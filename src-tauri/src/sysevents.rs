//! Hidden system-event window: display/DPI/work-area changes, foreground
//! changes, power wake, Explorer (shell) restarts and the power-state
//! gate (Energy Saver / display off / session lock), debounced ~150ms.
//! Broadcast messages are not delivered to message-only windows, so this is
//! a real top-level window that is simply never shown (tool window +
//! no-activate, so it cannot take focus or appear in Alt+Tab/taskbar).
//! The loop blocks in GetMessageW; a one-shot timer exists only while a
//! debounced event is pending, so idle cost is zero wakeups.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
    POWERBROADCAST_SETTING,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, KillTimer, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetTimer,
    GetForegroundWindow, GetWindowThreadProcessId, TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, MSG, MSGFLT_ALLOW, OBJID_WINDOW,
    PBT_POWERSETTINGCHANGE, WINEVENT_OUTOFCONTEXT, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SysEvent {
    /// Display connect/disconnect, resolution, DPI, taskbar/work-area move.
    Layout,
    /// Foreground window changed (fullscreen recheck trigger).
    Foreground,
    /// Resume from sleep/hibernate.
    Wake,
    /// Explorer restarted (TaskbarCreated). Tray re-add is handled by the
    /// tray-icon crate itself; this only re-places the notch.
    ShellRestart,
    /// Power gate flipped: Energy Saver on, display off, or session
    /// locked. Runtime-only overlay; never persisted.
    PowerGate(bool),
}

const KINDS: [SysEvent; 4] = [SysEvent::Layout, SysEvent::Foreground, SysEvent::Wake, SysEvent::ShellRestart];
const DEBOUNCE_MS: u64 = 150;
const TIMER_ID: usize = 1;
const WM_STOP: u32 = WM_APP + 7;
// PBT_APMRESUMEAUTOMATIC / PBT_APMRESUMESUSPEND
const PBT_RESUME: [usize; 2] = [0x0012, 0x0007];

/// Pure debounce state: burst marks coalesce, due kinds emit once and
/// reset. Kept free of Win32 so it is unit-testable.
#[derive(Default)]
struct Debounce {
    dirty: [bool; 4],
    last_ms: [u64; 4],
}

impl Debounce {
    fn mark(&mut self, kind: SysEvent, now: u64) {
        if let Some(i) = KINDS.iter().position(|k| *k == kind) {
            self.last_ms[i] = now;
            self.dirty[i] = true;
        }
    }
    /// Kinds quiet for the full debounce window; clears them.
    fn take_due(&mut self, now: u64) -> [bool; 4] {
        let mut due = [false; 4];
        for i in 0..4 {
            if self.dirty[i] && now.saturating_sub(self.last_ms[i]) >= DEBOUNCE_MS {
                self.dirty[i] = false;
                due[i] = true;
            }
        }
        due
    }
    /// Ms until the next kind is due, if any is pending.
    fn next_due_in(&self, now: u64) -> Option<u64> {
        (0..4)
            .filter(|&i| self.dirty[i])
            .map(|i| DEBOUNCE_MS.saturating_sub(now.saturating_sub(self.last_ms[i])))
            .min()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PowerSource {
    EnergySaver,
    Display,
    AcDc,
}

/// Pure power-gate reducer. Gate = Energy Saver OR display off OR locked.
/// AC/DC is tracked but never gates by itself (normal battery is fine).
/// The first notification per registered source is the registration
/// baseline: recorded, never emitted as a transition. Once every
/// baseline is in, a gated baseline emits once so the overlay applies;
/// an ungated baseline emits nothing (no spurious thaw at startup).
#[derive(Default)]
struct PowerGate {
    energy_saver: bool,
    display_off: bool,
    locked: bool,
    on_battery: bool,
    baselines_seen: [bool; 3],
    last_emitted: Option<bool>,
}

impl PowerGate {
    fn gated(&self) -> bool {
        self.energy_saver || self.display_off || self.locked
    }
    fn baseline_index(source: PowerSource) -> usize {
        match source {
            PowerSource::EnergySaver => 0,
            PowerSource::Display => 1,
            PowerSource::AcDc => 2,
        }
    }
    /// Registration failed: no baseline will arrive for this source.
    fn baseline_failed(&mut self, source: PowerSource) -> Option<bool> {
        self.baselines_seen[Self::baseline_index(source)] = true;
        self.maybe_emit()
    }
    /// Apply a power-setting value. Returns the new gate state to emit.
    fn apply(&mut self, source: PowerSource, value: u32) -> Option<bool> {
        match source {
            PowerSource::EnergySaver => self.energy_saver = value != 0,
            // MONITOR_DISPLAY_STATE: 0 off, 1 on, 2 dimmed (dim still shows).
            PowerSource::Display => self.display_off = value == 0,
            // SYSTEM_POWER_CONDITION: 0 AC, 1 battery, 2 short-term/UPS.
            PowerSource::AcDc => self.on_battery = value == 1,
        }
        let i = Self::baseline_index(source);
        if !self.baselines_seen[i] {
            self.baselines_seen[i] = true;
            if !self.baselines_seen.iter().all(|s| *s) {
                return None;
            }
        }
        self.maybe_emit()
    }
    /// Session lock/unlock; no baseline is delivered for these.
    fn apply_lock(&mut self, locked: bool) -> Option<bool> {
        self.locked = locked;
        self.maybe_emit()
    }
    fn maybe_emit(&mut self) -> Option<bool> {
        if !self.baselines_seen.iter().all(|s| *s) && !self.locked {
            return None;
        }
        let gated = self.gated();
        match self.last_emitted {
            Some(prev) if prev == gated => None,
            None if !gated => {
                self.last_emitted = Some(false);
                None
            }
            _ => {
                self.last_emitted = Some(gated);
                Some(gated)
            }
        }
    }
}

static DEBOUNCE: Mutex<Debounce> = Mutex::new(Debounce { dirty: [false; 4], last_ms: [0; 4] });
static GATE: Mutex<PowerGate> = Mutex::new(PowerGate {
    energy_saver: false,
    display_off: false,
    locked: false,
    on_battery: false,
    baselines_seen: [false; 3],
    last_emitted: None,
});
static PENDING_GATE: Mutex<Option<bool>> = Mutex::new(None);
static GATED: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicIsize = AtomicIsize::new(0);
static EVENT_HWND: AtomicIsize = AtomicIsize::new(0);
/// Foreground window the location hook is scoped to (HWND + PID + hook).
static FG_HWND: AtomicIsize = AtomicIsize::new(0);
static FG_PID: AtomicIsize = AtomicIsize::new(0);
static LOC_HOOK: AtomicIsize = AtomicIsize::new(0);
static THREAD: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
/// Set by stop() before it looks for the window: if the thread has not
/// published EVENT_HWND yet, it sees this right after publishing and
/// exits instead of blocking in GetMessageW while stop() joins forever.
static STOP: AtomicBool = AtomicBool::new(false);

/// Current power-gate state, for the cursor poller / glass thaw checks.
#[tauri::command]
pub fn power_gate_get() -> bool {
    power_gated()
}

pub fn power_gated() -> bool {
    GATED.load(Ordering::Relaxed)
}

/// Locked or display-off only (Energy Saver does not count): file
/// cards suppress on this, since nobody can see or should see them.
pub fn locked_or_display_off() -> bool {
    GATE.lock().map(|g| g.locked || g.display_off).unwrap_or(false)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn mark(kind: SysEvent) {
    if let Ok(mut d) = DEBOUNCE.lock() {
        d.mark(kind, now_ms());
    }
}

fn queue_gate(emit: Option<bool>) {
    if let Some(gated) = emit {
        GATED.store(gated, Ordering::Relaxed);
        if let Ok(mut p) = PENDING_GATE.lock() {
            *p = Some(gated);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let taskbar = TASKBAR_CREATED.load(Ordering::Relaxed) as u32;
    if taskbar != 0 && msg == taskbar {
        mark(SysEvent::ShellRestart);
    } else {
        match msg {
            WM_DISPLAYCHANGE | WM_DPICHANGED => mark(SysEvent::Layout),
            // SPI_SETWORKAREA (0x002F) is the taskbar/work-area move; other
            // setting changes do not move the notch.
            WM_SETTINGCHANGE if w.0 == 0x002F => mark(SysEvent::Layout),
            WM_POWERBROADCAST if PBT_RESUME.contains(&w.0) => mark(SysEvent::Wake),
            WM_POWERBROADCAST if w.0 == PBT_POWERSETTINGCHANGE as usize && l.0 != 0 => {
                let setting = &*(l.0 as *const POWERBROADCAST_SETTING);
                if setting.DataLength >= 4 {
                    // Data is a variable-length tail holding one DWORD;
                    // read it from the raw pointer, not the 1-byte array.
                    let value = (setting.Data.as_ptr() as *const u32).read_unaligned();
                    let source = if setting.PowerSetting == GUID_POWER_SAVING_STATUS {
                        Some(PowerSource::EnergySaver)
                    } else if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                        Some(PowerSource::Display)
                    } else if setting.PowerSetting == GUID_ACDC_POWER_SOURCE {
                        Some(PowerSource::AcDc)
                    } else {
                        None
                    };
                    if let (Some(source), Ok(mut gate)) = (source, GATE.lock()) {
                        let emit = gate.apply(source, value);
                        drop(gate);
                        queue_gate(emit);
                    }
                }
            }
            WM_WTSSESSION_CHANGE if w.0 == WTS_SESSION_LOCK as usize => {
                if let Ok(mut gate) = GATE.lock() {
                    let emit = gate.apply_lock(true);
                    drop(gate);
                    queue_gate(emit);
                }
            }
            WM_WTSSESSION_CHANGE if w.0 == WTS_SESSION_UNLOCK as usize => {
                if let Ok(mut gate) = GATE.lock() {
                    let emit = gate.apply_lock(false);
                    drop(gate);
                    queue_gate(emit);
                }
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

/// Pure location-event filter: only the foreground top-level window
/// itself, never child UI (which would flood the loop).
fn loc_accepted(hwnd: isize, fg: isize, id_object: i32, id_child: i32) -> bool {
    fg != 0 && hwnd == fg && id_object == OBJID_WINDOW.0 && id_child == 0
}

/// Pure retarget decision: same PID keeps the hook, a new PID (or none)
/// forces unhook + reinstall.
fn should_retarget(current_pid: isize, new_pid: isize) -> bool {
    current_pid != new_pid
}

/// Point the location hook at the foreground window's process. Runs on
/// the event thread (start + foreground callback), the hook's owner.
unsafe fn retarget_location(hwnd: HWND) {
    let mut pid: u32 = 0;
    if !hwnd.0.is_null() {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    FG_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
    if !should_retarget(FG_PID.load(Ordering::Relaxed), pid as isize) {
        return;
    }
    FG_PID.store(pid as isize, Ordering::Relaxed);
    let old = LOC_HOOK.swap(0, Ordering::Relaxed);
    if old != 0 {
        let _ = UnhookWinEvent(HWINEVENTHOOK(old as *mut _));
    }
    if pid != 0 {
        // Scoped to the foreground PID only, never global: F11/fullscreen
        // video inside the same window wakes the debounced recheck.
        let hook = SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(loc_event),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        LOC_HOOK.store(hook.0 as isize, Ordering::Relaxed);
    }
}

unsafe extern "system" fn loc_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if loc_accepted(hwnd.0 as isize, FG_HWND.load(Ordering::Relaxed), id_object, id_child) {
        mark(SysEvent::Foreground);
    }
}

unsafe extern "system" fn win_event(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    mark(SysEvent::Foreground);
    retarget_location(hwnd);
}

/// Start the event thread. `on_event` runs on that thread; debounced
/// kinds arrive after 150ms quiet, power-gate flips immediately.
/// Keep it cheap and non-blocking.
pub fn start<F: Fn(SysEvent) + Send + 'static>(on_event: F) {
    STOP.store(false, Ordering::SeqCst);
    let handle = std::thread::spawn(move || unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let hinstance = windows::Win32::Foundation::HINSTANCE(module.0);
        let class_name: Vec<u16> = "ParanoiaSysEvents\0".encode_utf16().collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return;
        }
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0, 0, 0, 0,
            None, None,
            Some(hinstance),
            None,
        ) else { return };
        EVENT_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        if STOP.load(Ordering::SeqCst) {
            // stop() ran before the window existed and found no HWND to
            // post to; exit now so its join() returns.
            let _ = DestroyWindow(hwnd);
            EVENT_HWND.store(0, Ordering::SeqCst);
            return;
        }
        let taskbar_name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
        let taskbar = RegisterWindowMessageW(PCWSTR(taskbar_name.as_ptr()));
        if taskbar != 0 {
            TASKBAR_CREATED.store(taskbar as isize, Ordering::Relaxed);
            // Let the broadcast through UIPI if Paranoia runs elevated.
            let _ = ChangeWindowMessageFilterEx(hwnd, taskbar, MSGFLT_ALLOW, None);
        }
        // Power gate registrations. Failures log and continue: the loop
        // and the remaining sources still work.
        let mut power_handles: Vec<HPOWERNOTIFY> = Vec::new();
        for (source, guid, label) in [
            (PowerSource::EnergySaver, &GUID_POWER_SAVING_STATUS, "Energy Saver"),
            (PowerSource::Display, &GUID_CONSOLE_DISPLAY_STATE, "console display state"),
            (PowerSource::AcDc, &GUID_ACDC_POWER_SOURCE, "AC/DC power source"),
        ] {
            match RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                guid,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ) {
                Ok(h) => power_handles.push(h),
                Err(e) => {
                    crate::crash::warn(&format!("Power notification registration failed ({label}): {e}"));
                    if let Ok(mut gate) = GATE.lock() {
                        let emit = gate.baseline_failed(source);
                        drop(gate);
                        queue_gate(emit);
                    }
                }
            }
        }
        let session_registered =
            match WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
                Ok(()) => true,
                Err(e) => {
                    crate::crash::warn(&format!("Session notification registration failed: {e}"));
                    false
                }
            };
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        retarget_location(GetForegroundWindow());
        let mut msg = MSG::default();
        let mut timer_armed = false;
        loop {
            // Blocking wait: zero wakeups while nothing is changing.
            let got = GetMessageW(&mut msg, None, 0, 0);
            if got.0 <= 0 {
                break; // WM_QUIT (0) or error (-1)
            }
            if msg.message == WM_STOP {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if msg.message == WM_TIMER && msg.wParam.0 == TIMER_ID {
                timer_armed = false;
            }
            // Power-gate flips go out immediately, undebounced.
            let pending = PENDING_GATE.lock().ok().and_then(|mut p| p.take());
            if let Some(gated) = pending {
                on_event(SysEvent::PowerGate(gated));
            }
            // Debounced kinds + one-shot timer for the next due kind.
            let now = now_ms();
            let (due, next) = match DEBOUNCE.lock() {
                Ok(mut d) => (d.take_due(now), d.next_due_in(now)),
                Err(_) => ([false; 4], None),
            };
            for (i, kind) in KINDS.iter().enumerate() {
                if due[i] {
                    on_event(*kind);
                }
            }
            match next {
                Some(ms) => {
                    // Re-arming the same id resets the countdown.
                    SetTimer(Some(hwnd), TIMER_ID, ms.clamp(1, DEBOUNCE_MS) as u32, None);
                    timer_armed = true;
                }
                None if timer_armed => {
                    let _ = KillTimer(Some(hwnd), TIMER_ID);
                    timer_armed = false;
                }
                None => {}
            }
        }
        // Shutdown order: timer, power/session registrations, hook, window.
        if timer_armed {
            let _ = KillTimer(Some(hwnd), TIMER_ID);
        }
        for h in power_handles {
            let _ = UnregisterPowerSettingNotification(h);
        }
        if session_registered {
            let _ = WTSUnRegisterSessionNotification(hwnd);
        }
        let loc = LOC_HOOK.swap(0, Ordering::Relaxed);
        if loc != 0 {
            let _ = UnhookWinEvent(HWINEVENTHOOK(loc as *mut _));
        }
        FG_HWND.store(0, Ordering::Relaxed);
        FG_PID.store(0, Ordering::Relaxed);
        if !hook.0.is_null() {
            let _ = UnhookWinEvent(hook);
        }
        let _ = DestroyWindow(hwnd);
        EVENT_HWND.store(0, Ordering::Relaxed);
        GATED.store(false, Ordering::Relaxed);
    });
    if let Ok(mut t) = THREAD.lock() {
        *t = Some(handle);
    }
}

/// Stop the event thread and wait for it: kill timer, unregister
/// power/session notifications, unhook, destroy window, join.
/// Safe to call when never started.
pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
    let hwnd = EVENT_HWND.load(Ordering::SeqCst);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_STOP, WPARAM(0), LPARAM(0));
        }
    }
    if let Ok(mut t) = THREAD.lock() {
        if let Some(handle) = t.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_coalesces_burst_and_resets() {
        let mut d = Debounce::default();
        d.mark(SysEvent::Layout, 0);
        d.mark(SysEvent::Layout, 100);
        d.mark(SysEvent::Foreground, 100);
        // 150ms after the first mark but only 50ms quiet: nothing due.
        assert_eq!(d.take_due(150), [false; 4]);
        assert_eq!(d.next_due_in(150), Some(100));
        // Quiet window reached: both emit once, then reset clean.
        assert_eq!(d.take_due(250), [true, true, false, false]);
        assert_eq!(d.take_due(1_000), [false; 4]);
        assert_eq!(d.next_due_in(1_000), None);
    }

    fn baselined() -> PowerGate {
        let mut g = PowerGate::default();
        assert_eq!(g.apply(PowerSource::EnergySaver, 0), None);
        assert_eq!(g.apply(PowerSource::Display, 1), None);
        assert_eq!(g.apply(PowerSource::AcDc, 0), None);
        g
    }

    #[test]
    fn initial_baseline_suppressed_ungated() {
        let g = baselined();
        assert!(!g.gated());
    }

    #[test]
    fn initial_baseline_gated_emits_once() {
        let mut g = PowerGate::default();
        assert_eq!(g.apply(PowerSource::EnergySaver, 1), None);
        assert_eq!(g.apply(PowerSource::Display, 1), None);
        assert_eq!(g.apply(PowerSource::AcDc, 1), Some(true));
        // Same state again: no duplicate emit.
        assert_eq!(g.apply(PowerSource::EnergySaver, 1), None);
        assert_eq!(g.apply(PowerSource::EnergySaver, 0), Some(false));
    }

    #[test]
    fn transitions_and_overlaps() {
        let mut g = baselined();
        assert_eq!(g.apply(PowerSource::EnergySaver, 1), Some(true));
        // Locking while already gated: no new emit.
        assert_eq!(g.apply_lock(true), None);
        // Unlock while Energy Saver still on: stays gated.
        assert_eq!(g.apply_lock(false), None);
        assert!(g.gated());
        assert_eq!(g.apply(PowerSource::EnergySaver, 0), Some(false));
        // Display off gates; dim does not; on while locked stays gated.
        assert_eq!(g.apply(PowerSource::Display, 2), None);
        assert_eq!(g.apply(PowerSource::Display, 0), Some(true));
        assert_eq!(g.apply_lock(true), None);
        assert_eq!(g.apply(PowerSource::Display, 1), None);
        assert!(g.gated());
        assert_eq!(g.apply_lock(false), Some(false));
    }

    #[test]
    fn location_filter_and_retarget() {
        // Matching top-level foreground window: accepted.
        assert!(loc_accepted(10, 10, OBJID_WINDOW.0, 0));
        // Child object / child id / other window / no foreground: ignored.
        assert!(!loc_accepted(10, 10, -4, 0));
        assert!(!loc_accepted(10, 10, OBJID_WINDOW.0, 3));
        assert!(!loc_accepted(11, 10, OBJID_WINDOW.0, 0));
        assert!(!loc_accepted(10, 0, OBJID_WINDOW.0, 0));
        // Same PID keeps the hook; new or vanished PID retargets.
        assert!(!should_retarget(42, 42));
        assert!(should_retarget(42, 43));
        assert!(should_retarget(42, 0));
        assert!(should_retarget(0, 42));
    }

    #[test]
    fn acdc_alone_never_gates() {
        let mut g = baselined();
        assert_eq!(g.apply(PowerSource::AcDc, 1), None);
        assert!(g.on_battery);
        assert!(!g.gated());
        assert_eq!(g.apply(PowerSource::AcDc, 0), None);
        assert!(!g.on_battery);
    }
}
