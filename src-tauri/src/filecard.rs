//! Screenshot / download live card (opt-in, off by default).
//!
//! When enabled, one watcher thread per folder (Screenshots first,
//! Downloads second) blocks in ReadDirectoryChangesW on an overlapped
//! request; idle cost is zero wakeups. A candidate file must settle
//! (same size + mtime across checks, openable share-read) before a card
//! is emitted, so half-written screenshots and in-progress downloads
//! never flash. Turning the setting off signals the stop event and the
//! threads close their own handles; off at startup means no thread at
//! all. File names go to the notch UI only, never to crash.log: every
//! log line here is a fixed code string with no name or path in it.

use std::{
    collections::{HashMap, HashSet},
    fs,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
            FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            Com::CoTaskMemFree,
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE},
        },
        UI::Shell::{SHGetKnownFolderPath, FOLDERID_Downloads, FOLDERID_Screenshots, KF_FLAG_DEFAULT},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Screenshot,
    Download,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Screenshot => "screenshot",
            Kind::Download => "download",
        }
    }
    fn dir_label(self) -> &'static str {
        match self {
            Kind::Screenshot => "Pictures / Screenshots",
            Kind::Download => "Downloads",
        }
    }
}

/// Fixed log lines only: kind + code, never a file name or path.
fn log_line(kind: Kind, code: &str) -> String {
    format!("filecard {} {code}", kind.as_str())
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FileCard {
    kind: &'static str,
    name: String,
    path: String,
    dir_label: &'static str,
    size: u64,
    ext: String,
    open_blocked: bool,
    thumb: Option<String>,
    at: u64,
}

struct Running {
    stop_event: isize,
    handles: Vec<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
pub struct FileCards {
    inner: Mutex<Option<Running>>,
    generation: AtomicU64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Read settings.fileCards (default off) and start/stop the watchers.
/// Called on startup and on every settings broadcast; idempotent, and
/// off means the threads are signalled and no new ones spawn.
pub fn apply_settings(app: &AppHandle, settings: &serde_json::Value) {
    let enabled = settings
        .get("fileCards")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if let Some(state) = app.try_state::<FileCards>() {
        set_enabled(app, &state, enabled);
    }
}

fn set_enabled(app: &AppHandle, state: &FileCards, enabled: bool) {
    let Ok(mut inner) = state.inner.lock() else { return };
    if enabled == inner.is_some() {
        return;
    }
    // Any toggle invalidates cards from the previous run of threads, so
    // a fast off/on cannot double-emit from a thread still exiting.
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    if !enabled {
        if let Some(running) = inner.take() {
            signal_stop(running.stop_event);
            // Join off-thread: this runs under the kv lock on a
            // settings write, and a watcher finishing a thumbnail
            // must not stall it. The joiner closes the stop event
            // once every watcher has exited and closed its handles.
            std::thread::spawn(move || {
                for h in running.handles {
                    let _ = h.join();
                }
                unsafe {
                    let _ = CloseHandle(stop_handle(running.stop_event));
                }
            });
        }
        return;
    }
    let stop_event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
        Ok(h) => h.0 as isize,
        Err(_) => {
            crate::crash::warn(&log_line(Kind::Screenshot, "stop-event-failed"));
            return;
        }
    };
    let mut handles = Vec::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    // Screenshots first, downloads second.
    for kind in [Kind::Screenshot, Kind::Download] {
        let Some(dir) = known_dir(kind) else { continue };
        let key = dir.to_string_lossy().to_lowercase();
        if !seen_dirs.insert(key) {
            continue; // same folder for both: one watcher, screenshot kind
        }
        let app = app.clone();
        handles.push(std::thread::spawn(move || {
            watch_dir(app, generation, kind, dir, stop_event);
        }));
    }
    if handles.is_empty() {
        signal_stop(stop_event);
        unsafe {
            let _ = CloseHandle(HANDLE(stop_event as *mut core::ffi::c_void));
        }
        return;
    }
    *inner = Some(Running { stop_event, handles });
}

/// App exit: signal and join so no watcher outlives the process state.
pub fn stop(state: &FileCards) {
    let running = state.inner.lock().ok().and_then(|mut g| g.take());
    if let Some(running) = running {
        state.generation.fetch_add(1, Ordering::SeqCst);
        signal_stop(running.stop_event);
        for h in running.handles {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(running.stop_event as *mut core::ffi::c_void));
        }
    }
}

fn signal_stop(stop_event: isize) {
    unsafe {
        let _ = SetEvent(HANDLE(stop_event as *mut core::ffi::c_void));
    }
}

fn stop_handle(stop_event: isize) -> HANDLE {
    HANDLE(stop_event as *mut core::ffi::c_void)
}

/// Known folder via SHGetKnownFolderPath, with the plain profile path
/// as fallback when the shell call fails.
fn known_dir(kind: Kind) -> Option<PathBuf> {
    let folder_id = match kind {
        Kind::Screenshot => &FOLDERID_Screenshots,
        Kind::Download => &FOLDERID_Downloads,
    };
    unsafe {
        if let Ok(pwstr) = SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None) {
            if !pwstr.0.is_null() {
                let mut len = 0usize;
                while len < 32_768 && *pwstr.0.add(len) != 0 {
                    len += 1;
                }
                let units = std::slice::from_raw_parts(pwstr.0, len);
                let path = String::from_utf16_lossy(units);
                CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
                if !path.is_empty() {
                    return Some(PathBuf::from(path));
                }
            }
        }
    }
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    Some(match kind {
        Kind::Screenshot => profile.join("Pictures").join("Screenshots"),
        Kind::Download => profile.join("Downloads"),
    })
}

/// Programs, scripts and shortcuts never open from a card: the card is
/// for the file that just landed, and a stray click must not run code.
/// Reveal stays available for everything. (The Shelf allows .lnk on
/// purpose; a download card does not.)
pub(crate) fn open_blocked(path: &str) -> bool {
    // Watcher paths are canonical (\\?\C:\...); the verbatim/device
    // prefix on a local drive or volume mount is not a UNC share,
    // so only a true share or a blocked extension refuses.
    if is_true_unc(path) {
        return true;
    }
    let plain = plain_path(Path::new(path));
    let judged = plain
        .strip_prefix(r"\\?\")
        .or_else(|| plain.strip_prefix(r"\\.\" ))
        .unwrap_or(&plain);
    crate::sys::open_refused(judged).is_some() || crate::sys::file_ext(judged) == "lnk"
}

/// Names that are never a finished file: browser partials, temp files,
/// dotfiles, Office lock files and shell bookkeeping.
fn ignored_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('.') || name.starts_with("~$") {
        return true;
    }
    let lower = name.to_lowercase();
    if matches!(lower.as_str(), "desktop.ini" | "thumbs.db" | "ehthumbs.db") {
        return true;
    }
    let ext = crate::sys::file_ext(name);
    matches!(
        ext.as_str(),
        "crdownload" | "part" | "partial" | "download" | "opdownload" | "tmp" | "temp"
            | "aria2" | "sdownload" | "bc!" | "!ut" | "filepart" | "incomplete" | "crx"
    ) || lower.ends_with(".crdownload")
        || lower.ends_with("!ut")
}

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

fn hidden_or_system(md: &fs::Metadata) -> bool {
    md.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

/// Pure settle state: a file is ready once size and mtime hold still
/// across repeated checks and it can be opened share-read. Any change
/// resets the count; a file still changing after the cap is dropped
/// rather than watched forever.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Settle {
    Waiting,
    Ready,
    GiveUp,
}

struct Candidate {
    size: u64,
    mtime_ms: u64,
    stable: u8,
    first_ms: u64,
}

const SETTLE_STABLE_CHECKS: u8 = 2;
const SETTLE_MIN_AGE_MS: u64 = 400;
const SETTLE_GIVE_UP_MS: u64 = 30 * 60 * 1000;
const MAX_CANDIDATES: usize = 64;

impl Candidate {
    fn new(size: u64, mtime_ms: u64, now: u64) -> Self {
        Candidate { size, mtime_ms, stable: 0, first_ms: now }
    }
    fn observe(&mut self, size: u64, mtime_ms: u64, now: u64, readable: bool) -> Settle {
        if now.saturating_sub(self.first_ms) > SETTLE_GIVE_UP_MS {
            return Settle::GiveUp;
        }
        if size != self.size || mtime_ms != self.mtime_ms {
            self.size = size;
            self.mtime_ms = mtime_ms;
            self.stable = 0;
            return Settle::Waiting;
        }
        if !readable {
            self.stable = 0;
            return Settle::Waiting;
        }
        self.stable = self.stable.saturating_add(1);
        if self.stable >= SETTLE_STABLE_CHECKS && now.saturating_sub(self.first_ms) >= SETTLE_MIN_AGE_MS {
            Settle::Ready
        } else {
            Settle::Waiting
        }
    }
}

fn mtime_ms(md: &fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Share-read probe: opening with full sharing succeeds while another
/// app still holds the file for writing, and fails only when the
/// writer locked it exclusively (still being produced).
fn share_readable(path: &Path) -> bool {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2 | 0x4) // FILE_SHARE_READ | WRITE | DELETE
        .open(path)
        .is_ok()
}

fn suppressed(app: &AppHandle) -> bool {
    crate::sysevents::locked_or_display_off()
        || crate::notch::is_hidden(app)
        || crate::notch::foreground_fullscreen(app)
}

fn emit_card(app: &AppHandle, generation: u64, kind: Kind, dir: &Path, name: &str) {
    let state_ok = app
        .try_state::<FileCards>()
        .map(|s| s.generation.load(Ordering::SeqCst) == generation)
        .unwrap_or(false);
    if !state_ok || suppressed(app) {
        return;
    }
    let path = dir.join(name);
    // Canonical inside-dir guard: a junction/symlink landing in the
    // folder must not turn the card into a pointer outside it.
    if !crate::clip::inside_dir(dir, &path.to_string_lossy()) {
        return;
    }
    let Ok(md) = fs::metadata(&path) else { return };
    if !md.is_file() || hidden_or_system(&md) {
        return;
    }
    // dir is canonicalized by the watcher, so path carries the \\?\
    // verbatim prefix; the card payload (and every button command
    // echoing it back) must carry the plain drive path instead.
    let path_str = plain_path(&path);
    let thumb = if crate::shelf::thumb_kind(&path_str).is_some() {
        crate::shelf::thumbnail_data_url(&path_str, &md)
    } else {
        None
    };
    let card = FileCard {
        kind: kind.as_str(),
        name: name.to_string(),
        open_blocked: open_blocked(&path_str),
        ext: crate::sys::file_ext(name),
        path: path_str,
        dir_label: kind.dir_label(),
        size: md.len(),
        thumb,
        at: now_ms(),
    };
    let _ = app.emit_to("notch", "file-card", card);
}

fn snapshot_names(dir: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            out.insert(e.file_name().to_string_lossy().to_lowercase());
        }
    }
    out
}

fn watch_dir(app: AppHandle, generation: u64, kind: Kind, dir: PathBuf, stop_event: isize) {
    // The Screenshots folder may not exist until the first capture:
    // wait for it (stop-aware) instead of giving up for the session.
    while !dir.is_dir() {
        let wait = unsafe { WaitForSingleObject(stop_handle(stop_event), 30_000) };
        if wait == WAIT_OBJECT_0 {
            return;
        }
    }
    let Ok(dir) = fs::canonicalize(&dir) else { return };
    // Files already there when the watcher starts never card; only
    // arrivals (add / rename-in) and their later writes count.
    let mut known = snapshot_names(&dir);
    let wide: Vec<u16> = dir
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let dir_handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    };
    let Ok(dir_handle) = dir_handle else {
        crate::crash::warn(&log_line(kind, "open-dir-failed"));
        return;
    };
    let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) };
    let Ok(event) = event else {
        unsafe {
            let _ = CloseHandle(dir_handle);
        }
        crate::crash::warn(&log_line(kind, "event-failed"));
        return;
    };

    let mut candidates: HashMap<String, Candidate> = HashMap::new();
    let mut buffer = vec![0u8; 64 * 1024];
    'outer: loop {
        let mut overlapped = OVERLAPPED::default();
        overlapped.hEvent = event;
        let issued = unsafe {
            ReadDirectoryChangesW(
                dir_handle,
                buffer.as_mut_ptr() as *mut core::ffi::c_void,
                buffer.len() as u32,
                false, // direct children only: subdirs never card
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
                None,
                Some(&mut overlapped),
                None,
            )
        };
        if issued.is_err() {
            crate::crash::warn(&log_line(kind, "watch-failed"));
            break;
        }
        loop {
            let timeout = if candidates.is_empty() { INFINITE } else { 250 };
            let wait = unsafe {
                WaitForMultipleObjects(&[event, stop_handle(stop_event)], false, timeout)
            };
            if wait == WAIT_OBJECT_0 {
                let mut bytes = 0u32;
                let done = unsafe {
                    GetOverlappedResult(dir_handle, &overlapped, &mut bytes, false)
                };
                if done.is_ok() {
                    if bytes == 0 {
                        // Buffer overflow: rescan and card only names
                        // that were not there at the last snapshot.
                        let fresh = snapshot_names(&dir);
                        for name in fresh.difference(&known) {
                            add_candidate(&dir, name, &mut candidates);
                        }
                        known = fresh;
                    } else {
                        for (action, name) in parse_notifications(&buffer[..bytes as usize]) {
                            handle_notification(action, &name, &dir, &mut known, &mut candidates);
                        }
                    }
                }
                settle_tick(&app, generation, kind, &dir, &mut candidates);
                break; // reissue the overlapped request
            } else if wait.0 == WAIT_OBJECT_0.0 + 1 {
                unsafe {
                    let _ = CancelIoEx(dir_handle, Some(&overlapped));
                    let mut bytes = 0u32;
                    let _ = GetOverlappedResult(dir_handle, &overlapped, &mut bytes, true);
                }
                break 'outer;
            } else if wait == WAIT_TIMEOUT {
                settle_tick(&app, generation, kind, &dir, &mut candidates);
                // Same overlapped request stays pending; keep waiting.
            } else {
                crate::crash::warn(&log_line(kind, "wait-failed"));
                unsafe {
                    let _ = CancelIoEx(dir_handle, Some(&overlapped));
                    let mut bytes = 0u32;
                    let _ = GetOverlappedResult(dir_handle, &overlapped, &mut bytes, true);
                }
                break 'outer;
            }
        }
    }
    unsafe {
        let _ = CloseHandle(event);
        let _ = CloseHandle(dir_handle);
    }
}

fn add_candidate(dir: &Path, name: &str, candidates: &mut HashMap<String, Candidate>) {
    if ignored_name(name) || candidates.len() >= MAX_CANDIDATES {
        return;
    }
    let key = name.to_lowercase();
    if candidates.contains_key(&key) {
        return;
    }
    let path = dir.join(name);
    let (size, mtime) = fs::metadata(&path)
        .map(|md| (md.len(), mtime_ms(&md)))
        .unwrap_or((0, 0));
    candidates.insert(key, Candidate::new(size, mtime, now_ms()));
}

fn handle_notification(
    action: u32,
    name: &str,
    dir: &Path,
    known: &mut HashSet<String>,
    candidates: &mut HashMap<String, Candidate>,
) {
    // Direct children only: a name with a separator is not ours.
    if name.contains('\\') || name.contains('/') {
        return;
    }
    let key = name.to_lowercase();
    if action == FILE_ACTION_ADDED.0 || action == FILE_ACTION_RENAMED_NEW_NAME.0 {
        known.insert(key);
        add_candidate(dir, name, candidates);
    } else if action == FILE_ACTION_REMOVED.0 || action == FILE_ACTION_RENAMED_OLD_NAME.0 {
        known.remove(&key);
        candidates.remove(&key);
    } else if action == FILE_ACTION_MODIFIED.0 {
        // Writes to a tracked arrival restart its settle count; writes
        // to pre-existing files (not candidates) are ignored.
        if let Some(c) = candidates.get_mut(&key) {
            c.stable = 0;
        }
    }
}

fn settle_tick(
    app: &AppHandle,
    generation: u64,
    kind: Kind,
    dir: &Path,
    candidates: &mut HashMap<String, Candidate>,
) {
    if candidates.is_empty() {
        return;
    }
    let now = now_ms();
    let mut ready: Vec<String> = Vec::new();
    let mut drop_keys: Vec<String> = Vec::new();
    for (key, cand) in candidates.iter_mut() {
        // Recover the display name from disk: the map key is lowercased.
        let path = dir.join(key);
        let Ok(md) = fs::metadata(&path) else {
            drop_keys.push(key.clone());
            continue;
        };
        if !md.is_file() || hidden_or_system(&md) {
            drop_keys.push(key.clone());
            continue;
        }
        match cand.observe(md.len(), mtime_ms(&md), now, share_readable(&path)) {
            Settle::Ready => ready.push(key.clone()),
            Settle::GiveUp => drop_keys.push(key.clone()),
            Settle::Waiting => {}
        }
    }
    for key in drop_keys {
        candidates.remove(&key);
    }
    for key in ready {
        candidates.remove(&key);
        // Exact on-disk casing for the card title.
        let name = fs::read_dir(dir)
            .ok()
            .and_then(|entries| {
                entries.flatten().find_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    (n.to_lowercase() == key).then_some(n)
                })
            })
            .unwrap_or(key);
        emit_card(app, generation, kind, dir, &name);
    }
}

/// FILE_NOTIFY_INFORMATION chain -> (action, file name) pairs.
fn parse_notifications(buffer: &[u8]) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    loop {
        if offset + 12 > buffer.len() {
            break;
        }
        let read_u32 = |at: usize| -> u32 {
            buffer
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0)
        };
        let next = read_u32(offset) as usize;
        let action = read_u32(offset + 4);
        let name_len = read_u32(offset + 8) as usize;
        let name_start = offset + 12;
        let name_end = name_start.saturating_add(name_len).min(buffer.len());
        let units: Vec<u16> = buffer[name_start..name_end]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        out.push((action, String::from_utf16_lossy(&units)));
        if next == 0 {
            break;
        }
        offset = offset.saturating_add(next);
    }
    out
}

/// Re-validate a card path from the frontend: it must canonicalize to
/// a direct child of the Screenshots or Downloads folder. The card
/// payload is never trusted on its own.
fn validate_card_path(window: &tauri::WebviewWindow, path: &str) -> Result<PathBuf, String> {
    if window.label() != "notch" {
        return Err("not allowed".into());
    }
    // A real UNC share (\\server, //server or \\?\UNC\server) stays
    // refused; every local form (plain drive, \\?\C:\ verbatim,
    // \\.\C:\ device, \\?\Volume{...}\ mount, forward slashes) is
    // judged by where it canonicalizes, never by its string prefix.
    if is_true_unc(path) {
        return Err("That file cannot be used from a file card.".into());
    }
    let canonical = fs::canonicalize(path.replace('/', "\\"))
        .map_err(|_| "That file is no longer there.".to_string())?;
    if is_true_unc(&canonical.to_string_lossy()) {
        return Err("That file cannot be used from a file card.".into());
    }
    for kind in [Kind::Screenshot, Kind::Download] {
        if let Some(dir) = known_dir(kind) {
            if let Ok(dir) = fs::canonicalize(&dir) {
                if canonical.parent() == Some(dir.as_path()) {
                    let md = fs::metadata(&canonical)
                        .map_err(|_| "That file is no longer there.".to_string())?;
                    if md.is_file() && !hidden_or_system(&md) {
                        return Ok(canonical);
                    }
                    return Err("That file cannot be used from a file card.".into());
                }
            }
        }
    }
    Err("That file is not in Screenshots or Downloads.".into())
}

/// True only for a network share path. The verbatim/device prefixes
/// on a local drive or volume mount are not a share.
fn is_true_unc(path: &str) -> bool {
    let s = path.replace('/', "\\").to_lowercase();
    s.starts_with(r"\\?\unc\")
        || (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
}

/// Canonical paths carry the \\?\ verbatim prefix; Explorer, the
/// opener and CF_HDROP all prefer the plain drive path. Only a
/// drive-letter remainder is stripped: a volume mount or UNC form
/// stays verbatim so it still resolves when echoed back.
fn plain_path(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\");
    for prefix in [r"\\?\", r"\\.\"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let b = rest.as_bytes();
            if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
                return rest.to_string();
            }
        }
    }
    s
}

#[tauri::command]
pub fn file_card_open(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    let canonical = validate_card_path(&window, &path)?;
    let path_str = plain_path(&canonical);
    if open_blocked(&path_str) {
        return Err(
            "Programs, scripts and shortcuts do not open from a file card. Use Reveal instead."
                .into(),
        );
    }
    tauri_plugin_opener::open_path(path_str, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn file_card_reveal(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    let canonical = validate_card_path(&window, &path)?;
    tauri_plugin_opener::reveal_item_in_dir(plain_path(&canonical))
        .map_err(|e| e.to_string())
}

/// Copy the file (CF_HDROP, pasteable in Explorer), or for a PNG
/// screenshot the image itself (pasteable into chats) when asked.
/// A PNG that does not decode falls back to copying the file.
#[tauri::command]
pub fn file_card_copy(
    app: AppHandle,
    window: tauri::WebviewWindow,
    path: String,
    as_image: bool,
) -> Result<(), String> {
    let canonical = validate_card_path(&window, &path)?;
    let path_str = plain_path(&canonical);
    crate::clip::suppress_next(&app);
    let result = if as_image && crate::sys::file_ext(&path_str) == "png" {
        copy_png_image(&canonical).or_else(|_| crate::clip::set_clipboard_files(&[path_str.clone()]))
    } else {
        crate::clip::set_clipboard_files(&[path_str])
    };
    match result {
        Ok(()) => {
            crate::clip::mark_own(&app);
            Ok(())
        }
        Err(e) => {
            crate::clip::clear_suppress(&app);
            Err(e)
        }
    }
}

fn copy_png_image(path: &Path) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let dec = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 || w.saturating_mul(h) > 20_000_000 {
        return Err("image too large to copy".into());
    }
    let rgba = png_to_rgba(&buf, w, h, info.color_type, info.bit_depth)?;
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_image(arboard::ImageData {
        width: w,
        height: h,
        bytes: std::borrow::Cow::Owned(rgba),
    })
    .map_err(|e| e.to_string())
}

/// 8-bit PNG rows -> RGBA. Other depths fall back to the file copy.
fn png_to_rgba(
    buf: &[u8],
    w: usize,
    h: usize,
    color: png::ColorType,
    depth: png::BitDepth,
) -> Result<Vec<u8>, String> {
    if depth != png::BitDepth::Eight {
        return Err("unsupported image depth".into());
    }
    let channels = match color {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return Err("indexed image".into()),
    };
    if buf.len() < w.saturating_mul(h).saturating_mul(channels) {
        return Err("short image data".into());
    }
    if channels == 4 {
        return Ok(buf[..w * h * 4].to_vec());
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for px in buf[..w * h * channels].chunks_exact(channels) {
        match channels {
            3 => out.extend_from_slice(&[px[0], px[1], px[2], 255]),
            2 => out.extend_from_slice(&[px[0], px[0], px[0], px[1]]),
            _ => out.extend_from_slice(&[px[0], px[0], px[0], 255]),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocklist_refuses_programs_scripts_shortcuts() {
        for p in [
            r"C:\Users\dark\Downloads\setup.exe",
            r"C:\Users\dark\Downloads\setup.EXE",
            r"C:\Users\dark\Downloads\run.ps1",
            r"C:\Users\dark\Downloads\run.bat",
            r"C:\Users\dark\Downloads\game.lnk",
            r"C:\Users\dark\Downloads\site.url",
            r"C:\Users\dark\Downloads\evil.exe.:$DATA",
            r"C:\Users\dark\Downloads\evil.lnk ",
            r"\\?\C:\Users\dark\Downloads\setup.exe",
            r"\\?\UNC\server\share\archive.zip",
            r"\\server\share\archive.zip",
        ] {
            assert!(open_blocked(p), "should block {p}");
        }
        for p in [
            r"C:\Users\dark\Pictures\Screenshots\Screenshot 1.png",
            r"C:\Users\dark\Downloads\report.pdf",
            r"C:\Users\dark\Downloads\archive.zip",
            r"C:\Users\dark\Downloads\song.mp3",
            // Canonical watcher form of a plain drive path.
            r"\\?\C:\Users\dark\Downloads\archive.zip",
            r"\\?\C:\Users\dark\Pictures\Screenshots\Screenshot 1.png",
        ] {
            assert!(!open_blocked(p), "should allow {p}");
        }
    }

    #[test]
    fn partial_and_temp_names_ignored() {
        for n in [
            "setup.exe.crdownload",
            "movie.mkv.part",
            "file.partial",
            "x.tmp",
            ".hidden.png",
            "~$report.docx",
            "desktop.ini",
            "Thumbs.db",
            "download.opdownload",
            "",
        ] {
            assert!(ignored_name(n), "should ignore {n}");
        }
        for n in ["Screenshot 2026-12-24.png", "setup.exe", "report.pdf"] {
            assert!(!ignored_name(n), "should keep {n}");
        }
    }

    #[test]
    fn settle_waits_for_stable_readable_file() {
        let mut c = Candidate::new(100, 10, 0);
        // Growing file: every change resets.
        assert_eq!(c.observe(200, 11, 250, true), Settle::Waiting);
        assert_eq!(c.observe(300, 12, 500, true), Settle::Waiting);
        // Stable but locked exclusively: still waiting.
        assert_eq!(c.observe(300, 12, 750, false), Settle::Waiting);
        // Stable + readable twice past the minimum age: ready.
        assert_eq!(c.observe(300, 12, 1000, true), Settle::Waiting);
        assert_eq!(c.observe(300, 12, 1250, true), Settle::Ready);
        // Never settles: gives up instead of watching forever.
        let mut slow = Candidate::new(1, 1, 0);
        assert_eq!(
            slow.observe(2, 2, SETTLE_GIVE_UP_MS + 1, true),
            Settle::GiveUp
        );
    }

    #[test]
    fn inside_guard_rejects_escape_and_subdirs() {
        let base = std::env::temp_dir().join(format!("paranoia-filecard-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dir = base.join("Downloads");
        let sub = dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(dir.join("a.txt"), b"a").unwrap();
        fs::write(sub.join("b.txt"), b"b").unwrap();
        fs::write(base.join("outside.txt"), b"o").unwrap();
        assert!(crate::clip::inside_dir(&dir, &dir.join("a.txt").to_string_lossy()));
        assert!(!crate::clip::inside_dir(&dir, &sub.join("b.txt").to_string_lossy()));
        assert!(!crate::clip::inside_dir(
            &dir,
            &dir.join("..").join("outside.txt").to_string_lossy()
        ));
        assert!(!crate::clip::inside_dir(&dir, &dir.join("missing.txt").to_string_lossy()));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn log_lines_never_carry_names() {
        // The log helper takes kind + code only; there is no name or
        // path parameter to leak into crash.log.
        assert_eq!(log_line(Kind::Screenshot, "watch-failed"), "filecard screenshot watch-failed");
        assert_eq!(log_line(Kind::Download, "open-dir-failed"), "filecard download open-dir-failed");
    }

    #[test]
    fn notifications_parse_chain() {
        let mut buf = Vec::new();
        let push = |buf: &mut Vec<u8>, next: u32, action: u32, name: &str| {
            buf.extend_from_slice(&next.to_le_bytes());
            buf.extend_from_slice(&action.to_le_bytes());
            let units: Vec<u16> = name.encode_utf16().collect();
            buf.extend_from_slice(&((units.len() * 2) as u32).to_le_bytes());
            for u in units {
                buf.extend_from_slice(&u.to_le_bytes());
            }
        };
        // First entry padded to a 4-byte boundary via next offset.
        let first_name = "a.png";
        let first_len = 12 + first_name.len() * 2;
        push(&mut buf, first_len as u32, FILE_ACTION_ADDED.0, first_name);
        push(&mut buf, 0, FILE_ACTION_RENAMED_NEW_NAME.0, "b.zip");
        let got = parse_notifications(&buf);
        assert_eq!(
            got,
            vec![
                (FILE_ACTION_ADDED.0, "a.png".to_string()),
                (FILE_ACTION_RENAMED_NEW_NAME.0, "b.zip".to_string()),
            ]
        );
        assert!(parse_notifications(&[]).is_empty());
        assert!(parse_notifications(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn plain_path_strips_verbatim_prefix_only() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\Users\dark\Downloads\a.zip")), r"C:\Users\dark\Downloads\a.zip");
        assert_eq!(plain_path(Path::new(r"C:\Users\dark\Downloads\a.zip")), r"C:\Users\dark\Downloads\a.zip");
        assert_eq!(plain_path(Path::new(r"\\.\C:\Users\dark\Downloads\a.zip")), r"C:\Users\dark\Downloads\a.zip");
        // Volume mounts and shares stay verbatim so they still resolve.
        assert_eq!(
            plain_path(Path::new(r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\dark\Downloads\a.zip")),
            r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\dark\Downloads\a.zip"
        );
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\server\share\a.zip")),
            r"\\?\UNC\server\share\a.zip"
        );
    }

    #[test]
    fn card_files_allow_every_local_path_form() {
        // Exact names from the failing cards, in every form the
        // watcher, payload or frontend echo can carry.
        for p in [
            r"C:\Users\youss\Downloads\paranoia-windows (16).zip",
            r"\\?\C:\Users\youss\Downloads\paranoia-windows (16).zip",
            r"\\.\C:\Users\youss\Downloads\paranoia-windows (16).zip",
            "//?/C:/Users/youss/Downloads/paranoia-windows (16).zip",
            "C:/Users/youss/Downloads/paranoia-windows (16).zip",
            r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\youss\Downloads\paranoia-windows (16).zip",
            r"C:\Users\youss\Pictures\Screenshots\Screenshot 2026-12-25 005209.png",
            r"\\?\C:\Users\youss\Pictures\Screenshots\Screenshot 2026-12-25 005209.png",
            r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\youss\Pictures\Screenshots\Screenshot 2026-12-25 005209.png",
        ] {
            assert!(!open_blocked(p), "should allow {p}");
            assert!(!is_true_unc(p), "not a share {p}");
        }
        for p in [
            r"\\server\share\paranoia-windows (16).zip",
            "//server/share/paranoia-windows (16).zip",
            r"\\?\UNC\server\share\Screenshot 2026-12-25 005209.png",
            r"\\?\C:\Users\youss\Downloads\setup.exe",
            r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\youss\Downloads\run.ps1",
            r"C:\Users\youss\Downloads\game.lnk",
        ] {
            assert!(open_blocked(p), "should block {p}");
        }
        assert!(is_true_unc(r"\\server\share\a.zip"));
        assert!(is_true_unc(r"\\?\UNC\server\share\a.zip"));
    }

    #[test]
    fn png_rows_convert_to_rgba() {
        let rgb = [255u8, 0, 0, 0, 255, 0];
        assert_eq!(
            png_to_rgba(&rgb, 2, 1, png::ColorType::Rgb, png::BitDepth::Eight).unwrap(),
            vec![255, 0, 0, 255, 0, 255, 0, 255]
        );
        assert!(png_to_rgba(&rgb, 2, 1, png::ColorType::Rgb, png::BitDepth::Sixteen).is_err());
        assert!(png_to_rgba(&[0u8; 2], 2, 1, png::ColorType::Rgb, png::BitDepth::Eight).is_err());
    }
}
