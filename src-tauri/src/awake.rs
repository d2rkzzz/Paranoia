//! Keep awake: hold the system and display awake until a deadline or
//! until turned off. One parked thread owns the execution state because
//! SetThreadExecutionState is thread-affine: the request lives on the
//! thread that made it and dies with that thread. The thread blocks on
//! its command channel (recv_timeout to the deadline when timed, plain
//! recv when off or indefinite), so idle cost is zero wakeups.
//!
//! Only the preferred duration is persisted (kv key "keepAwakeMinutes");
//! the feature always boots Off. Locking the session, Energy Saver and
//! display-off still gate the notch overlay exactly as before: this
//! holds off idle sleep/screen-off timers, it does not unlock anything
//! or override a manual sleep/lock.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, State, WebviewWindow};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    EXECUTION_STATE,
};

/// Minutes value meaning "until turned off".
pub const UNTIL_OFF: u32 = 0;
#[cfg(test)]
const ALLOWED: [u32; 4] = [30, 60, 120, UNTIL_OFF];
pub const DEFAULT_MINUTES: u32 = 60;

/// Snap any input to an offered duration. Invalid values clamp up to the
/// next offered step; anything past the longest timed step clamps to it
/// (never silently to indefinite).
pub fn sanitize_minutes(minutes: u32) -> u32 {
    match minutes {
        UNTIL_OFF => UNTIL_OFF,
        1..=30 => 30,
        31..=60 => 60,
        _ => 120,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Set ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED.
    Hold,
    /// Set ES_CONTINUOUS alone, releasing the hold.
    Release,
    None,
}

/// Pure state machine, free of Win32 and clocks (now_ms is supplied), so
/// every transition is unit-testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwakeState {
    pub active: bool,
    /// Current (or last chosen) duration; UNTIL_OFF means indefinite.
    pub minutes: u32,
    /// Epoch ms deadline when active and timed.
    pub ends_at_ms: Option<u64>,
}

impl AwakeState {
    pub fn off(minutes: u32) -> Self {
        AwakeState { active: false, minutes: sanitize_minutes(minutes), ends_at_ms: None }
    }

    /// Turn on, or extend/reset the deadline when already on.
    pub fn turn_on(&mut self, minutes: u32, now_ms: u64) -> Effect {
        self.minutes = sanitize_minutes(minutes);
        self.active = true;
        self.ends_at_ms = if self.minutes == UNTIL_OFF {
            None
        } else {
            Some(now_ms.saturating_add(u64::from(self.minutes) * 60_000))
        };
        Effect::Hold
    }

    pub fn turn_off(&mut self) -> Effect {
        if !self.active {
            return Effect::None;
        }
        self.active = false;
        self.ends_at_ms = None;
        Effect::Release
    }

    /// Deadline reached. Indefinite and already-off states never expire.
    pub fn expire(&mut self, now_ms: u64) -> Effect {
        match self.ends_at_ms {
            Some(end) if self.active && now_ms >= end => self.turn_off(),
            _ => Effect::None,
        }
    }

    /// Process exit: same release as turning off, from any state.
    pub fn exit(&mut self) -> Effect {
        self.turn_off()
    }

    pub fn ms_left(&self, now_ms: u64) -> Option<u64> {
        if self.active {
            self.ends_at_ms.map(|end| end.saturating_sub(now_ms))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AwakeStatus {
    pub active: bool,
    pub minutes: u32,
    pub ends_at_ms: Option<u64>,
}

impl From<AwakeState> for AwakeStatus {
    fn from(s: AwakeState) -> Self {
        AwakeStatus { active: s.active, minutes: s.minutes, ends_at_ms: s.ends_at_ms }
    }
}

enum Cmd {
    On(u32),
    Off,
    Shutdown,
}

#[derive(Default)]
pub struct Awake {
    tx: Mutex<Option<Sender<Cmd>>>,
    join: Mutex<Option<JoinHandle<()>>>,
    status: Arc<Mutex<AwakeState>>,
}

impl Default for AwakeState {
    fn default() -> Self {
        AwakeState::off(DEFAULT_MINUTES)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn apply(effect: Effect) {
    // Runs only on the parked thread: the hold is thread-affine.
    let flags = match effect {
        Effect::Hold => EXECUTION_STATE(
            ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0 | ES_DISPLAY_REQUIRED.0,
        ),
        Effect::Release => ES_CONTINUOUS,
        Effect::None => return,
    };
    unsafe {
        let _ = SetThreadExecutionState(flags);
    }
}

/// Start the parked thread. `preferred_minutes` is the persisted choice;
/// the state still boots Off.
pub fn start(app: AppHandle, awake: &Awake, preferred_minutes: u32) {
    let (tx, rx) = channel::<Cmd>();
    if let Ok(mut slot) = awake.tx.lock() {
        *slot = Some(tx);
    }
    let shared = Arc::clone(&awake.status);
    if let Ok(mut s) = shared.lock() {
        *s = AwakeState::off(preferred_minutes);
    }
    let handle = std::thread::spawn(move || {
        let mut state = AwakeState::off(preferred_minutes);
        loop {
            // Block: to the deadline when timed, forever otherwise.
            let cmd = match state.ms_left(now_ms()) {
                Some(left) => match rx.recv_timeout(Duration::from_millis(left.max(1))) {
                    Ok(cmd) => Some(cmd),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => Some(Cmd::Shutdown),
                },
                None => match rx.recv() {
                    Ok(cmd) => Some(cmd),
                    Err(_) => Some(Cmd::Shutdown),
                },
            };
            let effect = match cmd {
                Some(Cmd::On(minutes)) => state.turn_on(minutes, now_ms()),
                Some(Cmd::Off) => state.turn_off(),
                Some(Cmd::Shutdown) => {
                    apply(state.exit());
                    publish(&app, &shared, state);
                    break;
                }
                None => state.expire(now_ms()),
            };
            apply(effect);
            publish(&app, &shared, state);
        }
    });
    if let Ok(mut slot) = awake.join.lock() {
        *slot = Some(handle);
    }
}

fn publish(app: &AppHandle, shared: &Arc<Mutex<AwakeState>>, state: AwakeState) {
    if let Ok(mut s) = shared.lock() {
        *s = state;
    }
    let _ = app.emit_to("notch", "keep-awake", AwakeStatus::from(state));
}

/// Release the hold and join the parked thread. Called on app exit.
pub fn stop(awake: &Awake) {
    if let Ok(slot) = awake.tx.lock() {
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(Cmd::Shutdown);
        }
    }
    if let Ok(mut slot) = awake.join.lock() {
        if let Some(handle) = slot.take() {
            let _ = handle.join();
        }
    }
}

fn send(awake: &Awake, cmd: Cmd) {
    if let Ok(slot) = awake.tx.lock() {
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(cmd);
        }
    }
}

fn allowed(window: &WebviewWindow) -> bool {
    matches!(window.label(), "notch" | "ask")
}

#[tauri::command]
pub fn keep_awake_get(window: WebviewWindow, awake: State<'_, Awake>) -> AwakeStatus {
    if !allowed(&window) {
        return AwakeStatus::from(AwakeState::off(DEFAULT_MINUTES));
    }
    awake
        .status
        .lock()
        .map(|s| AwakeStatus::from(*s))
        .unwrap_or_else(|_| AwakeStatus::from(AwakeState::off(DEFAULT_MINUTES)))
}

/// Turn on (or extend/reset) for `minutes`, and persist that duration as
/// the preferred one. The active state itself is never persisted.
#[tauri::command]
pub fn keep_awake_on(
    window: WebviewWindow,
    awake: State<'_, Awake>,
    kv: State<'_, crate::kv::Kv>,
    minutes: u32,
) {
    if !allowed(&window) {
        return;
    }
    let minutes = sanitize_minutes(minutes);
    let _ = kv.set("keepAwakeMinutes", serde_json::Value::from(minutes));
    // Status arrives via the keep-awake event from the parked thread.
    send(&awake, Cmd::On(minutes));
}

#[tauri::command]
pub fn keep_awake_off(window: WebviewWindow, awake: State<'_, Awake>) {
    if allowed(&window) {
        send(&awake, Cmd::Off);
    }
}

/// Preferred duration from kv, sanitized; DEFAULT_MINUTES when absent or
/// malformed. Read once at startup; boot state stays Off either way.
pub fn preferred_minutes(kv: &crate::kv::Kv) -> u32 {
    kv.get("keepAwakeMinutes")
        .and_then(|v| v.as_u64())
        .map(|m| sanitize_minutes(m.min(u64::from(u32::MAX)) as u32))
        .unwrap_or(DEFAULT_MINUTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_to_on_timed_and_indefinite() {
        let mut s = AwakeState::off(60);
        assert_eq!(s.turn_on(30, 1_000), Effect::Hold);
        assert!(s.active);
        assert_eq!(s.ends_at_ms, Some(1_000 + 30 * 60_000));
        assert_eq!(s.turn_on(UNTIL_OFF, 2_000), Effect::Hold);
        assert!(s.active);
        assert_eq!(s.ends_at_ms, None);
    }

    #[test]
    fn clamp_and_invalid_durations() {
        assert_eq!(sanitize_minutes(0), UNTIL_OFF);
        assert_eq!(sanitize_minutes(1), 30);
        assert_eq!(sanitize_minutes(45), 60);
        assert_eq!(sanitize_minutes(90), 120);
        assert_eq!(sanitize_minutes(u32::MAX), 120);
        for m in ALLOWED {
            assert_eq!(sanitize_minutes(m), m);
        }
        // A malformed persisted preference cannot boot into a weird state.
        assert_eq!(AwakeState::off(45).minutes, 60);
        assert!(!AwakeState::off(30).active);
    }

    #[test]
    fn extend_and_reset_while_on() {
        let mut s = AwakeState::off(30);
        s.turn_on(30, 0);
        // Re-choosing resets the deadline from now, it does not stack.
        assert_eq!(s.turn_on(120, 10 * 60_000), Effect::Hold);
        assert_eq!(s.ends_at_ms, Some(130 * 60_000));
        assert_eq!(s.ms_left(10 * 60_000), Some(120 * 60_000));
    }

    #[test]
    fn expiry_releases_once() {
        let mut s = AwakeState::off(30);
        s.turn_on(30, 0);
        assert_eq!(s.expire(29 * 60_000), Effect::None);
        assert!(s.active);
        assert_eq!(s.expire(30 * 60_000), Effect::Release);
        assert!(!s.active);
        assert_eq!(s.expire(31 * 60_000), Effect::None);
        // Indefinite never expires.
        s.turn_on(UNTIL_OFF, 0);
        assert_eq!(s.expire(u64::MAX / 2), Effect::None);
        assert!(s.active);
    }

    #[test]
    fn exit_and_off_clear_from_any_state() {
        let mut s = AwakeState::off(60);
        assert_eq!(s.turn_off(), Effect::None);
        assert_eq!(s.exit(), Effect::None);
        s.turn_on(60, 0);
        assert_eq!(s.exit(), Effect::Release);
        assert!(!s.active);
        assert_eq!(s.ends_at_ms, None);
        // Preferred duration survives turning off.
        assert_eq!(s.minutes, 60);
    }
}
