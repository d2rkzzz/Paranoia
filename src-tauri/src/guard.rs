//! ShellGuard: the out-of-process taskbar watchdog that must exist
//! before any Dock UI. Hiding the Windows taskbar from inside the
//! main process would strand it hidden whenever Paranoia is killed,
//! crashes or is force-closed, because in-process exit handlers
//! never run then. So the hide lives in a second process: Paranoia
//! re-invokes its own exe with `--shell-guard`, and that process
//! owns the hidden taskbar until one of these ends it:
//!
//! - the parent Paranoia process dies for any reason (PID wait),
//! - Ctrl+Alt+Shift+T, registered by the guard itself so recovery
//!   works even when the main process is hung,
//! - the restore event the main process signals on toggle/exit.
//!
//! Every exit path restores the taskbar first. A state file records
//! the original taskbar state before hiding; if the guard itself is
//! killed, the next Paranoia start finds the stale file, sees the
//! guard pid is dead, and restores from it (stale sweep).
//!
//! No Dock UI yet: the only trigger is a Developer-mode hotkey
//! (Ctrl+Alt+Shift+G, rebindable in Shortcuts) so the kill tests can
//! run on a real machine before anything depends on this. A
//! separate paranoia-guard.exe is a packaging step for later; it
//! needs a CI workflow change, while self-invocation ships in the
//! installer and portable zip today with zero packaging changes.
//!
//! Mechanism (own code, standard Win32): record ABM_GETSTATE +
//! visibility of Shell_TrayWnd / Shell_SecondaryTrayWnd, set
//! ABS_AUTOHIDE so the work area expands, then ShowWindow(SW_HIDE).
//! Restore is the exact inverse. No tray hosting, no shell
//! spoofing, no injection.

use std::path::{Path, PathBuf};

/// What the guard recorded before hiding, persisted so a later
/// process can restore even if the guard was killed.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GuardState {
    pub parent_pid: u32,
    pub guard_pid: u32,
    /// ABM_GETSTATE flags of the primary taskbar before hiding.
    pub abm_state: u32,
    pub primary_was_visible: bool,
    pub secondary_was_visible: bool,
    /// False when Ctrl+Alt+Shift+T was already owned by another app:
    /// the main process reads this and tells the user, instead of
    /// the rescue shortcut silently not existing. Old state files
    /// predate the field and read as true.
    #[serde(default = "default_true")]
    pub hotkey_ok: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuardArgs {
    pub parent_pid: u32,
    pub state_path: PathBuf,
}

/// Parse `--shell-guard --parent-pid <pid> --state <path>`.
/// Anything malformed returns None and the app starts normally:
/// a broken guard invocation must never break Paranoia itself.
pub fn parse_args<I: Iterator<Item = String>>(args: I) -> Option<GuardArgs> {
    let args: Vec<String> = args.collect();
    if !args.iter().any(|a| a == "--shell-guard") {
        return None;
    }
    let mut parent_pid = None;
    let mut state_path = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--parent-pid" => {
                parent_pid = args.get(i + 1).and_then(|v| v.parse::<u32>().ok());
                i += 1;
            }
            "--state" => {
                state_path = args.get(i + 1).map(PathBuf::from);
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    match (parent_pid, state_path) {
        (Some(parent_pid), Some(state_path)) if parent_pid != 0 => {
            Some(GuardArgs { parent_pid, state_path })
        }
        _ => None,
    }
}

/// What a starting Paranoia should do about a leftover state file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sweep {
    /// No state file: taskbar was never hidden by us.
    None,
    /// A live guard owns the hidden taskbar; it restores itself.
    Leave,
    /// Guard is dead: the taskbar may be stranded hidden. Restore
    /// from the recorded state and clear the file.
    RestoreAndClear,
}

pub fn sweep_decision(state: Option<&GuardState>, guard_alive: bool) -> Sweep {
    match state {
        None => Sweep::None,
        Some(_) if guard_alive => Sweep::Leave,
        Some(_) => Sweep::RestoreAndClear,
    }
}

/// What the Developer-mode toggle hotkey should do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Toggle {
    Spawn,
    SignalRestore,
    /// Stale file from a dead guard: restore first, then spawn.
    SweepThenSpawn,
}

pub fn toggle_decision(state: Option<&GuardState>, guard_alive: bool) -> Toggle {
    match sweep_decision(state, guard_alive) {
        Sweep::None => Toggle::Spawn,
        Sweep::Leave => Toggle::SignalRestore,
        Sweep::RestoreAndClear => Toggle::SweepThenSpawn,
    }
}

fn state_path(app: &tauri::AppHandle) -> PathBuf {
    crate::portable::data_dir(app).join("shell-guard.json")
}

/// Marker the guard leaves on an intentional restore (rescue hotkey,
/// installer/Chocolatey fixed event, toggle). The Dock watchdog must
/// not treat that exit like a killed guard and re-hide the taskbar.
/// spawn_guard clears it, so a killed guard leaves no marker and the
/// watchdog still respawns it.
fn restored_marker_path(state_path: &Path) -> PathBuf {
    state_path.with_file_name("shell-guard-restored")
}

pub fn take_intentional_restore(app: &tauri::AppHandle) -> bool {
    std::fs::remove_file(restored_marker_path(&state_path(app))).is_ok()
}

/// Missing vs corrupt matters: a torn state file (power loss after
/// hiding) must still trigger a restore, not read as "never hidden".
enum StateRead {
    Missing,
    Valid(GuardState),
    Corrupt,
}

fn read_state_full(path: &Path) -> StateRead {
    match std::fs::read_to_string(path) {
        Err(_) => StateRead::Missing,
        Ok(raw) => match serde_json::from_str(&raw) {
            Ok(state) => StateRead::Valid(state),
            Err(_) => StateRead::Corrupt,
        },
    }
}

fn read_state(path: &Path) -> Option<GuardState> {
    match read_state_full(path) {
        StateRead::Valid(state) => Some(state),
        _ => None,
    }
}

/// Fallback restore for a corrupt state file: show every tray and
/// clear autohide. The user's exact flags are lost, but a visible
/// taskbar beats a permanently hidden one.
fn default_state() -> GuardState {
    GuardState {
        parent_pid: 0,
        guard_pid: 0,
        abm_state: 0,
        primary_was_visible: true,
        secondary_was_visible: true,
        hotkey_ok: true,
    }
}

fn write_state(path: &Path, state: &GuardState) -> bool {
    // Atomic-ish: write beside, then rename over. A torn state file
    // would make the stale sweep blind, so never write in place.
    let Some(parent) = path.parent() else { return false };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    // Per-process tmp: two racing guards must not share one file.
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    let Ok(raw) = serde_json::to_string(state) else { return false };
    // Sync before rename: NTFS can commit the rename before the data
    // pages flush on power loss, leaving a 0-byte state file while
    // autohide is already persisted.
    let synced = std::fs::File::create(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(raw.as_bytes())?;
        f.sync_all()
    });
    if synced.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    let ok = std::fs::rename(&tmp, path).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}

/// Entry point checked before Tauri starts. Returns true when this
/// process is the guard and has finished (caller exits).
pub fn maybe_run_guard() -> bool {
    let Some(args) = parse_args(std::env::args().skip(1)) else {
        return false;
    };
    run_guard(&args);
    true
}

/// Developer-mode toggle: hide the taskbar under a fresh guard, or
/// ask the running guard to restore it. Never runs outside
/// Developer mode until the Dock exists.
pub fn toggle(app: &tauri::AppHandle) {
    if !crate::export::developer_mode(app) {
        return;
    }
    let path = state_path(app);
    if matches!(read_state_full(&path), StateRead::Corrupt) {
        if restore_taskbar(&default_state()) {
            let _ = std::fs::remove_file(&path);
        }
        spawn_guard(&path);
        return;
    }
    let state = read_state(&path);
    let alive = state.as_ref().map(|s| guard_process_alive(s.guard_pid)).unwrap_or(false);
    match toggle_decision(state.as_ref(), alive) {
        Toggle::SignalRestore => {
            if let Some(s) = &state {
                signal_restore(s.parent_pid);
            }
        }
        Toggle::SweepThenSpawn => {
            // Only spawn over a restored taskbar; if Explorer is
            // absent the state file stays for the next sweep.
            if state.as_ref().map(restore_taskbar).unwrap_or(true) {
                let _ = std::fs::remove_file(&path);
                spawn_guard(&path);
            }
        }
        Toggle::Spawn => spawn_guard(&path),
    }
}

/// Dock integration: enabled = a guard owns the hidden taskbar,
/// disabled = restore it. Unlike the dev toggle this is the real
/// product switch, so no Developer-mode gate.
pub fn set_enabled(app: &tauri::AppHandle, enabled: bool) {
    let path = state_path(app);
    if matches!(read_state_full(&path), StateRead::Corrupt) {
        if restore_taskbar(&default_state()) {
            let _ = std::fs::remove_file(&path);
        }
        if enabled {
            spawn_guard(&path);
        }
        return;
    }
    let state = read_state(&path);
    let alive = state.as_ref().map(|s| guard_process_alive(s.guard_pid)).unwrap_or(false);
    match (enabled, toggle_decision(state.as_ref(), alive)) {
        (true, Toggle::SignalRestore) => {} // already hidden under a live guard
        (true, Toggle::SweepThenSpawn) => {
            if state.as_ref().map(restore_taskbar).unwrap_or(true) {
                let _ = std::fs::remove_file(&path);
                spawn_guard(&path);
            }
        }
        (true, Toggle::Spawn) => spawn_guard(&path),
        (false, Toggle::SignalRestore) => {
            if let Some(s) = &state { signal_restore(s.parent_pid); }
        }
        (false, Toggle::SweepThenSpawn) => {
            if state.as_ref().map(restore_taskbar).unwrap_or(true) {
                let _ = std::fs::remove_file(&path);
            }
        }
        (false, Toggle::Spawn) => {}
    }
}

/// Live guard state, if a guard process is actually running.
/// The Dock watchdog/reconciler confirm against this, not against
/// having merely spawned or signalled something.
pub fn running_state(app: &tauri::AppHandle) -> Option<GuardState> {
    let state = read_state(&state_path(app))?;
    guard_process_alive(state.guard_pid).then_some(state)
}

/// Startup stale sweep: a previous guard that was killed leaves the
/// taskbar hidden and this file behind. Restore and clear it. A
/// live guard is left alone; it restores on its own.
pub fn sweep_stale(app: &tauri::AppHandle) {
    let path = state_path(app);
    if matches!(read_state_full(&path), StateRead::Corrupt) {
        if restore_taskbar(&default_state()) {
            let _ = std::fs::remove_file(&path);
        }
        return;
    }
    let state = read_state(&path);
    let alive = state.as_ref().map(|s| guard_process_alive(s.guard_pid)).unwrap_or(false);
    if sweep_decision(state.as_ref(), alive) == Sweep::RestoreAndClear
        && state.as_ref().map(restore_taskbar).unwrap_or(true)
    {
        let _ = std::fs::remove_file(&path);
    }
}

/// Ask our own guard (if any) to restore now. Called on clean exit;
/// the PID wait covers every unclean one.
pub fn signal_own_restore() {
    signal_restore(std::process::id());
    signal_fixed_restore();
}

/// Fixed-name restore event (no pid) so the NSIS installer,
/// Chocolatey scripts and the in-app updater can ask the guard to
/// restore before Paranoia.exe is replaced or removed. The guard
/// waits on it alongside the per-parent event.
pub const FIXED_RESTORE_EVENT: &str = "Local\\ParanoiaShellGuardRestore";

#[cfg(not(windows))]
fn signal_fixed_restore() {}

/// Restore the taskbar and wait (max ~2s) for the guard to exit.
/// Called before an update replaces Paranoia.exe: a force-killed
/// guard never runs its restore, stranding the taskbar hidden.
#[tauri::command]
pub fn guard_restore_wait(window: tauri::WebviewWindow, app: tauri::AppHandle) -> bool {
    if !matches!(window.label(), "notch" | "settings" | "dock") {
        return false;
    }
    // Wanted off first, or the Dock watchdog would respawn the
    // guard mid-update and strand the taskbar hidden.
    crate::dock::guard_wanted_off(&app);
    signal_own_restore();
    let path = state_path(&app);
    for _ in 0..20 {
        match read_state(&path) {
            None => return true,
            Some(s) if !guard_process_alive(s.guard_pid) => return true,
            _ => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    false
}

fn spawn_guard(state_path: &Path) {
    let _ = std::fs::remove_file(restored_marker_path(state_path));
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--shell-guard")
        .arg("--parent-pid")
        .arg(std::process::id().to_string())
        .arg("--state")
        .arg(state_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the guard is invisible by design.
        cmd.creation_flags(0x0800_0000);
    }
    // Detached on purpose: the guard must outlive a killed parent
    // long enough to restore the taskbar. It exits by itself.
    let _ = cmd.spawn();
}

fn restore_event_name(parent_pid: u32) -> String {
    format!("Local\\ParanoiaShellGuardRestore-{parent_pid}")
}

// ---- Win32 side -------------------------------------------------

#[cfg(not(windows))]
fn run_guard(_args: &GuardArgs) {}
#[cfg(not(windows))]
fn guard_process_alive(_pid: u32) -> bool {
    false
}
#[cfg(not(windows))]
fn restore_taskbar(_state: &GuardState) -> bool {
    true
}
#[cfg(not(windows))]
fn signal_restore(_parent_pid: u32) {}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// True only for a live process whose image is this exe, so a
/// recycled pid belonging to some other app never reads as a guard.
#[cfg(windows)]
fn guard_process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 || pid == std::process::id() {
        // A recycled guard pid can land on the new main process;
        // we are never our own guard.
        return false;
    }
    unsafe {
        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        // STILL_ACTIVE
        let running = GetExitCodeProcess(proc, &mut code).is_ok() && code == 259;
        let mut ours = false;
        if running {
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
                if let Ok(exe) = std::env::current_exe() {
                    ours = path.eq_ignore_ascii_case(&exe.to_string_lossy());
                }
            }
        }
        let _ = CloseHandle(proc);
        running && ours
    }
}

#[cfg(windows)]
fn signal_restore(parent_pid: u32) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    let name = wide(&restore_event_name(parent_pid));
    unsafe {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
}

#[cfg(windows)]
fn signal_fixed_restore() {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    let name = wide(FIXED_RESTORE_EVENT);
    unsafe {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        CreateEventW, OpenProcess, INFINITE, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    };
    use windows::Win32::UI::Shell::{SHAppBarMessage, APPBARDATA};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW,
        FindWindowW, IsWindowVisible, KillTimer, MsgWaitForMultipleObjects, PeekMessageW,
        RegisterClassW, RegisterWindowMessageW, SetTimer, ShowWindow, TranslateMessage, MSG,
        PM_REMOVE, QS_ALLINPUT, SW_HIDE, SW_SHOW, WM_ENDSESSION, WM_HOTKEY, WM_TIMER, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    // SHAppBarMessage codes / state flags (shellapi.h).
    const ABM_GETSTATE: u32 = 0x4;
    const ABM_SETSTATE: u32 = 0xA;
    const ABS_AUTOHIDE: u32 = 0x1;
    const HOTKEY_ID: i32 = 1;
    const VK_T: u32 = 0x54;
    const REHIDE_TIMER: usize = 1;

    /// (primary, secondaries): index-based branching once applied
    /// the primary's recorded state to a secondary tray when the
    /// primary was transiently missing.
    fn trays() -> (Option<HWND>, Vec<HWND>) {
        let mut primary = None;
        let mut secondaries = Vec::new();
        unsafe {
            let name = wide("Shell_TrayWnd");
            if let Ok(hwnd) = FindWindowW(PCWSTR(name.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    primary = Some(hwnd);
                }
            }
            let secondary = wide("Shell_SecondaryTrayWnd");
            let mut after: Option<HWND> = None;
            loop {
                match FindWindowExW(None, after, PCWSTR(secondary.as_ptr()), PCWSTR::null()) {
                    Ok(hwnd) if !hwnd.0.is_null() => {
                        secondaries.push(hwnd);
                        after = Some(hwnd);
                    }
                    _ => break,
                }
            }
        }
        (primary, secondaries)
    }

    fn all_trays() -> Vec<HWND> {
        let (primary, secondaries) = trays();
        primary.into_iter().chain(secondaries).collect()
    }

    fn abm_state(hwnd: HWND) -> u32 {
        unsafe {
            let mut data = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                ..Default::default()
            };
            SHAppBarMessage(ABM_GETSTATE, &mut data) as u32
        }
    }

    fn abm_set_state(hwnd: HWND, state: u32) {
        unsafe {
            let mut data = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                lParam: LPARAM(state as isize),
                ..Default::default()
            };
            SHAppBarMessage(ABM_SETSTATE, &mut data);
        }
    }

    /// Record the original state, persist it, then hide. Returns
    /// None without touching anything when there is no taskbar or
    /// the state file cannot be written: hiding without a recorded
    /// way back is the one thing this module must never do.
    pub fn hide_taskbar(parent_pid: u32, state_path: &Path) -> Option<GuardState> {
        let (primary, secondaries) = trays();
        let primary = primary?;
        let all: Vec<HWND> = std::iter::once(primary).chain(secondaries.iter().copied()).collect();
        let state = GuardState {
            parent_pid,
            guard_pid: std::process::id(),
            abm_state: abm_state(primary),
            primary_was_visible: unsafe { IsWindowVisible(primary).as_bool() },
            secondary_was_visible: secondaries
                .iter()
                .any(|h| unsafe { IsWindowVisible(*h).as_bool() }),
            hotkey_ok: true,
        };
        if !write_state(state_path, &state) {
            return None;
        }
        hide_windows(&all);
        Some(state)
    }

    fn hide_windows(all: &[HWND]) {
        for hwnd in all {
            // Autohide first so the work area expands to full
            // screen, then hide the window itself.
            abm_set_state(*hwnd, ABS_AUTOHIDE);
            unsafe {
                let _ = ShowWindow(*hwnd, SW_HIDE);
            }
        }
    }

    /// Explorer restarted and made fresh, visible taskbars while we
    /// own the hidden state: hide the new ones too.
    pub fn rehide() {
        hide_windows(&all_trays());
    }

    /// Restore, returning whether the primary taskbar was found.
    /// Always SW_SHOW: recorded invisibility can be stale (a second
    /// monitor plugged in while hidden, or the primary covered by a
    /// fullscreen app at hide time), and SW_HIDE here stranded that
    /// taskbar hidden. Autohide flags still restore exactly, so an
    /// autohide user's taskbar stays autohide.
    pub fn restore(state: &GuardState) -> bool {
        let (primary, secondaries) = trays();
        for hwnd in primary.iter().chain(secondaries.iter()) {
            unsafe {
                let _ = ShowWindow(*hwnd, SW_SHOW);
            }
            abm_set_state(*hwnd, state.abm_state);
        }
        primary.is_some()
    }

    // Set by wndproc: Explorer's TaskbarCreated and WM_ENDSESSION
    // are SENT straight to the window procedure, never queued, so
    // looking for them in the PeekMessage drain missed both.
    static TASKBAR_CREATED: std::sync::atomic::AtomicU32 =
        std::sync::atomic::AtomicU32::new(0);
    static END_SESSION: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        use std::sync::atomic::Ordering;
        let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
        if taskbar_created != 0 && msg == taskbar_created {
            // Explorer made a fresh visible taskbar. Hide now and
            // once more shortly after, in case secondary trays
            // appear late.
            rehide();
            let _ = SetTimer(Some(hwnd), REHIDE_TIMER, 500, None);
            return LRESULT(0);
        }
        if msg == WM_TIMER && w.0 == REHIDE_TIMER {
            let _ = KillTimer(Some(hwnd), REHIDE_TIMER);
            rehide();
            return LRESULT(0);
        }
        if msg == WM_ENDSESSION && w.0 != 0 {
            // Shutdown/logoff: the wait loop restores before
            // Windows kills us, or autohide stays stuck when
            // autostart is off.
            END_SESSION.store(true, Ordering::Relaxed);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    pub fn run(args: &GuardArgs) {
        // Single-instance mutex before anything else: two guards
        // spawned in a double-tap race once both hid the taskbar,
        // the second recording the hidden state as "original" and
        // restoring to hidden forever. The loser exits untouched.
        let mutex = unsafe {
            use windows::Win32::Foundation::GetLastError;
            use windows::Win32::System::Threading::CreateMutexW;
            let name = wide("Local\\ParanoiaShellGuardMutex");
            match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
                Ok(h) => {
                    // ERROR_ALREADY_EXISTS
                    if GetLastError().0 == 183 {
                        let _ = CloseHandle(h);
                        return;
                    }
                    h
                }
                Err(_) => return,
            }
        };
        // Corrupt state from a power loss: restore to visible
        // before recording anything new.
        if matches!(read_state_full(&args.state_path), StateRead::Corrupt) {
            if restore(&default_state()) {
                let _ = std::fs::remove_file(&args.state_path);
            }
        }
        // Another live guard already owns the taskbar: do nothing.
        if let Some(old) = read_state(&args.state_path) {
            if old.guard_pid != std::process::id() && guard_process_alive(old.guard_pid) {
                unsafe { let _ = CloseHandle(mutex); }
                return;
            }
            // Stale file from a dead guard: put the taskbar back to
            // its recorded state before hiding it again, so the new
            // recording is the user's real state, not our hidden one.
            restore(&old);
            let _ = std::fs::remove_file(&args.state_path);
        }

        // Parent handle first: if the parent is already gone there
        // is nothing to guard and the taskbar stays untouched.
        let parent: HANDLE = unsafe {
            match OpenProcess(PROCESS_SYNCHRONIZE, false, args.parent_pid) {
                Ok(h) => h,
                Err(_) => {
                    unsafe { let _ = CloseHandle(mutex); }
                    return;
                }
            }
        };
        let event_name = wide(&restore_event_name(args.parent_pid));
        let restore_event: HANDLE = unsafe {
            match CreateEventW(None, true, false, PCWSTR(event_name.as_ptr())) {
                Ok(h) => h,
                Err(_) => {
                    let _ = CloseHandle(parent);
                    let _ = CloseHandle(mutex);
                    return;
                }
            }
        };
        // Fixed-name event for installer/updater restore signals.
        let fixed_name = wide(FIXED_RESTORE_EVENT);
        let fixed_event: HANDLE = unsafe {
            match CreateEventW(None, true, false, PCWSTR(fixed_name.as_ptr())) {
                Ok(h) => h,
                Err(_) => {
                    let _ = CloseHandle(restore_event);
                    let _ = CloseHandle(parent);
                    let _ = CloseHandle(mutex);
                    return;
                }
            }
        };

        let Some(state) = hide_taskbar(args.parent_pid, &args.state_path) else {
            unsafe {
                let _ = CloseHandle(fixed_event);
                let _ = CloseHandle(restore_event);
                let _ = CloseHandle(parent);
                let _ = CloseHandle(mutex);
            }
            return;
        };

        // Hidden top-level window: broadcast messages (TaskbarCreated
        // after an Explorer restart) are not delivered to
        // message-only windows. Never shown, tool + no-activate.
        let hwnd = unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                finish(&state, &args.state_path, parent, restore_event, fixed_event, mutex, None);
                return;
            };
            let hinstance = windows::Win32::Foundation::HINSTANCE(module.0);
            let class_name = wide("ParanoiaShellGuard");
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                finish(&state, &args.state_path, parent, restore_event, fixed_event, mutex, None);
                return;
            }
            match CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0, 0, 0, 0,
                None, None,
                Some(hinstance),
                None,
            ) {
                Ok(h) => h,
                Err(_) => {
                    finish(&state, &args.state_path, parent, restore_event, fixed_event, mutex, None);
                    return;
                }
            }
        };
        let taskbar_created = unsafe {
            let name = wide("TaskbarCreated");
            RegisterWindowMessageW(PCWSTR(name.as_ptr()))
        };
        TASKBAR_CREATED.store(taskbar_created, std::sync::atomic::Ordering::Relaxed);
        if taskbar_created != 0 {
            // Let the broadcast through UIPI if we run elevated.
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    ChangeWindowMessageFilterEx, MSGFLT_ALLOW,
                };
                let _ = ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None);
            }
        }
        // Recovery hotkey, owned by the guard so it works even when
        // the main process is hung. If another app owns the combo,
        // parent-death and toggle restore still cover recovery.
        let hotkey = unsafe {
            RegisterHotKey(
                Some(hwnd),
                HOTKEY_ID,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                VK_T,
            )
            .is_ok()
        };
        if !hotkey {
            // Another app owns the rescue combo. Record it where
            // the main process can see and tell the user.
            let mut recorded = state.clone();
            recorded.hotkey_ok = false;
            let _ = write_state(&args.state_path, &recorded);
        }

        // Block with zero idle wakeups until the parent dies, the
        // restore event fires, or a window message arrives.
        let handles = [parent, restore_event, fixed_event];
        'wait: loop {
            let waited = unsafe {
                MsgWaitForMultipleObjects(Some(&handles), false, 300, QS_ALLINPUT)
            };
            match waited.0 {
                // Tick: Explorer re-shows an autohide taskbar on
                // bottom-edge hover; hide it again at once.
                258 => {
                    if all_trays().iter().any(|h| unsafe { IsWindowVisible(*h).as_bool() }) {
                        rehide();
                    }
                }
                // Parent died or restore was signalled.
                0 | 1 | 2 => break 'wait,
                // Messages are queued: drain them.
                3 => unsafe {
                    let mut msg = MSG::default();
                    // PeekMessage also delivers sent messages to
                    // wndproc (TaskbarCreated, WM_ENDSESSION);
                    // queued ones dispatch there too. Only the
                    // hotkey is handled here.
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        if msg.message == WM_HOTKEY && msg.wParam.0 == HOTKEY_ID as usize {
                            break 'wait;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    if END_SESSION.load(std::sync::atomic::Ordering::Relaxed) {
                        break 'wait;
                    }
                },
                // WAIT_FAILED or anything unexpected: fail open by
                // restoring rather than holding the taskbar hostage.
                _ => break 'wait,
            }
        }

        if hotkey {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
            }
        }
        finish(&state, &args.state_path, parent, restore_event, fixed_event, mutex, Some(hwnd));
    }

    /// Every guard exit goes through here: taskbar back first,
    /// then state file and handles cleaned up.
    fn finish(
        state: &GuardState,
        state_path: &Path,
        parent: HANDLE,
        restore_event: HANDLE,
        fixed_event: HANDLE,
        mutex: HANDLE,
        hwnd: Option<HWND>,
    ) {
        // Explorer may be mid-restart with no Shell_TrayWnd: retry
        // briefly, and if it never appears keep the state file so
        // the next Paranoia start sweeps and restores autohide
        // instead of stranding it.
        let mut restored = restore(state);
        for _ in 0..15 {
            if restored {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            restored = restore(state);
        }
        if restored {
            let _ = std::fs::write(restored_marker_path(state_path), b"1");
            let _ = std::fs::remove_file(state_path);
        }
        unsafe {
            if let Some(hwnd) = hwnd {
                let _ = DestroyWindow(hwnd);
            }
            let _ = CloseHandle(fixed_event);
            let _ = CloseHandle(restore_event);
            let _ = CloseHandle(parent);
            let _ = CloseHandle(mutex);
        }
    }
}

#[cfg(windows)]
fn run_guard(args: &GuardArgs) {
    win::run(args);
}

#[cfg(windows)]
fn restore_taskbar(state: &GuardState) -> bool {
    win::restore(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> GuardState {
        GuardState {
            parent_pid: 100,
            guard_pid: 200,
            abm_state: 2,
            primary_was_visible: true,
            secondary_was_visible: false,
            hotkey_ok: true,
        }
    }

    #[test]
    fn parse_guard_args() {
        let ok = parse_args(
            ["--shell-guard", "--parent-pid", "1234", "--state", "C:\\data\\shell-guard.json"]
                .into_iter()
                .map(String::from),
        );
        assert_eq!(
            ok,
            Some(GuardArgs {
                parent_pid: 1234,
                state_path: PathBuf::from("C:\\data\\shell-guard.json"),
            })
        );
        // Normal app launch and malformed guard launches both fall
        // through to a normal start.
        assert_eq!(parse_args(["--autostart"].into_iter().map(String::from)), None);
        assert_eq!(parse_args(["--shell-guard"].into_iter().map(String::from)), None);
        assert_eq!(
            parse_args(
                ["--shell-guard", "--parent-pid", "0", "--state", "x"]
                    .into_iter()
                    .map(String::from)
            ),
            None
        );
        assert_eq!(
            parse_args(
                ["--shell-guard", "--parent-pid", "abc", "--state", "x"]
                    .into_iter()
                    .map(String::from)
            ),
            None
        );
    }

    #[test]
    fn sweep_and_toggle_decisions() {
        let s = state();
        assert_eq!(sweep_decision(None, false), Sweep::None);
        assert_eq!(sweep_decision(Some(&s), true), Sweep::Leave);
        assert_eq!(sweep_decision(Some(&s), false), Sweep::RestoreAndClear);
        assert_eq!(toggle_decision(None, false), Toggle::Spawn);
        assert_eq!(toggle_decision(Some(&s), true), Toggle::SignalRestore);
        assert_eq!(toggle_decision(Some(&s), false), Toggle::SweepThenSpawn);
    }

    #[test]
    fn state_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("paranoia-guard-test-{}", std::process::id()));
        let path = dir.join("shell-guard.json");
        let s = state();
        assert!(write_state(&path, &s));
        assert_eq!(read_state(&path), Some(s));
        // Torn content reads as corrupt (restore-to-visible), a
        // missing file as missing; neither panics.
        std::fs::write(&path, "{nope").unwrap();
        assert_eq!(read_state(&path), None);
        assert!(matches!(read_state_full(&path), StateRead::Corrupt));
        std::fs::write(&path, "").unwrap();
        assert!(matches!(read_state_full(&path), StateRead::Corrupt));
        let _ = std::fs::remove_file(&path);
        assert!(matches!(read_state_full(&path), StateRead::Missing));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_event_name_is_per_parent() {
        assert_ne!(restore_event_name(1), restore_event_name(2));
        assert!(restore_event_name(42).ends_with("-42"));
    }
}
