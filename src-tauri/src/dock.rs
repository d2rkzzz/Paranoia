//! Dock: one floating glass bar at the bottom edge, RustyFiles-style
//! (one-bar glass, real app icons, running dots) with Dark's own
//! categories. Dock mechanisms adapted from rustyfiles (MIT, see
//! THIRD-PARTY-NOTICES.md); the bar itself is Paranoia code, since
//! rustyfiles' dock is native GPUI and cannot drop into Tauri.
//! ShellGuard owns
//! hiding/restoring the Windows taskbar; this module only places the
//! dock window and serves its small command set (recent windows,
//! focus, launch, Start, Trash, tray reveal). No tray hosting, no
//! shell spoofing: Tray reveal honestly restores the real taskbar.

use serde::Serialize;
use tauri::Manager;

pub const DOCK_W: f64 = 1180.0;
pub const DOCK_H: f64 = 96.0;

#[derive(Serialize, Clone)]
pub struct RecentWindow {
    pub hwnd: isize,
    pub title: String,
    pub app: String,
    pub icon: Option<String>,
}

#[derive(Serialize, Clone, Default)]
pub struct DockState {
    pub recent: Vec<RecentWindow>,
    /// Lowercase exe stems with a visible window (running dots).
    pub running: Vec<String>,
    /// Foreground window is maximized/fullscreen: smart-hide.
    pub smart_hide: bool,
}

/// Dedupe recent windows by app, cap at 3 (pure, unit-tested).
pub fn cap_recent(mut list: Vec<RecentWindow>) -> Vec<RecentWindow> {
    let mut seen = std::collections::HashSet::new();
    list.retain(|w| seen.insert(w.app.to_lowercase()));
    list.truncate(3);
    list
}

pub fn place(win: &tauri::WebviewWindow) {
    let mon = win
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| win.current_monitor().ok().flatten());
    if let Some(m) = mon {
        let s = m.scale_factor();
        let w = (DOCK_W * s).round() as i32;
        let h = (DOCK_H * s).round() as i32;
        let x = m.position().x + (m.size().width as i32 - w) / 2;
        let y = m.position().y + m.size().height as i32 - h - (6.0 * s).round() as i32;
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        let _ = win.set_size(tauri::PhysicalSize::new(w as u32, h as u32));
    }
}

/// Show/hide the dock and keep ShellGuard in step: dock on = guard
/// hides the taskbar, dock off = taskbar restored first.
pub fn apply(app: &tauri::AppHandle, enabled: bool) {
    if let Some(win) = app.get_webview_window("dock") {
        if enabled {
            place(&win);
            crate::notch::show_no_activate(&win);
        } else {
            let _ = win.hide();
        }
    }
    crate::guard::set_enabled(app, enabled);
}

fn dock_only(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "dock" {
        Ok(())
    } else {
        Err("not allowed".into())
    }
}

#[tauri::command]
pub fn dock_apply(window: tauri::WebviewWindow, app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    if !matches!(window.label(), "settings" | "dock" | "notch") {
        return Err("not allowed".into());
    }
    apply(&app, enabled);
    Ok(())
}

#[tauri::command]
pub fn dock_recent(window: tauri::WebviewWindow) -> Vec<RecentWindow> {
    if dock_only(&window).is_err() {
        return Vec::new();
    }
    windows_state().recent
}

#[tauri::command]
pub fn dock_state(window: tauri::WebviewWindow) -> DockState {
    if dock_only(&window).is_err() {
        return DockState::default();
    }
    windows_state()
}

/// Real Explorer icons for pinned apps (same shell icon path the
/// Shelf uses). Only .exe/.lnk, capped like the pin list.
#[tauri::command]
pub fn dock_icons(window: tauri::WebviewWindow, paths: Vec<String>) -> Vec<Option<String>> {
    if dock_only(&window).is_err() {
        return Vec::new();
    }
    paths
        .iter()
        .take(12)
        .map(|path| {
            let lower = path.to_lowercase();
            if lower.ends_with(".exe") || lower.ends_with(".lnk") {
                crate::shelf::icon_data_url(path)
            } else {
                None
            }
        })
        .collect()
}

#[tauri::command]
pub fn dock_focus(window: tauri::WebviewWindow, hwnd: isize) -> Result<(), String> {
    dock_only(&window)?;
    focus_window(hwnd)
}

#[tauri::command]
pub fn dock_launch(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    dock_only(&window)?;
    if path.starts_with("\\\\") {
        return Err("Network paths cannot launch from the Dock.".into());
    }
    let ext = std::path::Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(ext.as_str(), "exe" | "lnk") {
        return Err("Only apps (.exe) and shortcuts (.lnk) launch from the Dock.".into());
    }
    std::process::Command::new(&path)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn dock_start(window: tauri::WebviewWindow) -> Result<(), String> {
    dock_only(&window)?;
    press_start_key()
}

#[tauri::command]
pub fn dock_trash(window: tauri::WebviewWindow) -> Result<(), String> {
    dock_only(&window)?;
    std::process::Command::new("explorer.exe")
        .arg("shell:RecycleBinFolder")
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Honest tray reveal: restore the real Windows taskbar (guard
/// exits). The dock stays floating; toggling Dock off/on re-hides.
#[tauri::command]
pub fn dock_tray_reveal(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<(), String> {
    dock_only(&window)?;
    crate::guard::set_enabled(&app, false);
    Ok(())
}

#[cfg(not(windows))]
fn windows_state() -> DockState {
    DockState::default()
}
#[cfg(not(windows))]
fn focus_window(_hwnd: isize) -> Result<(), String> {
    Err("Windows only".into())
}
#[cfg(not(windows))]
fn press_start_key() -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
fn windows_state() -> DockState {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };
    struct Ctx {
        own_pid: u32,
        out: Vec<RecentWindow>,
        running: Vec<String>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if ctx.out.len() >= 24 {
            return BOOL(0);
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex & WS_EX_TOOLWINDOW.0 as isize != 0 {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == ctx.own_pid {
                return BOOL(1);
            }
            // App name from the exe file name; unknown stays honest.
            let mut app = String::from("App");
            let mut icon = None;
            if let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut path = vec![0u16; 1024];
                let mut size = path.len() as u32;
                if QueryFullProcessImageNameW(
                    proc,
                    PROCESS_NAME_WIN32,
                    windows::core::PWSTR(path.as_mut_ptr()),
                    &mut size,
                )
                .is_ok()
                {
                    let full = String::from_utf16_lossy(&path[..size as usize]);
                    if let Some(stem) = std::path::Path::new(&full).file_stem() {
                        app = stem.to_string_lossy().into_owned();
                    }
                    if ctx.out.len() < 12 {
                        icon = crate::shelf::icon_data_url(&full);
                    }
                }
                let _ = windows::Win32::Foundation::CloseHandle(proc);
            }
            if app.eq_ignore_ascii_case("explorer") && title.is_empty() {
                return BOOL(1);
            }
            let stem = app.to_lowercase();
            if !ctx.running.contains(&stem) {
                ctx.running.push(stem);
            }
            ctx.out.push(RecentWindow {
                hwnd: hwnd.0 as isize,
                title,
                app,
                icon,
            });
        }
        BOOL(1)
    }
    let mut ctx = Ctx {
        own_pid: std::process::id(),
        out: Vec::new(),
        running: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    DockState {
        recent: cap_recent(ctx.out),
        running: ctx.running,
        smart_hide: foreground_covers_screen(ctx.own_pid),
    }
}

/// Smart-hide signal: foreground window maximized or covering its
/// monitor (fullscreen game/video). Own windows never trigger it.
#[cfg(windows)]
fn foreground_covers_screen(own_pid: u32) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, IsZoomed,
    };
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || !IsWindowVisible(fg).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == own_pid {
            return false;
        }
        if IsZoomed(fg).as_bool() {
            return true;
        }
        let mut rect = RECT::default();
        if GetWindowRect(fg, &mut rect).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
    }
}

#[cfg(windows)]
fn focus_window(hwnd: isize) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    let h = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return Err("That window is gone.".into());
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if SetForegroundWindow(h).as_bool() {
            Ok(())
        } else {
            Err("Windows would not bring that window forward.".into())
        }
    }
}

#[cfg(windows)]
fn press_start_key() -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_LWIN,
    };
    let mk = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(VK_LWIN.0),
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [mk(false), mk(true)];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent == 2 {
        Ok(())
    } else {
        Err("Start key was blocked.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(app: &str) -> RecentWindow {
        RecentWindow { hwnd: 1, title: app.into(), app: app.into(), icon: None }
    }

    #[test]
    fn recent_caps_at_three_and_dedupes_apps() {
        let out = cap_recent(vec![w("Brave"), w("brave"), w("Discord"), w("Code"), w("Spotify")]);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].app, "Brave");
        assert_eq!(out[2].app, "Code");
    }
}
