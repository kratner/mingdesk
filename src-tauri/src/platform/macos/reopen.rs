//! Bringing windows back after a restart, on the Mac: what to save about each one, starting its app again, and
//! putting the window where it was (snapshots.rs drives this; platform/windows/reopen.rs is the Windows side).
//!
//! App ids are bundle ids. macOS has no "maximized": `Sit::Maximized` only comes from a window that was full
//! screen, so that's what it goes back to.

use super::super::{Platform, Rect, Reopen, Sit, WindowInfo};
use super::ax::Element;
use super::{appkit, cg, element_for, ffi};
use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};
use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FINDER: &str = "com.apple.finder";
/// Limits on looking for a Finder window's folder, so a huge folder or a busy Finder can't hold up a snapshot.
const FOLDER_BUDGET: Duration = Duration::from_millis(400);
const FOLDER_ELEMENTS: usize = 2000;
const FILES_PER_LIST: usize = 4;
/// How long one Accessibility call may wait for an app while its window is placed, in seconds.
const PLACE_TIMEOUT: f32 = 1.0;
/// A window sliding into or out of the Dock, and into or out of full screen.
const DOCK_ANIMATION: Duration = Duration::from_millis(1500);
const FULL_SCREEN_ANIMATION: Duration = Duration::from_millis(3000);
/// When a logout that never finished is taken as called off, if macOS didn't say so.
const ENDING_LIMIT: Duration = Duration::from_secs(10 * 60);

pub fn details(windows: &[WindowInfo]) -> Vec<Reopen> {
    windows
        .iter()
        .map(|w| Reopen {
            folder: (w.app_id.as_deref() == Some(FINDER))
                .then(|| finder_folder(w))
                .flatten(),
            ..Default::default()
        })
        .collect()
}

/// The folder a Finder window shows. Finder leaves AXDocument empty, but the files listed in the window carry
/// their URLs: it's the folder above one of them that has the window's name. None for places that aren't one
/// folder (Recents, a search, AirDrop) and for an empty folder, which has no files to tell.
fn finder_folder(w: &WindowInfo) -> Option<String> {
    let named = |p: &Path| appkit::display_name(p).is_some_and(|n| n == w.title);
    // Finder can be set to show the whole path as the title.
    if w.title.starts_with('/') && Path::new(&w.title).is_dir() {
        return Some(w.title.clone());
    }
    let started = Instant::now();
    // Last one first: in column view the right-most column is the folder's own.
    let mut next = vec![element_for(w.id).ok()?.1];
    let mut tried: HashSet<PathBuf> = HashSet::new();
    let mut itself = None;
    for _ in 0..FOLDER_ELEMENTS {
        let Some(e) = next.pop() else { break };
        if started.elapsed() > FOLDER_BUDGET {
            break;
        }
        if let Some(path) = e.url("AXURL") {
            if let Some(f) = folder_above(&path, &mut tried, named) {
                return Some(f.display().to_string());
            }
            // In column view an empty folder shows only as the item picked in the column before it.
            if itself.is_none() && path.is_dir() && named(&path) {
                itself = Some(path.display().to_string());
            }
        }
        next.extend(worth_looking_at(&e));
    }
    itself
}

/// An element's children; of a list of files only a few, since all of them are in the same folder, and the
/// selected ones.
fn worth_looking_at(e: &Element) -> Vec<Element> {
    let mut children = e.children();
    if matches!(e.string("AXRole").as_deref(), Some("AXList" | "AXOutline" | "AXTable")) {
        children.truncate(FILES_PER_LIST);
        for selected in ["AXSelectedChildren", "AXSelectedRows"] {
            children.extend(e.elements(selected).into_iter().take(FILES_PER_LIST));
        }
    }
    children
}

/// The nearest folder above `item` that `named` accepts. `tried` skips folders already looked at.
fn folder_above(
    item: &Path,
    tried: &mut HashSet<PathBuf>,
    named: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    item.ancestors()
        .skip(1)
        .take_while(|p| tried.insert(p.to_path_buf()))
        .find(|p| named(p))
        .map(Path::to_path_buf)
}

/// `open` starts the app, or asks one that's running without windows for one, as a click in the Dock does.
/// -g: without bringing it forward.
pub fn launch(app_id: &str, how: &Reopen) -> Result<(), String> {
    let mut open = Command::new("/usr/bin/open");
    open.args(["-g", "-b", app_id]);
    if let Some(folder) = &how.folder {
        if !Path::new(folder).is_dir() {
            return Err(format!("The folder {folder} isn't there."));
        }
        open.arg(folder);
    }
    let out = open.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    if !appkit::installed(app_id) {
        return Err("The app isn't on this Mac any more.".into());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(format!("macOS couldn't start it: {}", why.lines().next().unwrap_or("no reason given")))
}

fn until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    loop {
        if done() {
            return true;
        }
        if started.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn close_to(a: &Rect, b: &Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() <= 1.0)
}

/// Apps side by side, each app's own windows one after the other (it answers one call at a time anyway).
/// Windows going to full screen come last, one by one: macOS animates each to a desktop of its own.
pub fn place_all(moves: &[(u32, Rect, Sit)]) -> Vec<Result<(), String>> {
    let listed = cg::windows();
    let mut out: Vec<Result<(), String>> = vec![Err("That window has closed.".into()); moves.len()];
    let mut apps: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for (n, (id, _, sit)) in moves.iter().enumerate() {
        if let Some(w) = listed.iter().find(|w| w.id == *id)
            && *sit != Sit::Maximized
        {
            apps.entry(w.pid).or_default().push(n);
        }
    }
    std::thread::scope(|s| {
        let all: Vec<_> = apps
            .iter()
            .map(|(pid, which)| (which, s.spawn(move || place_in_app(*pid, which, moves))))
            .collect();
        for (which, t) in all {
            let done = t
                .join()
                .unwrap_or_else(|_| vec![Err("It couldn't be moved.".into()); which.len()]);
            for (n, r) in which.iter().zip(done) {
                out[*n] = r;
            }
        }
    });
    for (n, (id, frame, sit)) in moves.iter().enumerate() {
        if *sit == Sit::Maximized {
            out[n] = element_for(*id).and_then(|(_, e)| full_screen(&e, *frame));
        }
    }
    out
}

fn place_in_app(pid: i32, which: &[usize], moves: &[(u32, Rect, Sit)]) -> Vec<Result<(), String>> {
    let app = Element::app(pid);
    // With this on (screen readers and some tools set it), apps animate each move and end up in the wrong place.
    let animated = app.boolean("AXEnhancedUserInterface") == Some(true)
        && app.set_bool("AXEnhancedUserInterface", false).is_ok();
    let windows = app.windows();
    let out = which
        .iter()
        .map(|&n| {
            let (id, frame, sit) = moves[n];
            match windows.iter().find(|e| e.window_id() == Some(id)) {
                Some(e) => place(e, frame, sit),
                None => place(&element_for(id)?.1, frame, sit), // on another desktop
            }
        })
        .collect();
    if animated {
        let _ = app.set_bool("AXEnhancedUserInterface", true);
    }
    out
}

fn place(e: &Element, want: Rect, sit: Sit) -> Result<(), String> {
    e.set_timeout(PLACE_TIMEOUT);
    leave_full_screen(e)?;
    let minimized = || e.boolean("AXMinimized") == Some(true);
    if sit != Sit::Minimized && minimized() {
        e.set_bool("AXMinimized", false)?;
        until(DOCK_ANIMATION, || !minimized());
    }
    move_to(e, want)?;
    if sit == Sit::Minimized && !minimized() {
        e.set_bool("AXMinimized", true)?;
        until(DOCK_ANIMATION, minimized);
    }
    Ok(())
}

/// Moves and resizes, and returns once the window is there. A window that keeps a size of its own (a fixed-size
/// one, or a Terminal's whole rows) isn't an error; one that can't be moved at all is.
fn move_to(e: &Element, want: Rect) -> Result<(), String> {
    let there = || e.frame().is_some_and(|f| close_to(&f, &want));
    let mut moved = Ok(());
    for _ in 0..2 {
        if there() {
            return Ok(());
        }
        // Size on both sides of the move: macOS trims a window to the display it's on, before and after.
        let _ = e.set_size(want.w, want.h);
        moved = e.set_position(want.x, want.y);
        let _ = e.set_size(want.w, want.h);
        if until(Duration::from_millis(200), there) {
            return Ok(());
        }
    }
    moved
}

fn is_full_screen(e: &Element) -> bool {
    e.boolean("AXFullScreen") == Some(true)
}

fn leave_full_screen(e: &Element) -> Result<(), String> {
    if !is_full_screen(e) {
        return Ok(());
    }
    let full = e.frame();
    e.set_bool("AXFullScreen", false)?;
    // The attribute changes as the animation starts, and the frame as it lands.
    until(FULL_SCREEN_ANIMATION, || !is_full_screen(e) && e.frame() != full);
    settle(e);
    Ok(())
}

/// Waits for a window to stop moving.
fn settle(e: &Element) {
    let mut last = e.frame();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        let now = e.frame();
        if now == last {
            return;
        }
        last = now;
    }
}

/// Full screen on the display `on` lies in.
fn full_screen(e: &Element, on: Rect) -> Result<(), String> {
    e.set_timeout(PLACE_TIMEOUT);
    if is_full_screen(e) && e.frame().is_some_and(|f| f.overlap(&on) > on.area() / 2.0) {
        return Ok(());
    }
    place(e, on, Sit::Normal)?;
    e.set_bool("AXFullScreen", true)?;
    if !until(FULL_SCREEN_ANIMATION, || is_full_screen(e)) {
        return Err("It didn't go back to full screen.".into());
    }
    settle(e);
    Ok(())
}

/// Raises the windows one by one from the back (PLAN.md §7.9), only when they aren't in that order in front of
/// everything else already. An app hidden with ⌘H is shown again: its windows are part of this desk.
pub fn restack(back_to_front: &[u32]) {
    let listed = cg::windows();
    let pid_of = |id: u32| listed.iter().find(|w| w.id == id).map(|w| w.pid);
    let pids: HashSet<i32> = back_to_front.iter().filter_map(|id| pid_of(*id)).collect();
    let mut shown = false;
    for pid in &pids {
        let app = Element::app(*pid);
        if app.boolean("AXHidden") == Some(true) {
            shown |= app.set_bool("AXHidden", false).is_ok();
        }
    }
    if shown {
        std::thread::sleep(Duration::from_millis(200));
    }
    let own = std::process::id() as i32;
    let mut screen: Vec<_> = cg::stacking().into_iter().collect();
    screen.sort_by_key(|(_, order)| *order);
    let screen: Vec<u32> = screen
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| listed.iter().any(|w| w.id == *id && w.layer == 0 && w.alpha > 0.0 && w.pid != own))
        .collect();
    for id in to_raise(back_to_front, &screen) {
        if let Ok((_, e)) = element_for(id) {
            let _ = e.perform("AXRaise");
        }
    }
}

/// The windows to raise, in turn: those on this desktop, or none when they're in place. `screen` is front to back.
fn to_raise(back_to_front: &[u32], screen: &[u32]) -> Vec<u32> {
    let want: Vec<u32> = back_to_front.iter().copied().filter(|id| screen.contains(id)).collect();
    if screen.iter().take(want.len()).eq(want.iter().rev()) {
        return Vec::new();
    }
    want
}

/// Quits the app, as ⌘Q would (Keith, 2026-12-23). Finder is always running, so only its windows close; the same
/// for an app that also has windows on another desktop, which quitting would take away unseen.
pub fn close_unused(platform: &dyn Platform, windows: &[WindowInfo]) -> Result<(), String> {
    if quits(windows) {
        return appkit::quit(windows[0].pid);
    }
    let mut out = Err("It has no window in sight.".into());
    for w in windows.iter().filter(|w| w.on_current_desktop) {
        out = platform.close(w.id).or(out);
    }
    out
}

fn quits(windows: &[WindowInfo]) -> bool {
    !windows.is_empty()
        && windows.iter().all(|w| w.on_current_desktop && w.app_id.as_deref() != Some(FINDER))
}

/// The boot's id with the login session's (the one `launchctl print gui/<uid>` calls asid): macOS numbers login
/// sessions anew after each restart. Not the boot time, which shifts whenever the clock is corrected.
pub fn session() -> Option<String> {
    let mut boot = [0u8; 64];
    let mut len = boot.len();
    let mut audit = ffi::auditinfo_addr::default();
    // SAFETY: each call gets its buffer's real size.
    let ok = unsafe {
        ffi::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            boot.as_mut_ptr() as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        ) == 0
            && ffi::getaudit_addr(&mut audit, size_of::<ffi::auditinfo_addr>() as i32) == 0
    };
    let boot = std::ffi::CStr::from_bytes_until_nul(&boot).ok()?.to_str().ok()?;
    (ok && !boot.is_empty()).then(|| format!("{boot}-{}", audit.ai_asid))
}

/// When a logout, restart or shutdown began, until it's called off.
static ENDING: Mutex<Option<Instant>> = Mutex::new(None);

pub fn set_ending(on: bool) {
    *ENDING.lock().unwrap() = on.then(Instant::now);
}

pub fn ending() -> bool {
    ENDING.lock().unwrap().is_some_and(|t| t.elapsed() < ENDING_LIMIT)
}

/// Hears loginwindow announce a logout, restart or shutdown before it closes the first app, and call one off (an
/// app asked to save and the user chose Cancel). NSWorkspace's own notice (watch.rs) has no "called off".
/// Main thread only: that's where they arrive.
pub fn watch_ending() {
    extern "C" fn heard(
        _center: *const c_void,
        _observer: *mut c_void,
        name: CFStringRef,
        _object: *const c_void,
        _info: *const c_void,
    ) {
        // SAFETY: the name is alive for the call.
        let name = unsafe { CFString::wrap_under_get_rule(name) }.to_string();
        crate::log::event(&format!("login window: {name}"));
        match name.trim_start_matches("com.apple.") {
            "logoutCancelled" => set_ending(false),
            // An app is holding it up; others may have closed already, so it still counts.
            "logoutInterrupted" => {}
            _ => set_ending(true),
        }
    }
    for name in [
        "com.apple.logoutInitiated",
        "com.apple.restartInitiated",
        "com.apple.shutdownInitiated",
        "com.apple.logoutContinued",
        "com.apple.logoutInterrupted",
        "com.apple.logoutCancelled",
    ] {
        let name = CFString::from_static_string(name);
        // SAFETY: the callback is a plain function that lives for the whole program; the center copies the name.
        unsafe {
            ffi::CFNotificationCenterAddObserver(
                ffi::CFNotificationCenterGetDistributedCenter(),
                heard as *const c_void,
                heard,
                name.as_concrete_TypeRef(),
                std::ptr::null(),
                // Otherwise macOS holds them back while MingDesk isn't the active app.
                ffi::CFNotificationSuspensionBehaviorDeliverImmediately,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finder_windows_folder_is_the_nearest_one_above_its_files_with_its_name() {
        let find = |item: &str, title: &str| {
            folder_above(Path::new(item), &mut HashSet::new(), |p| {
                p.file_name().is_some_and(|n| n == title)
            })
        };
        assert_eq!(find("/a/Work/b/Work/file.txt", "Work"), Some("/a/Work/b/Work".into()));
        // Column view lists the folders above too.
        assert_eq!(find("/a/Work/b/file.txt", "Work"), Some("/a/Work".into()));
        assert_eq!(find("/a/b/Work", "Work"), None, "the item itself isn't above it");
        assert_eq!(find("/a/b/file.txt", "Recents"), None);
    }

    #[test]
    fn windows_are_raised_only_when_out_of_order_or_covered() {
        assert!(to_raise(&[3, 2, 1], &[1, 2, 3, 9]).is_empty());
        assert_eq!(to_raise(&[3, 2, 1], &[9, 1, 2, 3]), [3, 2, 1], "another window covers them");
        assert_eq!(to_raise(&[3, 2, 1], &[2, 1, 3]), [3, 2, 1]);
        assert_eq!(to_raise(&[7, 2, 1], &[2, 1]), [2, 1], "7 is on another desktop");
        assert!(to_raise(&[], &[1]).is_empty());
    }

    #[test]
    fn unused_apps_quit_except_finder_and_ones_with_windows_out_of_sight() {
        use crate::platform::fake::window;
        let mut w = window(1, "Notes", "n", Rect::default(), 0);
        assert!(quits(&[w.clone(), w.clone()]) && !quits(&[]));
        let mut away = w.clone();
        away.on_current_desktop = false;
        assert!(!quits(&[w.clone(), away]));
        w.app_id = Some(FINDER.into());
        assert!(!quits(&[w]));
    }

    /// Starts Calculator in the background and quits it. Does nothing if it's open already.
    /// `cargo test --lib e2e_quit -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn e2e_quit_an_unused_app() {
        const APP: &str = "com.apple.calculator";
        let mac = super::super::MacPlatform;
        let open = || -> Vec<WindowInfo> {
            let all = mac.snapshot().unwrap().windows;
            all.into_iter().filter(|w| w.app_id.as_deref() == Some(APP)).collect()
        };
        assert!(open().is_empty(), "Calculator is open: close it first");
        launch(APP, &Reopen::default()).unwrap();
        assert!(until(Duration::from_secs(10), || !open().is_empty()), "it never opened");
        let windows = open();
        close_unused(&mac, &windows).unwrap();
        let running = || appkit::app_info(windows[0].pid).bundle_id.is_some();
        assert!(until(Duration::from_secs(10), || !running()), "still running");
    }

    #[test]
    fn a_called_off_logout_is_not_an_ending() {
        assert!(!ending());
        set_ending(true);
        assert!(ending());
        set_ending(false);
        assert!(!ending());
    }

    #[test]
    fn the_session_is_stable_and_names_the_boot_and_login() {
        let s = session().expect("macOS gives both ids");
        assert_eq!(Some(&s), session().as_ref());
        assert!(s.len() > 37 && s.rsplit('-').next().unwrap().parse::<i32>().is_ok(), "{s}");
    }

    #[test]
    fn what_cannot_be_opened_is_an_error() {
        let gone = launch("live.fourounces.no-such-app", &Reopen::default());
        assert_eq!(gone.unwrap_err(), "The app isn't on this Mac any more.");
        let how = Reopen { folder: Some("/no/such/folder".into()), ..Default::default() };
        assert!(launch(FINDER, &how).unwrap_err().contains("isn't there"));
    }
}
