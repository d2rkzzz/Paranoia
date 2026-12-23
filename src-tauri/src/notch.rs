//! The notch window: a transparent, always-on-top window at the top center of the
//! monitor the user picked in Settings (primary by default, and as the fallback
//! when the picked monitor is unplugged). It stays click-through while collapsed;
//! a cursor poller expands it when the pointer reaches the pill and collapses it
//! when the pointer leaves the panel.

use serde::{Deserialize, Serialize};
use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    UI::HiDpi::GetDpiForWindow,
    UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_SHIFT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsZoomed, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
        SWP_NOACTIVATE, SWP_NOZORDER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    },
};

/// Window width, the SAME open and collapsed. A narrower collapsed
/// window (560) saved GPU composite area, but shrink_later then moved
/// the window sideways 100px to stay centered after every close, and
/// WebView2 repainted a frame late: the pill jumped sideways for one
/// frame. Constant width means the window only ever changes height,
/// anchored at the top, so the centered island cannot move sideways.
/// Cost: the collapsed transparent surface is 760x84 instead of
/// 560x84 (+36% pixels, only composited while something animates).
pub const NOTCH_W: f64 = 760.0;
/// The window is only as tall as what is on screen: a 760x600 transparent
/// always-on-top surface forced WebView2's GPU process to composite the
/// whole area on every animated frame (beatwaves, spinning cover), which
/// showed up as ~11% CPU / "Very high" power while everything else sat at
/// 0%. Collapsed it is pill + shadow; open it is panel + shadow.
pub const NOTCH_H: f64 = 84.0;
pub const NOTCH_H_OPEN: f64 = 500.0; // 440 panel * 1.05 + 8 top + shadow margin

/// Window surface for a notch scale (Settings slider, 0.8..=1.5).
/// Width is constant across open/collapsed (see NOTCH_W); only the
/// height changes. At or below 105% the historic sizes stand. Past
/// that the window grows with the island: width fits the 680 panel
/// scaled (1020 at 150%) plus the same margins as at 105%; collapsed
/// height fits the tallest pill (Bluetooth 56 + top offset).
/// Frontend winW() in Notch.tsx mirrors this width.
pub fn dims(open: bool, scale: f64) -> (f64, f64) {
    let scale = scale.clamp(0.8, 1.5);
    if scale <= 1.05 {
        (NOTCH_W, if open { NOTCH_H_OPEN } else { NOTCH_H })
    } else {
        (680.0 * scale + 46.0, if open { 440.0 * scale + 38.0 } else { 64.0 * scale + 20.0 })
    }
}

#[derive(Deserialize, Clone, Copy, Default, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn contains(&self, px: f64, py: f64, pad: f64) -> bool {
        // The pill touches the top edge, so treat everything above it as inside too:
        // flicking the pointer to the very top of the screen should open it.
        px >= self.x - pad && px <= self.x + self.w + pad && py <= self.y + self.h + pad && py >= -50.0
    }
}

#[derive(Default)]
pub struct Inner {
    pill: Rect,
    panel: Rect,
    expanded: bool,
    pinned: bool,
    forced: bool,
    /// A file drag from Explorer/the desktop is over the notch. While set,
    /// nothing may collapse, peek, fullscreen-hide, resize or toggle
    /// click-through: any of those mid-OLE-drag cancels drop delivery, so
    /// the drag looks accepted (enter/over fire) but `drop` never arrives.
    dragging: bool,
    /// Snooze/update overlay showing: pill stays clickable, no hover-expand.
    hold_pill: bool,
    hide_fullscreen: bool,
    hidden_for_fullscreen: bool,
    /// Key that, held over the pill, fades it out so you can see and click what is behind.
    peek_key: PeekKey,
    peeking: bool,
    /// Hidden by the user (hotkey or tray) until they show it again.
    user_hidden: bool,
    /// Monitor the user picked in Settings, by monitor id (see monitor_id).
    /// Empty means the primary monitor.
    monitor: String,
    /// Notch size scale from Settings (0.8..=1.5); sizes the window.
    scale: f64,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub enum PeekKey {
    #[default]
    Ctrl,
    Alt,
    Shift,
    Off,
}

impl PeekKey {
    pub fn parse(s: &str) -> Self {
        match s {
            "alt" => PeekKey::Alt,
            "shift" => PeekKey::Shift,
            "off" => PeekKey::Off,
            _ => PeekKey::Ctrl,
        }
    }
    fn down(self) -> bool {
        let vk = match self {
            PeekKey::Ctrl => VK_CONTROL,
            PeekKey::Alt => VK_MENU,
            PeekKey::Shift => VK_SHIFT,
            PeekKey::Off => return false,
        };
        unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
    }
}

/// Left mouse button currently held. A file drag from the desktop starts
/// with the button down long before the cursor reaches the pill.
fn left_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

impl Inner {
    pub fn set_hide_fullscreen(&mut self, v: bool) {
        self.hide_fullscreen = v;
    }
    pub fn set_peek_key(&mut self, k: PeekKey) {
        self.peek_key = k;
    }
    pub fn set_monitor(&mut self, id: String) {
        self.monitor = id;
    }
    pub fn monitor(&self) -> &str {
        &self.monitor
    }
    pub fn expanded(&self) -> bool {
        self.expanded
    }
    pub fn set_scale(&mut self, v: f64) {
        self.scale = v.clamp(0.8, 1.5);
    }
    pub fn scale(&self) -> f64 {
        if self.scale > 0.0 { self.scale } else { 1.0 }
    }
}

#[derive(Default)]
pub struct NotchState(pub Mutex<Inner>);

/// True while the pill cannot be seen (user-hidden or fullscreen-hidden):
/// overlay pollers gate on this so they do no work nobody can see.
pub fn is_hidden(app: &AppHandle) -> bool {
    app.try_state::<NotchState>()
        .and_then(|st| st.0.lock().ok().map(|s| s.user_hidden || s.hidden_for_fullscreen))
        .unwrap_or(false)
}

fn hwnd_of(win: &WebviewWindow) -> Option<HWND> {
    win.hwnd().ok()
}

/// Move + resize in ONE SetWindowPos call. Tauri's set_position then
/// set_size (or the reverse) paints one frame in between with the new
/// origin but the old size: the island, centered in the window, jumps
/// sideways by half the width change and back -- the one-frame glitch
/// at the end of close (shrink_later) and the start of open.
fn set_bounds(win: &WebviewWindow, x: i32, y: i32, w: u32, h: u32) {
    if let Some(hwnd) = hwnd_of(win) {
        let ok = unsafe {
            SetWindowPos(hwnd, None, x, y, w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE)
        }
        .is_ok();
        if ok {
            return;
        }
    }
    let _ = win.set_size(PhysicalSize::new(w, h));
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

/// Remove the window from Alt+Tab and the taskbar.
pub fn make_tool_window(win: &WebviewWindow) {
    if let Some(h) = hwnd_of(win) {
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let ex = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
        }
    }
}

/// Show through Tauri so its own visibility state stays in sync. The window was built with
/// `focused(false)`, so showing it does not take focus from the app the user is in.
pub fn show_no_activate(win: &WebviewWindow) {
    let _ = win.show();
    // Fresh glass frame on return from hidden, instead of the stale one
    // from before the hide (no-op when glass is off).
    if let Some(h) = hwnd_of(win) {
        rf_glass::shown(h.0 as isize);
    }
}

fn hide(win: &WebviewWindow) {
    let _ = win.hide();
}

/// Stable id for a monitor: its device name (e.g. `\\.\DISPLAY2`) when
/// Windows reports one, else its position, which at least survives a
/// restart with the same layout. Stored in settings as the user's pick.
fn monitor_id(m: &tauri::Monitor) -> String {
    match m.name() {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => format!("{}x{}", m.position().x, m.position().y),
    }
}

/// Put the notch window at the top center of the picked monitor. An empty
/// pick, or a pick that is no longer connected, falls back to the primary
/// monitor. No-op when the window is already exactly there, so the
/// frontend can re-assert the pick on a timer (unplug/replug self-heals)
/// without fighting the open/close resize.
pub fn place(win: &WebviewWindow, chosen: &str, open: bool, scale: f64) {
    let picked = if chosen.is_empty() {
        None
    } else {
        win.available_monitors()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| monitor_id(m) == chosen))
    };
    let mon = picked
        .or_else(|| win.primary_monitor().ok().flatten())
        .or_else(|| win.current_monitor().ok().flatten());
    if let Some(m) = mon {
        let s = m.scale_factor();
        let (logical_w, logical_h) = dims(open, scale);
        let w = (logical_w * s).round() as u32;
        let h = (logical_h * s).round() as u32;
        let x = m.position().x + (m.size().width as i32 - w as i32) / 2;
        let y = m.position().y;
        let already = win.outer_position().map(|p| p.x == x && p.y == y).unwrap_or(false)
            && win.outer_size().map(|sz| sz.width == w && sz.height == h).unwrap_or(false);
        if !already {
            set_bounds(win, x, y, w, h);
        }
    }
}

#[derive(Serialize)]
pub struct MonitorInfo {
    id: String,
    /// Logical size, for the Settings label ("1920 x 1080").
    width: u32,
    height: u32,
    primary: bool,
}

/// Monitors the user can pick from in Settings, primary first.
#[tauri::command]
pub fn notch_list_monitors(app: AppHandle, window: tauri::WebviewWindow) -> Vec<MonitorInfo> {
    if window.label() != "settings" { return Vec::new(); }
    let Some(win) = app.get_webview_window("notch") else { return Vec::new() };
    let primary_id = win.primary_monitor().ok().flatten().map(|m| monitor_id(&m));
    let mut list: Vec<MonitorInfo> = win
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let s = m.scale_factor();
            MonitorInfo {
                primary: primary_id.as_deref() == Some(monitor_id(m).as_str()),
                id: monitor_id(m),
                width: (m.size().width as f64 / s).round() as u32,
                height: (m.size().height as f64 / s).round() as u32,
            }
        })
        .collect();
    list.sort_by_key(|m| !m.primary);
    list
}

/// Remember the picked monitor ("" = primary) and move the notch there.
/// The frontend re-sends this every few seconds, so a monitor unplugged
/// (falls back to primary) or plugged back in (notch returns) is picked
/// up without a restart. Never moves mid-drag: resizing under an OLE
/// drag cancels drop delivery (see Inner::dragging).
#[tauri::command]
pub fn notch_set_monitor(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, NotchState>, id: String) {
    if window.label() != "notch" { return; }
    let Some(win) = app.get_webview_window("notch") else { return };
    let (open, scale) = {
        let Ok(mut st) = state.0.lock() else { return };
        st.set_monitor(id.clone());
        if st.dragging {
            return;
        }
        (st.expanded, st.scale())
    };
    place(&win, &id, open, scale);
}

/// Resize the window surface to the mode: grow before the panel animates
/// in, shrink only after the close animation has finished.
pub fn set_height(win: &WebviewWindow, open: bool, scale: f64) {
    let s = win.scale_factor().unwrap_or(1.0);
    let (w, h) = dims(open, scale);
    // Width is constant, so x does not move; still one atomic bounds
    // change (set_bounds), no in-between frame.
    let new_w = (w * s).round() as u32;
    let new_h = (h * s).round() as u32;
    if let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) {
        let x = pos.x + (size.width as i32 - new_w as i32) / 2;
        set_bounds(win, x, pos.y, new_w, new_h);
    } else {
        let _ = win.set_size(PhysicalSize::new(new_w, new_h));
    }
}

fn shrink_later(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(550));
        let state = app.state::<NotchState>();
        // !dragging too: a shrink scheduled just before a drag started must
        // not resize the window under the in-flight OLE drag.
        let shrink = state.0.lock().ok().and_then(|st| (!st.expanded && !st.dragging).then(|| st.scale()));
        if let Some(scale) = shrink {
            if let Some(win) = app.get_webview_window("notch") {
                set_height(&win, false, scale);
            }
        }
    });
}

fn set_expanded(app: &AppHandle, win: &WebviewWindow, st: &mut Inner, value: bool) {
    // Never collapse under a file drag (e.g. the focus-loss notch_collapse
    // when Explorer keeps focus during the drag).
    if !value && st.dragging {
        return;
    }
    if st.expanded == value {
        return;
    }
    st.expanded = value;
    if !value {
        st.forced = false;
        st.pinned = false;
    }
    if value {
        set_height(win, true, st.scale());
        let _ = win.set_ignore_cursor_events(false);
    } else if !st.hold_pill && !st.dragging && !left_button_down() {
        // Collapsing must not make the pill click-through while it is
        // meant to stay clickable (snooze/update hold, file drag, or a
        // drag approaching with the button held): the poller tracks the
        // state it last applied, so a toggle it did not make is never
        // undone until the wanted state flips again. The poller turns
        // click-through back on once the hold/drag/button ends.
        let _ = win.set_ignore_cursor_events(true);
    }
    let _ = app.emit_to("notch", "notch-expanded", value);
    if !value {
        shrink_later(app);
    }
}

/// True when the foreground window covers the whole monitor the notch is
/// on (games, videos, slides). A fullscreen game on another monitor must
/// not hide the notch.
fn foreground_is_fullscreen(notch_hwnd: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        // A maximized window can cover the whole monitor when the taskbar auto-hides;
        // that is normal work, not a full-screen game or video.
        if IsZoomed(fg).as_bool() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if mon != MonitorFromWindow(notch_hwnd, MONITOR_DEFAULTTONEAREST) {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

enum Act {
    None,
    Expand,
    Collapse,
    Hide,
    Show,
    Peek(bool),
}

/// Cursor poller. It never holds the state lock while talking to the window: Tauri window
/// getters wait for the main thread, and the main thread takes the same lock in commands.
pub fn start_poller(app: AppHandle) {
    thread::spawn(move || {
        let hwnd = loop {
            if let Some(w) = app.get_webview_window("notch") {
                if let Ok(h) = w.hwnd() {
                    break h.0 as isize;
                }
            }
            thread::sleep(Duration::from_millis(100));
        };
        let hwnd = HWND(hwnd as *mut _);
        let mut inside_since: Option<Instant> = None;
        let mut outside_since: Option<Instant> = None;
        let mut last_fs_check = Instant::now();
        let mut peek_out_since: Option<Instant> = None;
        // Adaptive rate (idle audit): 25ms while expanded or near the pill so
        // hover still feels instant, 80ms when the cursor is far away,
        // 300ms while hidden. The 90ms hover dwell absorbs the slow rate.
        let mut sleep_ms = 40u64;
        // Click-through state last applied by this poller (the window is
        // built click-through). Tracked so we only call into Tauri when it
        // actually flips, not every poll.
        let mut ignore_applied = true;
        // Pointer inside the pill/panel last poll, for the enter edge.
        let mut pointer_was_in = false;
        loop {
            thread::sleep(Duration::from_millis(sleep_ms));
            // Window geometry and cursor straight from Win32 (no main-thread round trip).
            let mut r = RECT::default();
            let mut pt = POINT::default();
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() || unsafe { GetCursorPos(&mut pt) }.is_err() {
                continue;
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
            let lx = (pt.x - r.left) as f64 / scale;
            let ly = (pt.y - r.top) as f64 / scale;
            let fs_due = last_fs_check.elapsed() > Duration::from_millis(1000);
            let fs = if fs_due {
                last_fs_check = Instant::now();
                Some(foreground_is_fullscreen(hwnd))
            } else {
                None
            };

            let button_down = left_button_down();
            // Pill rect arrives in window coordinates. Width is constant
            // open/collapsed, so this shift is 0; kept as a formula so
            // the poller stays correct if the widths ever diverge again.
            let pill_shift = {
                let scale = app.state::<NotchState>().0.lock().map(|st| st.scale()).unwrap_or(1.0);
                (dims(true, scale).0 - dims(false, scale).0) / 2.0
            };
            let (act, next_sleep, want_ignore, pointer_entered) = {
                let state = app.state::<NotchState>();
                let Ok(mut st) = state.0.lock() else { continue };
                let mut act = Act::None;
                if let Some(fs) = fs {
                    let fs = fs && st.hide_fullscreen;
                    if fs && !st.hidden_for_fullscreen && !st.dragging {
                        // Hide even if the panel is open: the setting means
                        // no notch over a fullscreen app, open or collapsed.
                        st.expanded = false;
                        st.forced = false;
                        st.pinned = false;
                        st.hidden_for_fullscreen = true;
                        act = Act::Hide;
                    } else if !fs && st.hidden_for_fullscreen {
                        st.hidden_for_fullscreen = false;
                        act = if st.user_hidden { Act::None } else { Act::Show };
                    }
                }
                // Peek: hold the key over the pill and it fades away (and stays away while the
                // pointer is still there), so whatever is behind it can be seen and clicked.
                // !dragging: Ctrl is both the peek key and the copy-drag
                // modifier, so a Ctrl+drag over the pill must not peek.
                if matches!(act, Act::None) && !st.hidden_for_fullscreen && !st.user_hidden && !st.expanded && !st.dragging {
                    let near = st.pill.w > 0.0 && st.pill.contains(lx + pill_shift, ly, 36.0);
                    if !st.peeking && near && st.peek_key.down() {
                        st.peeking = true;
                        inside_since = None;
                        peek_out_since = None;
                        act = Act::Peek(true);
                    } else if st.peeking {
                        if near || st.peek_key.down() {
                            peek_out_since = None;
                        } else if peek_out_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(350) {
                            peek_out_since = None;
                            st.peeking = false;
                            act = Act::Peek(false);
                        }
                    }
                }
                if st.hold_pill && !st.expanded {
                    inside_since = None;
                } else if st.dragging {
                    // Hold the panel open for the whole drag and keep the
                    // hover timers reset, so the 260ms collapse grace only
                    // starts once the drag ends (drop/leave), not mid-drag.
                    inside_since = None;
                    outside_since = None;
                } else if matches!(act, Act::None) && !st.hidden_for_fullscreen && !st.user_hidden && !st.peeking {
                    if !st.expanded {
                        outside_since = None;
                        if st.pill.w > 0.0 && st.pill.contains(lx + pill_shift, ly, 4.0) {
                            let t = *inside_since.get_or_insert_with(Instant::now);
                            if t.elapsed() >= Duration::from_millis(90) {
                                inside_since = None;
                                st.expanded = true;
                                act = Act::Expand;
                            }
                        } else {
                            inside_since = None;
                        }
                    } else {
                        inside_since = None;
                        let inside = st.panel.w > 0.0 && st.panel.contains(lx, ly, 14.0);
                        if inside {
                            outside_since = None;
                            st.forced = false;
                        } else if !st.pinned && !st.forced {
                            let t = *outside_since.get_or_insert_with(Instant::now);
                            if t.elapsed() >= Duration::from_millis(260) {
                                outside_since = None;
                                st.expanded = false;
                                st.pinned = false;
                                act = Act::Collapse;
                            }
                        }
                    }
                }
                let near = (st.pill.w > 0.0 && st.pill.contains(lx + if st.expanded { 0.0 } else { pill_shift }, ly, 140.0))
                    || (st.expanded && st.panel.contains(lx, ly, 140.0));
                // Shelf drag fix: a click-through (WS_EX_TRANSPARENT) window
                // is skipped by Windows OLE drag hit-testing, so DragEnter
                // never fires when a file drag crosses the collapsed pill —
                // and turning click-through off 90ms later, once the panel
                // expands under the already-inside cursor, does not make
                // OLE re-enter. So while the left button is held (a drag
                // may be in flight) and the cursor is approaching the pill,
                // force click-through OFF before the drag reaches it. The
                // 140px pad matches the near zone above; normal hover with
                // the button up is unchanged, and releasing the button
                // while collapsed restores click-through next poll.
                let drag_approach = button_down && st.pill.w > 0.0 && st.pill.contains(lx + if st.expanded { 0.0 } else { pill_shift }, ly, 140.0);
                // Hit-test: the open window is wider/taller than the panel
                // (shadow margins). While the cursor is outside the panel
                // rect those transparent margins must not eat clicks meant
                // for the app behind. Pinned/forced (typing, hotkey open)
                // and drags keep the whole window interactive.
                let outside_panel = st.expanded && !st.pinned && !st.forced && !st.dragging
                    && !(st.panel.w > 0.0 && st.panel.contains(lx, ly, 2.0));
                // One-click open: while the cursor is on the collapsed
                // pill itself, stop click-through so the click lands on
                // the island (DOM expands at once) instead of passing to
                // the app behind. Transparent margins stay click-through;
                // peek/hidden/fullscreen below still force ignore.
                let pill_hover = !st.expanded && st.pill.w > 0.0 && st.pill.contains(lx + pill_shift, ly, 4.0);
                let want_ignore = !(st.expanded || st.dragging || st.hold_pill || drag_approach || pill_hover)
                    || outside_panel
                    || st.user_hidden || st.hidden_for_fullscreen || st.peeking;
                let next_sleep = if st.user_hidden || st.hidden_for_fullscreen {
                    300
                } else if st.expanded || st.peeking {
                    25
                } else if near {
                    40
                } else {
                    120
                };
                // Enter edge only: the collapsed pill is click-through, so
                // no DOM hover fires; this poller is the hover source.
                let pointer_in = !st.user_hidden && !st.hidden_for_fullscreen
                    && if st.expanded {
                        st.panel.w > 0.0 && st.panel.contains(lx, ly, 14.0)
                    } else {
                        st.pill.w > 0.0 && st.pill.contains(lx + pill_shift, ly, 4.0)
                    };
                let pointer_entered = pointer_in && !pointer_was_in;
                pointer_was_in = pointer_in;
                (act, next_sleep, want_ignore, pointer_entered)
            };
            sleep_ms = next_sleep;
            if pointer_entered {
                // Full-rate glass + thaw on hover, once per enter.
                rf_glass::pointer_over(hwnd.0 as isize);
            }
            if want_ignore != ignore_applied {
                if let Some(win) = app.get_webview_window("notch") {
                    let _ = win.set_ignore_cursor_events(want_ignore);
                    ignore_applied = want_ignore;
                }
            }
            if matches!(act, Act::None) {
                continue;
            }
            let Some(win) = app.get_webview_window("notch") else { continue };
            match act {
                Act::Expand | Act::Collapse => {
                    let open = matches!(act, Act::Expand);
                    if open {
                        let scale = app.state::<NotchState>().0.lock().map(|st| st.scale()).unwrap_or(1.0);
                        set_height(&win, true, scale);
                    }
                    // Click-through was already applied above from
                    // want_ignore, which knows about the pill hold and
                    // an approaching drag; forcing !open here undid it
                    // for a poll and desynced ignore_applied.
                    let _ = app.emit_to("notch", "notch-expanded", open);
                    if !open {
                        shrink_later(&app);
                    }
                }
                Act::Hide => {
                    let _ = app.emit_to("notch", "notch-expanded", false);
                    hide(&win);
                    shrink_later(&app);
                }
                Act::Show => show_no_activate(&win),
                Act::Peek(on) => {
                    let _ = app.emit_to("notch", "notch-peek", on);
                }
                Act::None => {}
            }
        }
    });
}

#[tauri::command]
pub fn notch_set_rects(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, NotchState>, pill: Rect, panel: Rect, scale: Option<f64>) {
    if window.label() != "notch" { return; }
    // Panel rect width is 680 * notch scale, so the scale rides along
    // without a second command. On change, resize/recenter the window
    // (never mid-drag: resizing under an OLE drag cancels the drop).
    let resize = {
        let Ok(mut st) = state.0.lock() else { return };
        st.pill = pill;
        st.panel = panel;
        let scale = scale.unwrap_or(panel.w / 680.0).clamp(0.8, 1.5);
        if (scale - st.scale()).abs() > 0.001 && !st.dragging {
            st.set_scale(scale);
            Some((st.monitor.clone(), st.expanded, scale))
        } else {
            None
        }
    };
    if let Some((monitor, open, scale)) = resize {
        if let Some(win) = app.get_webview_window("notch") {
            place(&win, &monitor, open, scale);
        }
    }
}

#[tauri::command]
pub fn notch_set_pinned(window: tauri::WebviewWindow, state: State<'_, NotchState>, pinned: bool) {
    if window.label() != "notch" { return; }
    if let Ok(mut st) = state.0.lock() {
        st.pinned = pinned;
    }
}

/// A file drag entered/left the notch (Shelf drop). On enter, force the
/// panel open exactly once and pin it there: the poller then cannot
/// collapse, peek or fullscreen-hide, and no resize/click-through toggle
/// happens again until the drag ends — toggling either mid-OLE-drag is
/// what made drops silently vanish. On leave/drop, clear the pin and let
/// normal hover resume (the poller's 260ms grace covers a cursor that is
/// already outside the panel; a drop inside it simply stays open).
#[tauri::command]
pub fn notch_set_dragging(app: AppHandle, window: tauri::WebviewWindow, dragging: bool) {
    if window.label() != "notch" { return; }
    set_dragging(&app, dragging);
}

/// Shared by the JS command and the Rust shelf drop handler.
pub fn set_dragging(app: &AppHandle, dragging: bool) {
    let Some(win) = app.get_webview_window("notch") else { return };
    let state = app.state::<NotchState>();
    let Ok(mut st) = state.0.lock() else { return };
    if dragging {
        st.dragging = true;
        st.forced = true;
        if st.hidden_for_fullscreen || st.user_hidden {
            st.hidden_for_fullscreen = false;
            st.user_hidden = false;
            show_no_activate(&win);
            let _ = app.emit("notch-hidden", false);
        }
        if st.peeking {
            st.peeking = false;
            let _ = app.emit_to("notch", "notch-peek", false);
        }
        if st.expanded {
            // Already open: do not resize or re-toggle click-through under
            // the drag; just make sure the frontend knows it is open.
            let _ = app.emit_to("notch", "notch-expanded", true);
        } else {
            set_expanded(app, &win, &mut st, true);
            st.forced = true;
        }
    } else {
        st.dragging = false;
        st.forced = false;
        st.pinned = false;
    }
}

#[tauri::command]
pub fn notch_set_hide_fullscreen(window: tauri::WebviewWindow, state: State<'_, NotchState>, value: bool) {
    if window.label() != "notch" { return; }
    if let Ok(mut st) = state.0.lock() {
        st.hide_fullscreen = value;
    }
}

#[tauri::command]
pub fn notch_collapse(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, NotchState>) {
    if window.label() != "notch" { return; }
    if let (Some(win), Ok(mut st)) = (app.get_webview_window("notch"), state.0.lock()) {
        set_expanded(&app, &win, &mut st, false);
    }
}

/// One click on the collapsed pill opens at once (no 90ms hover dwell).
/// Snooze/update hold keeps its buttons; peek/hidden stay untouched.
#[tauri::command]
pub fn notch_expand(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, NotchState>) {
    if window.label() != "notch" { return; }
    if let (Some(win), Ok(mut st)) = (app.get_webview_window("notch"), state.0.lock()) {
        if st.hold_pill || st.peeking || st.user_hidden || st.hidden_for_fullscreen {
            return;
        }
        set_expanded(&app, &win, &mut st, true);
    }
}

/// Open the panel from a hotkey or the tray, optionally on a given tab.
pub fn open_panel(app: &AppHandle, tab: &str) {
    let Some(win) = app.get_webview_window("notch") else { return };
    let state = app.state::<NotchState>();
    if let Ok(mut st) = state.0.lock() {
        if st.hidden_for_fullscreen || st.user_hidden {
            st.hidden_for_fullscreen = false;
            st.user_hidden = false;
            show_no_activate(&win);
            let _ = app.emit("notch-hidden", false);
        }
        if st.peeking {
            st.peeking = false;
            let _ = app.emit_to("notch", "notch-peek", false);
        }
        set_expanded(app, &win, &mut st, true);
        st.forced = true;
    }
    let _ = app.emit_to("notch", "notch-open", tab.to_string());
    let _ = win.set_focus();
}

#[tauri::command]
pub fn notch_set_peek_key(window: tauri::WebviewWindow, state: State<'_, NotchState>, key: String) {
    if window.label() != "notch" { return; }
    if let Ok(mut st) = state.0.lock() {
        st.peek_key = PeekKey::parse(&key);
    }
}

/// Hide or show the whole notch (hotkey and tray). Returns the new hidden state.
pub fn toggle_hidden(app: &AppHandle) -> bool {
    let Some(win) = app.get_webview_window("notch") else { return false };
    let state = app.state::<NotchState>();
    let hidden = {
        let Ok(mut st) = state.0.lock() else { return false };
        st.user_hidden = !st.user_hidden;
        if st.user_hidden {
            st.expanded = false;
            st.forced = false;
            st.pinned = false;
            st.dragging = false;
            st.peeking = false;
        }
        st.user_hidden
    };
    if hidden {
        let _ = win.set_ignore_cursor_events(true);
        let _ = app.emit_to("notch", "notch-expanded", false);
        let _ = app.emit_to("notch", "notch-peek", false);
        hide(&win);
    } else {
        let fs_hidden = state.0.lock().map(|s| s.hidden_for_fullscreen).unwrap_or(false);
        if !fs_hidden {
            let scale = state.0.lock().map(|s| s.scale()).unwrap_or(1.0);
            set_height(&win, false, scale);
            show_no_activate(&win);
        }
    }
    let _ = app.emit("notch-hidden", hidden);
    hidden
}


#[tauri::command]
pub fn notch_set_hold(window: tauri::WebviewWindow, state: State<'_, NotchState>, hold: bool) {
    if window.label() != "notch" { return; }
    if let Ok(mut st) = state.0.lock() { st.hold_pill = hold; }
}

// ---------------------------------------------------------------- HyperGlass
// The glass engine is rustyfiles' rf-glass crate, copied exactly through a
// pinned git dependency (MIT, THIRD-PARTY-NOTICES.md): it captures the live
// screen behind the window, keeps this window out of that capture, and a
// pixel shader bends and frosts it into a DirectComposition swap chain
// behind the WebView2 scene. The island is only part of this transparent
// window, so the glass is a shape (the pill/panel rectangle) inside it,
// and this thread eases that shape with the same 380ms curve the CSS
// island morphs with, retargeting mid-flight like a CSS transition.

struct GlassCtl {
    enabled: bool,
    /// Island corner radius in visual logical px (frontend sends it with
    /// the style: pill 20, open panel 26, mini circle 18, pre-scaled).
    radius: f64,
    running: bool,
}

static GLASS: Mutex<GlassCtl> = Mutex::new(GlassCtl { enabled: false, radius: 20.0, running: false });

#[tauri::command]
pub fn notch_set_glass(app: AppHandle, window: tauri::WebviewWindow, enabled: bool, radius: f64) {
    if window.label() != "notch" { return; }
    if enabled {
        // Lighter blur (frost 52 -> 10, ~10.35px -> ~2px
        // deviation); tint/refraction/saturation keep the default look.
        rf_glass::set_look(rf_glass::LookParams { frost: 10.0, ..rf_glass::LookParams::DEFAULT });
    }
    let spawn = {
        let Ok(mut g) = GLASS.lock() else { return };
        g.enabled = enabled;
        g.radius = radius;
        if enabled && !g.running {
            g.running = true;
            true
        } else {
            false
        }
    };
    if spawn {
        let app = app.clone();
        thread::spawn(move || glass_thread(app));
    }
    if !enabled {
        if let Some(h) = hwnd_of(&window) {
            rf_glass::detach(h.0 as isize);
            // A leftover capture exclusion would keep the plain pill out
            // of screenshots and screen sharing with no glass to show for it.
            rf_glass::lift_leftover_exclusion(h.0 as isize);
        }
    }
}

static ASK_GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// HyperGlass behind the Ask/Translate card too: same rf-glass engine,
/// attached to the ask window with the card rect (logical px, frontend
/// sends it on resize). Failure returns Err so the frontend keeps the
/// frosted CSS wash instead of a see-through card.
#[tauri::command]
pub fn ask_set_glass(window: tauri::WebviewWindow, enabled: bool, x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
    if window.label() != "ask" { return Ok(()); }
    let Some(hwnd) = hwnd_of(&window) else { return Err("no hwnd".into()) };
    let hwnd = hwnd.0 as isize;
    if !enabled {
        ask_glass_detach(&window);
        return Ok(());
    }
    rf_glass::set_look(rf_glass::LookParams { frost: 10.0, ..rf_glass::LookParams::DEFAULT });
    let dpi = window.scale_factor().unwrap_or(1.0);
    let opts = rf_glass::GlassOptions {
        dark: true,
        radius_px: Some((20.0 * dpi) as f32),
        cut_corners: true,
        shape: Some([(x * dpi) as f32, (y * dpi) as f32, (w * dpi) as f32, (h * dpi) as f32]),
        shadow: Some(rf_glass::Shadow::SOFT),
    };
    if ASK_GLASS.swap(true, std::sync::atomic::Ordering::SeqCst) {
        rf_glass::set_options(hwnd, opts);
        Ok(())
    } else if rf_glass::attach_with(hwnd, opts) {
        Ok(())
    } else {
        ASK_GLASS.store(false, std::sync::atomic::Ordering::SeqCst);
        rf_glass::lift_leftover_exclusion(hwnd);
        Err("glass attach failed".into())
    }
}

/// Detach Ask glass on hide so capture stops and no leftover exclusion
/// keeps the hidden window out of screenshots.
pub fn ask_glass_detach(window: &tauri::WebviewWindow) {
    if ASK_GLASS.swap(false, std::sync::atomic::Ordering::SeqCst) {
        if let Some(hwnd) = hwnd_of(window) {
            rf_glass::detach(hwnd.0 as isize);
            rf_glass::lift_leftover_exclusion(hwnd.0 as isize);
        }
    }
}

/// How HyperGlass keeps the notch out of its own capture, for the Settings
/// notice: "affinity" also hides Paranoia from screenshots, recordings and
/// screen sharing; "session" and "off" do not.
#[tauri::command]
pub fn notch_glass_capture_mode(window: tauri::WebviewWindow) -> &'static str {
    if window.label() != "settings" { return "off"; }
    match rf_glass::capture_mode() {
        rf_glass::CaptureMode::Affinity => "affinity",
        rf_glass::CaptureMode::Session => "session",
        rf_glass::CaptureMode::Off => "off",
    }
}

/// CSS cubic-bezier(0.2, 0.9, 0.25, 1.05), the island morph curve: y for x.
fn morph_ease(x: f32) -> f32 {
    let (x1, y1, x2, y2) = (0.2f32, 0.9f32, 0.25f32, 1.05f32);
    let bez = |t: f32, a: f32, b: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if bez(mid, x1, x2) < x { lo = mid; } else { hi = mid; }
    }
    bez((lo + hi) / 2.0, y1, y2)
}

fn glass_thread(app: AppHandle) {
    let mut failed = false;
    let mut attached = false;
    let mut cur = [0.0f32; 4]; // device px shape now on screen
    let mut cur_r = 0.0f32;
    let mut from = cur;
    let mut from_r = 0.0f32;
    let mut target = cur;
    let mut target_r = 0.0f32;
    let mut anim_start: Option<Instant> = None;
    let mut opacity = 1.0f32;
    loop {
        let (enabled, radius) = match GLASS.lock() {
            Ok(g) => (g.enabled, g.radius),
            Err(_) => (false, 20.0),
        };
        if !enabled {
            break;
        }
        let Some(win) = app.get_webview_window("notch") else { break };
        let Some(hwnd) = hwnd_of(&win) else { break };
        let hwnd = hwnd.0 as isize;
        let dpi = win.scale_factor().unwrap_or(1.0);
        let (rect, peeking) = {
            let state = app.state::<NotchState>();
            let Ok(st) = state.0.lock() else { break };
            (if st.expanded { st.panel } else { st.pill }, st.peeking)
        };
        let want = [
            (rect.x * dpi) as f32,
            (rect.y * dpi) as f32,
            (rect.w * dpi) as f32,
            (rect.h * dpi) as f32,
        ];
        let want_r = (radius * dpi) as f32;
        let opts = |shape: [f32; 4], r: f32| rf_glass::GlassOptions {
            dark: true,
            radius_px: Some(r),
            cut_corners: true,
            shape: Some(shape),
            shadow: Some(rf_glass::Shadow::SOFT),
        };
        if !attached {
            // First frame lands exactly on the island, no grow-in.
            cur = want;
            cur_r = want_r;
            from = want;
            from_r = want_r;
            target = want;
            target_r = want_r;
            if !rf_glass::attach_with(hwnd, opts(cur, cur_r)) {
                let _ = app.emit_to("notch", "notch-glass-failed", ());
                failed = true;
                break;
            }
            attached = true;
        }
        if matches!(rf_glass::state(hwnd), rf_glass::GlassState::Failed(_)) {
            // Engine gave up (no D3D11, capture refused): frontend falls
            // back to the frosted CSS wash, nothing breaks.
            rf_glass::detach(hwnd);
            rf_glass::lift_leftover_exclusion(hwnd);
            let _ = app.emit_to("notch", "notch-glass-failed", ());
            failed = true;
            break;
        }
        if want != target || (want_r - target_r).abs() > 0.5 {
            from = cur;
            from_r = cur_r;
            target = want;
            target_r = want_r;
            anim_start = Some(Instant::now());
        }
        let mut animating = false;
        if let Some(start) = anim_start {
            let t = (start.elapsed().as_millis() as f32 / 380.0).min(1.0);
            let e = morph_ease(t);
            for i in 0..4 {
                cur[i] = from[i] + (target[i] - from[i]) * e;
            }
            cur_r = from_r + (target_r - from_r) * e;
            rf_glass::set_options(hwnd, opts(cur, cur_r));
            if t >= 1.0 {
                anim_start = None;
            } else {
                animating = true;
            }
        }
        // Peek fades the island out in CSS; the glass must go with it.
        let want_opacity = if peeking { 0.0 } else { 1.0 };
        if (want_opacity - opacity).abs() > 0.01 {
            opacity = want_opacity;
            rf_glass::set_effects(hwnd, rf_glass::GlassEffects { opacity, ..Default::default() });
        }
        thread::sleep(Duration::from_millis(if animating { 16 } else { 50 }));
    }
    if let Ok(mut g) = GLASS.lock() {
        g.running = false;
        if failed { g.enabled = false; }
    }
}
