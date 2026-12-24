//! What MingDesk needs from the operating system, behind one trait so each OS gets its own implementation
//! (PLAN.md §4). M0 covered the permission MingDesk needs before it can see other apps' windows; M1 adds the
//! snapshot of every display and window, and focusing, minimizing and closing windows.
//!
//! Coordinates: one system throughout (PLAN.md §9), global points with the origin at the top-left of the main
//! display and y growing downwards. That is what CoreGraphics and Accessibility use on the Mac; each platform
//! converts anything else at its edge.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(target_os = "windows")]
mod windows;
/// This PC's Windows version and model, for Export desk.
#[cfg(target_os = "windows")]
pub use self::windows::{model as windows_model, os_version as windows_version};

/// Whether MingDesk may see and control other apps' windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    /// Allowed: on the Mac, MingDesk is ticked under Accessibility.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Granted,
    /// Not yet: the board shows the steps to allow it.
    Missing,
    /// This OS asks for no permission (Windows, Linux on X11).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    NotNeeded,
}

impl Permission {
    pub fn usable(self) -> bool {
        matches!(self, Permission::Granted | Permission::NotNeeded)
    }
}

/// A rectangle in global points (see the module comment).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    /// Area shared with `other`; 0 when they don't touch.
    pub fn overlap(&self, other: &Rect) -> f64 {
        let w = self.right().min(other.right()) - self.x.max(other.x);
        let h = self.bottom().min(other.bottom()) - self.y.max(other.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
    pub fn area(&self) -> f64 {
        self.w.max(0.0) * self.h.max(0.0)
    }
    /// What's left of this rectangle with `cut` taken out: up to four pieces (above, below, left, right).
    pub fn minus(&self, cut: &Rect) -> Vec<Rect> {
        if self.overlap(cut) == 0.0 {
            return vec![*self];
        }
        let top = cut.y.max(self.y);
        let bottom = cut.bottom().min(self.bottom());
        let mut pieces = Vec::new();
        if top > self.y {
            pieces.push(Rect::new(self.x, self.y, self.w, top - self.y));
        }
        if bottom < self.bottom() {
            pieces.push(Rect::new(self.x, bottom, self.w, self.bottom() - bottom));
        }
        if cut.x > self.x {
            pieces.push(Rect::new(self.x, top, cut.x - self.x, bottom - top));
        }
        if cut.right() < self.right() {
            pieces.push(Rect::new(
                cut.right(),
                top,
                self.right() - cut.right(),
                bottom - top,
            ));
        }
        pieces
    }
    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }
}

/// A display the OS reports as connected. Mirrored displays come through once (the platform keeps one of each
/// mirror set), so every display here is a separate place a window can be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    /// Stable across unplugging and waking (on the Mac, the display's UUID), unlike the OS's display number.
    pub id: String,
    /// What System Settings calls it, e.g. "Built-in Retina Display" or "DELL U2723QE".
    pub name: String,
    pub frame: Rect,
    /// The display with the menu bar, whose top-left corner is the origin.
    pub main: bool,
}

/// One window as the OS reports it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    /// The OS's window number (CGWindowID on the Mac); what the actions take.
    pub id: u32,
    pub pid: i32,
    pub app: String,
    /// Bundle id on the Mac, executable path elsewhere; None when the OS won't say.
    pub app_id: Option<String>,
    /// Empty when the OS won't say, e.g. a window on another desktop that Accessibility can't see.
    pub title: String,
    pub frame: Rect,
    pub minimized: bool,
    pub full_screen: bool,
    /// False for a window on another Mission Control desktop: listed, but MingDesk can't move it (PLAN.md §8).
    pub on_current_desktop: bool,
    /// The desktop (Mission Control space) it's on, when the OS says (PLAN.md §7.12).
    pub desktop: Option<u64>,
    /// The window that has keyboard focus, if it's this one.
    pub focused: bool,
    /// Stacking order, 0 = front-most. Minimized windows have no place in it and come after every visible one.
    pub order: u32,
}

/// A desktop in Mission Control: an ordinary one ("Desktop 2") or a window's full-screen space.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Desktop {
    pub id: u64,
    /// The display it belongs to (`Display::id`).
    pub display: String,
    /// Its place on that display, left to right in Mission Control, from 1.
    pub index: u32,
    /// A full-screen window's space rather than an ordinary desktop.
    pub full_screen: bool,
    /// The one showing on its display now.
    pub current: bool,
}

/// Everything the OS reports at one moment.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Snapshot {
    pub displays: Vec<Display>,
    pub windows: Vec<WindowInfo>,
    /// Empty when the OS won't say (the private calls failed, or another OS).
    pub desktops: Vec<Desktop>,
}

/// What it takes to bring a window back after its app has quit, beyond `WindowInfo` (snapshots.rs).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reopen {
    /// A Windows Store app's id (AUMID): its exe can't be started by path, and the path changes on every update.
    pub store_id: Option<String>,
    /// The folder a File Explorer window shows.
    pub folder: Option<String>,
    pub maximized: bool,
}

/// How a window should sit once it's placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sit {
    Normal,
    Maximized,
    Minimized,
}

/// What changed, as a platform reports it to MingDesk's live refresh (live.rs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A window opened, closed, moved, resized, was retitled, minimized or focused; an app launched, quit, hid
    /// or came forward; or the desktop changed. Worth a refresh while the board or switcher is showing.
    Windows,
    /// A display was added, removed or rearranged: always worth a refresh, to keep setups current.
    Displays,
}

/// Where a platform sends changes. Called from any thread, often in bursts.
pub type Sink = Arc<dyn Fn(Change) + Send + Sync>;

pub trait Platform: Send + Sync {
    /// Short name of the OS, shown in the board's footer.
    fn name(&self) -> &'static str;
    fn permission(&self) -> Permission;
    /// Asks the OS to list MingDesk in its permission settings (and, on the Mac, shows the system prompt once).
    fn request_permission(&self);
    /// Opens the settings page where the user allows MingDesk.
    fn open_permission_settings(&self) -> Result<(), String>;

    /// Every connected display and every app window, now.
    fn snapshot(&self) -> Result<Snapshot, String>;
    /// Brings the window to the front and gives it focus, activating its app (and restoring it if minimized).
    fn focus(&self, window: u32) -> Result<(), String>;
    fn minimize(&self, window: u32) -> Result<(), String>;
    /// Asks the window to close, as its close button would; the app may still ask to save first.
    fn close(&self, window: u32) -> Result<(), String>;
    /// Activates the app with all of its windows in front.
    fn bring_app_forward(&self, pid: i32) -> Result<(), String>;

    /// Starts telling `sink` about changes, for as long as MingDesk runs. Platforms that can't watch leave it
    /// to the refresh's timer.
    fn watch(&self, _sink: Sink) {}

    /// Whether this platform can reopen apps and place windows (the methods below). The board hides snapshots
    /// where it can't.
    fn can_restore(&self) -> bool {
        false
    }
    /// What each window needs to be reopened, in the same order.
    fn reopen_details(&self, windows: &[WindowInfo]) -> Vec<Reopen> {
        vec![Reopen::default(); windows.len()]
    }
    /// Starts an app, or opens the folder for a file manager's window. Returns before its window shows.
    fn launch(&self, _app_id: &str, _how: &Reopen) -> Result<(), String> {
        Err("MingDesk can't reopen apps on this system yet.".into())
    }
    fn place(&self, _window: u32, _frame: Rect, _sit: Sit) -> Result<(), String> {
        Err("MingDesk can't move windows on this system yet.".into())
    }
    /// Places several windows, at once where the platform can. One answer each, in the same order.
    fn place_all(&self, moves: &[(u32, Rect, Sit)]) -> Vec<Result<(), String>> {
        moves.iter().map(|(id, frame, sit)| self.place(*id, *frame, *sit)).collect()
    }
    /// Puts these windows in this stacking order, back-most first, without activating any.
    fn restack(&self, _back_to_front: &[u32]) {}
    /// Asks an app the layout doesn't have to close ("Close unused apps"); it may still ask to save. `windows` are
    /// all of its windows; the ones on another desktop, out of sight, stay.
    fn close_unused(&self, windows: &[WindowInfo]) -> Result<(), String> {
        let mut out = Err("It has no window in sight.".into());
        for w in windows.iter().filter(|w| w.on_current_desktop) {
            out = self.close(w.id).or(out);
        }
        out
    }
    /// Identifies this sign-in: the same until the user signs out or the computer restarts.
    fn session(&self) -> Option<String> {
        None
    }
    /// True while the user is being signed out or the computer is shutting down (apps are closing).
    fn ending(&self) -> bool {
        false
    }

    /// The app's icon as a PNG, from its `WindowInfo::app_id`, about 64 px square. None when the OS has none to
    /// give, or the platform doesn't read icons yet: the board then shows the app's initial.
    fn app_icon(&self, _app_id: &str) -> Option<Vec<u8>> {
        None
    }
}

pub fn current() -> Box<dyn Platform> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacPlatform)
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(self::windows::WinPlatform)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Box::new(other::OtherPlatform)
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::sync::Mutex;

    /// A platform the test sets up (permission, displays, windows), recording what MingDesk asked of it.
    pub struct FakePlatform {
        pub permission: Mutex<Permission>,
        pub requests: Mutex<u32>,
        pub settings_opened: Mutex<u32>,
        pub snapshot: Mutex<Snapshot>,
        /// Every action, as "focus 12", "close 7", "forward 501".
        pub actions: Mutex<Vec<String>>,
        /// How many snapshots MingDesk has taken.
        pub snapshots_taken: Mutex<u32>,
        /// The sink MingDesk passed to `watch`, so a test can report changes.
        pub sink: Mutex<Option<Sink>>,
        /// Windows an app opens when it's launched, by app id.
        pub opens: Mutex<Vec<(String, WindowInfo)>>,
        pub ending: Mutex<bool>,
        pub session: Mutex<String>,
    }

    impl FakePlatform {
        pub fn new(permission: Permission) -> Self {
            Self {
                permission: Mutex::new(permission),
                requests: Mutex::new(0),
                settings_opened: Mutex::new(0),
                snapshot: Mutex::new(Snapshot::default()),
                actions: Mutex::new(Vec::new()),
                snapshots_taken: Mutex::new(0),
                sink: Mutex::new(None),
                opens: Mutex::new(Vec::new()),
                ending: Mutex::new(false),
                session: Mutex::new("first".into()),
            }
        }

        pub fn with(displays: Vec<Display>, windows: Vec<WindowInfo>) -> Self {
            let p = Self::new(Permission::Granted);
            *p.snapshot.lock().unwrap() = Snapshot {
                displays,
                windows,
                desktops: Vec::new(),
            };
            p
        }

        fn record(&self, verb: &str, id: i64) -> Result<(), String> {
            self.actions.lock().unwrap().push(format!("{verb} {id}"));
            let snap = self.snapshot.lock().unwrap();
            let known = if verb == "forward" {
                snap.windows.iter().any(|w| i64::from(w.pid) == id)
            } else {
                snap.windows.iter().any(|w| i64::from(w.id) == id)
            };
            if known {
                Ok(())
            } else {
                Err(format!("{verb}: nothing with id {id}"))
            }
        }
    }

    /// A display for tests.
    pub fn display(id: &str, frame: Rect, main: bool) -> Display {
        Display {
            id: id.into(),
            name: format!("Display {id}"),
            frame,
            main,
        }
    }

    /// A visible window for tests; tweak fields with struct update syntax.
    pub fn window(id: u32, app: &str, title: &str, frame: Rect, order: u32) -> WindowInfo {
        WindowInfo {
            id,
            pid: 100 + app.len() as i32,
            app: app.into(),
            app_id: Some(format!("com.example.{}", app.to_lowercase())),
            title: title.into(),
            frame,
            minimized: false,
            full_screen: false,
            on_current_desktop: true,
            desktop: None,
            focused: false,
            order,
        }
    }

    impl Platform for FakePlatform {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn permission(&self) -> Permission {
            *self.permission.lock().unwrap()
        }
        fn request_permission(&self) {
            *self.requests.lock().unwrap() += 1;
        }
        fn open_permission_settings(&self) -> Result<(), String> {
            *self.settings_opened.lock().unwrap() += 1;
            Ok(())
        }
        fn snapshot(&self) -> Result<Snapshot, String> {
            *self.snapshots_taken.lock().unwrap() += 1;
            Ok(self.snapshot.lock().unwrap().clone())
        }
        fn watch(&self, sink: Sink) {
            *self.sink.lock().unwrap() = Some(sink);
        }
        fn focus(&self, window: u32) -> Result<(), String> {
            self.record("focus", window.into())
        }
        fn minimize(&self, window: u32) -> Result<(), String> {
            self.record("minimize", window.into())
        }
        fn close(&self, window: u32) -> Result<(), String> {
            self.record("close", window.into())
        }
        fn bring_app_forward(&self, pid: i32) -> Result<(), String> {
            self.record("forward", pid.into())
        }
        fn can_restore(&self) -> bool {
            true
        }
        fn launch(&self, app_id: &str, _how: &Reopen) -> Result<(), String> {
            self.actions.lock().unwrap().push(format!("launch {app_id}"));
            let mut opens = self.opens.lock().unwrap();
            if !opens.iter().any(|(a, _)| a == app_id) {
                return Err("not installed".into());
            }
            let mut snap = self.snapshot.lock().unwrap();
            opens.retain(|(a, w)| {
                if a == app_id {
                    snap.windows.push(w.clone());
                }
                a != app_id
            });
            Ok(())
        }
        fn place(&self, window: u32, frame: Rect, sit: Sit) -> Result<(), String> {
            self.record(if sit == Sit::Minimized { "place-min" } else { "place" }, window.into())?;
            let mut snap = self.snapshot.lock().unwrap();
            let w = snap.windows.iter_mut().find(|w| w.id == window).unwrap();
            w.frame = frame;
            w.minimized = sit == Sit::Minimized;
            Ok(())
        }
        fn restack(&self, back_to_front: &[u32]) {
            self.actions.lock().unwrap().push(format!("restack {back_to_front:?}"));
        }
        fn session(&self) -> Option<String> {
            Some(self.session.lock().unwrap().clone())
        }
        fn ending(&self) -> bool {
            *self.ending.lock().unwrap()
        }
    }

    #[test]
    fn overlap_and_union() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(a.overlap(&Rect::new(50.0, 50.0, 100.0, 100.0)), 2500.0);
        assert_eq!(
            a.overlap(&Rect::new(100.0, 0.0, 10.0, 10.0)),
            0.0,
            "touching edges don't overlap"
        );
        assert_eq!(
            a.overlap(&Rect::new(-50.0, -50.0, 60.0, 60.0)),
            100.0,
            "negative coordinates"
        );
        assert_eq!(
            a.union(&Rect::new(-10.0, 120.0, 20.0, 20.0)),
            Rect::new(-10.0, 0.0, 110.0, 140.0)
        );
    }
}
