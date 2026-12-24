//! MingDesk's core: the menu-bar icon, the board window and the commands the board calls.

mod agent;
mod desk;
mod hub;
mod live;
mod log;
#[cfg(target_os = "macos")]
mod mac_app;
mod platform;
mod service;
mod snapshots;

use platform::{Change, Permission, Platform};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

const BOARD: &str = "main";
/// How MingDesk is started at sign-in, when that setting is on.
const AT_SIGN_IN: &str = "--at-sign-in";
/// How long after starting an activation can still be macOS's own, not the user's.
#[cfg(target_os = "macos")]
const STARTING: std::time::Duration = std::time::Duration::from_secs(5);

type PlatformState = Arc<dyn Platform>;
/// Snapshots of the desk; set up once the settings folder is known.
type SnapState = Arc<service::Service>;
/// Displays and setups seen so far (PLAN.md §9), saved to known.json in MingDesk's settings folder.
type KnownState = Mutex<desk::Known>;
/// Nudges the refresh thread, e.g. when the board is shown.
type NudgeState = Mutex<Option<Sender<Change>>>;

/// The event the board listens to for a changed desk.
const DESK_EVENT: &str = "desk";
/// ...and for a snapshot taken, deleted, or being restored.
const SNAPSHOTS_EVENT: &str = "snapshots";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    permission: Permission,
    platform: &'static str,
    version: &'static str,
}

fn status_of(platform: &dyn Platform) -> Status {
    Status {
        permission: platform.permission(),
        platform: platform.name(),
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// The board's "Allow access" button: have the OS list MingDesk, then open the page where the user ticks it.
fn allow_access_on(platform: &dyn Platform) -> Result<Status, String> {
    if platform.permission() == Permission::Missing {
        platform.request_permission();
        platform.open_permission_settings()?;
    }
    Ok(status_of(platform))
}

#[tauri::command]
fn status(platform: State<'_, PlatformState>) -> Status {
    status_of(platform.as_ref())
}

#[tauri::command]
fn allow_access(platform: State<'_, PlatformState>) -> Result<Status, String> {
    allow_access_on(platform.as_ref())
}

/// The desk as it is now: displays (ghosts included), their windows, and off-screen windows.
fn desk_of(platform: &dyn Platform, known: &KnownState) -> Result<desk::Desk, String> {
    if !platform.permission().usable() {
        return Ok(desk::Desk::default());
    }
    let snapshot = platform.snapshot()?;
    let mut known = known.lock().map_err(|e| e.to_string())?;
    known.remember(&snapshot.displays);
    Ok(desk::build(&snapshot, &known))
}

#[tauri::command]
fn desk(
    platform: State<'_, PlatformState>,
    known: State<'_, KnownState>,
) -> Result<desk::Desk, String> {
    desk_of(platform.as_ref(), &known)
}

/// "Export desk": the desk as it is now and the Mac it came from, saved as JSON in Downloads and shown in
/// Finder. For trying board designs on a real desk in the browser preview (`?snapshot=`, src/desk/api.ts).
/// The file holds real window titles: keep it out of the repo (`snapshots/` is git-ignored).
#[tauri::command]
fn export_desk(
    _app: AppHandle,
    platform: State<'_, PlatformState>,
    known: State<'_, KnownState>,
    stamp: String,
) -> Result<String, String> {
    let desk = desk_of(platform.as_ref(), &known)?;
    #[cfg(not(target_os = "windows"))]
    let (os, model) = (
        command_output("sw_vers", &["-productVersion"]),
        command_output("sysctl", &["-n", "hw.model"]),
    );
    #[cfg(target_os = "windows")]
    let (os, model) = (platform::windows_version(), platform::windows_model());
    let file = serde_json::json!({
        "kind": "mingdesk-snapshot",
        "format": 1,
        "exported": stamp,
        "version": env!("CARGO_PKG_VERSION"),
        "platform": platform.name(),
        "os": os,
        "model": model,
        "desk": desk,
    });
    #[cfg(not(target_os = "windows"))]
    let downloads = PathBuf::from(std::env::var_os("HOME").ok_or("No home folder to save into.")?)
        .join("Downloads");
    // Windows lets people move Downloads (to another drive, to OneDrive): ask for the known folder.
    #[cfg(target_os = "windows")]
    let downloads = _app
        .path()
        .download_dir()
        .map_err(|e| format!("No Downloads folder to save into: {e}"))?;
    let name: String = stamp
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let path = downloads.join(format!("MingDesk desk {name}.json"));
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
    log::event(&format!("exported the desk to {}", path.display()));
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(&path)
        .spawn();
    // Opens a File Explorer window with the file selected. The comma belongs to the switch, so the path is
    // passed raw rather than as a separately quoted argument.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn();
    }
    Ok(path.display().to_string())
}

/// A short command's trimmed output (for the export's OS version and Mac model), or None.
#[cfg(not(target_os = "windows"))]
fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// An app's icon for the board's badges, as a `data:image/png;base64,…` URL; None when the platform has none
/// (the board then shows the app's initial). The board asks once per app and keeps the answer.
#[tauri::command]
fn app_icon(platform: State<'_, PlatformState>, app_id: String) -> Option<String> {
    platform
        .app_icon(&app_id)
        .map(|png| format!("data:image/png;base64,{}", base64(&png)))
}

/// Standard base64 with padding (for icon data URLs).
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ABC[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// The switcher's search over the desk as it is now: window ids, best match first.
#[tauri::command]
fn search(
    platform: State<'_, PlatformState>,
    known: State<'_, KnownState>,
    query: String,
) -> Result<Vec<u32>, String> {
    Ok(desk::search(&desk_of(platform.as_ref(), &known)?, &query))
}

#[tauri::command]
fn act(app: AppHandle, action: desk::Action) -> Result<(), String> {
    act_on(&app, action)
}

/// What the board and the command line both do with a window.
fn act_on(app: &AppHandle, action: desk::Action) -> Result<(), String> {
    let platform = app.state::<PlatformState>();
    use desk::Action::*;
    // MingDesk's own board is listed too; act on it through Tauri, not Accessibility.
    let own = std::process::id() as i32;
    let on_own = match &action {
        BringAppForward { pid } => *pid == own,
        Focus { window } | Minimize { window } | Close { window } => platform
            .snapshot()
            .is_ok_and(|s| s.windows.iter().any(|w| w.id == *window && w.pid == own)),
    };
    if !on_own {
        return desk::perform(platform.as_ref(), &action);
    }
    let board = app
        .get_webview_window(BOARD)
        .ok_or("The board is missing.")?;
    match action {
        Focus { .. } | BringAppForward { .. } => show_board(app),
        Minimize { .. } => board.minimize().map_err(|e| e.to_string())?,
        // Closing the board hides it, as its own close button does.
        Close { .. } => board.hide().map_err(|e| e.to_string())?,
    }
    Ok(())
}

#[tauri::command]
fn snapshots(snaps: State<'_, SnapState>) -> Result<service::View, String> {
    snaps.view()
}

/// Async, so reading every window's app and folder doesn't hold up the board.
#[tauri::command(async)]
fn take_snapshot(snaps: State<'_, SnapState>, name: Option<String>) -> Result<u64, String> {
    snaps.take(name).map(|(id, _)| id)
}

#[tauri::command]
fn restore_snapshot(snaps: State<'_, SnapState>, id: u64, close_unused: bool) -> Result<(), String> {
    snaps.restore(id, close_unused)
}

#[tauri::command]
fn delete_snapshot(snaps: State<'_, SnapState>, id: u64) -> Result<(), String> {
    snaps.delete(id)
}

#[tauri::command]
fn dismiss_snapshot(snaps: State<'_, SnapState>, id: u64) -> Result<(), String> {
    snaps.dismiss(id)
}

/// "Start MingDesk when I sign in": off until the user turns it on. The OS holds the setting (the Run key on
/// Windows, a LaunchAgent on the Mac), so what the board shows is what will happen.
#[tauri::command]
fn starts_at_sign_in(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
fn set_starts_at_sign_in(app: AppHandle, on: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let auto = app.autolaunch();
    if on { auto.enable() } else { auto.disable() }.map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    mac_app::starts_itself(on);
    Ok(())
}

/// Whether to open the board as MingDesk starts: always when the user opened it; at sign-in only when there's a
/// desk to offer back, and quietly in the tray otherwise.
fn opens_board(at_sign_in: bool, offer: bool) -> bool {
    !at_sign_in || offer
}

/// Snapshots, and the pipe or socket the command line and MCP server use.
fn start_snapshots(app: &AppHandle) -> tauri::Result<()> {
    let config = app.path().app_config_dir()?;
    std::fs::create_dir_all(&config)?;
    let platform = app.state::<PlatformState>().inner().clone();
    let handle = app.clone();
    let service = service::Service::new(platform.clone(), config.join("snapshots.json"), move || {
        let _ = handle.emit(SNAPSHOTS_EVENT, ());
    });
    service.start_keeping();
    app.manage::<SnapState>(service.clone());
    let (a, b) = (app.clone(), app.clone());
    agent::start(
        agent::address(&config),
        agent::Api {
            service,
            platform: platform.name(),
            desk: Box::new(move || {
                desk_of(a.state::<PlatformState>().inner().as_ref(), a.state::<KnownState>().inner())
            }),
            act: Box::new(move |action| act_on(&b, action)),
        },
    );
    Ok(())
}

/// Saves the remembered displays and setups after the board changed them, and refreshes the desk.
fn after_setup_change(app: &AppHandle, known: &desk::Known) -> Result<(), String> {
    if let Some(path) = known_path(app) {
        live::save(&path, known)?;
    }
    if let Some(tx) = app.state::<NudgeState>().lock().unwrap().as_ref() {
        let _ = tx.send(Change::Displays);
    }
    Ok(())
}

/// "This is a setup of its own": the displays connected now become a setup, and their ghosts go.
#[tauri::command]
fn adopt_setup(
    app: AppHandle,
    platform: State<'_, PlatformState>,
    known: State<'_, KnownState>,
) -> Result<(), String> {
    let displays = platform.snapshot()?.displays;
    let mut known = known.lock().map_err(|e| e.to_string())?;
    if known.adopt(&displays) {
        after_setup_change(&app, &known)?;
    }
    Ok(())
}

#[tauri::command]
fn rename_setup(
    app: AppHandle,
    known: State<'_, KnownState>,
    id: String,
    name: String,
) -> Result<(), String> {
    let mut known = known.lock().map_err(|e| e.to_string())?;
    if known.rename_setup(&id, &name) {
        after_setup_change(&app, &known)?;
    }
    Ok(())
}

#[tauri::command]
fn forget_setup(app: AppHandle, known: State<'_, KnownState>, id: String) -> Result<(), String> {
    let mut known = known.lock().map_err(|e| e.to_string())?;
    if known.forget_setup(&id) {
        after_setup_change(&app, &known)?;
    }
    Ok(())
}

#[tauri::command]
fn open_permission_settings(platform: State<'_, PlatformState>) -> Result<(), String> {
    platform.open_permission_settings()
}

fn show_board(app: &AppHandle) {
    // Closing the board hides the app too; bring the app back before its window.
    #[cfg(target_os = "macos")]
    let _ = app.show();
    if let Some(board) = app.get_webview_window(BOARD) {
        let unmin = board.unminimize();
        let shown = board.show();
        let focused = board.set_focus();
        log::event(&format!(
            "show_board unminimize={unmin:?} show={shown:?} focus={focused:?}"
        ));
    } else {
        log::event("show_board: no board window");
    }
    // Windows may have changed while it was hidden.
    if let Some(tx) = app.state::<NudgeState>().lock().unwrap().as_ref() {
        let _ = tx.send(Change::Windows);
    }
}

fn known_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|d| d.join("known.json"))
}

fn showing(app: &AppHandle) -> bool {
    app.get_webview_window(BOARD)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// The refresh thread (live.rs has the rules): waits for a change or the backstop timer, lets a burst settle,
/// then takes a snapshot if one is wanted, saves remembered displays and tells the board.
fn start_live(app: &AppHandle) {
    let (tx, rx) = mpsc::channel::<Change>();
    let sink_tx = Mutex::new(tx.clone());
    app.state::<PlatformState>().watch(Arc::new(move |change| {
        let _ = sink_tx.lock().unwrap().send(change);
    }));
    *app.state::<NudgeState>().lock().unwrap() = Some(tx);
    let app = app.clone();
    std::thread::Builder::new()
        .name("mingdesk-live".into())
        .spawn(move || {
            let mut state = live::Live::default();
            loop {
                let mut tick = live::Tick::default();
                let mut note = |c: Change| match c {
                    Change::Windows => tick.windows = true,
                    Change::Displays => tick.displays = true,
                };
                match rx.recv_timeout(live::POLL) {
                    Ok(first) => {
                        note(first);
                        std::thread::sleep(live::SETTLE);
                        rx.try_iter().for_each(&mut note);
                    }
                    Err(RecvTimeoutError::Timeout) => tick.timer = true,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                tick.showing = showing(&app);
                let platform = app.state::<PlatformState>();
                let known_state = app.state::<KnownState>();
                let mut known = known_state.lock().unwrap();
                match state.step(tick, platform.as_ref(), &mut known) {
                    Ok(step) => {
                        if step.save_known
                            && let Some(path) = known_path(&app)
                            && let Err(e) = live::save(&path, &*known)
                        {
                            eprintln!("MingDesk: couldn't save known displays: {e}");
                        }
                        drop(known);
                        if let Some(desk) = step.emit {
                            let _ = app.emit(DESK_EVENT, desk);
                        }
                    }
                    Err(e) => eprintln!("MingDesk: refresh failed: {e}"),
                }
            }
        })
        .expect("start the refresh thread");
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open MingDesk", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit MingDesk", true, Some("CmdOrCtrl+Q"))?;
    let menu = Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &quit])?;
    // The Mac's icon is a black template image the menu bar recolours; the Windows tray draws icons as they are,
    // so it gets the app icon, which shows on light and dark taskbars.
    #[cfg(not(target_os = "windows"))]
    let icon = include_bytes!("../icons/tray-template.png").as_slice();
    #[cfg(target_os = "windows")]
    let icon = include_bytes!("../icons/32x32.png").as_slice();
    let builder = TrayIconBuilder::with_id("mingdesk")
        .icon(tauri::image::Image::from_bytes(icon)?)
        .icon_as_template(true)
        .tooltip("MingDesk")
        .menu(&menu)
        // Windows: left-click opens the board, right-click shows the menu, as tray icons do there.
        .show_menu_on_left_click(cfg!(not(target_os = "windows")))
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                log::event("menu-bar icon: Open MingDesk");
                show_board(app);
            }
            "quit" => app.exit(0),
            _ => {}
        });
    #[cfg(target_os = "windows")]
    let builder = builder.on_tray_icon_event(|tray, event| {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            log::event("tray icon: left click");
            show_board(tray.app_handle());
        }
    });
    builder.build(app)?;
    Ok(())
}

/// The Four Ounces hub (kratner/fourounces-hub): while it runs, MingDesk is listed under its one menu-bar icon
/// and MingDesk's own icon is hidden; when it isn't running, MingDesk's icon comes back.
fn start_hub(app: &AppHandle) {
    let (a, b) = (app.clone(), app.clone());
    hub::start(
        "live.fourounces.mingdesk",
        "MingDesk",
        vec![("open", "Open MingDesk".into()), ("-", String::new()), ("quit", "Quit MingDesk".into())],
        move |on| {
            log::event(if on { "hub connected: own menu-bar icon hidden" } else { "hub gone: own menu-bar icon shown" });
            let h = a.clone();
            let _ = a.run_on_main_thread(move || {
                if let Some(t) = h.tray_by_id("mingdesk") {
                    let _ = t.set_visible(!on);
                }
            });
        },
        move |cmd| match cmd.action.as_str() {
            "open" => {
                log::event("hub menu: Open MingDesk");
                show_board(&b);
            }
            "quit" => b.exit(0),
            _ => {}
        },
    );
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![AT_SIGN_IN]),
        ))
        .manage::<PlatformState>(Arc::from(platform::current()))
        .manage::<KnownState>(Mutex::new(desk::Known::default()))
        .manage::<NudgeState>(Mutex::new(None))
        .invoke_handler(tauri::generate_handler![
            status,
            allow_access,
            open_permission_settings,
            desk,
            search,
            act,
            adopt_setup,
            rename_setup,
            forget_setup,
            export_desk,
            app_icon,
            snapshots,
            take_snapshot,
            restore_snapshot,
            delete_snapshot,
            dismiss_snapshot,
            starts_at_sign_in,
            set_starts_at_sign_in
        ])
        .setup(|app| {
            log::event(&format!("started, version {}", env!("CARGO_PKG_VERSION")));
            // A Dock app with the standard menus; the menu-bar icon stays too (PLAN.md §7.13, 2026-11-22).
            build_tray(app.handle())?;
            start_hub(app.handle());
            if let Some(path) = known_path(app.handle()) {
                *app.state::<KnownState>().lock().unwrap() = live::load(&path);
            }
            start_snapshots(app.handle())?;
            start_live(app.handle());
            // Launching MingDesk opens the board, as any Mac app opens its window.
            let at_sign_in = std::env::args().any(|a| a == AT_SIGN_IN);
            let offer = app.state::<SnapState>().view().is_ok_and(|v| v.offer.is_some());
            let opens = opens_board(at_sign_in, offer);
            if opens {
                show_board(app.handle());
            }
            #[cfg(target_os = "macos")]
            {
                use tauri_plugin_autostart::ManagerExt;
                mac_app::starts_itself(app.autolaunch().is_enabled().unwrap_or(false));
                // Starting makes MingDesk the active app. When the board is to stay closed, that first time only
                // hands focus back, so that a later ⌘-Tab to MingDesk is a real switch and opens the board.
                let started = std::time::Instant::now();
                let quiet = std::cell::Cell::new(!opens);
                let handle = app.handle().clone();
                mac_app::on_activate(move || {
                    if quiet.replace(false) && started.elapsed() < STARTING {
                        log::event("started at sign-in: staying in the background");
                        let _ = handle.hide();
                        return;
                    }
                    log::event("app became active");
                    show_board(&handle);
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the board hides it; MingDesk keeps running (Dock, menu bar) until Quit.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == BOARD
            {
                api.prevent_close();
                let _ = window.hide();
                // Also step back from being the active app, as ⌘H does: you land in the app you were using, and
                // ⌘-Tab to MingDesk is then a real switch, which opens the board (Keith's check 2026-11-22: with
                // MingDesk left active and windowless, ⌘-Tab to it did nothing).
                #[cfg(target_os = "macos")]
                let _ = window.app_handle().hide();
                log::event("board closed (board hidden, app hidden)");
            }
        });
    // About, Hide, Quit (⌘Q), Edit (copy and paste in the board's fields), Window. Settings… joins with the
    // hotkey setting (M1 step 5). Mac only: on Windows a menu bar would sit inside the board's window, and Windows
    // apps reach Quit from the tray.
    #[cfg(target_os = "macos")]
    let builder = builder.menu(tauri::menu::Menu::default);
    builder
        .build(tauri::generate_context!())
        .expect("error while starting MingDesk")
        .run(|_app, _event| {
            // A click on the Dock icon shows the board, whether or not it was open.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                let app = _app;
                log::event("dock icon clicked (reopen)");
                show_board(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform::fake::FakePlatform;

    #[test]
    fn allow_access_asks_the_os_and_opens_settings_when_missing() {
        let p = FakePlatform::new(Permission::Missing);
        let status = allow_access_on(&p).unwrap();
        assert_eq!(status.permission, Permission::Missing);
        assert_eq!(*p.requests.lock().unwrap(), 1);
        assert_eq!(*p.settings_opened.lock().unwrap(), 1);
    }

    #[test]
    fn allow_access_does_nothing_once_granted_or_not_needed() {
        for permission in [Permission::Granted, Permission::NotNeeded] {
            let p = FakePlatform::new(permission);
            assert_eq!(allow_access_on(&p).unwrap().permission, permission);
            assert_eq!(*p.requests.lock().unwrap(), 0);
            assert_eq!(*p.settings_opened.lock().unwrap(), 0);
        }
    }

    #[test]
    fn status_reports_the_grant_after_the_user_ticks_mingdesk() {
        let p = FakePlatform::new(Permission::Missing);
        assert!(!status_of(&p).permission.usable());
        *p.permission.lock().unwrap() = Permission::Granted;
        assert!(status_of(&p).permission.usable());
    }

    #[test]
    fn permission_serializes_as_the_board_expects() {
        assert_eq!(
            serde_json::to_string(&Permission::NotNeeded).unwrap(),
            "\"notNeeded\""
        );
        let json =
            serde_json::to_value(status_of(&FakePlatform::new(Permission::Granted))).unwrap();
        assert_eq!(json["permission"], "granted");
        assert_eq!(json["platform"], "fake");
    }

    #[test]
    fn the_desk_is_empty_until_access_is_allowed_and_remembers_displays_after() {
        use crate::platform::Rect;
        use platform::fake::display;
        let p = FakePlatform::with(
            vec![display("laptop", Rect::new(0.0, 0.0, 1512.0, 982.0), true)],
            vec![],
        );
        let known = KnownState::default();
        *p.permission.lock().unwrap() = Permission::Missing;
        assert!(desk_of(&p, &known).unwrap().displays.is_empty());
        assert!(
            known.lock().unwrap().displays.is_empty(),
            "nothing read without access"
        );
        *p.permission.lock().unwrap() = Permission::Granted;
        assert_eq!(desk_of(&p, &known).unwrap().displays.len(), 1);
        assert_eq!(known.lock().unwrap().displays.len(), 1);
    }

    #[test]
    fn at_sign_in_the_board_opens_only_to_offer_the_desk_back() {
        assert!(opens_board(false, false) && opens_board(false, true) && opens_board(true, true));
        assert!(!opens_board(true, false));
    }

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn this_machine_reports_a_permission_state() {
        // Real platform, no prompt: just proves the OS call links and returns.
        let _ = platform::current().permission();
    }
}
