//! Dock: separate floating glass category pills at the bottom edge
//! with Dark's own categories. Sizes/mechanisms translated from
//! rustyfiles source actually read (MIT, gelenmedya/rustyfiles
//! layout.rs/magnify.rs/look.rs/plan.rs; see THIRD-PARTY-NOTICES.md)
//! and reimplemented for Tauri/React, since rustyfiles' dock is
//! native GPUI and cannot drop in. Only the notch rf-glass engine
//! is copied rustyfiles code.
//! ShellGuard owns
//! hiding/restoring the Windows taskbar; this module only places the
//! dock window and serves its small command set (recent windows,
//! focus, launch, Start, Trash, tray reveal). No tray hosting, no
//! shell spoofing: Tray reveal honestly restores the real taskbar.

use serde::Serialize;
use tauri::Manager;

/// Wide enough for every category pill at natural width (72px
/// pills, 44px icons, 12px gaps): the old 1180 window squeezed
/// media/tray text into overlap. Clamped to the monitor in place().
pub const DOCK_W: f64 = 1560.0;
/// Taller than the bar: tooltips, the note toast and the bounce +
/// magnification peak live above the tiles and clipped at 96px.
pub const DOCK_H: f64 = 340.0;

#[derive(Serialize, Clone)]
pub struct RecentWindow {
    pub hwnd: isize,
    pub title: String,
    pub app: String,
    pub icon: Option<String>,
    /// Exe path for icon extraction after capping; never sent out.
    #[serde(skip)]
    pub path: String,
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
        // Clamp to the monitor: at high DPI the fixed width
        // logical width overflowed both screen edges.
        let max_w = (m.size().width as i32 - (16.0 * s).round() as i32).max(320);
        let w = ((DOCK_W * s).round() as i32).min(max_w);
        let h = (DOCK_H * s).round() as i32;
        let x = m.position().x + (m.size().width as i32 - w) / 2;
        let y = m.position().y + m.size().height as i32 - h;
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        let _ = win.set_size(tauri::PhysicalSize::new(w as u32, h as u32));
    }
}

/// Show/hide the dock and keep ShellGuard in step: dock on = guard
/// hides the taskbar, dock off = taskbar restored.
///
/// One owner for the wanted guard state: apply()/tray-reveal only
/// record what is wanted and kick the reconciler, which makes one
/// change at a time and waits for the guard to confirm it (live
/// process + state file, or both gone) before the next. Fast
/// on/off toggles used to race spawn against restore and end with
/// the taskbar hidden and no Dock, or both showing.
static DOCK_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DOCK_EDIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WATCHER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GUARD_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RECONCILER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Last dock_state poll from the Dock window (its 2s heartbeat).
static HEARTBEAT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static HOTKEY_NOTIFIED_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Visible pill/panel rects (logical, window-relative) reported by
/// the Dock frontend. The 340px transparent window must only eat
/// clicks on these; gaps and the area above pass through.
static HIT_RECTS: std::sync::Mutex<Vec<[f64; 4]>> = std::sync::Mutex::new(Vec::new());
static LAST_CLICK_THROUGH: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1);

pub fn is_on() -> bool {
    DOCK_ON.load(std::sync::atomic::Ordering::Relaxed)
}

fn point_in_rects(rects: &[[f64; 4]], x: f64, y: f64) -> bool {
    if rects.is_empty() {
        return y >= DOCK_H - 92.0; // pre-report fallback: bottom strip
    }
    rects.iter().any(|r| x >= r[0] - 2.0 && x <= r[0] + r[2] + 2.0 && y >= r[1] - 2.0 && y <= r[1] + r[3] + 2.0)
}

#[tauri::command]
pub fn dock_hit_rects(window: tauri::WebviewWindow, rects: Vec<[f64; 4]>) {
    if dock_only(&window).is_err() { return; }
    let clean: Vec<[f64; 4]> = rects.into_iter().take(32)
        .filter(|r| r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0)
        .map(|r| [r[0].clamp(-64.0, 4096.0), r[1].clamp(-64.0, 1024.0), r[2].clamp(0.0, 4096.0), r[3].clamp(0.0, 1024.0)])
        .collect();
    if let Ok(mut g) = HIT_RECTS.lock() { *g = clean; }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Create the Dock window on first enable only. Released installs
/// with Dock off must not pay a hidden WebView + media/cover events.
fn ensure_window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    if let Some(win) = app.get_webview_window("dock") {
        return Some(win);
    }
    let win = crate::portable::apply(
        tauri::WebviewWindowBuilder::new(app, "dock", tauri::WebviewUrl::App("index.html".into()))
            .title("Paranoia Dock")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .focused(false)
            .focusable(false)
            .inner_size(DOCK_W, DOCK_H),
    )
    .build()
    .ok()?;
    crate::notch::make_tool_window(&win);
    crate::notch::set_no_activate(&win, true);
    let dw = win.clone();
    win.on_window_event(move |e| {
        if matches!(e, tauri::WindowEvent::ScaleFactorChanged { .. })
            && dw.is_visible().unwrap_or(false)
        {
            place(&dw);
        }
    });
    Some(win)
}

static CAPTURE_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Snip/OCR snapshot must not freeze the Dock into the capture.
pub fn hide_for_capture(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("dock") {
        if win.is_visible().unwrap_or(false) {
            CAPTURE_HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed);
            crate::notch::hide_window(&win);
        }
    }
}

pub fn restore_after_capture(app: &tauri::AppHandle) {
    if CAPTURE_HIDDEN.swap(false, std::sync::atomic::Ordering::Relaxed)
        && DOCK_ON.load(std::sync::atomic::Ordering::Relaxed)
    {
        note_heartbeat();
        refresh_smart_hide(app);
    }
}

/// Ordered worker: building a webview from a synchronous command
/// deadlocks on Windows (Tauri docs), so the command itself only
/// queues synchronously (invocation order preserved) and one
/// background thread builds/shows the window, FIFO. An async
/// command would race: Tauri runs each as a separate task.
fn ordered_queue<T: Send + 'static>(mut f: impl FnMut(T) + Send + 'static) -> std::sync::mpsc::Sender<T> {
    let (tx, rx) = std::sync::mpsc::channel::<T>();
    std::thread::spawn(move || {
        while let Ok(item) = rx.recv() {
            f(item);
        }
    });
    tx
}

pub fn apply(app: &tauri::AppHandle, _enabled: bool) {
    // Dormant until the Dock redesign is ready: every apply is
    // forced off, so no caller can show the Dock or hide the
    // taskbar. Code stays for the later redesign.
    use std::sync::OnceLock;
    static QUEUE: OnceLock<std::sync::mpsc::Sender<(tauri::AppHandle, bool)>> = OnceLock::new();
    let tx = QUEUE.get_or_init(|| ordered_queue(|(app, enabled)| apply_now(&app, enabled)));
    let _ = tx.send((app.clone(), false));
}

fn apply_now(app: &tauri::AppHandle, enabled: bool) {
    use std::sync::atomic::Ordering;
    DOCK_ON.store(enabled, Ordering::Relaxed);
    LAST_CLICK_THROUGH.store(-1, Ordering::Relaxed);
    GUARD_WANTED.store(enabled, Ordering::Relaxed);
    if enabled {
        HEARTBEAT_MS.store(now_ms(), Ordering::Relaxed);
    }
    let win = if enabled { ensure_window(app) } else { app.get_webview_window("dock") };
    if let Some(win) = win {
        if enabled {
            place(&win);
            crate::notch::set_click_through(&win, true);
            crate::notch::show_no_activate(&win);
            start_smart_hide_watcher(app);
        } else {
            crate::notch::hide_window(&win);
        }
    }
    kick_reconciler(app);
}

/// Tray reveal / update / exit: guard wanted off, Dock setting
/// untouched. The watchdog must not re-hide the taskbar behind
/// the user's back; toggling Dock off/on re-arms it.
pub fn note_heartbeat() {
    HEARTBEAT_MS.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
}

pub fn guard_wanted_off(app: &tauri::AppHandle) {
    GUARD_WANTED.store(false, std::sync::atomic::Ordering::Relaxed);
    kick_reconciler(app);
}

fn kick_reconciler(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    if RECONCILER.swap(true, Ordering::Relaxed) {
        return; // running loop re-reads GUARD_WANTED each pass
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut fails = 0u32;
        loop {
            let wanted = GUARD_WANTED.load(Ordering::Relaxed);
            let running = crate::guard::running_state(&app).is_some();
            if wanted == running {
                break;
            }
            crate::guard::set_enabled(&app, wanted);
            // Wait for the guard to confirm, but bail early if the
            // wanted state flips again (fast toggle): the next
            // pass then drives to the newest wanted state.
            let mut confirmed = false;
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if GUARD_WANTED.load(Ordering::Relaxed) != wanted {
                    break;
                }
                if (crate::guard::running_state(&app).is_some()) == wanted {
                    confirmed = true;
                    break;
                }
            }
            if GUARD_WANTED.load(Ordering::Relaxed) != wanted {
                fails = 0;
                continue;
            }
            if confirmed {
                break;
            }
            fails += 1;
            if fails >= 5 {
                // Guard will not start/stop: fail open. Taskbar
                // back, wanted off, user told once. Dock stays
                // visible; toggling it off/on retries.
                GUARD_WANTED.store(false, Ordering::Relaxed);
                crate::guard::set_enabled(&app, false);
                notify_note(
                    &app,
                    "Dock could not change the taskbar. Toggle Dock off and on to retry.",
                );
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        RECONCILER.store(false, Ordering::Relaxed);
        // A toggle that landed after the last wanted read but
        // before RECONCILER cleared would be lost without this.
        let wanted = GUARD_WANTED.load(Ordering::Relaxed);
        if wanted != crate::guard::running_state(&app).is_some() {
            kick_reconciler(&app);
        }
    });
}

fn notify_note(app: &tauri::AppHandle, label: &str) {
    use tauri::Emitter;
    crate::crash::warn(label);
    let _ = app.emit_to(
        "notch",
        "overlay",
        serde_json::json!({ "kind": "note", "value": 0, "on": true, "label": label, "icon": "bell" }),
    );
}

/// Edit mode must never smart-hide (dragging categories while the
/// bar vanishes is unusable); the frontend reports it here.
#[tauri::command]
pub fn dock_edit_state(window: tauri::WebviewWindow, app: tauri::AppHandle, editing: bool) {
    if dock_only(&window).is_ok() {
        note_heartbeat();
        DOCK_EDIT.store(editing, std::sync::atomic::Ordering::Relaxed);
        if !editing {
            refresh_smart_hide(&app);
        } else if let Some(win) = app.get_webview_window("dock") {
            if DOCK_ON.load(std::sync::atomic::Ordering::Relaxed) {
                crate::notch::show_no_activate(&win);
                refresh_smart_hide(&app);
            }
        }
    }
}

/// Smart-hide watcher: CSS alone left a 1180px always-on-top window
/// over fullscreen games stealing clicks. The real window hides;
/// a bottom-edge cursor check reveals it over maximized windows.
/// 50ms tick only while Dock is on (click-through hit-test); foreground events refresh
/// instantly via refresh_smart_hide. The same tick is the guard /
/// Dock watchdog (checked once a second).
fn start_smart_hide_watcher(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    if WATCHER.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut tick = 0u64;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if DOCK_ON.load(Ordering::Relaxed) {
                tick += 1;
                // Cursor/click-through at 50ms; foreground fullscreen
                // state only needs 200ms.
                refresh_smart_hide_inner(&app, tick % 4 == 0);
                if tick % 20 == 0 {
                    watchdog(&app);
                }
            }
        }
    });
}

/// Nothing used to notice a dead guard or a crashed Dock window:
/// the taskbar just stayed hidden (or came back with no Dock).
fn watchdog(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    if !GUARD_WANTED.load(Ordering::Relaxed) {
        return;
    }
    match crate::guard::running_state(app) {
        None if crate::guard::take_intentional_restore(app) => {
            // Rescue hotkey / installer restored on purpose: wanted
            // off, never re-hide behind the user's back.
            GUARD_WANTED.store(false, Ordering::Relaxed);
        }
        None => kick_reconciler(app), // guard killed: bring it back
        Some(state) if !state.hotkey_ok => {
            if HOTKEY_NOTIFIED_PID.swap(state.guard_pid, Ordering::Relaxed) != state.guard_pid {
                notify_note(
                    app,
                    "Ctrl+Alt+Shift+T is used by another app, so the taskbar rescue shortcut is off.",
                );
            }
        }
        Some(_) => {}
    }
    // Dock window stopped answering (webview crash): restore the
    // taskbar instead of stranding it hidden. Only while the bar
    // is meant to be visible; a smart-hidden window's timers may
    // be throttled by the webview, which is not a crash.
    let beat = HEARTBEAT_MS.load(Ordering::Relaxed);
    let visible = app
        .get_webview_window("dock")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if visible && beat != 0 && now_ms().saturating_sub(beat) > 15_000 {
        GUARD_WANTED.store(false, Ordering::Relaxed);
        kick_reconciler(app);
        notify_note(
            app,
            "Dock stopped responding, so the taskbar is back. Toggle Dock off and on to retry.",
        );
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum SmartHide {
    Show,
    Hide,
    Keep,
}

/// Reveal at the bottom edge, then stay while the cursor is
/// anywhere over the bar, with a short grace after it leaves.
/// Before, only the 4px edge strip kept it shown, so moving up
/// to a button hid it within one tick: unusable over a
/// maximized window.
fn smart_hide_decision(
    fg: Foreground,
    _visible: bool,
    _at_edge: bool,
    _over_bar: bool,
    _left_ms_ago: Option<u64>,
) -> SmartHide {
    match fg {
        Foreground::Fullscreen => SmartHide::Hide,
        Foreground::Normal => SmartHide::Show,
        // Floating categories stay over maximized apps (Dark's
        // screenshot spec); only true fullscreen hides the Dock.
        Foreground::Maximized => SmartHide::Show,
    }
}

pub fn refresh_smart_hide(app: &tauri::AppHandle) {
    refresh_smart_hide_inner(app, true);
}

fn refresh_smart_hide_inner(app: &tauri::AppHandle, check_foreground: bool) {
    use std::sync::atomic::Ordering;
    if !DOCK_ON.load(Ordering::Relaxed) || CAPTURE_HIDDEN.load(Ordering::Relaxed) {
        return;
    }
    let Some(win) = app.get_webview_window("dock") else { return };
    static LEFT_AT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let visible = win.is_visible().unwrap_or(false);
    let over = cursor_over_dock(&win);
    if over {
        LEFT_AT_MS.store(0, Ordering::Relaxed);
    } else if visible && LEFT_AT_MS.load(Ordering::Relaxed) == 0 {
        LEFT_AT_MS.store(now_ms(), Ordering::Relaxed);
    }
    let left = LEFT_AT_MS.load(Ordering::Relaxed);
    static LAST_FOREGROUND: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    if check_foreground {
        LAST_FOREGROUND.store(match foreground_state() {
            Foreground::Normal => 0,
            Foreground::Maximized => 1,
            Foreground::Fullscreen => 2,
        }, Ordering::Relaxed);
    }
    let foreground = match LAST_FOREGROUND.load(Ordering::Relaxed) {
        1 => Foreground::Maximized,
        2 => Foreground::Fullscreen,
        _ => Foreground::Normal,
    };
    let decision = if DOCK_EDIT.load(Ordering::Relaxed) {
        SmartHide::Show // edit never hides, but gaps still pass clicks
    } else {
        smart_hide_decision(
        foreground,
        visible,
        cursor_at_bottom_edge(&win),
        over,
        (left != 0).then(|| now_ms().saturating_sub(left)),
        )
    };
    // Change-only window style/visibility: resetting every 50ms
    // tick was pure idle cost (the Island already does this).
    let set_click = |ignore: bool| {
        if LAST_CLICK_THROUGH.swap(ignore as i8, Ordering::Relaxed) != ignore as i8 {
            crate::notch::set_click_through(&win, ignore);
        }
    };
    match decision {
        SmartHide::Hide => {
            set_click(true);
            if visible {
                crate::notch::hide_window(&win);
            }
            LEFT_AT_MS.store(0, Ordering::Relaxed);
        }
        SmartHide::Keep => {}
        SmartHide::Show => {
            if !visible {
                place(&win);
                crate::notch::show_no_activate(&win);
                note_heartbeat();
            }
            // Only visible pills/panel eat clicks; transparent
            // window area and category gaps click through.
            set_click(!cursor_over_hit(&win));
        }
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum Foreground {
    Normal,
    Maximized,
    Fullscreen,
}

#[cfg(not(windows))]
fn foreground_state() -> Foreground {
    Foreground::Normal
}
#[cfg(not(windows))]
fn cursor_at_bottom_edge(_win: &tauri::WebviewWindow) -> bool {
    false
}
#[cfg(not(windows))]
fn cursor_over_dock(_win: &tauri::WebviewWindow) -> bool {
    false
}
#[cfg(not(windows))]
fn cursor_over_hit(_win: &tauri::WebviewWindow) -> bool {
    true
}
#[cfg(windows)]
fn cursor_over_hit(win: &tauri::WebviewWindow) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let Ok(pos) = win.outer_position() else { return true };
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() { return true; }
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let x = (pt.x - pos.x) as f64 / scale;
    let y = (pt.y - pos.y) as f64 / scale;
    HIT_RECTS.lock().map(|g| point_in_rects(&g, x, y)).unwrap_or(true)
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
pub async fn dock_recent(window: tauri::WebviewWindow) -> Vec<RecentWindow> {
    if dock_only(&window).is_err() {
        return Vec::new();
    }
    // Off the UI thread: icon extraction is synchronous shell work.
    tauri::async_runtime::spawn_blocking(|| windows_state().recent)
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn dock_state(window: tauri::WebviewWindow) -> DockState {
    if dock_only(&window).is_err() {
        return DockState::default();
    }
    // The 2s poll doubles as the Dock window heartbeat.
    HEARTBEAT_MS.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
    tauri::async_runtime::spawn_blocking(windows_state)
        .await
        .unwrap_or_default()
}

/// path -> icon cache: extraction every 2s poll was the Dock's main
/// idle cost. Cleared wholesale past 64 entries (pins + recents are
/// a handful of paths).
fn cached_icon(path: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    let key = path.to_lowercase();
    if let Ok(mut guard) = CACHE.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        if let Some(hit) = map.get(&key) {
            return hit.clone();
        }
        if map.len() > 64 {
            map.clear();
        }
    }
    let icon = crate::shelf::icon_data_url(path);
    if icon.is_some() {
        if let Ok(mut guard) = CACHE.lock() {
            if let Some(map) = guard.as_mut() {
                map.insert(key, icon.clone());
            }
        }
    }
    icon
}

/// Real Explorer icons for pinned apps (same shell icon path the
/// Shelf uses). Only .exe/.lnk, capped like the pin list.
#[tauri::command]
pub async fn dock_icons(window: tauri::WebviewWindow, paths: Vec<String>) -> Vec<Option<String>> {
    if dock_only(&window).is_err() {
        return Vec::new();
    }
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .take(12)
            .map(|path| {
                let lower = path.to_lowercase();
                if lower.ends_with(".exe") || lower.ends_with(".lnk") {
                    cached_icon(path)
                } else {
                    None
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub fn dock_focus(window: tauri::WebviewWindow, hwnd: isize) -> Result<(), String> {
    dock_only(&window)?;
    focus_window(hwnd)
}

#[tauri::command]
pub fn dock_launch(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    dock_only(&window)?;
    if crate::sys::is_unc(&path) {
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
    if ext == "lnk" {
        // CreateProcess cannot launch shortcuts (error 193); the
        // shell resolves the target.
        return shell_open(&path);
    }
    std::process::Command::new(&path)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn shell_open(_path: &str) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
fn shell_open(path: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err("That shortcut would not open.".into())
    }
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


#[derive(Serialize, Clone)]
pub struct DockPinOut { pub name: String, pub path: String }

/// Real Windows taskbar pins (User Pinned\TaskBar shortcuts), so
/// the center category mirrors Dark's taskbar instead of defaults.
#[tauri::command]
pub async fn dock_taskbar_pins(window: tauri::WebviewWindow) -> Vec<DockPinOut> {
    if dock_only(&window).is_err() { return Vec::new(); }
    tauri::async_runtime::spawn_blocking(|| {
        let Ok(appdata) = std::env::var("APPDATA") else { return Vec::new() };
        let dir = std::path::Path::new(&appdata)
            .join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut out: Vec<DockPinOut> = rd.flatten().filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("lnk")) != Some(true) { return None; }
            Some(DockPinOut {
                name: path.file_stem()?.to_string_lossy().into_owned(),
                path: path.to_string_lossy().into_owned(),
            })
        }).collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out.truncate(12);
        out
    }).await.unwrap_or_default()
}

#[derive(Serialize, Clone)]
pub struct AgentOut { pub name: String, pub running: bool, pub detail: String }

/// Detect known AI agent processes by exe name. Limits/usage are
/// NOT invented: no local source exposes Claude/Codex weekly or
/// 5h limits, so detail says unknown honestly.
#[tauri::command]
pub async fn dock_agents(window: tauri::WebviewWindow) -> Vec<AgentOut> {
    if dock_only(&window).is_err() { return Vec::new(); }
    tauri::async_runtime::spawn_blocking(agent_list).await.unwrap_or_default()
}

const AGENTS: &[(&str, &[&str])] = &[
    ("Claude Code", &["claude"]), ("Codex", &["codex"]),
    ("Muse", &["muse"]), ("Grok", &["grok"]),
    ("Antigravity", &["antigravity"]), ("OpenCode", &["opencode"]),
    ("Cursor", &["cursor"]), ("Windsurf", &["windsurf"]),
    ("Aider", &["aider"]), ("Gemini CLI", &["gemini"]),
    ("Copilot", &["copilot"]), ("Ollama", &["ollama"]),
    ("LM Studio", &["lm studio", "lmstudio"]), ("Continue", &["continue"]),
];

#[cfg(not(windows))]
fn agent_list() -> Vec<AgentOut> { Vec::new() }

#[cfg(windows)]
fn agent_list() -> Vec<AgentOut> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut names: Vec<String> = Vec::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    let raw = &e.szExeFile;
                    let len = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
                    names.push(String::from_utf16_lossy(&raw[..len]).to_lowercase());
                    if Process32NextW(snap, &mut e).is_err() { break; }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
    }
    // Window titles catch web agents (Muse/Grok in a browser tab
    // or app window) that have no own process name.
    let titles: Vec<String> = windows_state().recent.iter()
        .map(|w| format!("{} {}", w.app, w.title).to_lowercase()).collect();
    AGENTS.iter().map(|(label, keys)| {
        let running = keys.iter().any(|k| {
            names.iter().any(|n| n.trim_end_matches(".exe") == *k)
                || titles.iter().any(|t| t.contains(k))
        });
        AgentOut {
            name: label.to_string(),
            running,
            detail: if running { "running · limits unknown (no local source)".into() }
                    else { "not detected".into() },
        }
    }).collect()
}

/// Live window preview thumbnail (PrintWindow) for Recent hover.
#[tauri::command]
pub async fn dock_preview(window: tauri::WebviewWindow, hwnd: isize) -> Option<String> {
    if dock_only(&window).is_err() { return None; }
    tauri::async_runtime::spawn_blocking(move || window_preview(hwnd)).await.ok().flatten()
}

#[cfg(not(windows))]
fn window_preview(_hwnd: isize) -> Option<String> { None }

#[cfg(windows)]
fn window_preview(hwnd: isize) -> Option<String> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let hwnd = HWND(hwnd as *mut core::ffi::c_void);
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w < 40 || h < 40 || w > 4096 || h > 4096 || (w as i64) * (h as i64) > 16_000_000 { return None; }
        if windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool() { return None; }
        let screen = GetDC(None);
        if screen.is_invalid() { return None; }
        let dc = CreateCompatibleDC(Some(screen));
        if dc.is_invalid() { ReleaseDC(None, screen); return None; }
        let bmp = CreateCompatibleBitmap(screen, w, h);
        if bmp.is_invalid() { let _ = DeleteDC(dc); ReleaseDC(None, screen); return None; }
        let old = SelectObject(dc, bmp.into());
        // PW_RENDERFULLCONTENT (2): capture DWM-composited content.
        let ok = PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(2)).as_bool();
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32,
                biCompression: BI_RGB.0, ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
        let got = if ok { GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS) } else { 0 };
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if got == 0 { return None; }
        // Downscale to 320 wide, BGRA -> RGBA, PNG data URL.
        let tw = 320i32.min(w);
        let th = ((h as f64) * (tw as f64 / w as f64)).round().max(1.0) as i32;
        let mut rgba = vec![0u8; (tw as usize) * (th as usize) * 4];
        for y in 0..th {
            let sy = (y as f64 * h as f64 / th as f64) as i32;
            for x in 0..tw {
                let sx = (x as f64 * w as f64 / tw as f64) as i32;
                let si = ((sy * w + sx) as usize) * 4;
                let di = ((y * tw + x) as usize) * 4;
                rgba[di] = px[si + 2]; rgba[di + 1] = px[si + 1];
                rgba[di + 2] = px[si]; rgba[di + 3] = 255;
            }
        }
        let mut png: Vec<u8> = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, tw as u32, th as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().ok()?;
            writer.write_image_data(&rgba).ok()?;
        }
        use base64::Engine;
        Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
    }
}

/// Tray cluster click targets: real Windows settings pages.
#[tauri::command]
pub fn dock_open_settings(window: tauri::WebviewWindow, kind: String) -> Result<(), String> {
    dock_only(&window)?;
    let uri = match kind.as_str() {
        "wifi" => "ms-settings:network-wifi",
        "volume" => "ms-settings:sound",
        "battery" => "ms-settings:batterysaver",
        "calendar" => "ms-settings:dateandtime",
        "weather" => "msnweather:",
        _ => return Err("unknown".into()),
    };
    shell_open(uri)
}

/// Honest tray reveal: restore the real Windows taskbar (guard
/// exits). The dock stays floating; toggling Dock off/on re-hides.
#[tauri::command]
pub fn dock_tray_reveal(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<(), String> {
    dock_only(&window)?;
    guard_wanted_off(&app);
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
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER, GWL_EXSTYLE,
        WS_EX_TOOLWINDOW,
    };
    struct Ctx {
        own_pid: u32,
        out: Vec<RecentWindow>,
        running: Vec<String>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if ctx.out.len() >= 256 {
            return BOOL(0);
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            // Cloaked = suspended UWP / other virtual desktop: not
            // a running window the user can switch to.
            let mut cloaked = 0u32;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut core::ffi::c_void,
                4,
            )
            .is_ok()
                && cloaked != 0
            {
                return BOOL(1);
            }
            // Owned windows are dialogs/popups of a main window.
            if GetWindow(hwnd, GW_OWNER).map(|h| !h.0.is_null()).unwrap_or(false) {
                return BOOL(1);
            }
            // Desktop shell windows: Progman made Explorer look
            // permanently running and leaked into Recent.
            let mut class = [0u16; 64];
            let cn = GetClassNameW(hwnd, &mut class);
            if cn > 0 {
                let class = String::from_utf16_lossy(&class[..cn as usize]);
                if class == "Progman" || class == "WorkerW" {
                    return BOOL(1);
                }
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
            let mut exe_path = String::new();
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
                    exe_path = full;
                }
                let _ = windows::Win32::Foundation::CloseHandle(proc);
            }
            let stem = app.to_lowercase();
            if !ctx.running.contains(&stem) {
                ctx.running.push(stem);
            }
            ctx.out.push(RecentWindow {
                hwnd: hwnd.0 as isize,
                title,
                app,
                icon: None,
                path: exe_path,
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
    // Cap first, extract icons only for the 3 shown (cached).
    let mut recent = cap_recent(ctx.out);
    for w in &mut recent {
        if !w.path.is_empty() {
            w.icon = cached_icon(&w.path);
        }
    }
    DockState {
        recent,
        running: ctx.running,
        smart_hide: foreground_state() != Foreground::Normal,
    }
}

/// Smart-hide signal, corrected: the empty Desktop (Progman covers
/// the monitor) never hides the Dock, a maximized window on another
/// monitor never hides this monitor's Dock, and a D3D fullscreen
/// app hides it outright.
#[cfg(windows)]
fn foreground_state() -> Foreground {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
        IsWindowVisible, IsZoomed,
    };
    unsafe {
        if SHQueryUserNotificationState()
            .map(|q| q == QUNS_RUNNING_D3D_FULL_SCREEN)
            .unwrap_or(false)
        {
            return Foreground::Fullscreen;
        }
        let fg = GetForegroundWindow();
        if fg.is_invalid() || !IsWindowVisible(fg).as_bool() {
            return Foreground::Normal;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return Foreground::Normal;
        }
        let mut class = [0u16; 64];
        let cn = GetClassNameW(fg, &mut class);
        if cn > 0 {
            let class = String::from_utf16_lossy(&class[..cn as usize]);
            if class == "Progman" || class == "WorkerW" {
                return Foreground::Normal;
            }
        }
        // Only the Dock's own monitor counts. The dock window is on
        // the primary monitor (place()); compare against it.
        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(fg_mon, &mut info).as_bool() {
            return Foreground::Normal;
        }
        if info.dwFlags & 1 == 0 {
            // MONITORINFOF_PRIMARY: not the Dock's monitor.
            return Foreground::Normal;
        }
        if IsZoomed(fg).as_bool() {
            return Foreground::Maximized;
        }
        let mut rect = RECT::default();
        if GetWindowRect(fg, &mut rect).is_err() {
            return Foreground::Normal;
        }
        let m = info.rcMonitor;
        if rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom {
            Foreground::Fullscreen
        } else {
            Foreground::Normal
        }
    }
}

#[cfg(windows)]
fn cursor_at_bottom_edge(win: &tauri::WebviewWindow) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
        return false;
    };
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    // Bottom 4 physical px of the dock window's span reveals it.
    pt.y >= pos.y + size.height as i32 - 4
        && pt.x >= pos.x
        && pt.x <= pos.x + size.width as i32
}

#[cfg(windows)]
fn cursor_over_dock(win: &tauri::WebviewWindow) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
        return false;
    };
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    pt.x >= pos.x
        && pt.x <= pos.x + size.width as i32
        && pt.y >= pos.y
        && pt.y <= pos.y + size.height as i32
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

    #[test]
    fn apply_queue_keeps_order() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let tx = ordered_queue(move |v: u32| { let _ = done_tx.send(v); });
        for v in [1, 0, 1, 0] { tx.send(v).unwrap(); }
        let got: Vec<u32> = (0..4).map(|_| done_rx.recv().unwrap()).collect();
        assert_eq!(got, vec![1, 0, 1, 0]);
    }

    fn w(app: &str) -> RecentWindow {
        RecentWindow { hwnd: 1, title: app.into(), app: app.into(), icon: None, path: String::new() }
    }

    #[test]
    fn smart_hide_keeps_bar_reachable_over_maximized() {
        use Foreground::*;
        use SmartHide::*;
        // Floating categories stay over maximized apps; only
        // true fullscreen hides the Dock.
        assert_eq!(smart_hide_decision(Maximized, false, false, false, None), Show);
        assert_eq!(smart_hide_decision(Maximized, true, false, false, Some(900)), Show);
        assert_eq!(smart_hide_decision(Fullscreen, true, true, true, None), Hide);
        assert_eq!(smart_hide_decision(Normal, false, false, false, None), Show);
    }

    #[test]
    fn hit_rects_pass_gaps_and_transparent_area() {
        let rects = [[0.0, 260.0, 120.0, 60.0], [140.0, 260.0, 200.0, 60.0]];
        assert!(point_in_rects(&rects, 60.0, 290.0));
        assert!(!point_in_rects(&rects, 130.0, 290.0)); // gap
        assert!(!point_in_rects(&rects, 60.0, 100.0)); // above pills
        assert!(point_in_rects(&[], 60.0, 300.0)); // fallback strip
        assert!(!point_in_rects(&[], 60.0, 100.0));
    }

    #[test]
    fn recent_caps_at_three_and_dedupes_apps() {
        let out = cap_recent(vec![w("Brave"), w("brave"), w("Discord"), w("Code"), w("Spotify")]);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].app, "Brave");
        assert_eq!(out[2].app, "Code");
    }
}
