//! Bringing windows back after a restart: what to save about each one, starting its app again, and putting the
//! window where it was (snapshots.rs drives this).
//!
//! Command lines are deliberately not saved: they can hold tokens, and most apps' (browsers', editors') mean
//! nothing after a restart. Apps that reopen their own windows (Chrome, VS Code) do so once started.

use super::super::{Rect, Reopen, Sit, WindowInfo};
use super::{actions, list, rules};
use ::windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, MAX_PATH, RECT};
use ::windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics};
use ::windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use ::windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use ::windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::System::Variant::VARIANT;
use ::windows::Win32::UI::Shell::{
    IShellWindows, IWebBrowserApp, PathCreateFromUrlW, ShellExecuteW, ShellWindows,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowRect, IsIconic, IsZoomed, SM_SHUTTINGDOWN, SW_MAXIMIZE, SW_RESTORE,
    SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos, ShowWindowAsync,
};
use ::windows::core::{HSTRING, Interface, PCWSTR, PWSTR};
use std::path::Path;
use std::time::Duration;

/// COM on this thread until dropped.
struct Com(bool);
impl Com {
    fn enter() -> Self {
        // SAFETY: balanced by CoUninitialize on drop, only when it succeeded.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

fn is_explorer(app_id: &str) -> bool {
    app_id.to_ascii_lowercase().ends_with(r"\explorer.exe")
}

pub fn details(windows: &[WindowInfo]) -> Vec<Reopen> {
    let folders = if windows.iter().any(|w| w.app_id.as_deref().is_some_and(is_explorer)) {
        explorer_folders()
    } else {
        Vec::new()
    };
    windows
        .iter()
        .map(|w| Reopen {
            store_id: store_id(w.pid as u32),
            folder: folder_for(w, &folders),
            // SAFETY: a plain query; false for a window that has gone.
            maximized: unsafe { IsZoomed(list::hwnd(w.id)) }.as_bool(),
        })
        .collect()
}

/// A Store app's id, or None for an ordinary program.
fn store_id(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; the buffer's length is passed with it.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let got = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        (got == ERROR_SUCCESS && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
    }
}

/// Every open File Explorer tab's window and folder. Places that aren't folders on disk (Home, This PC) are left
/// out.
fn explorer_folders() -> Vec<(u32, String)> {
    let _com = Com::enter();
    let mut out = Vec::new();
    // SAFETY: COM calls on interfaces this function owns; each failure just skips that window.
    unsafe {
        let Ok(shell) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else {
            return out;
        };
        for i in 0..shell.Count().unwrap_or(0) {
            let Ok(item) = shell.Item(&VARIANT::from(i)) else { continue };
            let Ok(browser) = item.cast::<IWebBrowserApp>() else { continue };
            let (Ok(h), Ok(url)) = (browser.HWND(), browser.LocationURL()) else { continue };
            if url.is_empty() {
                continue;
            }
            let mut buf = [0u16; MAX_PATH as usize * 8];
            let mut len = buf.len() as u32;
            let url = HSTRING::from(url.to_string());
            if PathCreateFromUrlW(PCWSTR(url.as_ptr()), PWSTR(buf.as_mut_ptr()), &mut len, 0).is_ok() {
                out.push((h.0 as u32, String::from_utf16_lossy(&buf[..len as usize])));
            }
        }
    }
    out
}

/// A window's folder: with tabs, the one its title names (the tab showing), else its first.
fn folder_for(w: &WindowInfo, folders: &[(u32, String)]) -> Option<String> {
    let mine = || folders.iter().filter(|(id, _)| *id == w.id).map(|(_, f)| f);
    mine()
        .find(|f| {
            Path::new(f)
                .file_name()
                .is_some_and(|n| w.title.starts_with(&*n.to_string_lossy()))
        })
        .or_else(|| mine().next())
        .cloned()
}

pub fn launch(app_id: &str, how: &Reopen) -> Result<(), String> {
    let _com = Com::enter();
    let target = match (&how.folder, &how.store_id) {
        (Some(folder), _) => {
            if !Path::new(folder).is_dir() {
                return Err(format!("The folder {folder} isn't there."));
            }
            folder.clone()
        }
        (None, Some(id)) => format!(r"shell:AppsFolder\{id}"),
        (None, None) => {
            if !Path::new(app_id).is_file() {
                return Err(format!("{app_id} isn't there any more."));
            }
            app_id.to_string()
        }
    };
    let dir = Path::new(app_id)
        .parent()
        .map(|p| HSTRING::from(p.as_os_str()))
        .unwrap_or_default();
    let (verb, target) = (HSTRING::from("open"), HSTRING::from(target));
    // SAFETY: every string is NUL-terminated and outlives the call.
    let code = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR(dir.as_ptr()),
            SW_SHOWNORMAL,
        )
    }
    .0 as usize;
    // Documented: values above 32 mean it worked.
    if code > 32 {
        Ok(())
    } else {
        Err(format!("Windows couldn't start it (error {code})."))
    }
}

pub fn place(id: u32, want: Rect, sit: Sit) -> Result<(), String> {
    let h = actions::alive(id)?;
    // SAFETY: plain calls on a live window; the Async forms never wait on a hung app.
    unsafe {
        if IsZoomed(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        } else if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
        }
        for _ in 0..25 {
            if !IsZoomed(h).as_bool() && !IsIconic(h).as_bool() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Twice: crossing to a monitor with another scale makes the app resize itself after the first move.
        for _ in 0..2 {
            let (l, t, r, b) = borders(id);
            SetWindowPos(
                h,
                None,
                (want.x - l).round() as i32,
                (want.y - t).round() as i32,
                (want.w + l + r).round() as i32,
                (want.h + t + b).round() as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
            .map_err(|_| "Windows wouldn't let MingDesk move it (it may run as administrator).")?;
            std::thread::sleep(Duration::from_millis(80));
            if list::frame_of(h).is_some_and(|f| close_to(&f, &want)) {
                break;
            }
        }
        match sit {
            Sit::Normal => {}
            Sit::Maximized => {
                let _ = ShowWindowAsync(h, SW_MAXIMIZE);
            }
            Sit::Minimized => {
                let _ = ShowWindowAsync(h, SW_SHOWMINNOACTIVE);
            }
        }
    }
    Ok(())
}

fn close_to(a: &Rect, b: &Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() <= 1.0)
}

/// The window's invisible resize borders as they are now.
fn borders(id: u32) -> rules::Insets {
    let h = list::hwnd(id);
    let mut o = RECT::default();
    // SAFETY: fills a RECT.
    let outer = unsafe { GetWindowRect(h, &mut o) }.map(|_| rules::rect(o.left, o.top, o.right, o.bottom));
    match (outer, list::frame_of(h)) {
        (Ok(outer), Some(drawn)) => {
            let i = rules::insets(&outer, &drawn);
            let ok = |v: f64| (0.0..=32.0).contains(&v);
            if ok(i.0) && ok(i.1) && ok(i.2) && ok(i.3) { i } else { (0.0, 0.0, 0.0, 0.0) }
        }
        _ => (0.0, 0.0, 0.0, 0.0),
    }
}

/// The sign-in's id, which Windows gives anew at each sign-in, with the boot count, since ids can repeat after a
/// restart.
pub fn session() -> Option<String> {
    let mut stats = TOKEN_STATISTICS::default();
    let mut len = 0u32;
    // SAFETY: the token is closed before returning; TokenStatistics fills a TOKEN_STATISTICS.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let got = GetTokenInformation(
            token,
            TokenStatistics,
            Some(&mut stats as *mut _ as *mut _),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        got.ok()?;
    }
    let id = stats.AuthenticationId;
    Some(format!("{}-{:x}-{:x}", super::system::boot_count().unwrap_or(0), id.HighPart, id.LowPart))
}

pub fn ending() -> bool {
    // SAFETY: a plain query.
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}
