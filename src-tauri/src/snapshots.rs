//! Snapshots of the desk that survive a restart: which apps were open and where their windows sat, saved to
//! snapshots.json, and putting them back. The first part of M3 (PLAN.md §6).
//!
//! Two kinds: ones the user takes, kept until deleted, and one MingDesk keeps by itself for each sign-in, brought
//! up to date every minute. After a restart a new automatic one starts, so the desk as it was before is never
//! written over by the near-empty one after it.
//!
//! What comes back is the app and its windows' places, not what was unsaved or typed in them.

use crate::desk::display_for;
use crate::platform::{Display, Platform, Rect, Reopen, Sit, WindowInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

/// Automatic snapshots kept, one per sign-in, the current one included.
const KEEP_AUTO: usize = 5;
/// How often a restore looks for windows that have opened.
const TICK: Duration = Duration::from_millis(500);
/// The same when every app is open already: only a second look, for a window that resisted.
const QUICK_TICK: Duration = Duration::from_millis(120);
const QUICK_STEADY: u32 = 1;
/// How long an app gets to open its windows under the titles they had, before the rest are matched in order.
const TITLES: u32 = 30;
/// When a restore stops waiting for windows.
const GIVE_UP: u32 = 120;
/// How long every window must have stayed put before a restore is done: apps move their own windows as they start.
const STEADY: u32 = 6;
/// How many times one window is placed, so MingDesk doesn't fight an app that insists on its own size.
const TRIES: u32 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindow {
    /// The window itself, which stays the same until it closes; only means something in the same sign-in.
    #[serde(default)]
    pub window: Option<u32>,
    pub app: String,
    pub app_id: String,
    pub title: String,
    pub frame: Rect,
    /// The display it was on (`Display::id`).
    pub display: Option<String>,
    pub minimized: bool,
    pub full_screen: bool,
    #[serde(flatten)]
    pub reopen: Reopen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub id: u64,
    pub name: Option<String>,
    pub automatic: bool,
    /// Milliseconds since 1970.
    pub taken: u64,
    /// The sign-in it was taken in (`Platform::session`).
    pub session: Option<String>,
    pub displays: Vec<Display>,
    /// Front-most first, minimized last.
    pub windows: Vec<SavedWindow>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub snapshots: Vec<Saved>,
    /// The automatic snapshot whose offer to restore the user has answered.
    pub answered: Option<u64>,
}

impl Store {
    /// None when there's no file yet. A file that won't read is an error, so it's never replaced by an empty one.
    pub fn load(path: &Path) -> Result<Store, String> {
        match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{} can't be read: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
            Err(e) => Err(format!("{} can't be read: {e}", path.display())),
        }
    }

    /// Adds one the user saved, or updates the one already under that name. Returns its id and whether it was
    /// there already.
    pub fn add(&mut self, mut s: Saved, name: Option<String>) -> (u64, bool) {
        s.name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        s.automatic = false;
        let same = s.name.as_ref().map(|n| n.to_lowercase());
        let old = self
            .snapshots
            .iter_mut()
            .find(|x| same.is_some() && x.name.as_ref().map(|n| n.to_lowercase()) == same);
        if let Some(old) = old {
            s.id = old.id;
            let id = s.id;
            *old = s;
            return (id, true);
        }
        s.id = self.next_id();
        let id = s.id;
        self.snapshots.push(s);
        (id, false)
    }

    /// Brings this sign-in's automatic snapshot up to date, or starts it.
    pub fn keep(&mut self, mut s: Saved) {
        s.automatic = true;
        s.name = None;
        match self.snapshots.iter_mut().find(|x| x.automatic && x.session == s.session) {
            Some(x) => {
                s.id = x.id;
                *x = s;
            }
            None => {
                s.id = self.next_id();
                self.snapshots.push(s);
                let autos: Vec<u64> = self.snapshots.iter().filter(|x| x.automatic).map(|x| x.id).collect();
                let drop: HashSet<u64> = autos.iter().rev().skip(KEEP_AUTO).copied().collect();
                self.snapshots.retain(|x| !drop.contains(&x.id));
            }
        }
    }

    fn next_id(&self) -> u64 {
        self.snapshots.iter().map(|s| s.id).max().max(self.answered).unwrap_or(0) + 1
    }

    pub fn get(&self, id: u64) -> Option<&Saved> {
        self.snapshots.iter().find(|s| s.id == id)
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let before = self.snapshots.len();
        self.snapshots.retain(|s| s.id != id);
        self.snapshots.len() != before
    }

    /// The desk as it was before the last restart or sign-out, until the user has restored or dismissed it.
    pub fn offer(&self, session: Option<&str>) -> Option<&Saved> {
        let session = session?;
        self.snapshots
            .iter()
            .filter(|s| s.automatic && s.session.as_deref() != Some(session))
            .max_by_key(|s| s.id)
            .filter(|s| Some(s.id) > self.answered)
    }
}

/// The desk as it is now, without MingDesk's own board.
pub fn capture(platform: &dyn Platform, now: u64) -> Result<Saved, String> {
    let own = std::process::id() as i32;
    let snap = platform.snapshot()?;
    let mut windows: Vec<WindowInfo> =
        snap.windows.into_iter().filter(|w| w.pid != own && w.app_id.is_some()).collect();
    windows.sort_by_key(|w| (w.minimized, w.order));
    let details = platform.reopen_details(&windows);
    Ok(Saved {
        id: 0,
        name: None,
        automatic: false,
        taken: now,
        session: platform.session(),
        windows: windows
            .into_iter()
            .zip(details)
            .map(|(w, reopen)| SavedWindow {
                window: Some(w.id),
                display: display_for(&w.frame, &snap.displays).map(|d| d.id.clone()),
                app: w.app,
                app_id: w.app_id.unwrap_or_default(),
                title: w.title,
                frame: w.frame,
                minimized: w.minimized,
                full_screen: w.full_screen,
                reopen,
            })
            .collect(),
        displays: snap.displays,
    })
}

/// The same app before and after an update: the path in lower case, with the version left out where installers put
/// one (`WindowsApps\Name_1.2.3_x64__publisher\`, `app-1.2.3\`).
fn app_key(app_id: &str) -> String {
    app_id
        .to_lowercase()
        .split('\\')
        .map(|part| {
            let bits: Vec<&str> = part.split('_').collect();
            if bits.len() == 5 && bits[1].starts_with(|c: char| c.is_ascii_digit()) {
                return format!("{}_{}", bits[0], bits[4]);
            }
            match part.strip_prefix("app-") {
                Some(v) if v.starts_with(|c: char| c.is_ascii_digit()) => "app".into(),
                _ => part.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\\")
}

/// Where a saved window goes on the displays connected now: the same spot if its display hasn't changed, else the
/// same relative spot on it (or on the main display if it's gone), shrunk only if it doesn't fit.
fn frame_now(w: &SavedWindow, then: &[Display], now: &[Display]) -> Rect {
    let was = w.display.as_ref().and_then(|id| then.iter().find(|d| d.id == *id));
    let here = was.and_then(|d| now.iter().find(|n| n.id == d.id));
    if let (Some(a), Some(b)) = (was, here)
        && a.frame == b.frame
    {
        return w.frame;
    }
    let Some(to) = here.or_else(|| now.iter().find(|d| d.main)).or(now.first()).map(|d| d.frame) else {
        return w.frame;
    };
    let from = was.map_or(to, |d| d.frame);
    let (ww, hh) = (w.frame.w.min(to.w), w.frame.h.min(to.h));
    let x = to.x + (w.frame.x - from.x) * to.w / from.w.max(1.0);
    let y = to.y + (w.frame.y - from.y) * to.h / from.h.max(1.0);
    Rect::new(x.clamp(to.x, to.right() - ww), y.clamp(to.y, to.bottom() - hh), ww, hh)
}

fn near(a: &Rect, b: &Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() <= 8.0)
}

fn same(a: &Rect, b: &Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() <= 1.0)
}

/// A window that didn't come back, and why.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Missing {
    pub app: String,
    pub title: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Progress {
    pub snapshot: u64,
    pub total: usize,
    pub placed: usize,
    pub done: bool,
    pub missing: Vec<Missing>,
    /// Apps asked to close because the snapshot doesn't have them. One may still be asking about unsaved work.
    pub closing: Vec<String>,
}

struct Item<'a> {
    saved: &'a SavedWindow,
    key: String,
    window: Option<u32>,
    placed: u32,
    error: Option<String>,
}

/// Puts a snapshot back: starts the apps that have no window open, waits for windows, and places each. When all
/// of them are open already, that's a quick switch with nothing to wait for. With `close_unused`, apps the
/// snapshot doesn't have are then asked to close; otherwise nothing is closed, and other windows end up behind.
/// `sleep` is the wait between looks.
pub fn restore(
    platform: &dyn Platform,
    saved: &Saved,
    close_unused: bool,
    mut report: impl FnMut(&Progress),
    sleep: impl Fn(Duration),
) -> Result<Progress, String> {
    let own = std::process::id() as i32;
    let look = || -> Result<(Vec<Display>, Vec<WindowInfo>), String> {
        let s = platform.snapshot()?;
        Ok((s.displays, s.windows.into_iter().filter(|w| w.pid != own).collect()))
    };
    let mut items: Vec<Item> = saved
        .windows
        .iter()
        .map(|w| Item { saved: w, key: app_key(&w.app_id), window: None, placed: 0, error: None })
        .collect();
    let keys = |live: &[WindowInfo]| -> Vec<Option<String>> {
        live.iter().map(|w| w.app_id.as_deref().map(app_key)).collect()
    };

    let (_, live) = look()?;
    let live_keys = keys(&live);
    if saved.session.is_some() && saved.session == platform.session() {
        for i in &mut items {
            i.window = live
                .iter()
                .zip(&live_keys)
                .find(|(w, k)| Some(w.id) == i.saved.window && k.as_ref() == Some(&i.key))
                .map(|(w, _)| w.id);
        }
    }
    match_titles(&mut items, &live, &live_keys);
    // Everything's open: every app has at least as many windows as it had.
    let quick = items.iter().all(|i| {
        let open = live_keys.iter().filter(|k| k.as_ref() == Some(&i.key)).count();
        open >= items.iter().filter(|x| x.key == i.key).count()
            && (i.window.is_some() || i.saved.reopen.folder.is_none())
    });
    let (wait, settled) = if quick { (QUICK_TICK, QUICK_STEADY) } else { (TICK, STEADY) };
    let mut started: HashSet<String> = HashSet::new();
    for i in &mut items {
        // Each folder window is opened by itself; any other app is started once, if it has no window, and opens
        // its own.
        let open = live_keys.iter().flatten().any(|k| *k == i.key);
        let needed = if i.saved.reopen.folder.is_some() {
            i.window.is_none()
        } else {
            !open && started.insert(i.key.clone())
        };
        if needed {
            i.error = platform.launch(&i.saved.app_id, &i.saved.reopen).err();
        }
    }
    // A failed start holds for all of that app's windows.
    let failed: Vec<(String, String)> = items
        .iter()
        .filter(|i| i.saved.reopen.folder.is_none())
        .filter_map(|i| i.error.clone().map(|e| (i.key.clone(), e)))
        .collect();
    for i in items.iter_mut().filter(|i| i.saved.reopen.folder.is_none()) {
        i.error = failed.iter().find(|(k, _)| *k == i.key).map(|(_, e)| e.clone());
    }

    let mut progress = Progress { snapshot: saved.id, total: items.len(), ..Default::default() };
    let mut steady = 0;
    for tick in 0..GIVE_UP {
        let (displays, live) = look()?;
        let live_keys = keys(&live);
        for i in &mut items {
            // A splash screen or a window that closed again: look for another.
            if i.window.is_some_and(|id| !live.iter().any(|w| w.id == id)) {
                i.window = None;
                i.placed = 0;
            }
        }
        match_titles(&mut items, &live, &live_keys);
        match_rest(&mut items, &live, &live_keys, quick || tick >= TITLES);

        let mut moves = Vec::new();
        for (n, i) in items.iter_mut().enumerate() {
            let Some(w) = i.window.and_then(|id| live.iter().find(|w| w.id == id)) else { continue };
            let sit = if i.saved.minimized {
                Sit::Minimized
            } else if i.saved.reopen.maximized || i.saved.full_screen {
                Sit::Maximized
            } else {
                Sit::Normal
            };
            let mut to = frame_now(i.saved, &saved.displays, &displays);
            if i.placed == 0 && w.minimized == i.saved.minimized && same(&w.frame, &to) {
                i.placed = 1; // where it should be already
                continue;
            }
            if sit == Sit::Maximized {
                // Its size before maximizing isn't saved; a tenth in from each edge lands it on the right display.
                to = Rect::new(to.x + to.w * 0.1, to.y + to.h * 0.1, to.w * 0.8, to.h * 0.8);
            }
            let adrift = sit == Sit::Normal && (w.minimized || !near(&w.frame, &to));
            if i.placed == 0 || (adrift && i.placed < TRIES) {
                i.placed += 1;
                moves.push((n, (w.id, to, sit)));
            }
        }
        let moved = !moves.is_empty();
        let (which, moves): (Vec<usize>, Vec<_>) = moves.into_iter().unzip();
        for (n, r) in which.into_iter().zip(platform.place_all(&moves)) {
            items[n].error = r.err();
        }
        let placed = items.iter().filter(|i| i.placed > 0 && i.error.is_none()).count();
        if placed != progress.placed {
            progress.placed = placed;
            report(&progress);
        }
        let waiting = items.iter().any(|i| i.window.is_none() && i.error.is_none());
        steady = if moved { 0 } else { steady + 1 };
        // Apps that were open already and have fewer windows than before won't open more by themselves.
        let may_come = items.iter().any(|i| {
            i.window.is_none()
                && i.error.is_none()
                && (tick < TITLES || i.saved.reopen.folder.is_some() || started.contains(&i.key))
        });
        if steady >= settled && !(waiting && may_come) {
            break;
        }
        sleep(wait);
    }

    let order: Vec<u32> =
        items.iter().rev().filter(|i| !i.saved.minimized).filter_map(|i| i.window).collect();
    platform.restack(&order);
    if close_unused {
        let (_, live) = look()?;
        // Whole apps only: another window of an app the snapshot has stays.
        let mut unused: Vec<Vec<WindowInfo>> = Vec::new();
        for (w, k) in live.iter().zip(keys(&live)) {
            if k.is_none_or(|k| items.iter().any(|i| i.key == k)) {
                continue;
            }
            match unused.iter_mut().find(|a| a[0].pid == w.pid) {
                Some(app) => app.push(w.clone()),
                None => unused.push(vec![w.clone()]),
            }
        }
        for app in unused {
            if platform.close_unused(&app).is_ok() && !progress.closing.contains(&app[0].app) {
                progress.closing.push(app[0].app.clone());
            }
        }
    }
    progress.missing = items
        .iter()
        .filter(|i| i.window.is_none() || i.error.is_some())
        .map(|i| Missing {
            app: i.saved.app.clone(),
            title: i.saved.title.clone(),
            why: i.error.clone().unwrap_or_else(|| "The app didn't open this window again.".into()),
        })
        .collect();
    progress.done = true;
    report(&progress);
    Ok(progress)
}

/// Windows of the item's app that no item has yet.
fn free<'w>(items: &[Item], live: &'w [WindowInfo], live_keys: &[Option<String>], key: &str) -> Vec<&'w WindowInfo> {
    live.iter()
        .zip(live_keys)
        .filter(|(w, k)| k.as_deref() == Some(key) && !items.iter().any(|i| i.window == Some(w.id)))
        .map(|(w, _)| w)
        .collect()
}

fn match_titles(items: &mut [Item], live: &[WindowInfo], live_keys: &[Option<String>]) {
    for n in 0..items.len() {
        if items[n].window.is_none() {
            let found = free(items, live, live_keys, &items[n].key)
                .into_iter()
                .find(|w| w.title == items[n].saved.title)
                .map(|w| w.id);
            items[n].window = found;
        }
    }
}

/// Titles change (another tab, an unread count): once an app has as many windows as the snapshot, or has had time
/// to retitle them, the rest are paired in order.
fn match_rest(items: &mut [Item], live: &[WindowInfo], live_keys: &[Option<String>], late: bool) {
    for n in 0..items.len() {
        if items[n].window.is_some() {
            continue;
        }
        let key = items[n].key.clone();
        let wanted = items.iter().filter(|i| i.window.is_none() && i.key == key).count();
        let found = free(items, live, live_keys, &key);
        // With one window there's nothing to mix up. With several, let titles settle first.
        if late || (wanted == 1 && found.len() == 1) {
            items[n].window = found.first().map(|w| w.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::fake::{FakePlatform, display, window};

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    const A: Rect = Rect::new(10.0, 10.0, 800.0, 600.0);
    const B: Rect = Rect::new(900.0, 100.0, 700.0, 500.0);

    fn desk(windows: Vec<WindowInfo>) -> FakePlatform {
        FakePlatform::with(vec![display("one", SCREEN, true)], windows)
    }
    fn go(p: &FakePlatform, s: &Saved) -> Progress {
        restore(p, s, false, |_| {}, |_| {}).unwrap()
    }
    fn frame(p: &FakePlatform, id: u32) -> Rect {
        p.snapshot.lock().unwrap().windows.iter().find(|w| w.id == id).unwrap().frame
    }

    #[test]
    fn after_a_restart_apps_start_once_and_windows_go_back_by_title() {
        let before = desk(vec![window(1, "Web", "Mail", A, 0), window(2, "Web", "News", B, 1)]);
        let saved = capture(&before, 5).unwrap();
        let after = desk(vec![]);
        // The browser reopens both windows, new ids, other order, stacked in a corner.
        *after.opens.lock().unwrap() = vec![
            ("com.example.web".into(), window(21, "Web", "News", Rect::new(0.0, 0.0, 300.0, 300.0), 0)),
            ("com.example.web".into(), window(22, "Web", "Mail", Rect::new(0.0, 0.0, 300.0, 300.0), 1)),
        ];
        let done = go(&after, &saved);
        assert_eq!((done.placed, done.total, done.missing.len()), (2, 2, 0));
        assert_eq!((frame(&after, 22), frame(&after, 21)), (A, B));
        let actions = after.actions.lock().unwrap();
        assert_eq!(actions.iter().filter(|a| a.starts_with("launch")).count(), 1);
        assert_eq!(actions.last().unwrap(), "restack [21, 22]", "Mail was in front");
    }

    #[test]
    fn an_open_app_is_moved_not_started_and_other_windows_are_left_alone() {
        let saved = capture(&desk(vec![window(1, "Notes", "list", A, 0)]), 5).unwrap();
        let p = desk(vec![window(7, "Notes", "retitled", B, 0), window(8, "Other", "x", B, 1)]);
        assert_eq!(go(&p, &saved).placed, 1);
        assert_eq!((frame(&p, 7), frame(&p, 8)), (A, B));
        assert!(!p.actions.lock().unwrap().iter().any(|a| a.starts_with("launch")));
    }

    #[test]
    fn switching_between_layouts_of_open_windows_is_quick_even_when_titles_changed() {
        let p = desk(vec![window(1, "Web", "Mail", A, 0), window(2, "Web", "News", B, 1), window(3, "Notes", "n", A, 2)]);
        let first = capture(&p, 5).unwrap();
        for w in &mut p.snapshot.lock().unwrap().windows {
            w.title = "another tab".into();
            w.frame = if w.id == 1 { B } else { A };
        }
        let slept = std::cell::Cell::new(Duration::ZERO);
        let done = restore(&p, &first, false, |_| {}, |d| slept.set(slept.get() + d)).unwrap();
        assert_eq!((done.placed, frame(&p, 1), frame(&p, 2)), (3, A, B));
        assert!(slept.get() <= Duration::from_millis(300), "waited {:?}", slept.get());
        let actions = p.actions.lock().unwrap();
        assert!(!actions.contains(&"place 3".into()), "already in place: {actions:?}");
    }

    #[test]
    fn unused_apps_close_only_when_asked_and_only_whole_apps_in_sight() {
        let saved = capture(&desk(vec![window(1, "Web", "Mail", A, 0)]), 5).unwrap();
        let mut away = window(4, "Away", "a", B, 3);
        away.on_current_desktop = false;
        let p = desk(vec![window(1, "Web", "Mail", B, 0), window(2, "Web", "extra", B, 1), window(3, "Music", "m", B, 2), away]);
        assert!(go(&p, &saved).closing.is_empty());
        assert!(!p.actions.lock().unwrap().iter().any(|a| a.starts_with("close")));
        let done = restore(&p, &saved, true, |_| {}, |_| {}).unwrap();
        assert_eq!(done.closing, ["Music"]);
        let actions = p.actions.lock().unwrap();
        assert_eq!(actions.iter().filter(|a| a.starts_with("close")).collect::<Vec<_>>(), ["close 3"]);
    }

    #[test]
    fn saving_under_a_name_again_updates_that_layout() {
        let p = desk(vec![window(1, "Notes", "n", A, 0)]);
        let mut s = Store::default();
        let (id, _) = s.add(capture(&p, 1).unwrap(), Some("Editing".into()));
        assert_eq!(s.add(capture(&p, 2).unwrap(), Some("editing ".into())), (id, true));
        assert_eq!((s.snapshots.len(), s.snapshots[0].taken), (1, 2));
        s.add(capture(&p, 3).unwrap(), None);
        s.add(capture(&p, 4).unwrap(), None);
        assert_eq!(s.snapshots.len(), 3, "unnamed ones never replace each other");
    }

    #[test]
    fn what_could_not_come_back_is_reported() {
        let saved = capture(&desk(vec![window(1, "Gone", "g", A, 0), window(2, "Notes", "n", A, 1), window(3, "Notes", "m", B, 2)]), 5).unwrap();
        let p = desk(vec![window(9, "Notes", "n", B, 0)]);
        let done = go(&p, &saved);
        let missing: Vec<_> = done.missing.iter().map(|m| (m.app.as_str(), m.title.as_str())).collect();
        assert_eq!(missing, [("Gone", "g"), ("Notes", "m")]);
        assert_eq!(done.missing[0].why, "not installed");
        assert_eq!(done.placed, 1);
    }

    #[test]
    fn minimized_windows_come_back_minimized() {
        let mut w = window(1, "Notes", "n", A, 0);
        w.minimized = true;
        let saved = capture(&desk(vec![w]), 5).unwrap();
        let p = desk(vec![window(9, "Notes", "n", B, 0)]);
        go(&p, &saved);
        assert!(p.snapshot.lock().unwrap().windows[0].minimized);
    }

    #[test]
    fn a_missing_display_sends_its_windows_to_the_main_one() {
        let second = Rect::new(1920.0, 0.0, 3840.0, 2160.0);
        let then = vec![display("one", SCREEN, true), display("two", second, false)];
        let p = FakePlatform::with(then.clone(), vec![window(1, "Notes", "n", Rect::new(3840.0, 1080.0, 3000.0, 1000.0), 0)]);
        let saved = capture(&p, 5).unwrap();
        let w = &saved.windows[0];
        assert_eq!(w.display.as_deref(), Some("two"));
        assert_eq!(frame_now(w, &then, &then), w.frame);
        assert_eq!(frame_now(w, &then, &then[..1]), Rect::new(0.0, 80.0, 1920.0, 1000.0));
    }

    #[test]
    fn the_desk_before_a_restart_is_kept_and_offered_once() {
        let p = desk(vec![window(1, "Notes", "n", A, 0)]);
        let mut s = Store::default();
        s.keep(capture(&p, 1).unwrap());
        s.keep(capture(&p, 2).unwrap());
        assert_eq!((s.snapshots.len(), s.snapshots[0].taken), (1, 2), "same sign-in: brought up to date");
        assert!(s.offer(Some("first")).is_none());

        *p.session.lock().unwrap() = "second".into();
        p.snapshot.lock().unwrap().windows.clear();
        s.keep(capture(&p, 3).unwrap());
        let offer = s.offer(Some("second")).unwrap();
        assert_eq!((offer.taken, offer.windows.len()), (2, 1), "not written over by the empty desk");
        s.answered = Some(offer.id);
        assert!(s.offer(Some("second")).is_none());
    }

    #[test]
    fn old_automatic_snapshots_go_and_taken_ones_stay() {
        let p = desk(vec![]);
        let mut s = Store::default();
        let (mine, _) = s.add(capture(&p, 1).unwrap(), Some(" Work ".into()));
        for n in 0..9 {
            *p.session.lock().unwrap() = format!("s{n}");
            s.keep(capture(&p, 10 + n).unwrap());
        }
        assert_eq!(s.snapshots.len(), 1 + KEEP_AUTO);
        assert_eq!(s.get(mine).unwrap().name.as_deref(), Some("Work"));
        assert_eq!(s.snapshots.last().unwrap().taken, 18);
    }

    #[test]
    fn an_updated_app_is_the_same_app() {
        let slack = |v| format!(r"C:\Program Files\WindowsApps\91750D7E.Slack_{v}_x64__8she8kybcnzg4\app\Slack.exe");
        assert_eq!(app_key(&slack("4.53.304.0")), app_key(&slack("4.54.1.0")));
        assert_eq!(app_key(r"C:\X\app-1.2.3\x.exe"), app_key(r"c:\x\app-1.3.0\X.exe"));
        assert_ne!(app_key(r"C:\X\a.exe"), app_key(r"C:\X\b.exe"));
        assert_eq!(app_key("com.microsoft.VSCode"), "com.microsoft.vscode", "a Mac bundle id, whole");
    }

    #[test]
    fn the_file_round_trips_and_a_broken_one_is_an_error() {
        let dir = std::env::temp_dir().join(format!("mingdesk-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("snapshots.json");
        assert_eq!(Store::load(&path).unwrap(), Store::default());
        let mut s = Store::default();
        s.add(capture(&desk(vec![window(1, "Notes", "n", A, 0)]), 1).unwrap(), None);
        crate::live::save(&path, &s).unwrap();
        assert_eq!(Store::load(&path).unwrap(), s);
        std::fs::write(&path, "{").unwrap();
        assert!(Store::load(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
