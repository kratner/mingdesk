//! Four Ounces menu-bar hub: the client side. Copy this file into a Four Ounces app (src-tauri/src/hub.rs);
//! the canonical copy lives in kratner/fourounces-hub (client/hub.rs). See that repo's README for the protocol.
//!
//! Protocol v1: newline-delimited JSON over a Unix socket at
//!   ~/Library/Application Support/live.fourounces.hub/hub.sock
//! App → hub, once, on connecting:
//!   {"v":1,"id":"live.fourounces.mingchat","name":"MingChat","actions":[{"id":"open","label":"Open MingChat"},…]}
//! Hub → app, one line per message:
//!   {"action":"open","anchor":{"x":…,"y":…,"w":…,"h":…}}   a menu choice (anchor: the hub icon, physical px)
//!   {"action":"anchor","anchor":{…}}                         where the hub icon is now (no menu choice)
//! The app stays connected while it runs, so the hub lists exactly the apps that are running. While it is connected
//! the app hides its own menu-bar icon; when the connection drops (the hub quit) it shows it again and retries
//! every few seconds, so every app still works on its own.

use serde::Deserialize;

#[allow(dead_code)] // not every app opens anything under the hub icon
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct Command {
    pub action: String,
    #[serde(default)]
    pub anchor: Option<Anchor>,
}

/// Starts the connection thread. `on_hub(true)` when the hub is there (hide your icon), `on_hub(false)` when it
/// goes away (show it); `on_command` for each message. Both are called from a background thread.
#[cfg(unix)]
pub fn start(
    id: &'static str,
    name: &'static str,
    actions: Vec<(&'static str, String)>,
    on_hub: impl Fn(bool) + Send + 'static,
    on_command: impl Fn(Command) + Send + 'static,
) {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let Some(home) = std::env::var_os("HOME") else { return };
    let path = std::path::PathBuf::from(home).join("Library/Application Support/live.fourounces.hub/hub.sock");
    let hello = serde_json::json!({
        "v": 1, "id": id, "name": name,
        "actions": actions.iter().map(|(i, l)| serde_json::json!({ "id": i, "label": l })).collect::<Vec<_>>(),
    })
    .to_string()
        + "\n";
    let _ = std::thread::Builder::new().name("fourounces-hub".into()).spawn(move || {
        loop {
            if let Ok(mut s) = UnixStream::connect(&path) {
                if s.write_all(hello.as_bytes()).is_ok() {
                    on_hub(true);
                    if let Ok(r) = s.try_clone() {
                        for line in BufReader::new(r).lines() {
                            let Ok(line) = line else { break };
                            if let Ok(cmd) = serde_json::from_str::<Command>(&line) {
                                on_command(cmd);
                            }
                        }
                    }
                    on_hub(false);
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

#[cfg(not(unix))]
pub fn start(
    _id: &'static str,
    _name: &'static str,
    _actions: Vec<(&'static str, String)>,
    _on_hub: impl Fn(bool) + Send + 'static,
    _on_command: impl Fn(Command) + Send + 'static,
) {
}
