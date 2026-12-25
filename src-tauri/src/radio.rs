//! Wi-Fi / Bluetooth radio toggles through Windows.Devices.Radios.
//!
//! One worker thread owns every WinRT call (MTA, like media.rs): IPC
//! commands only queue work, so a slow SetStateAsync (0.5-3s is normal)
//! never blocks the notch. Access is requested once, the first time the
//! Tools tab opens; after that only an explicit toggle click may ask
//! again, so a denial can never turn into a prompt loop. External
//! changes (Quick Settings, airplane mode, hardware switch) arrive via
//! StateChanged and re-publish the real state; the tile never shows a
//! target state Windows did not confirm.
//!
//! Unverified on unpackaged builds: RequestAccessAsync may return a
//! denial instead of Allowed. That path is a graceful Blocked tile,
//! not a crash, and an explicit click retries the request.

use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use windows::{
    Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState},
    Foundation::TypedEventHandler,
    Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wifi,
    Bluetooth,
}

impl Kind {
    fn idx(self) -> usize {
        match self {
            Kind::Wifi => 0,
            Kind::Bluetooth => 1,
        }
    }
    fn parse(s: &str) -> Option<Kind> {
        match s {
            "wifi" => Some(Kind::Wifi),
            "bluetooth" => Some(Kind::Bluetooth),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Kind::Wifi => "wifi",
            Kind::Bluetooth => "bluetooth",
        }
    }
}

/// One adapter's raw state, mapped off the WinRT enum so the aggregate
/// logic below is pure and unit-testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raw {
    On,
    Off,
    Disabled,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    DeniedUser,
    DeniedSystem,
    /// RequestAccessAsync itself failed; an explicit click may retry.
    Failed,
}

/// What one tile shows. Serialized as the lowercase name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TileState {
    Unknown,
    Unavailable,
    Blocked,
    On,
    Off,
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tile {
    pub state: TileState,
    /// Adapters of this kind Windows reported (0 when unavailable).
    pub count: u32,
    pub on_count: u32,
    pub busy: bool,
    /// Error category only ("denied-user", "partial", ...); the UI
    /// owns the wording. None when the last change settled cleanly.
    pub error: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RadioStatus {
    pub wifi: Tile,
    pub bluetooth: Tile,
}

impl Tile {
    fn unknown() -> Tile {
        Tile { state: TileState::Unknown, count: 0, on_count: 0, busy: false, error: None }
    }
}

/// Aggregate every adapter of one kind into one tile state. Any On
/// reads On (on_count keeps a partial set honest in the UI); a denial
/// blocks the tile outright, whatever the adapters claim.
pub fn aggregate(access: Access, states: &[Raw]) -> TileState {
    if matches!(access, Access::DeniedUser | Access::DeniedSystem) {
        return TileState::Blocked;
    }
    if states.is_empty() {
        return if access == Access::Failed {
            TileState::Unknown
        } else {
            TileState::Unavailable
        };
    }
    if states.contains(&Raw::On) {
        TileState::On
    } else if states.contains(&Raw::Off) {
        TileState::Off
    } else if states.contains(&Raw::Disabled) {
        TileState::Disabled
    } else {
        TileState::Unknown
    }
}

/// Outcome of one SetStateAsync call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    DeniedUser,
    DeniedSystem,
    Failed,
}

/// Decide the error category after a toggle attempt, from the states
/// Windows reports afterwards — never from the target. None means the
/// target was reached on every adapter that can change. A failure
/// leaves the tile on the re-read state (the revert), with the reason.
pub fn settle(target_on: bool, outcomes: &[Outcome], after: &[Raw]) -> Option<&'static str> {
    let reached = if target_on {
        !after.is_empty() && after.iter().all(|s| *s == Raw::On)
    } else {
        !after.is_empty() && !after.contains(&Raw::On)
    };
    if reached {
        return None;
    }
    if outcomes.contains(&Outcome::DeniedUser) {
        return Some("denied-user");
    }
    if outcomes.contains(&Outcome::DeniedSystem) {
        return Some("denied-system");
    }
    if after.contains(&Raw::Disabled) {
        return Some("disabled");
    }
    let progressed = if target_on {
        after.contains(&Raw::On)
    } else {
        after.contains(&Raw::Off)
    };
    if progressed {
        Some("partial")
    } else {
        Some("failed")
    }
}

enum Cmd {
    /// Tools tab opened: request access only if never asked.
    Refresh,
    /// Explicit tile click: may re-request after a denial.
    Set(Kind, bool),
    /// StateChanged from Windows: re-read, never request access.
    Wake,
    Quit,
}

#[derive(Default)]
pub struct Radios {
    tx: Mutex<Option<SyncSender<Cmd>>>,
    /// Queued-or-running toggle per kind. Set by the command, cleared
    /// by the worker when the toggle settles, so a second click while
    /// the first is still queued behind the other radio is dropped
    /// instead of flipping the radio back afterwards.
    pending: Arc<Mutex<[bool; 2]>>,
}

fn send(radios: &Radios, cmd: Cmd) -> bool {
    if let Ok(slot) = radios.tx.lock() {
        if let Some(tx) = slot.as_ref() {
            return tx.try_send(cmd).is_ok();
        }
    }
    false
}

fn allowed(window: &WebviewWindow) -> bool {
    window.label() == "notch"
}

#[tauri::command]
pub fn radio_refresh(window: WebviewWindow, radios: State<'_, Radios>) {
    if allowed(&window) {
        send(&radios, Cmd::Refresh);
    }
}

#[tauri::command]
pub fn radio_set(window: WebviewWindow, radios: State<'_, Radios>, kind: String, on: bool) {
    if allowed(&window) {
        if let Some(kind) = Kind::parse(&kind) {
            let claimed = radios
                .pending
                .lock()
                .map(|mut p| {
                    if p[kind.idx()] {
                        false
                    } else {
                        p[kind.idx()] = true;
                        true
                    }
                })
                .unwrap_or(false);
            if claimed && !send(&radios, Cmd::Set(kind, on)) {
                // Queue full / worker gone: release the claim so the
                // tile is not dead for the rest of the session.
                if let Ok(mut p) = radios.pending.lock() {
                    p[kind.idx()] = false;
                }
            }
        }
    }
}

/// Spawn the parked worker. It blocks on its channel and asks Windows
/// for nothing until the first Refresh/Set arrives.
pub fn start(app: AppHandle, radios: &Radios) {
    // Bounded: Wake bursts from StateChanged must not queue behind a
    // toggle; a dropped Wake is covered by the toggle's own re-read.
    let (tx, rx) = sync_channel::<Cmd>(16);
    let wake = tx.clone();
    if let Ok(mut slot) = radios.tx.lock() {
        *slot = Some(tx);
    }
    let pending = Arc::clone(&radios.pending);
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut worker = Worker {
            app,
            wake,
            pending,
            access: None,
            radios: Vec::new(),
            busy: [false, false],
            errors: [None, None],
            last: None,
        };
        while let Ok(cmd) = rx.recv() {
            match cmd {
                Cmd::Refresh => worker.refresh(false),
                Cmd::Set(kind, on) => {
                    worker.set(kind, on);
                    if let Ok(mut p) = worker.pending.lock() {
                        p[kind.idx()] = false;
                    }
                }
                Cmd::Wake => worker.wake(),
                Cmd::Quit => break,
            }
        }
        worker.drop_radios();
    });
}

/// Ask the worker to exit. Never joins: a SetStateAsync already in
/// flight must not hold app exit hostage.
pub fn stop(radios: &Radios) {
    let _ = send(radios, Cmd::Quit);
}

struct Worker {
    app: AppHandle,
    wake: SyncSender<Cmd>,
    pending: Arc<Mutex<[bool; 2]>>,
    /// None = never asked. Cached after the first request so opening
    /// Tools again cannot re-prompt.
    access: Option<Access>,
    /// Live adapters with their StateChanged tokens, kept so external
    /// changes keep arriving between enumerations.
    radios: Vec<(Kind, Radio, i64)>,
    busy: [bool; 2],
    errors: [Option<&'static str>; 2],
    last: Option<RadioStatus>,
}

impl Worker {
    fn ensure_access(&mut self, explicit: bool) -> Access {
        match self.access {
            Some(Access::Allowed) => Access::Allowed,
            // A denial is only re-asked on an explicit tile click,
            // never on refresh: no prompt loops.
            Some(a) if !explicit => a,
            _ => {
                let access = match Radio::RequestAccessAsync().and_then(|op| op.join()) {
                    Ok(s) if s == RadioAccessStatus::Allowed => Access::Allowed,
                    Ok(s) if s == RadioAccessStatus::DeniedByUser => Access::DeniedUser,
                    Ok(s) if s == RadioAccessStatus::DeniedBySystem => Access::DeniedSystem,
                    Ok(_) => Access::Failed,
                    Err(_) => Access::Failed,
                };
                if access != Access::Allowed {
                    crate::crash::warn(&format!("radio access {}", access_name(access)));
                }
                self.access = Some(access);
                access
            }
        }
    }

    fn refresh(&mut self, explicit: bool) {
        let access = self.ensure_access(explicit);
        if access == Access::Allowed {
            self.enumerate();
        } else if access == Access::Failed {
            // Otherwise the tile would sit on "Checking…" forever; an
            // explicit click retries the request.
            for i in 0..2 {
                if !self.busy[i] {
                    self.errors[i] = Some("failed");
                }
            }
        }
        self.publish(true);
    }

    fn wake(&mut self) {
        // External change: re-read only. If access was never granted
        // there are no radios to hear from, so this is unreachable
        // until Allowed; the guard keeps that true by construction.
        if self.access != Some(Access::Allowed) {
            return;
        }
        let before = self.last.clone();
        self.enumerate();
        // An error clears only when the real state moved under it
        // (user fixed it in Quick Settings). The Wake our own toggle
        // triggers lands after its final publish with the same state,
        // so it must not wipe the error that publish just showed.
        let now = self.snapshot();
        if let Some(prev) = before {
            for (i, (old, new)) in [(prev.wifi, now.wifi), (prev.bluetooth, now.bluetooth)]
                .into_iter()
                .enumerate()
            {
                if (old.state, old.count, old.on_count) != (new.state, new.count, new.on_count) {
                    self.errors[i] = None;
                }
            }
        }
        self.publish(false);
    }

    fn set(&mut self, kind: Kind, on: bool) {
        let i = kind.idx();
        if self.busy[i] {
            return; // double-click guard; the UI disables too
        }
        self.busy[i] = true;
        self.errors[i] = None;
        // Busy publish keeps the current real state: spinner, no fake On.
        self.publish(true);

        let access = self.ensure_access(true);
        if access != Access::Allowed {
            self.errors[i] = Some(match access {
                Access::DeniedUser => "denied-user",
                Access::DeniedSystem => "denied-system",
                _ => "failed",
            });
            self.busy[i] = false;
            self.publish(true);
            return;
        }

        self.enumerate();
        let target = if on { Raw::On } else { Raw::Off };
        let mut outcomes = Vec::new();
        for (k, radio, _) in &self.radios {
            if *k != kind {
                continue;
            }
            let state = raw_state(radio);
            // Disabled cannot change programmatically (hardware switch
            // / airplane mode); settle() reports it instead of asking.
            if state == target || state == Raw::Disabled {
                continue;
            }
            let want = if on { RadioState::On } else { RadioState::Off };
            outcomes.push(match radio.SetStateAsync(want).and_then(|op| op.join()) {
                Ok(s) if s == RadioAccessStatus::Allowed => Outcome::Allowed,
                Ok(s) if s == RadioAccessStatus::DeniedByUser => Outcome::DeniedUser,
                Ok(s) if s == RadioAccessStatus::DeniedBySystem => Outcome::DeniedSystem,
                Ok(_) => Outcome::Failed,
                Err(_) => Outcome::Failed,
            });
        }

        // Re-read: the tile settles on what Windows says now, which is
        // also the revert when the change was refused.
        self.enumerate();
        let after: Vec<Raw> = self
            .radios
            .iter()
            .filter(|(k, _, _)| *k == kind)
            .map(|(_, r, _)| raw_state(r))
            .collect();
        self.errors[i] = if after.is_empty() {
            None // Unavailable tile text explains itself.
        } else {
            settle(on, &outcomes, &after)
        };
        if let Some(err) = self.errors[i] {
            crate::crash::warn(&format!("radio set {} {}", kind.name(), err));
        }
        self.busy[i] = false;
        self.publish(true);
    }

    /// Replace the adapter list and its StateChanged registrations.
    /// A failed enumeration keeps the previous list: last known state
    /// plus external-change events beats blanking the tiles.
    fn enumerate(&mut self) {
        let list = match Radio::GetRadiosAsync().and_then(|op| op.join()) {
            Ok(list) => list,
            Err(_) => {
                crate::crash::warn("radio enumerate failed");
                return;
            }
        };
        let mut next: Vec<(Kind, Radio, i64)> = Vec::new();
        if let Ok(n) = list.Size() {
            for idx in 0..n {
                let Ok(radio) = list.GetAt(idx) else { continue };
                let kind = match radio.Kind() {
                    Ok(k) if k == RadioKind::WiFi => Kind::Wifi,
                    Ok(k) if k == RadioKind::Bluetooth => Kind::Bluetooth,
                    _ => continue, // mobile broadband, FM, other: not ours
                };
                let wake = self.wake.clone();
                let token = radio
                    .StateChanged(&TypedEventHandler::new(move |_, _| {
                        let _ = wake.try_send(Cmd::Wake);
                        Ok(())
                    }))
                    .unwrap_or(0);
                next.push((kind, radio, token));
            }
        }
        self.drop_radios();
        self.radios = next;
    }

    fn drop_radios(&mut self) {
        for (_, radio, token) in self.radios.drain(..) {
            if token != 0 {
                let _ = radio.RemoveStateChanged(token);
            }
        }
    }

    fn snapshot(&self) -> RadioStatus {
        let access = self.access.unwrap_or(Access::Failed);
        let tile = |kind: Kind| {
            let states: Vec<Raw> = self
                .radios
                .iter()
                .filter(|(k, _, _)| *k == kind)
                .map(|(_, r, _)| raw_state(r))
                .collect();
            // Before the first request the honest tile is Unknown,
            // not Blocked/Unavailable.
            let state = if self.access.is_none() {
                TileState::Unknown
            } else {
                aggregate(access, &states)
            };
            Tile {
                state,
                count: states.len() as u32,
                on_count: states.iter().filter(|s| **s == Raw::On).count() as u32,
                busy: self.busy[kind.idx()],
                error: self.errors[kind.idx()],
            }
        };
        RadioStatus { wifi: tile(Kind::Wifi), bluetooth: tile(Kind::Bluetooth) }
    }

    fn publish(&mut self, force: bool) {
        let status = self.snapshot();
        if !force && self.last.as_ref() == Some(&status) {
            return;
        }
        self.last = Some(status.clone());
        let _ = self.app.emit_to("notch", "radios", status);
    }
}

fn raw_state(radio: &Radio) -> Raw {
    match radio.State() {
        Ok(s) if s == RadioState::On => Raw::On,
        Ok(s) if s == RadioState::Off => Raw::Off,
        Ok(s) if s == RadioState::Disabled => Raw::Disabled,
        _ => Raw::Unknown,
    }
}

fn access_name(access: Access) -> &'static str {
    match access {
        Access::Allowed => "allowed",
        Access::DeniedUser => "denied-user",
        Access::DeniedSystem => "denied-system",
        Access::Failed => "failed",
    }
}

impl Default for RadioStatus {
    fn default() -> Self {
        RadioStatus { wifi: Tile::unknown(), bluetooth: Tile::unknown() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_single_and_missing() {
        assert_eq!(aggregate(Access::Allowed, &[Raw::On]), TileState::On);
        assert_eq!(aggregate(Access::Allowed, &[Raw::Off]), TileState::Off);
        assert_eq!(aggregate(Access::Allowed, &[Raw::Disabled]), TileState::Disabled);
        assert_eq!(aggregate(Access::Allowed, &[Raw::Unknown]), TileState::Unknown);
        assert_eq!(aggregate(Access::Allowed, &[]), TileState::Unavailable);
        assert_eq!(aggregate(Access::Failed, &[]), TileState::Unknown);
    }

    #[test]
    fn aggregate_multi_adapter() {
        // Any On reads On; on_count (snapshot) keeps partial honest.
        assert_eq!(aggregate(Access::Allowed, &[Raw::On, Raw::Off]), TileState::On);
        assert_eq!(aggregate(Access::Allowed, &[Raw::Off, Raw::Disabled]), TileState::Off);
        assert_eq!(
            aggregate(Access::Allowed, &[Raw::Disabled, Raw::Unknown]),
            TileState::Disabled
        );
    }

    #[test]
    fn aggregate_denied_blocks_regardless() {
        assert_eq!(aggregate(Access::DeniedUser, &[Raw::On]), TileState::Blocked);
        assert_eq!(aggregate(Access::DeniedSystem, &[]), TileState::Blocked);
    }

    #[test]
    fn settle_reached_is_clean() {
        assert_eq!(settle(true, &[Outcome::Allowed], &[Raw::On]), None);
        assert_eq!(settle(false, &[Outcome::Allowed], &[Raw::Off]), None);
        // Already there: no attempts needed, still clean.
        assert_eq!(settle(true, &[], &[Raw::On, Raw::On]), None);
        // Turning off with a disabled adapter present is reached.
        assert_eq!(settle(false, &[Outcome::Allowed], &[Raw::Off, Raw::Disabled]), None);
    }

    #[test]
    fn settle_failure_reverts_with_reason() {
        // Refused: after-state is still Off, so the tile reverts to Off.
        assert_eq!(
            settle(true, &[Outcome::DeniedUser], &[Raw::Off]),
            Some("denied-user")
        );
        assert_eq!(
            settle(true, &[Outcome::DeniedSystem], &[Raw::Off]),
            Some("denied-system")
        );
        assert_eq!(settle(true, &[Outcome::Failed], &[Raw::Off]), Some("failed"));
        // Airplane mode / kill switch: Disabled, never fake On.
        assert_eq!(settle(true, &[], &[Raw::Disabled]), Some("disabled"));
        assert_eq!(
            settle(true, &[Outcome::Allowed], &[Raw::On, Raw::Disabled]),
            Some("disabled")
        );
    }

    #[test]
    fn settle_partial_is_honest() {
        assert_eq!(
            settle(true, &[Outcome::Allowed, Outcome::Failed], &[Raw::On, Raw::Off]),
            Some("partial")
        );
        assert_eq!(
            settle(false, &[Outcome::Allowed, Outcome::Failed], &[Raw::Off, Raw::On]),
            Some("partial")
        );
        // Denial outranks partial: it tells the user where to fix it.
        assert_eq!(
            settle(true, &[Outcome::Allowed, Outcome::DeniedUser], &[Raw::On, Raw::Off]),
            Some("denied-user")
        );
    }
}
