//! How scripts and AI agents reach the running MingDesk (planning #34): one JSON request per connection, one JSON
//! line back, over a local channel only this user can write to. agent/ holds the command line and MCP server that
//! talk to it.
//!
//! Windows: the named pipe `\\.\pipe\mingdesk-<user name>`, closed to other computers; Windows' default access
//! for a pipe lets other users read at most, and a request needs writing. Elsewhere: a socket file in MingDesk's
//! settings folder, for this user only.
//!
//! Request: `{"cmd":"focus","window":12}`. Answer: `{"ok":…}` or `{"error":"…"}`.

use crate::desk::{self, Action, Desk};
use crate::service::Service;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;

/// Longest request read.
const MAX_REQUEST: u64 = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
enum Request {
    Status,
    Desk,
    Search { query: String },
    Act { action: Action },
    Snapshots,
    Snapshot { id: u64 },
    Take { name: Option<String> },
    #[serde(rename_all = "camelCase")]
    Restore {
        id: u64,
        #[serde(default)]
        close_unused: bool,
    },
    Delete { id: u64 },
}

type DeskFn = Box<dyn Fn() -> Result<Desk, String> + Send + Sync>;
type ActFn = Box<dyn Fn(Action) -> Result<(), String> + Send + Sync>;

pub struct Api {
    pub service: Arc<Service>,
    pub platform: &'static str,
    pub desk: DeskFn,
    pub act: ActFn,
}

impl Api {
    fn run(&self, request: &str) -> Result<Value, String> {
        let to = |v: Result<Value, serde_json::Error>| v.map_err(|e| e.to_string());
        let request: Request = serde_json::from_str(request).map_err(|e| format!("Not a request MingDesk knows: {e}"))?;
        match request {
            Request::Status => Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "platform": self.platform })),
            Request::Desk => to(serde_json::to_value((self.desk)()?)),
            Request::Search { query } => {
                let desk = (self.desk)()?;
                let found: Vec<_> = desk::search(&desk, &query)
                    .into_iter()
                    .filter_map(|id| desk.windows().find(|w| w.id == id))
                    .collect();
                to(serde_json::to_value(found))
            }
            Request::Act { action } => (self.act)(action).map(|_| json!(true)),
            Request::Snapshots => to(serde_json::to_value(self.service.view()?)),
            Request::Snapshot { id } => to(serde_json::to_value(self.service.get(id)?)),
            Request::Take { name } => self.service.take(name).map(|(id, updated)| json!({ "id": id, "updated": updated })),
            Request::Restore { id, close_unused } => self.service.restore(id, close_unused).map(|_| json!(true)),
            Request::Delete { id } => self.service.delete(id).map(|_| json!(true)),
        }
    }

    fn answer<S: Read + Write>(&self, stream: S) {
        let mut reader = BufReader::new(stream.take(MAX_REQUEST));
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            return;
        }
        let reply = match self.run(&line) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": e }),
        };
        let mut stream = reader.into_inner().into_inner();
        let _ = stream.write_all(format!("{reply}\n").as_bytes());
        let _ = stream.flush();
    }
}

/// Serves requests on the pipe or socket `at` until MingDesk quits.
pub fn start(at: String, api: Api) {
    let _ = std::thread::Builder::new().name("mingdesk-agent".into()).spawn(move || {
        if let Err(e) = serve(&at, Arc::new(api)) {
            crate::log::event(&format!("command line access is off: {e}"));
        }
    });
}

#[cfg(target_os = "windows")]
pub fn address(_config: &std::path::Path) -> String {
    format!(r"\\.\pipe\mingdesk-{}", std::env::var("USERNAME").unwrap_or_default().to_lowercase())
}

#[cfg(not(target_os = "windows"))]
pub fn address(config: &std::path::Path) -> String {
    config.join("agent.sock").display().to_string()
}

#[cfg(target_os = "windows")]
fn serve(at: &str, api: Arc<Api>) -> Result<(), String> {
    use std::fs::File;
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
        PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::core::HSTRING;

    let name = HSTRING::from(at);
    let open = |first: bool| -> Result<HANDLE, String> {
        // The first one must be ours: another program can't have taken the name before.
        let first = if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
        // SAFETY: the name outlives the call; the handle is checked before use.
        let h = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX | first,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                None,
            )
        };
        if h.is_invalid() { Err(windows::core::Error::from_thread().to_string()) } else { Ok(h) }
    };
    let mut pipe = open(true)?;
    loop {
        // SAFETY: `pipe` is a live pipe handle; waits for a client.
        let connected = match unsafe { ConnectNamedPipe(pipe, None) } {
            Ok(()) => true,
            Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
        };
        // The next one opens before this one closes, so the name stays ours.
        let next = open(false)?;
        // SAFETY: this File is the handle's only owner from here and closes it.
        let file = unsafe { File::from_raw_handle(pipe.0) };
        pipe = next;
        if connected {
            let api = api.clone();
            std::thread::spawn(move || {
                let keep = file.try_clone();
                api.answer(file);
                // Waits until the client has read the answer; closing a pipe drops what's unread.
                if let Ok(f) = keep {
                    let _ = f.sync_all();
                }
            });
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn serve(at: &str, api: Arc<Api>) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    if UnixStream::connect(at).is_ok() {
        return Err("another MingDesk is answering".into());
    }
    let _ = std::fs::remove_file(at); // left by a MingDesk that has quit
    let listener = UnixListener::bind(at).map_err(|e| e.to_string())?;
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    for stream in listener.incoming().flatten() {
        let api = api.clone();
        std::thread::spawn(move || api.answer(stream));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Known;
    use crate::platform::{Platform, Rect};
    use crate::platform::fake::{FakePlatform, display, window};

    fn api(platform: Arc<dyn Platform>, file: std::path::PathBuf) -> Api {
        let (a, b) = (platform.clone(), platform.clone());
        Api {
            service: Service::new(platform.clone(), file, || {}),
            platform: platform.name(),
            desk: Box::new(move || Ok(desk::build(&a.snapshot()?, &Known::default()))),
            act: Box::new(move |x| desk::perform(b.as_ref(), &x)),
        }
    }

    fn fake() -> Arc<FakePlatform> {
        let r = Rect::new(0.0, 0.0, 800.0, 600.0);
        Arc::new(FakePlatform::with(
            vec![display("one", r, true)],
            vec![window(1, "Notes", "shopping", r, 0), window(2, "Mail", "inbox", r, 1)],
        ))
    }

    #[test]
    fn requests_reach_the_desk_and_mistakes_are_errors() {
        let p = fake();
        let api = api(p.clone(), std::env::temp_dir().join("mingdesk-agent-none.json"));
        assert_eq!(api.run(r#"{"cmd":"search","query":"inbox"}"#).unwrap()[0]["id"], 2);
        api.run(r#"{"cmd":"act","action":{"kind":"focus","window":2}}"#).unwrap();
        assert_eq!(p.actions.lock().unwrap().as_slice(), ["focus 2"]);
        assert!(api.run(r#"{"cmd":"format"}"#).unwrap_err().contains("Not a request"));
        assert!(api.run(r#"{"cmd":"restore","id":99}"#).unwrap_err().contains("no snapshot 99"));
    }

    /// For agent/test: serves made-up windows (or, with MINGDESK_REAL=1, this computer's) on MINGDESK_ADDRESS for
    /// MINGDESK_SERVE seconds, or until stdin closes.
    #[test]
    #[ignore]
    fn serve_for_the_agent_tests() {
        let var = |n: &str| std::env::var(n).ok();
        let at = var("MINGDESK_ADDRESS").expect("MINGDESK_ADDRESS");
        let secs = var("MINGDESK_SERVE").and_then(|s| s.parse().ok()).unwrap_or(20);
        let platform: Arc<dyn Platform> =
            if var("MINGDESK_REAL").is_some() { Arc::from(crate::platform::current()) } else { fake() };
        let file = std::env::temp_dir().join(format!("mingdesk-agent-{}", std::process::id())).join("snapshots.json");
        start(at, api(platform, file.clone()));
        // Until the tests let go of stdin, or the time is up.
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(std::time::Duration::from_secs(secs));
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}
