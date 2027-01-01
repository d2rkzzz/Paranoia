//! The notch window: a transparent, always-on-top window at the top center of the
//! monitor the user picked in Settings (primary by default, and as the fallback
//! when the picked monitor is unplugged). It stays click-through while collapsed;
//! a cursor poller expands it when the pointer reaches the pill and collapses it
//! when the pointer leaves the panel.

use serde::{Deserialize, Serialize};
use std::{
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow};
use windows::Win32::{
    Foundation::{CloseHandle, HWND, POINT, RECT},
    UI::HiDpi::GetDpiForWindow,
    UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_SHIFT},
    Graphics::Gdi::{
        EnumDisplayDevicesW, GetMonitorInfoW, MonitorFromWindow, DISPLAY_DEVICEW, MONITORINFO,
        MONITOR_DEFAULTTONEAREST,
    },
    System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsZoomed, SetForegroundWindow,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, SWP_NOACTIVATE,
        SWP_NOZORDER, SW_SHOWNOACTIVATE, WS_CAPTION, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    },
};

/// Set by the system-event window on foreground changes so the poller
/// rechecks fullscreen at once instead of waiting for its 1s fallback.
static FS_RECHECK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn request_fs_recheck() {
    FS_RECHECK.store(true, std::sync::atomic::Ordering::Relaxed);
}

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
///
/// `pill_bottom` is the collapsed island's bottom edge (top offset +
/// height, already scaled, from the rects the frontend sends). The
/// file card island is 112 tall (96 minimal) -- taller than the base
/// collapsed window, which clipped its bottom ~36px including the
/// action row. So collapsed height is max(base, pill_bottom + 16
/// shadow margin): the window grows for the card and shrinks back
/// when the pill is short again. Open height never depends on it.
pub fn dims(open: bool, scale: f64, pill_bottom: f64) -> (f64, f64) {
    let scale = scale.clamp(0.8, 1.5);
    let pill_bottom = if pill_bottom.is_finite() { pill_bottom.clamp(0.0, 400.0) } else { 0.0 };
    if scale <= 1.05 {
        (NOTCH_W, if open { NOTCH_H_OPEN } else { NOTCH_H.max(pill_bottom + 16.0) })
    } else {
        (680.0 * scale + 46.0, if open { 440.0 * scale + 38.0 } else { (64.0 * scale + 20.0).max(pill_bottom + 16.0) })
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
    /// A text field has DOM focus: window may activate for keyboard/IME.
    /// Off (the default) the window is WS_EX_NOACTIVATE, so pill/panel
    /// clicks never steal foreground from a game or editor.
    text_entry: bool,
    /// Foreground window recorded when the clipboard panel was opened by
    /// hotkey: the paste-to-target destination (0 = none recorded).
    paste_target: isize,
    forced: bool,
    /// Explicit hotkey/tray open may stay over fullscreen until it
    /// collapses. Separate from forced: cursor entering the panel
    /// clears forced, which used to hide it under the cursor.
    allow_over_fullscreen: bool,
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
    pub fn dragging(&self) -> bool {
        self.dragging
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
    /// Collapsed island bottom edge, for sizing the window (see dims).
    pub fn pill_bottom(&self) -> f64 {
        self.pill.y + self.pill.h
    }
}

#[derive(Default)]
pub struct NotchState(pub Mutex<Inner>);

/// True while the pill cannot be seen (user-hidden or fullscreen-hidden):
/// overlay pollers gate on this so they do no work nobody can see.
/// True when a fullscreen app covers the notch's monitor right now,
/// whether or not hide-in-fullscreen is enabled. File cards check
/// this so they never flash over a game or video.
pub fn foreground_fullscreen(app: &AppHandle) -> bool {
    app.get_webview_window("notch")
        .and_then(|win| hwnd_of(&win))
        .map(foreground_is_fullscreen)
        .unwrap_or(false)
}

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

/// Toggle no-activate (WS_EX_NOACTIVATE via focusable): on = clicks
/// dispatch to the WebView but the
/// window never becomes foreground (Windows answers WM_MOUSEACTIVATE
/// with MA_NOACTIVATE for such windows, no subclass needed); off =
/// normal activation so text fields get keyboard + IME. Shortcut: if
/// WebView2 ever drops the first click under NOACTIVATE on Dark's
/// screen, gate this behind a setting instead of removing text entry.
pub fn set_no_activate(win: &WebviewWindow, on: bool) {
    // Through the library, not by hand: tao rebuilds the whole
    // extended style on the next show/hide/click-through change and
    // dropped a hand-set WS_EX_NOACTIVATE, so clicks started taking
    // keyboard focus from the app underneath. focusable(false) is
    // tao's own record of that style, so rebuilds keep it.
    let _ = win.set_focusable(!on);
    // The rebuild also drops the hand-set tool-window style.
    make_tool_window(win);
}

/// Click-through toggle that reapplies the tool-window style after
/// tao rebuilds the extended style for WS_EX_TRANSPARENT.
pub fn set_click_through(win: &WebviewWindow, ignore: bool) {
    let _ = win.set_ignore_cursor_events(ignore);
    make_tool_window(win);
}

/// Paste destination recorded at clipboard-hotkey time (0 = none).
/// Record the app in front right now as paste destination (Command
/// Bar opens over it; snippet/clipboard paste must return there).
pub fn record_paste_target(app: &AppHandle) {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() { return; }
    if let Some(st) = app.try_state::<NotchState>() {
        if let Ok(mut s) = st.0.lock() { s.paste_target = fg.0 as isize; }
    }
}

pub fn paste_target(app: &AppHandle) -> isize {
    app.try_state::<NotchState>()
        .and_then(|st| st.0.lock().ok().map(|s| s.paste_target))
        .unwrap_or(0)
}

/// Collapse the panel and hand foreground back to the recorded paste
/// target, but only when the notch itself is foreground (text entry):
/// while browsing under NOACTIVATE the target never lost focus, and if
/// the user switched apps on purpose we must not steal it back.
pub fn collapse_and_restore(app: &AppHandle) {
    let Some(win) = app.get_webview_window("notch") else { return };
    let mut target = 0;
    set_expanded(app, &win, false, |st| { target = st.paste_target; true });
    if target != 0 {
        if let Some(h) = hwnd_of(&win) {
            let fg = unsafe { GetForegroundWindow() };
            let tgt = HWND(target as *mut core::ffi::c_void);
            if fg == h && unsafe { IsWindow(Some(tgt)) }.as_bool() {
                unsafe {
                    let _ = SetForegroundWindow(tgt);
                }
            }
        }
    }
}

/// Show through Tauri so its own visibility state stays in sync. The window was built with
/// `focused(false)`, so showing it does not take focus from the app the user is in.
pub fn show_no_activate(win: &WebviewWindow) {
    let _ = win.show();
    make_tool_window(win);
    // Fresh glass frame on return from hidden, instead of the stale one
    // from before the hide. Routed through the glass owner thread (the
    // only engine caller); no-op when glass is off.
    request_glass_shown();
}

pub fn hide_window(win: &WebviewWindow) {
    let _ = win.hide();
    make_tool_window(win);
}

/// Stable id for a monitor: its device interface path (survives replug
/// into another port / DISPLAYn renumbering), else the device name
/// (e.g. `\\.\DISPLAY2`), else its position. Stored in settings.
fn monitor_id(m: &tauri::Monitor) -> String {
    if let Some(n) = m.name().filter(|n| !n.is_empty()) {
        if let Some(path) = device_interface_path(n) {
            return path;
        }
        return n.to_string();
    }
    format!("{}x{}", m.position().x, m.position().y)
}

/// `\\.\DISPLAY2` -> the monitor's device interface path via
/// EnumDisplayDevices (DeviceID), when Windows reports one.
fn device_interface_path(display: &str) -> Option<String> {
    let wide: Vec<u16> = display.encode_utf16().chain([0]).collect();
    let mut dev = DISPLAY_DEVICEW {
        cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        EnumDisplayDevicesW(
            windows::core::PCWSTR(wide.as_ptr()),
            0,
            &mut dev,
            0,
        )
    }
    .as_bool();
    if !ok {
        return None;
    }
    let id = String::from_utf16_lossy(&dev.DeviceID);
    let id = id.trim_end_matches('\0').trim().to_string();
    (!id.is_empty()).then_some(id)
}

/// Does a saved pick match this monitor? Accepts the current stable id
/// plus the legacy ids older builds stored (device name, position), so
/// an existing pick keeps working after the id scheme changed.
fn monitor_matches(saved: &str, stable: &str, legacy_name: &str, legacy_pos: &str) -> bool {
    !saved.is_empty() && (saved == stable || saved == legacy_name || saved == legacy_pos)
}

fn monitor_is_pick(m: &tauri::Monitor, saved: &str) -> bool {
    monitor_matches(
        saved,
        &monitor_id(m),
        m.name().map(|v| v.as_str()).unwrap_or_default(),
        &format!("{}x{}", m.position().x, m.position().y),
    )
}

/// Clamp a window of (w,h) to the top-center of a monitor rect, never
/// wider/taller than the monitor and never outside it (negative-origin
/// secondary monitors included). Pure math, unit-tested below.
pub fn clamp_top_center(mx: i32, my: i32, mw: i32, mh: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let w = w.clamp(1, mw.max(1));
    let h = h.clamp(1, mh.max(1));
    let x = (mx + (mw - w) / 2).clamp(mx, mx + (mw - w).max(0));
    let y = my.clamp(my, my + (mh - h).max(0));
    (x, y, w, h)
}

/// Clamp a desired top-left so a (w,h) window stays inside a monitor
/// rect. Pure math, unit-tested below.
pub fn clamp_inside(mx: i32, my: i32, mw: i32, mh: i32, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (
        x.clamp(mx, mx + (mw - w).max(0)),
        y.clamp(my, my + (mh - h).max(0)),
    )
}

/// Put the notch window at the top center of the picked monitor. An empty
/// pick, or a pick that is no longer connected, falls back to the primary
/// monitor. No-op when the window is already exactly there, so the
/// frontend can re-assert the pick on a timer (unplug/replug self-heals)
/// without fighting the open/close resize.
pub fn place(win: &WebviewWindow, chosen: &str, open: bool, scale: f64, pill_bottom: f64) {
    let picked = if chosen.is_empty() {
        None
    } else {
        win.available_monitors()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| monitor_is_pick(m, chosen)))
    };
    let mon = picked
        .or_else(|| win.primary_monitor().ok().flatten())
        .or_else(|| win.current_monitor().ok().flatten());
    if let Some(m) = mon {
        let s = m.scale_factor();
        let (logical_w, logical_h) = dims(open, scale, pill_bottom);
        let (x, y, w, h) = clamp_top_center(
            m.position().x,
            m.position().y,
            m.size().width as i32,
            m.size().height as i32,
            (logical_w * s).round() as i32,
            (logical_h * s).round() as i32,
        );
        let (w, h) = (w as u32, h as u32);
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
    let (open, scale, pill_bottom) = {
        let Ok(mut st) = state.0.lock() else { return };
        st.set_monitor(id.clone());
        if st.dragging {
            return;
        }
        (st.expanded, st.scale(), st.pill_bottom())
    };
    place(&win, &id, open, scale, pill_bottom);
}

/// Resize the window surface to the mode: grow before the panel animates
/// in, shrink only after the close animation has finished.
pub fn set_height(win: &WebviewWindow, open: bool, scale: f64, pill_bottom: f64) {
    let s = win.scale_factor().unwrap_or(1.0);
    let (w, h) = dims(open, scale, pill_bottom);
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
        // Pill bottom read at fire time: a file card showing by now
        // keeps the window tall enough for it; one that just left has
        // finished its exit morph (550ms > the island transition).
        let shrink = state.0.lock().ok().and_then(|st| (!st.expanded && !st.dragging).then(|| (st.scale(), st.pill_bottom())));
        if let Some((scale, pill_bottom)) = shrink {
            if let Some(win) = app.get_webview_window("notch") {
                set_height(&win, false, scale, pill_bottom);
            }
        }
    });
}

#[derive(Debug, PartialEq)]
enum ExpandedPlan { Expand { scale: f64, pill_bottom: f64 }, Collapse { hold_pill: bool } }
fn plan_expanded(st: &mut Inner, value: bool) -> Option<ExpandedPlan> {
    if (!value && st.dragging) || st.expanded == value { return None; }
    st.expanded = value;
    if value { Some(ExpandedPlan::Expand { scale: st.scale(), pill_bottom: st.pill_bottom() }) }
    else { st.forced = false; st.allow_over_fullscreen = false; st.pinned = false; st.text_entry = false; Some(ExpandedPlan::Collapse { hold_pill: st.hold_pill }) }
}
fn apply_expanded(app: &AppHandle, win: &WebviewWindow, plan: Option<ExpandedPlan>) {
    let Some(plan) = plan else { return };
    let value = matches!(plan, ExpandedPlan::Expand { .. });
    match plan {
        ExpandedPlan::Expand { scale, pill_bottom } => { set_height(win, true, scale, pill_bottom); set_click_through(win, false); }
        ExpandedPlan::Collapse { hold_pill } => { set_no_activate(win, true); if !hold_pill && !left_button_down() { set_click_through(win, true); } }
    }
    let _ = app.emit_to("notch", "notch-expanded", value);
    notify_glass();
    if !value { shrink_later(app); }
}
static EXPANDED_APPLY: Mutex<()> = Mutex::new(());
fn set_expanded(app: &AppHandle, win: &WebviewWindow, value: bool, prepare: impl FnOnce(&mut Inner) -> bool) {
    let _apply = EXPANDED_APPLY.lock().unwrap_or_else(|e| e.into_inner());
    let plan = { let state = app.state::<NotchState>(); let Ok(mut st) = state.0.lock() else { return }; if !prepare(&mut st) { return; } plan_expanded(&mut st, value) };
    apply_expanded(app, win, plan);
}

/// Pure fullscreen/// Pure fullscreen decision, unit-tested below. `covers` = window rect
/// covers its monitor; `same_monitor` = that is the notch's monitor.
struct FsInput<'a> {
    class: &'a str,
    exe: &'a str,
    own: bool,
    zoomed: bool,
    has_caption: bool,
    covers: bool,
    same_monitor: bool,
}

fn classify_fullscreen(i: &FsInput) -> bool {
    if i.own || !i.covers || !i.same_monitor {
        return false;
    }
    // Shell surfaces and light-dismiss overlays (desktop, taskbar,
    // Start/search, Win+V clipboard, notification center).
    if matches!(
        i.class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            | "Xaml_WindowedPopupClass" | "Shell_LightDismissOverlay"
    ) {
        return false;
    }
    let exe = i.exe.to_ascii_lowercase();
    // Shell hosts draw CoreWindow overlays; a real UWP app in fullscreen
    // is also CoreWindow but from its own exe, so the exe decides.
    if matches!(
        exe.as_str(),
        "startmenuexperiencehost.exe" | "searchhost.exe" | "shellexperiencehost.exe"
            | "textinputhost.exe" | "lockapp.exe"
    ) {
        return false;
    }
    // Capture overlays cover the screen on purpose; hiding under them
    // would also hide from the screenshot the user is taking.
    if matches!(
        exe.as_str(),
        "snippingtool.exe" | "screenclippinghost.exe" | "sharex.exe" | "greenshot.exe"
            | "lightshot.exe" | "picpick.exe" | "flameshot.exe"
    ) {
        return false;
    }
    // A maximized window WITH a caption is normal work (it can cover the
    // monitor when the taskbar auto-hides). Maximized/borderless with no
    // caption covering everything is a borderless game or UWP fullscreen.
    if i.zoomed && i.has_caption {
        return false;
    }
    true
}

/// Foreground exe file name, cached by HWND+PID so the 1s poll does not
/// open the process every tick.
fn exe_name(hwnd: HWND, pid: u32) -> String {
    static CACHE: Mutex<Option<(isize, u32, String)>> = Mutex::new(None);
    if let Ok(cache) = CACHE.lock() {
        if let Some((h, p, name)) = &*cache {
            if *h == hwnd.0 as isize && *p == pid {
                return name.clone();
            }
        }
    }
    let mut name = String::new();
    unsafe {
        if let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(
                proc,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
            {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                name = path.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
            }
            let _ = CloseHandle(proc);
        }
    }
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((hwnd.0 as isize, pid, name.clone()));
    }
    name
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
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let same_monitor = mon == MonitorFromWindow(notch_hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        let m = mi.rcMonitor;
        let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        if !covers {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        classify_fullscreen(&FsInput {
            class: &class,
            exe: &exe_name(fg, pid),
            own: pid == std::process::id(),
            zoomed: IsZoomed(fg).as_bool(),
            has_caption: style & WS_CAPTION.0 != 0,
            covers,
            same_monitor,
        })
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
        // Stay-up: bounded minimize recovery (Win+D / Show Desktop).
        let mut restore_attempts: Vec<Instant> = Vec::new();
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
            let fs_due = FS_RECHECK.swap(false, std::sync::atomic::Ordering::Relaxed)
                || last_fs_check.elapsed() > Duration::from_millis(1000);
            let fs = if fs_due {
                last_fs_check = Instant::now();
                Some(foreground_is_fullscreen(hwnd))
            } else {
                None
            };

            // Stay-up: if something minimized the notch (Win+D, Show
            // Desktop, an external minimize), bring it back without
            // activating. Bounded: at most 5 restores per 10s, so it can
            // never fight the OS in a loop. Intentional hide uses
            // hide(), not minimize, so it is never undone here.
            if unsafe { IsIconic(hwnd) }.as_bool() {
                let intentional = app
                    .state::<NotchState>()
                    .0
                    .lock()
                    .map(|st| st.user_hidden || st.hidden_for_fullscreen || st.dragging)
                    .unwrap_or(false);
                restore_attempts.retain(|t| t.elapsed() < Duration::from_secs(10));
                if !intentional && restore_attempts.len() < 5 {
                    restore_attempts.push(Instant::now());
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    }
                    if let Some(win) = app.get_webview_window("notch") {
                        show_no_activate(&win);
                    }
                }
            }
            let button_down = left_button_down();
            // Pill rect arrives in window coordinates. Width is constant
            // open/collapsed, so this shift is 0; kept as a formula so
            // the poller stays correct if the widths ever diverge again.
            let pill_shift = {
                let scale = app.state::<NotchState>().0.lock().map(|st| st.scale()).unwrap_or(1.0);
                (dims(true, scale, 0.0).0 - dims(false, scale, 0.0).0) / 2.0
            };
            let (act, next_sleep, want_ignore, pointer_entered) = {
                let state = app.state::<NotchState>();
                let Ok(mut st) = state.0.lock() else { continue };
                let mut act = Act::None;
                if let Some(fs) = fs {
                    let fs = fs && st.hide_fullscreen;
                    if fs && !st.hidden_for_fullscreen && !st.dragging && !(st.allow_over_fullscreen && st.expanded) {
                        // Hide over a fullscreen app, unless the user just
                        // opened the panel on purpose (hotkey/tray): that
                        // explicit open wins until it collapses.
                        st.expanded = false;
                        st.forced = false;
                        st.allow_over_fullscreen = false;
                        st.pinned = false;
                        st.text_entry = false;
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
                                st.text_entry = false;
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
                let next_sleep = if crate::sysevents::power_gated() {
                    300
                } else if st.user_hidden || st.hidden_for_fullscreen {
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
            if pointer_entered && !crate::sysevents::power_gated() {
                // Full-rate glass + thaw on hover, once per enter,
                // routed through the glass owner thread. Skipped while
                // power-gated (Energy Saver/display/lock).
                request_glass_pointer();
            }
            if want_ignore != ignore_applied {
                if let Some(win) = app.get_webview_window("notch") {
                    set_click_through(&win, want_ignore);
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
                        let (scale, pill_bottom) = app.state::<NotchState>().0.lock().map(|st| (st.scale(), st.pill_bottom())).unwrap_or((1.0, 0.0));
                        set_height(&win, true, scale, pill_bottom);
                    }
                    // Click-through was already applied above from
                    // want_ignore, which knows about the pill hold and
                    // an approaching drag; forcing !open here undid it
                    // for a poll and desynced ignore_applied.
                    let _ = app.emit_to("notch", "notch-expanded", open);
                    if !open {
                        set_no_activate(&win, true);
                        shrink_later(&app);
                    }
                }
                Act::Hide => {
                    set_no_activate(&win, true);
                    let _ = app.emit_to("notch", "notch-expanded", false);
                    hide_window(&win);
                    shrink_later(&app);
                }
                Act::Show => show_no_activate(&win),
                Act::Peek(on) => {
                    let _ = app.emit_to("notch", "notch-peek", on);
                }
                Act::None => {}
            }
            notify_glass();
        }
    });
}

#[tauri::command]
pub fn notch_set_rects(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, NotchState>, pill: Rect, panel: Rect, scale: Option<f64>) {
    if window.label() != "notch" { return; }
    // Panel rect width is 680 * notch scale, so the scale rides along
    // without a second command. On change, resize/recenter the window
    // (never mid-drag: resizing under an OLE drag cancels the drop).
    // The pill bottom rides the same path: a file card island (112
    // tall) needs a taller collapsed window than the base 84, so when
    // the needed collapsed height changes while collapsed, resize
    // once -- grow at once on card show, shrink via shrink_later on
    // hide so the island exit morph is never clipped mid-flight.
    enum RectsAction {
        Place(String, bool, f64, f64),
        Resize(f64, f64),
    }
    let action = {
        let Ok(mut st) = state.0.lock() else { return };
        let old_bottom = st.pill_bottom();
        st.pill = pill;
        st.panel = panel;
        let scale = scale.unwrap_or(panel.w / 680.0).clamp(0.8, 1.5);
        if (scale - st.scale()).abs() > 0.001 && !st.dragging {
            st.set_scale(scale);
            Some(RectsAction::Place(st.monitor.clone(), st.expanded, scale, st.pill_bottom()))
        } else if !st.expanded && !st.dragging
            && dims(false, st.scale(), st.pill_bottom()).1 != dims(false, st.scale(), old_bottom).1
        {
            Some(RectsAction::Resize(st.scale(), st.pill_bottom()))
        } else {
            None
        }
    };
    match action {
        Some(RectsAction::Place(monitor, open, scale, pill_bottom)) => {
            if let Some(win) = app.get_webview_window("notch") {
                place(&win, &monitor, open, scale, pill_bottom);
            }
        }
        Some(RectsAction::Resize(scale, pill_bottom)) => {
            if let Some(win) = app.get_webview_window("notch") {
                // Grow only against the window's actual height: a card
                // appearing while the panel close morph still runs
                // (window still open-tall) must not shrink it early --
                // shrink_later then lands on the card height instead.
                let needed = dims(false, scale, pill_bottom).1;
                let current = win.outer_size().map(|sz| sz.height as f64 / win.scale_factor().unwrap_or(1.0)).unwrap_or(0.0);
                if needed > current + 1.0 {
                    set_height(&win, false, scale, pill_bottom);
                } else if needed < current - 1.0 {
                    shrink_later(&app);
                }
            }
        }
        None => {}
    }
    notify_glass();
}

#[tauri::command]
pub fn notch_set_pinned(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, NotchState>, pinned: bool) {
    if window.label() != "notch" { return; }
    // Pinned means a text field has focus (the only caller): allow
    // activation + take foreground so keyboard/IME reach the field.
    // Unpin (blur to a non-field, collapse) returns to NOACTIVATE.
    if let Ok(mut st) = state.0.lock() {
        st.pinned = pinned;
        st.text_entry = pinned;
    }
    if let Some(win) = app.get_webview_window("notch") {
        set_no_activate(&win, !pinned);
        if pinned {
            let _ = win.set_focus();
        }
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
    if dragging {
        set_expanded(app, &win, true, |st| {
            st.dragging = true; st.forced = true;
            if st.hidden_for_fullscreen || st.user_hidden { st.hidden_for_fullscreen = false; st.user_hidden = false; show_no_activate(&win); let _ = app.emit("notch-hidden", false); }
            if st.peeking { st.peeking = false; let _ = app.emit_to("notch", "notch-peek", false); }
            if st.expanded { let _ = app.emit_to("notch", "notch-expanded", true); false } else { true }
        });
    } else {
        let state = app.state::<NotchState>();
        if let Ok(mut st) = state.0.lock() { st.dragging = false; st.forced = false; st.pinned = false; };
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
pub fn notch_collapse(app: AppHandle, window: tauri::WebviewWindow) {
    if window.label() != "notch" { return; }
    if let Some(win) = app.get_webview_window("notch") { set_expanded(&app, &win, false, |_| true); }
}

/// One click on the collapsed pill opens at once (no 90ms hover dwell).
/// Snooze/update hold keeps its buttons; peek/hidden stay untouched.
#[tauri::command]
pub fn notch_expand(app: AppHandle, window: tauri::WebviewWindow) {
    if window.label() != "notch" { return; }
    if let Some(win) = app.get_webview_window("notch") {
        set_expanded(&app, &win, true, |st| !(st.hold_pill || st.peeking || st.user_hidden || st.hidden_for_fullscreen));
    }
}

/// Open the panel from a hotkey or the tray, optionally on a given tab.
pub fn open_panel(app: &AppHandle, tab: &str) {
    let Some(win) = app.get_webview_window("notch") else { return };
    let state = app.state::<NotchState>();
    if tab == "clipboard" {
        // Record the paste destination BEFORE showing, and stay
        // NOACTIVATE: browsing/clicking items must not steal foreground
        // from the app the user is about to paste into.
        let fg = unsafe { GetForegroundWindow() };
        if let Ok(mut st) = state.0.lock() {
            if let Some(h) = hwnd_of(&win) {
                if fg != h && !fg.0.is_null() {
                    st.paste_target = fg.0 as isize;
                }
            }
        }
        set_no_activate(&win, true);
    }
    set_expanded(app, &win, true, |st| {
        if st.hidden_for_fullscreen || st.user_hidden { st.hidden_for_fullscreen = false; st.user_hidden = false; show_no_activate(&win); let _ = app.emit("notch-hidden", false); }
        if st.peeking { st.peeking = false; let _ = app.emit_to("notch", "notch-peek", false); }
        st.forced = true; st.allow_over_fullscreen = true; true
    });
    let _ = app.emit_to("notch", "notch-open", tab.to_string());
    if tab != "clipboard" {
        // Explicit hotkey/tray open of a working section may activate
        // (search/typing there); collapse returns to NOACTIVATE.
        set_no_activate(&win, false);
        let _ = win.set_focus();
    }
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
            st.allow_over_fullscreen = false;
            st.pinned = false;
            st.text_entry = false;
            st.dragging = false;
            st.peeking = false;
        }
        st.user_hidden
    };
    if hidden {
        set_click_through(&win, true);
        let _ = app.emit_to("notch", "notch-expanded", false);
        let _ = app.emit_to("notch", "notch-peek", false);
        hide_window(&win);
    } else {
        let fs_hidden = state.0.lock().map(|s| s.hidden_for_fullscreen).unwrap_or(false);
        if !fs_hidden {
            let (scale, pill_bottom) = state.0.lock().map(|s| (s.scale(), s.pill_bottom())).unwrap_or((1.0, 0.0));
            set_height(&win, false, scale, pill_bottom);
            show_no_activate(&win);
        }
    }
    let _ = app.emit("notch-hidden", hidden);
    notify_glass();
    hidden
}


#[tauri::command]
pub fn notch_set_hold(window: tauri::WebviewWindow, state: State<'_, NotchState>, hold: bool) {
    if window.label() != "notch" { return; }
    if let Ok(mut st) = state.0.lock() { st.hold_pill = hold; }
}

// ---------------------------------------------------------------- HyperGlass
// The glass engine is glass engine' rf-glass crate, copied exactly through a
// pinned git dependency (MIT, THIRD-PARTY-NOTICES.md): it captures the live
// screen behind the window, keeps this window out of that capture, and a
// pixel shader bends and frosts it into a DirectComposition swap chain
// behind the WebView2 scene. The island is only part of this transparent
// window, so the glass is a shape (the pill/panel rectangle) inside it,
// and this thread eases that shape with the same 380ms curve the CSS
// island morphs with, retargeting mid-flight like a CSS transition.

struct GlassCtl {
    enabled: bool,
    /// Bumped on every shape-affecting change so the glass thread can
    /// sleep until woken instead of polling 20x/s forever.
    gen: u64,
    /// Bumped on every notch_set_glass call. The glass thread keys its
    /// failed-attach wait on it, so a retry happens only on an explicit
    /// re-send (style/motion toggle), never in a spin loop.
    epoch: u64,
    /// Island corner radius in visual logical px (frontend sends it with
    /// the style: pill 20, open panel 26, mini circle 18, pre-scaled).
    radius: f64,
    running: bool,
    /// User glass look (Settings sliders), 0..=100 each. Stashed here and
    /// applied by the glass thread only: frost/tint via set_look, opacity
    /// multiplied into the peek fade. look_dirty = stashed frost/tint not
    /// yet applied (power-gated/hidden/disabled at stash time); the next
    /// thaw applies it, nothing forces a thaw to apply it sooner.
    frost: f64,
    tint: f64,
    opacity: f64,
    look_dirty: bool,
    instant: bool,
    /// Pending shown/pointer_over thaws, consumed by the glass thread
    /// so it stays the only engine caller (cursor poller and show path
    /// used to call the engine directly, racing detach/attach).
    pending_shown: bool,
    pending_pointer: bool,
}

impl GlassCtl {
    /// Stash a look; true only when a value actually changed (an equal
    /// resend is a no-op and must not wake or re-apply anything).
    fn stash_look(&mut self, frost: f64, tint: f64, opacity: f64) -> bool {
        let (frost, tint, opacity) = (
            glass_value(frost, 10.0),
            glass_value(tint, 50.0),
            glass_value(opacity, 100.0),
        );
        if self.frost == frost && self.tint == tint && self.opacity == opacity {
            return false;
        }
        if self.frost != frost || self.tint != tint {
            self.look_dirty = true;
        }
        self.frost = frost;
        self.tint = tint;
        self.opacity = opacity;
        true
    }
}

/// One glass value: finite clamps to 0..=100, anything else (NaN/inf from
/// a corrupt caller) falls back to the shipped default for that field.
fn glass_value(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, 100.0) } else { fallback }
}

/// Glass opacity on screen: the peek fade (0 or 1) times the user's
/// opacity. One set_effects owner (the glass thread), never two writers.
fn glass_opacity(peeking: bool, user: f64) -> f32 {
    if peeking { 0.0 } else { (glass_value(user, 100.0) / 100.0) as f32 }
}

static GLASS: Mutex<GlassCtl> = Mutex::new(GlassCtl {
    enabled: false, gen: 0, epoch: 0, radius: 20.0, running: false,
    frost: 10.0, tint: 50.0, opacity: 100.0, look_dirty: false, instant: false,
    pending_shown: false, pending_pointer: false,
});
static GLASS_WAKE: Condvar = Condvar::new();

/// Wake the glass thread after expand/collapse/peek/rect/glass changes.
/// Cheap when glass is off (no thread waiting); the thread also re-checks
/// on a 1s fallback, so a missed notify can only delay a shape by that.
fn notify_glass() {
    if let Ok(mut g) = GLASS.lock() {
        g.gen = g.gen.wrapping_add(1);
    }
    GLASS_WAKE.notify_all();
}

/// Queue a fresh-frame thaw for the glass thread (show path).
fn request_glass_shown() {
    if let Ok(mut g) = GLASS.lock() {
        if !g.enabled { return; }
        g.pending_shown = true;
    }
    notify_glass();
}

/// Queue a hover thaw for the glass thread (cursor poller enter edge).
fn request_glass_pointer() {
    if let Ok(mut g) = GLASS.lock() {
        if !g.enabled { return; }
        g.pending_pointer = true;
    }
    notify_glass();
}

/// What the glass thread does next, from the control state alone. The
/// thread is the ONLY caller of attach/set_options/set_effects/set_look/
/// detach: the IPC command just stashes state and wakes it, so a rapid
/// off/on can never detach under a live pass, attach after a disable, or
/// re-enable into a thread that is already exiting. Whatever the final
/// toggle state is, the thread serially lands there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GlassStep { Run, Detach, Wait }

fn glass_step(enabled: bool, attached: bool, failed_epoch: Option<u64>, epoch: u64) -> GlassStep {
    if !enabled {
        return if attached { GlassStep::Detach } else { GlassStep::Wait };
    }
    // Attach already failed for this exact enable; wait for the next
    // notch_set_glass (frontend sends disable on the failure event, a
    // later re-enable retries) instead of spinning on a broken engine.
    if failed_epoch == Some(epoch) { return GlassStep::Wait; }
    GlassStep::Run
}

/// Sleep until notch_set_glass changes the enable state (epoch bump +
/// notify). Shape-only notifies wake, re-check the predicate, sleep again.
fn glass_wait(epoch: u64, enabled: bool) {
    if let Ok(mut g) = GLASS.lock() {
        while g.epoch == epoch && g.enabled == enabled {
            match GLASS_WAKE.wait(g) {
                Ok(guard) => g = guard,
                Err(_) => return,
            }
        }
    }
}

#[tauri::command]
pub fn notch_set_glass(
    app: AppHandle,
    window: tauri::WebviewWindow,
    enabled: bool,
    radius: f64,
    frost: Option<f64>,
    tint: Option<f64>,
    opacity: Option<f64>,
    instant: bool,
) {
    if window.label() != "notch" { return; }
    let spawn = {
        let Ok(mut g) = GLASS.lock() else { return };
        // Stash only; the glass thread applies frost/tint on its next
        // ungated, visible pass (defaults frost 10 / tint 50 keep the
        // shipped look: lighter blur than the engine's 52, default tint).
        g.stash_look(frost.unwrap_or(10.0), tint.unwrap_or(50.0), opacity.unwrap_or(100.0));
        g.enabled = enabled;
        g.radius = radius;
        g.instant = instant;
        g.epoch = g.epoch.wrapping_add(1);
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
    // No detach here: the glass thread owns every engine call and lands
    // the final toggle state itself (see glass_step). Detaching on this
    // IPC thread raced its set_options/attach and could strand glass
    // on-while-disabled or off-while-enabled on a rapid toggle.
    notify_glass();
}

/// Live glass look from the Settings sliders (throttled drag preview,
/// presets, reset). Stashes the values; wakes the glass thread only when
/// glass is on, visible and not power-gated, so a drag while hidden,
/// locked or on Energy Saver never forces a thaw -- the stashed look
/// applies on the next natural thaw instead. Equal values do nothing.
#[tauri::command]
pub fn notch_set_glass_look(app: AppHandle, window: tauri::WebviewWindow, frost: f64, tint: f64, opacity: f64) {
    if window.label() != "settings" && window.label() != "notch" { return; }
    let wake = {
        let Ok(mut g) = GLASS.lock() else { return };
        g.stash_look(frost, tint, opacity) && g.enabled
    };
    if wake && !crate::sysevents::power_gated() && !is_hidden(&app) {
        notify_glass();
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
    // Persistent owner: spawned once, idles on the condvar while glass
    // is off, and is the only thread that attaches, retargets or
    // detaches the engine. It exits only if the notch window or the
    // state lock is gone, clearing `running` so a later enable respawns.
    let mut attached = false;
    let mut attached_hwnd = 0isize;
    let mut failed_epoch: Option<u64> = None;
    let mut cur = [0.0f32; 4]; // device px shape now on screen
    let mut cur_r = 0.0f32;
    let mut from = cur;
    let mut from_r = 0.0f32;
    let mut target = cur;
    let mut target_r = 0.0f32;
    let mut anim_start: Option<Instant> = None;
    let mut opacity = 1.0f32;
    loop {
        let (enabled, radius, gen, epoch, user_opacity, instant) = match GLASS.lock() {
            Ok(g) => (g.enabled, g.radius, g.gen, g.epoch, g.opacity, g.instant || crate::sysevents::power_gated()),
            Err(_) => break,
        };
        match glass_step(enabled, attached, failed_epoch, epoch) {
            GlassStep::Wait => {
                glass_wait(epoch, enabled);
                continue;
            }
            GlassStep::Detach => {
                rf_glass::detach(attached_hwnd);
                // A leftover capture exclusion would keep the plain pill
                // out of screenshots and screen sharing with no glass to
                // show for it.
                rf_glass::lift_leftover_exclusion(attached_hwnd);
                attached = false;
                anim_start = None;
                // Fresh attach defaults to full opacity; forget the peek
                // fade so a re-enable while peeking re-applies it.
                opacity = 1.0;
                continue;
            }
            GlassStep::Run => {}
        }
        // Apply a stashed frost/tint only on a natural thaw: visible and
        // not power-gated (Energy Saver / display off / locked). While
        // gated or hidden it stays dirty and no engine call is made; the
        // 1s fallback below (or the next show/expand notify) lands it.
        let thawed = !crate::sysevents::power_gated() && !is_hidden(&app);
        if thawed {
            let look = match GLASS.lock() {
                Ok(mut g) if g.look_dirty => {
                    g.look_dirty = false;
                    Some((g.frost, g.tint))
                }
                _ => None,
            };
            if let Some((frost, tint)) = look {
                // Refraction/saturation keep the engine default look;
                // set_look itself no-ops on an equal value.
                rf_glass::set_look(rf_glass::LookParams {
                    frost: frost as f32,
                    tint: tint as f32,
                    ..rf_glass::LookParams::DEFAULT
                });
            }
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
                // A half-finished attach may still hold the capture
                // exclusion; detach is a no-op when nothing attached.
                rf_glass::detach(hwnd);
                rf_glass::lift_leftover_exclusion(hwnd);
                let _ = app.emit_to("notch", "notch-glass-failed", ());
                failed_epoch = Some(epoch);
                continue;
            }
            attached = true;
            attached_hwnd = hwnd;
        }
        if matches!(rf_glass::state(hwnd), rf_glass::GlassState::Failed(_)) {
            // Engine gave up (no D3D11, capture refused): frontend falls
            // back to the frosted CSS wash, nothing breaks.
            rf_glass::detach(hwnd);
            rf_glass::lift_leftover_exclusion(hwnd);
            attached = false;
            anim_start = None;
            opacity = 1.0;
            let _ = app.emit_to("notch", "notch-glass-failed", ());
            failed_epoch = Some(epoch);
            continue;
        }
        // Pending thaws land here, on the owner thread, only while
        // attached. Pointer thaw never forces work while power-gated.
        let (shown, pointer) = match GLASS.lock() {
            Ok(mut g) => (std::mem::take(&mut g.pending_shown), std::mem::take(&mut g.pending_pointer)),
            Err(_) => (false, false),
        };
        if shown { rf_glass::shown(hwnd); }
        if pointer && !crate::sysevents::power_gated() { rf_glass::pointer_over(hwnd); }
        if want != target || (want_r - target_r).abs() > 0.5 {
            from = cur;
            from_r = cur_r;
            target = want;
            target_r = want_r;
            anim_start = Some(Instant::now());
        }
        if instant && (cur != target || (cur_r - target_r).abs() > 0.5) {
            cur = target; cur_r = target_r; from = cur; from_r = cur_r; anim_start = None;
            rf_glass::set_options(hwnd, opts(cur, cur_r));
        } else if instant { anim_start = None; }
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
        // The user's opacity multiplies into that same fade (one writer).
        let want_opacity = glass_opacity(peeking, user_opacity);
        if (want_opacity - opacity).abs() > 0.001 {
            opacity = want_opacity;
            rf_glass::set_effects(hwnd, rf_glass::GlassEffects { opacity, ..Default::default() });
        }
        if animating {
            thread::sleep(Duration::from_millis(16));
        } else {
            // Idle: sleep until a shape-affecting change wakes us (was a
            // 50ms poll = 20 wakes/s forever, each a window lookup + DPI
            // read, even collapsed/minimized). 1s fallback bounds any
            // missed notify (e.g. a DPI change with no rect resend).
            if let Ok(g) = GLASS.lock() {
                if g.gen == gen && g.enabled {
                    let _ = GLASS_WAKE.wait_timeout(g, Duration::from_secs(1));
                }
            }
        }
    }
    if attached {
        rf_glass::detach(attached_hwnd);
        rf_glass::lift_leftover_exclusion(attached_hwnd);
    }
    if let Ok(mut g) = GLASS.lock() {
        g.running = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fs(class: &str, exe: &str, zoomed: bool, caption: bool) -> bool {
        classify_fullscreen(&FsInput {
            class,
            exe,
            own: false,
            zoomed,
            has_caption: caption,
            covers: true,
            same_monitor: true,
        })
    }

    #[test]
    fn fullscreen_matrix() {
        // Normal maximized app with caption: stays visible.
        assert!(!fs("Chrome_WidgetWin_1", "chrome.exe", true, true));
        // Borderless maximized game, no caption: hides.
        assert!(fs("UnrealWindow", "game.exe", true, false));
        // Exclusive/F11, not zoomed: hides.
        assert!(fs("Chrome_WidgetWin_1", "chrome.exe", false, true));
        // UWP fullscreen (CoreWindow, own exe): hides.
        assert!(fs("Windows.UI.Core.CoreWindow", "videoapp.exe", false, false));
        // Shell / light-dismiss overlays: stay visible.
        assert!(!fs("Xaml_WindowedPopupClass", "explorer.exe", false, false));
        assert!(!fs("Windows.UI.Core.CoreWindow", "StartMenuExperienceHost.exe", false, false));
        assert!(!fs("Progman", "explorer.exe", false, false));
        // Capture tools: stay visible.
        assert!(!fs("WinUIDesktopWin32WindowClass", "SnippingTool.exe", false, false));
        assert!(!fs("ShareX", "ShareX.exe", false, false));
        // Other monitor / not covering / own window: never hides.
        let mut i = FsInput { class: "UnrealWindow", exe: "game.exe", own: false, zoomed: false, has_caption: false, covers: true, same_monitor: false };
        assert!(!classify_fullscreen(&i));
        i.same_monitor = true;
        i.covers = false;
        assert!(!classify_fullscreen(&i));
        i.covers = true;
        i.own = true;
        assert!(!classify_fullscreen(&i));
    }

    #[test]
    fn monitor_legacy_migration() {
        let stable = "MONITOR\\ABC123\\{guid}";
        assert!(monitor_matches(stable, stable, "\\\\.\\DISPLAY2", "1920x0"));
        assert!(monitor_matches("\\\\.\\DISPLAY2", stable, "\\\\.\\DISPLAY2", "1920x0"));
        assert!(monitor_matches("1920x0", stable, "\\\\.\\DISPLAY2", "1920x0"));
        assert!(!monitor_matches("\\\\.\\DISPLAY3", stable, "\\\\.\\DISPLAY2", "1920x0"));
        assert!(!monitor_matches("", stable, "\\\\.\\DISPLAY2", "1920x0"));
    }

    #[test]
    fn glass_look_stash_and_opacity() {
        // Clamp + corrupt fallback per field.
        assert_eq!(glass_value(-5.0, 10.0), 0.0);
        assert_eq!(glass_value(250.0, 10.0), 100.0);
        assert_eq!(glass_value(f64::NAN, 50.0), 50.0);
        assert_eq!(glass_value(f64::INFINITY, 100.0), 100.0);
        // Equal resend is a no-op; a change stashes and marks dirty.
        let mut g = GlassCtl {
            enabled: true, gen: 0, epoch: 0, radius: 20.0, running: true,
            frost: 10.0, tint: 50.0, opacity: 100.0, look_dirty: false, instant: false,
            pending_shown: false, pending_pointer: false,
        };
        assert!(!g.stash_look(10.0, 50.0, 100.0));
        assert!(!g.look_dirty);
        assert!(g.stash_look(40.0, 80.0, 100.0));
        assert!(g.look_dirty);
        // Opacity-only change does not dirty frost/tint.
        g.look_dirty = false;
        assert!(g.stash_look(40.0, 80.0, 85.0));
        assert!(!g.look_dirty);
        assert!(!g.stash_look(40.0, 80.0, 85.0));
        // Corrupt values land on defaults, clamped values on the rails.
        assert!(g.stash_look(f64::NAN, 999.0, -1.0));
        assert_eq!((g.frost, g.tint, g.opacity), (10.0, 100.0, 0.0));
        // Peek multiplies the user opacity, never replaces it.
        assert_eq!(glass_opacity(false, 100.0), 1.0);
        assert_eq!(glass_opacity(false, 85.0), 0.85);
        assert_eq!(glass_opacity(true, 85.0), 0.0);
        assert_eq!(glass_opacity(false, f64::NAN), 1.0);
    }

    #[test]
    fn glass_step_rapid_toggle() {
        use GlassStep::*;
        // On, not yet attached: run (attach). On + attached: keep running.
        assert_eq!(glass_step(true, false, None, 1), Run);
        assert_eq!(glass_step(true, true, None, 2), Run);
        // Off while attached: the owner thread detaches, exactly once;
        // off + detached: idle wait, no repeated detach.
        assert_eq!(glass_step(false, true, None, 3), Detach);
        assert_eq!(glass_step(false, false, None, 3), Wait);
        // Rapid off->on before the thread saw the off: still attached,
        // final state on, so it just keeps running -- no detach/reattach
        // churn and no stuck-off.
        assert_eq!(glass_step(true, true, None, 5), Run);
        // Rapid on->off before attach: never attaches.
        assert_eq!(glass_step(false, false, None, 6), Wait);
        // Failed attach waits for the next explicit enable (new epoch),
        // shape notifies alone do not retry; disable still detaches.
        assert_eq!(glass_step(true, false, Some(7), 7), Wait);
        assert_eq!(glass_step(true, false, Some(7), 8), Run);
        assert_eq!(glass_step(false, true, Some(7), 8), Detach);
    }

    #[test]
    fn collapsed_height_fits_file_card() {
        // File card island 560x112 at top offset 8: bottom 120, window
        // grows past the base 84 so the action row is not clipped.
        assert_eq!(dims(false, 1.0, 120.0), (NOTCH_W, 136.0));
        // Minimal card 500x96: bottom 104.
        assert_eq!(dims(false, 1.0, 104.0).1, 120.0);
        // Classic style, card flush to the top: bottom 112.
        assert_eq!(dims(false, 1.0, 112.0).1, 128.0);
        // Bluetooth pill 56 at offset 8 and the plain pill stay base.
        assert_eq!(dims(false, 1.0, 64.0).1, NOTCH_H);
        assert_eq!(dims(false, 1.0, 40.0).1, NOTCH_H);
        assert_eq!(dims(false, 1.0, 0.0).1, NOTCH_H);
        // Scaled card at 150%: bottom 8 + 112*1.5 = 176.
        assert_eq!(dims(false, 1.5, 176.0).1, 192.0);
        // Scaled base still wins for a short pill at 150%.
        assert_eq!(dims(false, 1.5, 92.0).1, 64.0 * 1.5 + 20.0);
        // Open height ignores the pill; corrupt bottoms fall to base.
        assert_eq!(dims(true, 1.0, 120.0).1, NOTCH_H_OPEN);
        assert_eq!(dims(false, 1.0, f64::NAN).1, NOTCH_H);
    }

    #[test]
    fn clamp_math() {
        // Narrow monitor: width capped, centered inside.
        assert_eq!(clamp_top_center(0, 0, 640, 480, 760, 500), (0, 0, 640, 480));
        // Negative-origin secondary monitor.
        assert_eq!(clamp_top_center(-1920, 0, 1920, 1080, 760, 84), (-1340, 0, 760, 84));
        // Fractional DPI: 1280 logical at 150% = 1920 physical, window
        // 760*1.5=1140 physical still fits and centers.
        assert_eq!(clamp_top_center(0, 0, 1920, 1080, 1140, 126), (390, 0, 1140, 126));
        // Ask clamp inside a small monitor.
        assert_eq!(clamp_inside(0, 0, 800, 600, 100, 400, 760, 560), (40, 40));
        assert_eq!(clamp_inside(-800, 0, 800, 600, -900, -50, 760, 560), (-800, 0));
    }
}
