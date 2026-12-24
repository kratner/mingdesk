//! Windows: seeing and acting on windows (M1 on Windows, started 2026-11-23 ahead of M6; PLAN.md §2, §6).
//!
//! Win32 needs no permission to list, focus, minimize or close other apps' windows, so `permission` is
//! NotNeeded and the board skips onboarding. A snapshot joins four sources: the monitors (displays.rs), every
//! top-level window front to back with its app (list.rs), the virtual-desktop manager (desktops.rs) and the pure
//! rules that decide what's listed and convert coordinates (rules.rs, unit-tested).
//!
//! Coordinates: physical pixels, origin at the primary monitor's top-left (PLAN.md §9 says why). Every call that
//! reads coordinates runs per-monitor DPI-aware (`dpi`), so the numbers are physical whatever the process's own
//! awareness is: the app (Tauri makes it per-monitor aware), `cargo test`, or a probe.

mod actions;
mod desktops;
mod displays;
mod icons;
mod list;
mod reopen;
mod rules;
mod system;
mod watch;

pub use system::{model, os_version};

use super::{Desktop, Permission, Platform, Rect, Reopen, Sink, Sit, Snapshot, WindowInfo};
use ::windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use ::windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use std::collections::HashMap;

/// Where minimized windows start in the stacking order (they have no place in it), as on the Mac.
const STACK_REST: u32 = 100_000;

pub struct WinPlatform;

/// Makes this thread per-monitor DPI-aware until dropped, so every coordinate it reads is in physical pixels.
struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    fn enter() -> Self {
        // SAFETY: changes only this thread's awareness; the previous one is put back on drop.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: restores what `enter` replaced.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// The desk as Windows reports it now.
pub fn read() -> Snapshot {
    let _physical = PhysicalPixels::enter();
    let own = std::process::id();
    let monitors = displays::list();
    let vdm = desktops::Vdm::new();
    // SAFETY: a plain query.
    let foreground = list::id_of(unsafe { GetForegroundWindow() });

    let raws: Vec<list::Raw> = list::top_level()
        .into_iter()
        .enumerate()
        .filter_map(|(z, h)| list::describe(h, z as u32, vdm.as_ref()))
        .collect();

    // Desktops: numbered once, then listed under every display (a Windows desktop spans them all).
    let seen: Vec<u128> = raws.iter().filter_map(|r| r.desktop).collect();
    let ordered = rules::number_desktops(&desktops::registry_order(), &seen);
    let current = desktops::registry_current()
        .filter(|g| ordered.contains(g))
        .or_else(|| {
            raws.iter()
                .find(|r| r.on_current_desktop)
                .and_then(|r| r.desktop)
        });
    let desktop_list: Vec<Desktop> = if ordered.len() > 1 {
        monitors
            .iter()
            .flat_map(|m| {
                ordered.iter().enumerate().map(move |(i, g)| Desktop {
                    id: rules::desktop_key(*g),
                    display: m.display.id.clone(),
                    index: i as u32 + 1,
                    full_screen: false,
                    current: current == Some(*g),
                })
            })
            .collect()
    } else {
        Vec::new() // one desktop: nothing to tell apart
    };

    let mut apps: HashMap<u32, (Option<String>, String)> = HashMap::new();
    let windows = raws
        .into_iter()
        .map(|r| {
            let (app_id, app) = apps
                .entry(r.pid)
                .or_insert_with(|| {
                    if r.pid == own {
                        return (list::exe_path(own), "MingDesk".to_string());
                    }
                    let path = list::exe_path(r.pid);
                    let name = path
                        .as_deref()
                        .map_or_else(|| r.class.clone(), list::app_name);
                    (path, name)
                })
                .clone();
            let frame = if r.minimized {
                // Restored frames are in workspace coordinates: measured from the work area of the monitor they
                // land on.
                monitors
                    .iter()
                    .max_by(|a, b| {
                        a.work
                            .overlap(&r.frame)
                            .total_cmp(&b.work.overlap(&r.frame))
                    })
                    .map_or(r.frame, |m| {
                        rules::workspace_to_screen(r.frame, &m.display.frame, &m.work)
                    })
            } else {
                r.frame
            };
            let full_screen = !r.minimized
                && monitors
                    .iter()
                    .any(|m| rules::is_full_screen(&frame, &m.display.frame, r.has_caption));
            WindowInfo {
                id: r.id,
                pid: r.pid as i32,
                app,
                app_id,
                title: r.title,
                frame,
                minimized: r.minimized,
                full_screen,
                on_current_desktop: r.on_current_desktop,
                desktop: if ordered.len() > 1 {
                    r.desktop.map(rules::desktop_key)
                } else {
                    None
                },
                focused: r.id == foreground,
                order: if r.minimized { STACK_REST + r.z } else { r.z },
            }
        })
        .collect();

    Snapshot {
        displays: monitors.into_iter().map(|m| m.display).collect(),
        windows,
        desktops: desktop_list,
    }
}

impl Platform for WinPlatform {
    fn name(&self) -> &'static str {
        "Windows"
    }
    fn permission(&self) -> Permission {
        Permission::NotNeeded
    }
    fn request_permission(&self) {}
    fn open_permission_settings(&self) -> Result<(), String> {
        Ok(())
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        Ok(read())
    }

    fn focus(&self, window: u32) -> Result<(), String> {
        actions::focus(window)
    }

    fn minimize(&self, window: u32) -> Result<(), String> {
        actions::minimize(window)
    }

    fn close(&self, window: u32) -> Result<(), String> {
        actions::close(window)
    }

    fn bring_app_forward(&self, pid: i32) -> Result<(), String> {
        // The app's windows on the desktop showing now, back-most first so raising them in turn keeps their order.
        let mut mine: Vec<WindowInfo> = read()
            .windows
            .into_iter()
            .filter(|w| w.pid == pid && w.on_current_desktop && !w.minimized)
            .collect();
        mine.sort_by_key(|w| std::cmp::Reverse(w.order));
        actions::bring_forward(&mine.iter().map(|w| w.id).collect::<Vec<_>>())
    }

    fn watch(&self, sink: Sink) {
        watch::start(sink);
    }

    fn can_restore(&self) -> bool {
        true
    }
    fn reopen_details(&self, windows: &[WindowInfo]) -> Vec<Reopen> {
        reopen::details(windows)
    }
    fn launch(&self, app_id: &str, how: &Reopen) -> Result<(), String> {
        reopen::launch(app_id, how)
    }
    fn place(&self, window: u32, frame: Rect, sit: Sit) -> Result<(), String> {
        let _physical = PhysicalPixels::enter();
        reopen::place(window, frame, sit)
    }
    fn place_all(&self, moves: &[(u32, Rect, Sit)]) -> Vec<Result<(), String>> {
        // Placing waits for each app to respond, so side by side a whole desk takes as long as its slowest window.
        std::thread::scope(|s| {
            let all: Vec<_> = moves.iter().map(|(id, f, sit)| s.spawn(|| self.place(*id, *f, *sit))).collect();
            all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("It couldn't be moved.".into()))).collect()
        })
    }
    fn restack(&self, back_to_front: &[u32]) {
        actions::raise(back_to_front);
    }
    fn session(&self) -> Option<String> {
        reopen::session()
    }
    fn ending(&self) -> bool {
        reopen::ending()
    }

    fn app_icon(&self, app_id: &str) -> Option<Vec<u8>> {
        icons::icon(app_id)
    }
}

#[cfg(test)]
mod probe {
    use super::*;
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// End to end on the real desk, touching only windows it opens itself: two File Explorer windows on folders
    /// of its own in the temp folder. Checks MingDesk lists them, hears changes, minimizes, focuses, brings two
    /// forward in order, notices a new one and closes them. It takes focus while it runs: ask first.
    /// `cargo test e2e_own_explorer_windows -- --ignored --nocapture --test-threads=1`
    ///
    /// Not covered: bringing a whole app forward (for Explorer that would raise the user's own Explorer windows),
    /// and Notepad (Windows 11 opens files as tabs in a Notepad window that may be the user's).
    #[test]
    #[ignore]
    fn e2e_own_explorer_windows() {
        use crate::platform::Change;
        use std::sync::{Arc, Mutex};
        use std::thread::sleep;

        let root = std::env::temp_dir().join(format!("mingdesk-e2e-{}", std::process::id()));
        let folder = |name: &str| {
            let p = root.join(name);
            std::fs::create_dir_all(&p).unwrap();
            p
        };
        let open = |name: &str| {
            std::process::Command::new("explorer")
                .arg(format!("/n,{}", folder(name).display()))
                .spawn()
                .unwrap();
        };
        let find = |name: &str| read().windows.into_iter().find(|w| w.title.contains(name));
        let wait_for = |name: &str, check: &dyn Fn(Option<&WindowInfo>) -> bool| {
            for _ in 0..40 {
                if check(find(name).as_ref()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            panic!("{name}: never got there; now {:?}", find(name));
        };
        let (a, b) = ("mingdesk-e2e-a", "mingdesk-e2e-b");

        let heard = Arc::new(Mutex::new(Vec::<(Instant, Change)>::new()));
        let log = heard.clone();
        WinPlatform.watch(Arc::new(move |c| {
            log.lock().unwrap().push((Instant::now(), c))
        }));
        sleep(Duration::from_millis(500));
        let step = |label: &str, act: &dyn Fn()| {
            heard.lock().unwrap().clear();
            let at = Instant::now();
            act();
            sleep(Duration::from_millis(1200));
            let events = heard.lock().unwrap();
            println!(
                "{label:<30} {:>4} events, first after {:?}",
                events.len(),
                events.first().map(|(t, _)| t.duration_since(at))
            );
            events.len()
        };

        let opened = step("open a", &|| open(a));
        wait_for(a, &|w| w.is_some());
        let wa = find(a).unwrap();
        println!(
            "  listed: app={:?} title={:?} frame={:?}",
            wa.app, wa.title, wa.frame
        );

        let minimized = step("minimize a", &|| WinPlatform.minimize(wa.id).unwrap());
        wait_for(a, &|w| w.is_some_and(|w| w.minimized));
        println!(
            "  minimized frame (restored place): {:?}",
            find(a).unwrap().frame
        );

        let focused = step("focus a (restores it)", &|| {
            WinPlatform.focus(wa.id).unwrap()
        });
        wait_for(a, &|w| w.is_some_and(|w| !w.minimized && w.focused));

        let created = step("open b (new window noticed)", &|| open(b));
        wait_for(b, &|w| w.is_some());
        let wb = find(b).unwrap();

        // b is in front of a now; bring a then b forward in that order and check b ends up in front of a again,
        // after first putting a in front.
        WinPlatform.focus(wa.id).unwrap();
        sleep(Duration::from_millis(300));
        step("bring a, b forward in order", &|| {
            actions::bring_forward(&[wa.id, wb.id]).unwrap()
        });
        let (oa, ob) = (find(a).unwrap(), find(b).unwrap());
        assert!(
            ob.order < oa.order && ob.focused,
            "b in front of a and focused: a={oa:?} b={ob:?}"
        );

        let closed = step("close a and b", &|| {
            WinPlatform.close(wa.id).unwrap();
            WinPlatform.close(wb.id).unwrap();
        });
        wait_for(a, &|w| w.is_none());
        wait_for(b, &|w| w.is_none());
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            opened > 0 && minimized > 0 && focused > 0 && created > 0 && closed > 0,
            "every step was heard"
        );
    }

    /// Moves a console window of its own. Windows may give it focus for a moment as it starts; moving it must not.
    /// `cargo test --lib e2e_place -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn e2e_place_own_window() {
        let title = format!("mingdesk-place-{}", std::process::id());
        // `start /min` opens it minimized without activating it.
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .raw_arg(format!("/c start \"\" /min conhost.exe cmd /c \"title {title}& ping -n 12 127.0.0.1 >nul\""))
            .status()
            .unwrap();
        let find = || read().windows.into_iter().find(|w| w.title.contains(&title));
        let started = Instant::now();
        let w = loop {
            if let Some(w) = find() {
                break w;
            }
            assert!(started.elapsed() < Duration::from_secs(8), "the window never showed");
            std::thread::sleep(Duration::from_millis(100));
        };
        for d in read().displays {
            let want = Rect::new(d.frame.x + 120.0, d.frame.y + 90.0, 700.0, 420.0);
            WinPlatform.place(w.id, want, Sit::Normal).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            let now = find().unwrap();
            println!("{}: wanted {want:?}, got {:?}; minimized {}, focused {} (before: {})", d.name, now.frame, now.minimized, now.focused, w.focused);
            assert!(!now.minimized && (w.focused || !now.focused));
            // A console's size snaps to whole characters; its place must be exact.
            assert!((now.frame.x - want.x).abs() <= 2.0 && (now.frame.y - want.y).abs() <= 2.0);
            assert!((now.frame.w - want.w).abs() <= 24.0 && (now.frame.h - want.h).abs() <= 40.0);
        }
        WinPlatform.place(w.id, w.frame, Sit::Minimized).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(find().unwrap().minimized);
        println!("session {:?}, ending {}", WinPlatform.session(), WinPlatform.ending());
        assert!(WinPlatform.session().is_some() && !WinPlatform.ending());
    }

    /// A snapshot of two File Explorer windows of its own, closed and then restored. Takes focus: ask first.
    /// `cargo test --lib e2e_snapshot -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn e2e_snapshot_round_trip() {
        use crate::snapshots;
        let root = std::env::temp_dir().join(format!("mingdesk-snap-e2e-{}", std::process::id()));
        let names = ["mingdesk-snap-a", "mingdesk-snap-b"];
        let find = |n: &str| read().windows.into_iter().find(|w| w.title.starts_with(n));
        let wait = |n: &str, there: bool| {
            for _ in 0..60 {
                if find(n).is_some() == there {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            panic!("{n}: expected there={there}");
        };
        let main = read().displays.into_iter().find(|d| d.main).unwrap().frame;
        let mut want = Vec::new();
        for (i, n) in names.iter().enumerate() {
            let dir = root.join(n);
            std::fs::create_dir_all(&dir).unwrap();
            std::process::Command::new("explorer").arg(format!("/n,{}", dir.display())).spawn().unwrap();
            wait(n, true);
            let at = Rect::new(main.x + 80.0 + 500.0 * i as f64, main.y + 60.0, 900.0, 600.0);
            WinPlatform.place(find(n).unwrap().id, at, Sit::Normal).unwrap();
            std::thread::sleep(Duration::from_millis(500));
            want.push(find(n).unwrap().frame);
        }
        let mut saved = snapshots::capture(&WinPlatform, 0).unwrap();
        saved.windows.retain(|w| names.iter().any(|n| w.title.starts_with(n)));
        assert!(saved.windows.iter().all(|w| w.reopen.folder.is_some()), "{saved:?}");
        for n in names {
            WinPlatform.close(find(n).unwrap().id).unwrap();
            wait(n, false);
        }
        let done = snapshots::restore(&WinPlatform, &saved, false, |_| {}, std::thread::sleep).unwrap();
        println!("{done:?}");
        // Switching between two layouts of windows that are open: quick, and exact both ways.
        for (i, n) in names.iter().enumerate() {
            let at = Rect::new(main.x + 200.0, main.y + 100.0 + 300.0 * i as f64, 700.0, 500.0);
            WinPlatform.place(find(n).unwrap().id, at, Sit::Normal).unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        let other: Vec<_> = names.iter().map(|n| find(n).unwrap().frame).collect();
        let mut second = snapshots::capture(&WinPlatform, 0).unwrap();
        second.windows.retain(|w| names.iter().any(|n| w.title.starts_with(n)));
        for (layout, frames) in [(&saved, &want), (&second, &other), (&saved, &want)] {
            let at = Instant::now();
            snapshots::restore(&WinPlatform, layout, false, |_| {}, std::thread::sleep).unwrap();
            println!("switched in {:?}", at.elapsed());
            assert!(at.elapsed() < Duration::from_secs(2));
            for (n, f) in names.iter().zip(frames) {
                let g = find(n).unwrap().frame;
                assert!((g.x - f.x).abs() <= 2.0 && (g.y - f.y).abs() <= 2.0 && (g.w - f.w).abs() <= 2.0, "{g:?} vs {f:?}");
            }
        }
        let got: Vec<_> = names.iter().map(|n| find(n).map(|w| w.frame)).collect();
        for n in names {
            if let Some(w) = find(n) {
                let _ = WinPlatform.close(w.id);
                wait(n, false);
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!((done.placed, done.missing.len()), (2, 0));
        for (g, w) in got.iter().zip(&want) {
            let g = g.expect("came back");
            assert!((g.x - w.x).abs() <= 2.0 && (g.y - w.y).abs() <= 2.0 && (g.w - w.w).abs() <= 2.0 && (g.h - w.h).abs() <= 2.0, "{g:?} vs {w:?}");
        }
    }

    /// What MingDesk sees on this PC. Reads only; opens, focuses and changes nothing.
    /// `cargo test probe_this_pc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_this_pc() {
        let started = Instant::now();
        let snap = read();
        println!("snapshot took {:?}", started.elapsed());
        println!("os: {:?}\nmodel: {:?}", os_version(), model());
        let mut apps: Vec<&str> = snap
            .windows
            .iter()
            .filter_map(|w| w.app_id.as_deref())
            .collect();
        apps.sort();
        apps.dedup();
        for a in apps {
            let png = icons::icon(a);
            println!("icon {:>6} bytes  {a}", png.as_ref().map_or(0, Vec::len));
            if let (Some(png), Ok(dir)) = (png, std::env::var("MINGDESK_ICON_DIR")) {
                let name = Path::new(a)
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                std::fs::write(Path::new(&dir).join(format!("{name}.png")), png).unwrap();
            }
        }
        println!("\nDisplays:");
        for d in &snap.displays {
            println!("  {} | {} | {:?} | main={}", d.name, d.id, d.frame, d.main);
        }
        println!("\nDesktops (listed under each display):");
        for x in snap
            .desktops
            .iter()
            .filter(|x| Some(&x.display) == snap.displays.first().map(|d| &d.id))
        {
            println!("  {} id={} current={}", x.index, x.id, x.current);
        }
        println!("\nWindows (front to back):");
        let mut rows = snap.windows.clone();
        rows.sort_by_key(|w| w.order);
        for w in rows {
            println!(
                "  {:>9} {:<22} {:<44} here={} min={} fs={} focus={} desk={:?} {:?} {}",
                w.id,
                w.app.chars().take(22).collect::<String>(),
                w.title.chars().take(44).collect::<String>(),
                w.on_current_desktop as u8,
                w.minimized as u8,
                w.full_screen as u8,
                w.focused as u8,
                w.desktop.map(|d| d % 10_000),
                w.frame,
                w.app_id.as_deref().unwrap_or("?"),
            );
        }
    }
}
