//! Clipboard history: text, images and copied files, capped, stored only
//! on this PC. A clipboard-format listener window drives capture (no
//! polling); the old 700ms poll remains only if listener registration fails.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering},
        mpsc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::{
        DataExchange::GetClipboardSequenceNumber,
        SystemInformation::GetTickCount64,
        Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
            KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
            IsWindowVisible, SetForegroundWindow,
        },
    },
};

const MAX_TEXT: usize = 20_000;
/// History cap, applied to pinned and unpinned separately (oldest first
/// in each): at most 500 pinned + 500 unpinned.
const MAX_ITEMS: usize = 500;
/// Unpinned items older than this are dropped on load/push (pinned stay).
const TTL_MS: u64 = 30 * 86400_000;
/// Image cap: a huge copied bitmap must not fill the disk (500 x 8K PNGs).
/// 20MP covers a 5K screenshot; the byte cap bounds the raw RGBA buffer.
const MAX_IMAGE_PIXELS: u64 = 20_000_000;
const MAX_IMAGE_BYTES: usize = 96 * 1024 * 1024;
/// Decoded PNG cap, checked from the header before allocating the frame
/// buffer: a crafted header must not force a huge allocation.
const MAX_PNG_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

/// Validate PNG header dimensions, then the decoded size, before the
/// caller allocates. `output_size` is only evaluated once the pixel
/// count is known sane, so its arithmetic cannot overflow first.
pub(crate) fn checked_png_output_size(
    width: u32,
    height: u32,
    output_size: impl FnOnce() -> usize,
) -> Result<usize, String> {
    let pixels = (width as u64)
        .checked_mul(height as u64)
        .ok_or_else(|| "image too large to copy".to_string())?;
    if width == 0 || height == 0 || pixels > MAX_IMAGE_PIXELS {
        return Err("image too large to copy".into());
    }
    let size = output_size();
    if size > MAX_PNG_OUTPUT_BYTES {
        return Err("image too large to copy".into());
    }
    Ok(size)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: u64,
    pub kind: String, // "text" | "image" | "files"
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub hash: u64,
    pub ts: u64,
    #[serde(default)]
    pub pinned: bool,
    /// Copied file paths (kind == "files"); text holds their names.
    #[serde(default)]
    pub files: Vec<String>,
}

pub struct ClipStore {
    dir: PathBuf,
    /// History file unreadable and its backup failed: refuse saves so
    /// the original bytes are never overwritten (same rule as kv).
    blocked: bool,
    items: Mutex<Vec<ClipItem>>,
    own_seq: AtomicU32,
    suppress_until: AtomicU64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// True only when `path` canonicalizes to a direct child of `dir`:
/// no subdirectories, no ".." escape, no junction/symlink pointing
/// out. Clipboard images (history.json is untrusted) and file-card
/// paths (frontend payload is untrusted) both gate on this.
pub(crate) fn inside_dir(dir: &std::path::Path, path: &str) -> bool {
    let (Ok(dir), Ok(file)) = (fs::canonicalize(dir), fs::canonicalize(path)) else {
        return false;
    };
    file.parent() == Some(dir.as_path())
}

fn image_inside(dir: &std::path::Path, image: &str) -> bool {
    inside_dir(dir, image)
}

fn remove_image(dir: &std::path::Path, image: &str) {
    if image_inside(dir, image) {
        let _ = fs::remove_file(image);
    }
}

/// Image paths are stored as bare filenames so a moved portable folder
/// keeps its thumbnails. In memory (and for the UI) they are absolute:
/// resolve a stored name, or a stale absolute path from before a move,
/// against the current clipboard folder when that file is there.
fn resolve_image(dir: &std::path::Path, image: &str) -> String {
    if image.is_empty() {
        return String::new();
    }
    let p = std::path::Path::new(image);
    if p.is_absolute() && p.exists() {
        return image.to_string();
    }
    if let Some(name) = p.file_name() {
        let candidate = dir.join(name);
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    image.to_string()
}

/// Disk form of an item: image as bare filename when it lives in the
/// clipboard folder, so history.json carries no absolute paths.
fn stored_image(dir: &std::path::Path, image: &str) -> String {
    let p = std::path::Path::new(image);
    if p.parent() == Some(dir) {
        if let Some(name) = p.file_name() {
            return name.to_string_lossy().into_owned();
        }
    }
    image.to_string()
}

fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

/// Sealed clipboard image filename: PNG bytes DPAPI-sealed, never a
/// plain .png on disk for new captures.
fn is_sealed_image(image: &str) -> bool { image.to_lowercase().ends_with(".png.dpapi") }

/// Read an image file back to plain PNG bytes (sealed or legacy).
fn read_png_bytes(dir: &std::path::Path, image: &str) -> Result<Vec<u8>, String> {
    if !image_inside(dir, image) { return Err("image outside clipboard folder".into()); }
    let raw = fs::read(image).map_err(|e| e.to_string())?;
    if raw.len() > MAX_PNG_OUTPUT_BYTES + 1024 * 1024 { return Err("image too large".into()); }
    if is_sealed_image(image) {
        crate::kv::unprotect_bytes(&raw).ok_or_else(|| "image is sealed for another Windows user".to_string())
    } else {
        Ok(raw)
    }
}

/// Encode RGBA to PNG in memory, seal it, write `path` (.png.dpapi).
/// Fails closed: if DPAPI refuses, nothing plain reaches disk.
fn write_sealed_png(path: &PathBuf, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let mut png_bytes: Vec<u8> = Vec::new();
    {
        let mut enc = png::Encoder::new(std::io::Cursor::new(&mut png_bytes), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(rgba).map_err(|e| e.to_string())?;
        wr.finish().map_err(|e| e.to_string())?;
    }
    let sealed = crate::kv::protect_bytes(&png_bytes).ok_or("could not seal clipboard image")?;
    fs::write(path, sealed).map_err(|e| e.to_string())
}

impl ClipStore {
    pub fn load(app: &AppHandle) -> Self {
        let dir = crate::portable::data_dir(app).join("clipboard");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("history.json");
        let raw = fs::read_to_string(&path);
        let mut blocked = false;
        let mut items: Vec<ClipItem> = match raw {
            Ok(s) => {
                // History is DPAPI-sealed at rest; legacy plaintext
                // JSON still loads and upgrades on the next save. A
                // sealed file from another Windows user (moved portable
                // folder) cannot be read here: copy it aside untouched
                // before any save, so the original history survives for
                // the PC/user that sealed it instead of being wiped.
                let plain = match crate::kv::unprotect(s.trim()) {
                    Some(p) => p,
                    None if s.trim_start().starts_with("dpapi:v1:") => {
                        blocked = !crate::kv::backup_corrupt(&path);
                        "[]".to_string()
                    }
                    None => s,
                };
                match serde_json::from_str(&plain) {
                    Ok(v) => v,
                    Err(_) => {
                        // Back the corrupt file up before any save overwrites it.
                        blocked = !crate::kv::backup_corrupt(&path);
                        Vec::new()
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => {
                blocked = !crate::kv::backup_corrupt(&path);
                Vec::new()
            }
        };
        for it in items.iter_mut().filter(|x| x.kind == "image") {
            it.image = resolve_image(&dir, &it.image);
        }
        // Migrate legacy plain PNGs to sealed files. Only referenced
        // images, only when history loaded: sealing an orphan under
        // the wrong Windows user would lock the owner out. Plain file
        // is deleted only after the sealed history save lands below.
        let mut migrated_plain: Vec<String> = Vec::new();
        for it in items.iter_mut().filter(|x| x.kind == "image" && !is_sealed_image(&x.image)) {
            if !image_inside(&dir, &it.image) { continue; }
            let Ok(raw) = fs::read(&it.image) else { continue };
            if raw.len() > MAX_PNG_OUTPUT_BYTES + 1024 * 1024 { continue; }
            let Some(sealed) = crate::kv::protect_bytes(&raw) else { continue };
            let sealed_path = format!("{}.dpapi", it.image);
            if fs::write(&sealed_path, sealed).is_ok() {
                migrated_plain.push(it.image.clone());
                it.image = sealed_path;
            }
        }
        // Clear after PC restart (default on): boot time from uptime.
        // Store last boot in clipboard dir; new boot + setting on clears
        // unpinned only, pinned stay.
        let mut boot_removed: Vec<ClipItem> = Vec::new();
        {
            let boot_ms = now_ms().saturating_sub(unsafe { GetTickCount64() });
            let boot_path = dir.join("boot.json");
            let last_boot: u64 = fs::read_to_string(&boot_path).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            let clear_on = app.try_state::<crate::kv::Kv>()
                .and_then(|kv| kv.get("settings"))
                .and_then(|s| s.get("clipboardClearOnRestart").and_then(|v| v.as_bool()))
                .unwrap_or(true);
            if clear_on && last_boot != 0 && boot_ms.abs_diff(last_boot) > 120_000 {
                boot_removed = items.iter().filter(|x| !x.pinned).cloned().collect();
                items.retain(|x| x.pinned);
            }
            let _ = fs::write(&boot_path, boot_ms.to_string());
        }
        let store = ClipStore { dir, blocked, items: Mutex::new(Vec::new()), own_seq: AtomicU32::new(0), suppress_until: AtomicU64::new(0) };
        let trimmed = trim(&mut items);
        // One save; image files are deleted only after it lands, so a
        // refused/failed save (blocked backup, DPAPI) loses nothing.
        if store.save(&items).is_ok() {
            for it in trimmed.iter().chain(boot_removed.iter()).filter(|x| x.kind == "image") {
                remove_image(&store.dir, &it.image);
            }
            for f in &migrated_plain { remove_image(&store.dir, f); }
        }
        if let Ok(mut slot) = store.items.lock() {
            *slot = items;
        }
        store
    }

    fn save(&self, items: &[ClipItem]) -> Result<(), String> {
        if self.blocked {
            return Err("clipboard history could not be backed up; writes paused to protect it".into());
        }
        let stored: Vec<ClipItem> = items
            .iter()
            .map(|it| {
                let mut it = it.clone();
                if it.kind == "image" {
                    it.image = stored_image(&self.dir, &it.image);
                }
                it
            })
            .collect();
        let s = crate::kv::protect(&serde_json::to_string(&stored).map_err(|e| e.to_string())?)
            .ok_or("could not seal clipboard history; save refused")?;
        let tmp = self.dir.join("history.json.tmp");
        fs::write(&tmp, s).map_err(|e| format!("could not save clipboard history: {e}"))?;
        fs::rename(tmp, self.dir.join("history.json"))
            .map_err(|e| format!("could not save clipboard history: {e}"))
    }

    fn push(&self, mut item: ClipItem) -> bool {
        let Ok(mut items) = self.items.lock() else { return false };
        // Mutate a copy; only commit (and delete trimmed image files) once the
        // save reaches disk, so a failed save changes nothing.
        let mut next = items.clone();
        let mut drop_files: Vec<String> = Vec::new();
        // Same content again: move the old entry to the top instead of duplicating it.
        if let Some(i) = next.iter().position(|x| x.kind == item.kind && x.hash == item.hash) {
            let mut old = next.remove(i);
            old.ts = item.ts;
            if item.kind == "image" && !item.image.is_empty() && item.image != old.image {
                if std::path::Path::new(&old.image).exists() {
                    drop_files.push(item.image.clone());
                } else {
                    // Old file is gone (broken thumbnail): adopt the fresh
                    // copy so re-copying the image repairs the entry.
                    old.image = item.image.clone();
                }
            }
            next.insert(0, old);
        } else {
            item.id = next.iter().map(|x| x.id).max().unwrap_or(0) + 1;
            next.insert(0, item);
        }
        for it in trim(&mut next).iter().filter(|x| x.kind == "image") {
            drop_files.push(it.image.clone());
        }
        if self.save(&next).is_err() {
            return false;
        }
        *items = next;
        for f in drop_files {
            remove_image(&self.dir, &f);
        }
        true
    }
}

/// Drop oldest items past the cap in each of pinned/unpinned; returns what was removed.
fn trim(items: &mut Vec<ClipItem>) -> Vec<ClipItem> {
    let mut removed = Vec::new();
    let cutoff = now_ms().saturating_sub(TTL_MS);
    let mut i = 0;
    while i < items.len() {
        if !items[i].pinned && items[i].ts > 0 && items[i].ts < cutoff {
            removed.push(items.remove(i));
        } else {
            i += 1;
        }
    }
    let mut unpinned = items.iter().filter(|x| !x.pinned).count();
    let mut pinned = items.iter().filter(|x| x.pinned).count();
    let mut i = items.len();
    while (unpinned > MAX_ITEMS || pinned > MAX_ITEMS) && i > 0 {
        i -= 1;
        if !items[i].pinned && unpinned > MAX_ITEMS {
            removed.push(items.remove(i));
            unpinned -= 1;
        } else if items[i].pinned && pinned > MAX_ITEMS {
            removed.push(items.remove(i));
            pinned -= 1;
        }
    }
    removed
}

/// Password managers and other apps mark private copies with these standard formats.
/// Paranoia honors them and does not record such copies.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Marker {
    Exclude,
    Ignore,
    CanHistory,
    CanCloud,
}

const MARKERS: [(Marker, &str); 4] = [
    (Marker::Exclude, "ExcludeClipboardContentFromMonitorProcessing"),
    (Marker::Ignore, "Clipboard Viewer Ignore"),
    (Marker::CanHistory, "CanIncludeInClipboardHistory"),
    (Marker::CanCloud, "CanUploadToCloudClipboard"),
];

/// Pure privacy decision over the markers actually present in the format
/// list. Exclude/Ignore present at all means private; Can* present with a
/// zero or unreadable value means private (fail closed).
fn markers_exclude(present: &[(Marker, Option<u32>)]) -> bool {
    present.iter().any(|(m, v)| match m {
        Marker::Exclude | Marker::Ignore => true,
        Marker::CanHistory | Marker::CanCloud => v.map(|x| x == 0).unwrap_or(true),
    })
}

fn excluded_by_source() -> bool {
    use clipboard_win::raw;
    // Fail closed: if the privacy markers cannot be checked, do not record.
    let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) else { return true };
    // Format-list pre-check BEFORE reading any clipboard data: enumerate
    // what is on the clipboard and only touch marker values, never content.
    let formats: Vec<u32> = raw::EnumFormats::new().collect();
    let mut present: Vec<(Marker, Option<u32>)> = Vec::new();
    for (marker, name) in MARKERS {
        match raw::register_format(name) {
            Some(f) if formats.contains(&f.get()) => {
                let value = match marker {
                    Marker::CanHistory | Marker::CanCloud => {
                        let mut buf = [0u8; 4];
                        raw::get(f.get(), &mut buf).ok().map(|_| u32::from_le_bytes(buf))
                    }
                    _ => None,
                };
                present.push((marker, value));
            }
            Some(_) => {}
            None => return true,
        }
    }
    markers_exclude(&present)
}

/// CF_HDROP capture cap (same 500 as the shelf copy limit).
const MAX_FILES: usize = 500;

/// Trim, drop empties/NULs, dedupe (case-insensitive, order kept), cap.
fn sanitize_files(paths: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        let p = p.trim().to_string();
        if p.is_empty() || p.contains('\0') || !seen.insert(p.to_lowercase()) {
            continue;
        }
        out.push(p);
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out
}

/// Sequence gate: capture only a fresh sequence that is not our own set
/// and not inside the suppress window.
fn should_capture(seq: u32, last: u32, own: u32, suppress_until: u64, now: u64) -> bool {
    seq != last && seq != own && suppress_until <= now
}

/// Capture one clipboard change. Runs on the capture thread; `seq` is the
/// sequence number the change was announced with.
fn capture(app: &AppHandle, seq: u32, last_seq: &mut u32) {
    let store = app.state::<ClipStore>();
    if !should_capture(seq, *last_seq, store.own_seq.load(Ordering::SeqCst), store.suppress_until.load(Ordering::SeqCst), now_ms()) {
        // Our own set / suppressed change still advances the gate so the
        // next genuine copy is not compared against a stale sequence.
        *last_seq = seq;
        store.suppress_until.store(0, Ordering::SeqCst);
        return;
    }
    *last_seq = seq;
    // Settings off switch: clipboardHistory=false stops recording
    // (existing history is kept until the user clears it).
    let recording_off = app
        .state::<crate::kv::Kv>()
        .get("settings")
        .and_then(|s| s.get("clipboardHistory").and_then(|v| v.as_bool()))
        == Some(false);
    if recording_off {
        return;
    }
    // Brief settle: give the source app a moment to finish writing all
    // formats (delayed rendering), short enough that rapid copies are
    // each announced and read before the next lands.
    thread::sleep(Duration::from_millis(20));
    if excluded_by_source() {
        return;
    }
    // A newer copy landed while we checked: its own event is queued and
    // will be captured under its own privacy markers.
    if unsafe { GetClipboardSequenceNumber() } != seq {
        return;
    }
    let ts = now_ms();
    let mut added = false;
    // Copied files first: an Explorer copy also offers FileNameW text
    // formats that must not be recorded as a text entry instead.
    if clipboard_win::raw::is_format_avail(clipboard_win::formats::CF_HDROP) {
        let mut paths = Vec::new();
        if let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) {
            let _ = clipboard_win::raw::get_file_list(&mut paths);
        }
        let files = sanitize_files(paths);
        // Read may have raced a newer (possibly private) copy: if the
        // sequence moved, discard; that copy gets its own event.
        if unsafe { GetClipboardSequenceNumber() } != seq {
            return;
        }
        if !files.is_empty() {
            let hash = hash_bytes(files.join("\n").to_lowercase().as_bytes());
            let text = files
                .iter()
                .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            added = store.push(ClipItem {
                id: 0,
                kind: "files".into(),
                text,
                image: String::new(),
                width: 0,
                height: 0,
                hash,
                ts,
                pinned: false,
                files,
            });
        }
    }
    if !added {
        let Ok(mut cb) = arboard::Clipboard::new() else { return };
        if let Ok(text) = cb.get_text() {
            if unsafe { GetClipboardSequenceNumber() } != seq {
                return;
            }
            if !text.trim().is_empty() && !capture_secret(&text) {
                let text: String = text.chars().take(MAX_TEXT).collect();
                let hash = hash_bytes(text.as_bytes());
                added = store.push(ClipItem {
                    id: 0,
                    kind: "text".into(),
                    text,
                    image: String::new(),
                    width: 0,
                    height: 0,
                    hash,
                    ts,
                    pinned: false,
                    files: Vec::new(),
                });
            }
        } else if let Ok(img) = cb.get_image() {
            if unsafe { GetClipboardSequenceNumber() } != seq {
                return;
            }
            if (img.width as u64) * (img.height as u64) > MAX_IMAGE_PIXELS || img.bytes.len() > MAX_IMAGE_BYTES {
                return;
            }
            let hash = hash_bytes(&img.bytes);
            // Fresh name only: never overwrite (or later delete) a file an
            // existing history entry already references.
            let mut path = store.dir.join(format!("img-{ts}.png.dpapi"));
            let mut n = 1;
            while path.exists() {
                path = store.dir.join(format!("img-{ts}-{n}.png.dpapi"));
                n += 1;
            }
            if write_sealed_png(&path, img.width as u32, img.height as u32, &img.bytes).is_ok() {
                added = store.push(ClipItem {
                    id: 0,
                    kind: "image".into(),
                    text: String::new(),
                    image: path.to_string_lossy().into_owned(),
                    width: img.width as u32,
                    height: img.height as u32,
                    hash,
                    ts,
                    pinned: false,
                    files: Vec::new(),
                });
                if !added {
                    // Save failed: the new file has no history entry.
                    let _ = fs::remove_file(&path);
                }
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
    if added {
        let _ = app.emit_to("notch", "clipboard-changed", ());
    }
}

static LISTENER_HWND: AtomicIsize = AtomicIsize::new(0);
static LISTENER_THREAD: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
static CAPTURE_THREAD: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
static STOP: AtomicBool = AtomicBool::new(false);
const WM_STOP: u32 = 0x8000 + 9; // WM_APP + 9

/// Clipboard-format listener: hidden tool window (same discipline as
/// sysevents) receiving WM_CLIPBOARDUPDATE per copy. Events queue to the
/// capture thread so rapid copies are processed in order. If listener
/// registration fails, fall back to the old 700ms sequence poll.
pub fn start(app: AppHandle) {
    let (tx, rx) = mpsc::channel::<u32>();
    {
        let app = app.clone();
        let handle = thread::spawn(move || {
            let mut last_seq = unsafe { GetClipboardSequenceNumber() };
            while let Ok(seq) = rx.recv() {
                capture(&app, seq, &mut last_seq);
            }
        });
        if let Ok(mut t) = CAPTURE_THREAD.lock() {
            *t = Some(handle);
        }
    }
    let poll_tx = tx.clone();
    let handle = thread::spawn(move || unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
            RegisterClassW, TranslateMessage, MSG, WM_CLIPBOARDUPDATE, WNDCLASSW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        };
        // The wndproc needs the sender; a thread-local set before the
        // window exists keeps it off any global lock.
        thread_local! {
            static TX: std::cell::RefCell<Option<mpsc::Sender<u32>>> = const { std::cell::RefCell::new(None) };
        }
        unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == WM_CLIPBOARDUPDATE {
                let seq = GetClipboardSequenceNumber();
                TX.with(|t| {
                    if let Some(tx) = t.borrow().as_ref() {
                        let _ = tx.send(seq);
                    }
                });
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        TX.with(|t| *t.borrow_mut() = Some(tx));
        let Ok(module) = GetModuleHandleW(None) else { return poll_fallback(poll_tx) };
        let hinstance = windows::Win32::Foundation::HINSTANCE(module.0);
        let class_name: Vec<u16> = "ParanoiaClipListener\0".encode_utf16().collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return poll_fallback(poll_tx);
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
        ) else { return poll_fallback(poll_tx) };
        if AddClipboardFormatListener(hwnd).is_err() {
            crate::crash::warn("Clipboard listener registration failed, using poll fallback");
            let _ = DestroyWindow(hwnd);
            return poll_fallback(poll_tx);
        }
        LISTENER_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        if STOP.load(Ordering::Relaxed) {
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = DestroyWindow(hwnd);
            LISTENER_HWND.store(0, Ordering::Relaxed);
            return;
        }
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 || msg.message == WM_STOP {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = RemoveClipboardFormatListener(hwnd);
        let _ = DestroyWindow(hwnd);
        LISTENER_HWND.store(0, Ordering::Relaxed);
    });
    if let Ok(mut t) = LISTENER_THREAD.lock() {
        *t = Some(handle);
    }
}

/// Old sequence poll, only when the format listener cannot register.
fn poll_fallback(tx: mpsc::Sender<u32>) {
    crate::crash::warn("Clipboard listener unavailable, polling every 700ms");
    let mut last_seq = unsafe { GetClipboardSequenceNumber() };
    while !STOP.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(700));
        let seq = unsafe { GetClipboardSequenceNumber() };
        if seq != last_seq {
            last_seq = seq;
            if tx.send(seq).is_err() {
                break;
            }
        }
    }
}

/// Stop listener + capture threads and wait for them. Safe if never started.
pub fn stop() {
    STOP.store(true, Ordering::Relaxed);
    let hwnd = LISTENER_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(windows::Win32::Foundation::HWND(hwnd as *mut _)),
                WM_STOP,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
    if let Ok(mut t) = LISTENER_THREAD.lock() {
        if let Some(handle) = t.take() {
            let _ = handle.join();
        }
    }
    // Listener thread owned the last sender clone besides poll_tx's move;
    // dropping it closed the channel, so the capture thread ends on its own.
    if let Ok(mut t) = CAPTURE_THREAD.lock() {
        if let Some(handle) = t.take() {
            let _ = handle.join();
        }
    }
}


/// Shell IDList Array (CIDA) bytes: count, offsets, parent PIDL, then
/// each child PIDL relative to the parent.
fn build_cida(parent: &[u8], children: &[&[u8]]) -> Vec<u8> {
    let header = 4 + 4 * (children.len() + 1);
    let mut out = Vec::with_capacity(header + parent.len() + children.iter().map(|c| c.len()).sum::<usize>());
    out.extend_from_slice(&(children.len() as u32).to_le_bytes());
    let mut offset = header;
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    offset += parent.len();
    for c in children {
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += c.len();
    }
    out.extend_from_slice(parent);
    for c in children {
        out.extend_from_slice(c);
    }
    out
}

/// CIDA for files sharing one parent folder; None when parents differ or
/// the shell cannot resolve a path (best effort, CF_HDROP still works).
fn cida_bytes(paths: &[String]) -> Option<Vec<u8>> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{ILClone, ILCreateFromPathW, ILFindLastID, ILFree, ILGetSize, ILRemoveLastID};
    let parent_of = |p: &str| std::path::Path::new(p).parent().map(|x| x.to_string_lossy().to_lowercase());
    let parent = parent_of(paths.first()?)?;
    if paths.iter().any(|p| parent_of(p).as_deref() != Some(parent.as_str())) {
        return None;
    }
    unsafe {
        let mut full = Vec::new();
        for p in paths {
            let wide: Vec<u16> = p.encode_utf16().chain(std::iter::once(0)).collect();
            let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            if pidl.is_null() {
                for q in full {
                    ILFree(Some(q));
                }
                return None;
            }
            full.push(pidl);
        }
        let parent_pidl = ILClone(full[0]);
        let ok = !parent_pidl.is_null() && ILRemoveLastID(Some(parent_pidl)).as_bool();
        let bytes = if ok {
            let psize = ILGetSize(Some(parent_pidl)) as usize;
            let parent_bytes = std::slice::from_raw_parts(parent_pidl as *const u8, psize).to_vec();
            let mut child_bytes = Vec::new();
            for pidl in &full {
                let last = ILFindLastID(*pidl);
                let size = ILGetSize(Some(last)) as usize;
                child_bytes.push(std::slice::from_raw_parts(last as *const u8, size).to_vec());
            }
            let refs: Vec<&[u8]> = child_bytes.iter().map(|c| c.as_slice()).collect();
            Some(build_cida(&parent_bytes, &refs))
        } else {
            None
        };
        if !parent_pidl.is_null() {
            ILFree(Some(parent_pidl));
        }
        for pidl in full {
            ILFree(Some(pidl));
        }
        bytes
    }
}

/// Put files on the clipboard for Explorer paste. clipboard-win's
/// set_file_list emits CF_HDROP only (verified in its 5.5.0 source), so
/// add the formats Explorer itself sets: Preferred DropEffect (copy),
/// FileNameW (first path) and Shell IDList Array (same-folder files).
pub fn set_clipboard_files(paths: &[String]) -> Result<(), String> {
    use clipboard_win::raw;
    let _clip = clipboard_win::Clipboard::new_attempts(10).map_err(|e| e.to_string())?;
    raw::empty().map_err(|e| e.to_string())?;
    raw::set_file_list(paths).map_err(|e| e.to_string())?;
    if let Some(f) = raw::register_format("Preferred DropEffect") {
        let _ = raw::set_without_clear(f.get(), &1u32.to_le_bytes()); // DROPEFFECT_COPY
    }
    if let (Some(f), Some(first)) = (raw::register_format("FileNameW"), paths.first()) {
        let wide: Vec<u8> = first.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
        let _ = raw::set_without_clear(f.get(), &wide);
    }
    if let (Some(f), Some(cida)) = (raw::register_format("Shell IDList Array"), cida_bytes(paths)) {
        let _ = raw::set_without_clear(f.get(), &cida);
    }
    Ok(())
}

/// Mark the clipboard change we just caused as ours, so it is not re-recorded.
pub fn mark_own(app: &AppHandle) {
    let seq = unsafe { GetClipboardSequenceNumber() };
    let store = app.state::<ClipStore>();
    store.own_seq.store(seq, Ordering::SeqCst);
    store.suppress_until.store(0, Ordering::SeqCst);
}

/// Suppress the next clipboard change before causing it (OCR / private copy):
/// closes the race where the monitor polls between set_text and mark_own.
pub fn suppress_next(app: &AppHandle) {
    app.state::<ClipStore>().suppress_until.store(now_ms() + 2000, Ordering::SeqCst);
}

pub fn clear_suppress(app: &AppHandle) {
    app.state::<ClipStore>().suppress_until.store(0, Ordering::SeqCst);
}

#[tauri::command]
pub async fn clip_list(
    window: tauri::WebviewWindow,
    store: State<'_, ClipStore>,
    query: String,
    limit: usize,
    filter: String,
) -> Result<(Vec<ClipItem>, usize), String> {
    if window.label() != "notch" {
        return Ok((Vec::new(), 0));
    }
    // Clone under the lock, then search/sort off the main thread: history
    // can hold 500 items with long texts, and this runs per keystroke.
    let items = store.items.lock().map(|i| i.clone()).unwrap_or_default();
    let limit = limit.clamp(1, 500);
    let query: String = query.chars().take(200).collect();
    Ok(tauri::async_runtime::spawn_blocking(move || clip_list_blocking(items, query, limit, filter))
        .await
        .unwrap_or_default())
}

fn clip_list_blocking(items: Vec<ClipItem>, query: String, limit: usize, filter: String) -> (Vec<ClipItem>, usize) {
    let total = items.len();
    let q = query.to_lowercase();
    let keep = |x: &ClipItem| match filter.as_str() {
        "text" => x.kind == "text",
        "image" => x.kind == "image",
        "files" => x.kind == "files",
        "link" => {
            let t = x.text.trim_start().to_lowercase();
            x.kind == "text" && (t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www."))
        }
        "pinned" => x.pinned,
        _ => true,
    };
    let mut out: Vec<ClipItem> = items
        .into_iter()
        .filter(|x| keep(x) && (q.is_empty() || ((x.kind == "text" || x.kind == "files") && x.text.to_lowercase().contains(&q))))
        .collect();
    out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.ts.cmp(&a.ts)));
    out.truncate(limit);
    // Keep payloads small: long texts are trimmed in the list view.
    for x in out.iter_mut() {
        if x.text.len() > 2000 {
            x.text = x.text.chars().take(2000).collect();
        }
    }
    (out, total)
}

/// Put one history entry back on the clipboard, suppressed against
/// self-re-capture. Image paths stay canonical-inside-dir checked (C7);
/// file entries drop UNC paths (never probe/paste a network share the
/// user did not name). Never logs contents or paths.
fn copy_item(app: &AppHandle, dir: &std::path::Path, item: &ClipItem) -> Result<(), String> {
    suppress_next(app);
    let result = (|| -> Result<(), String> {
        if item.kind == "files" {
            let files: Vec<String> = sanitize_files(item.files.clone())
                .into_iter()
                .filter(|f| !crate::sys::is_unc(f))
                .collect();
            if files.is_empty() {
                return Err("no files in this entry".into());
            }
            return set_clipboard_files(&files);
        }
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        if item.kind == "text" {
            cb.set_text(item.text.clone()).map_err(|e| e.to_string())?;
        } else {
            let png_bytes = read_png_bytes(dir, &item.image)?;
            let dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
            let mut reader = dec.read_info().map_err(|e| e.to_string())?;
            let size = checked_png_output_size(reader.info().width, reader.info().height, || {
                reader.output_buffer_size()
            })?;
            let mut buf = vec![0; size];
            let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
            buf.truncate(info.buffer_size());
            cb.set_image(arboard::ImageData {
                width: info.width as usize,
                height: info.height as usize,
                bytes: std::borrow::Cow::Owned(buf),
            })
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            mark_own(app);
            Ok(())
        }
        Err(e) => {
            clear_suppress(app);
            Err(e)
        }
    }
}

/// Secret/PII classifier for Command Bar clipboard rows. Runs in
/// Rust so unsafe text never reaches the Ask window DOM. Best-effort
/// seatbelt mirroring transforms.ts, plus OTP/JWT shapes.
fn looks_secret(text: &str) -> bool {
    let t = text.trim();
    let lower = t.to_lowercase();
    if lower.contains("private key-----") || lower.contains("bearer ") { return true; }
    for pat in ["sk-", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "akia", "xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-", "aiza"] {
        if lower.contains(pat) { return true; }
    }
    if has_secret_assignment(&lower) { return true; }
    // Email anywhere.
    if t.split_whitespace().any(|w| {
        let mut it = w.split('@');
        matches!((it.next(), it.next(), it.next()), (Some(a), Some(b), None) if !a.is_empty() && b.contains('.'))
    }) { return true; }
    if is_jwt_shape(t) { return true; }
    // Bare OTP / PIN.
    if (4..=8).contains(&t.len()) && t.chars().all(|c| c.is_ascii_digit()) { return true; }
    is_luhn_card(t)
}

fn has_secret_assignment(lower: &str) -> bool {
    ["password=", "password:", "passwd=", "pwd=", "api_key=", "api-key=", "apikey=", "secret=", "token="]
        .iter()
        .any(|pat| lower.contains(pat))
}

/// Capture-time version: word boundary + a real value, so ordinary
/// text like "Forgot password: reset here" is still recorded while
/// "password=hunter2x" is not.
fn has_strict_secret_assignment(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    for key in ["password", "passwd", "pwd", "api_key", "api-key", "apikey", "secret", "token"] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(key) {
            let start = from + pos;
            let boundary = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let rest = lower[start + key.len()..].trim_start();
            if boundary {
                if let Some(v) = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')) {
                    let value = v.trim_start().trim_matches(['"', '\'']);
                    if value.chars().take_while(|c| !c.is_whitespace()).count() >= 6 {
                        return true;
                    }
                }
            }
            from = start + key.len();
        }
    }
    false
}

/// JWT shape: three base64url segments.
fn is_jwt_shape(t: &str) -> bool {
    let parts: Vec<&str> = t.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| p.len() >= 8 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

/// Luhn-valid card-like run.
fn is_luhn_card(t: &str) -> bool {
    let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
    if (13..=19).contains(&digits.len()) && t.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == '-') {
        let mut sum = 0u32;
        for (i, c) in digits.chars().rev().enumerate() {
            let mut d = c.to_digit(10).unwrap_or(0);
            if i % 2 == 1 { d *= 2; if d > 9 { d -= 9; } }
            sum += d;
        }
        if sum % 10 == 0 { return true; }
    }
    false
}

/// True when `pat` appears at a word boundary followed by at least
/// `min_tail` token characters, so "slovakia" or a bare "sk-" in prose
/// does not count as a key.
fn has_prefixed_token(lower: &str, pat: &str, min_tail: usize) -> bool {
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(pat) {
        let start = from + pos;
        let boundary = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let tail = lower[start + pat.len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .count();
        if boundary && tail >= min_tail { return true; }
        from = start + pat.len();
    }
    false
}

/// Capture-time skip: high-confidence secrets are never recorded, even
/// when the source app did not mark the copy private. Narrower than
/// looks_secret on purpose: plain emails and bare OTP/PIN codes are
/// still recorded (they are common, low-value copies, and silently
/// dropping them reads as lost history). Existing history is untouched;
/// snippets the user saves on purpose are not filtered either.
fn capture_secret(text: &str) -> bool {
    let t = text.trim();
    let lower = t.to_lowercase();
    if lower.contains("private key-----") { return true; }
    if has_prefixed_token(&lower, "bearer ", 10) { return true; }
    for pat in ["sk-", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "akia", "xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-", "aiza"] {
        if has_prefixed_token(&lower, pat, 8) { return true; }
    }
    has_strict_secret_assignment(&lower) || is_jwt_shape(t) || is_luhn_card(t)
}

fn ask_paste_allowed(kind: &str, text: &str) -> bool {
    kind == "text" && !looks_secret(text)
}

#[derive(Serialize)]
pub struct SafeClip { pub id: u64, pub text: String }

/// Command Bar clipboard search: text only, query required, secrets
/// filtered here, rows truncated. Ask window only.
#[tauri::command]
pub fn clip_safe_list(window: tauri::WebviewWindow, store: State<'_, ClipStore>, query: String) -> Vec<SafeClip> {
    if window.label() != "ask" { return Vec::new(); }
    let q = query.trim().to_lowercase();
    if q.chars().count() < 2 { return Vec::new(); }
    let items = store.items.lock().map(|i| i.clone()).unwrap_or_default();
    let mut out: Vec<SafeClip> = items.iter()
        .filter(|x| x.kind == "text" && x.text.to_lowercase().contains(&q) && !looks_secret(&x.text))
        .take(5)
        .map(|x| SafeClip { id: x.id, text: x.text.chars().take(120).collect() })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.id));
    out
}

/// Thumbnail data for a sealed image (asset protocol cannot read
/// .dpapi). Notch only, inside-dir checked, size capped.
#[tauri::command]
pub fn clip_image_data(window: tauri::WebviewWindow, store: State<'_, ClipStore>, id: u64) -> Result<String, String> {
    if window.label() != "notch" { return Err("not allowed".into()); }
    let item = store.items.lock().ok().and_then(|i| i.iter().find(|x| x.id == id && x.kind == "image").cloned()).ok_or("not found")?;
    let png_bytes = read_png_bytes(&store.dir, &item.image)?;
    use base64::Engine;
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png_bytes)))
}

#[tauri::command]
pub fn clip_copy(app: AppHandle, window: tauri::WebviewWindow, store: State<'_, ClipStore>, id: u64) -> Result<(), String> {
    if window.label() != "notch" {
        return Err("not allowed".into());
    }
    let item = store.items.lock().ok().and_then(|i| i.iter().find(|x| x.id == id).cloned()).ok_or("not found")?;
    copy_item(&app, &store.dir.clone(), &item)
}

// ---------------------------------------------------------- paste-to-target

/// Ordered paste guards, pure and unit-tested: the first failing check
/// decides the copy-only fallback reason.
#[derive(Clone, Copy)]
struct PasteInput {
    target: isize,
    own: isize,
    alive: bool,
    visible: bool,
    shell: bool,
    elevated: bool,
}

#[derive(Debug, PartialEq)]
enum PasteDecision {
    Paste,
    CopyOnly(&'static str),
}

fn classify_paste(i: &PasteInput) -> PasteDecision {
    if i.target == 0 {
        return PasteDecision::CopyOnly("Copied. Open Clipboard with its hotkey to paste straight into an app.");
    }
    if i.target == i.own {
        return PasteDecision::CopyOnly("Copied.");
    }
    if !i.alive || !i.visible {
        return PasteDecision::CopyOnly("Copied. The app you were in is gone.");
    }
    if i.shell {
        return PasteDecision::CopyOnly("Copied.");
    }
    if i.elevated {
        return PasteDecision::CopyOnly("Copied. Windows blocks pasting into an admin window.");
    }
    PasteDecision::Paste
}

fn token_elevated(proc: HANDLE) -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(proc, TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

/// True when the target process is elevated and we are not: UIPI would
/// silently drop the synthetic Ctrl+V, so fall back to copy-only.
fn target_elevated(hwnd: HWND) -> bool {
    if token_elevated(unsafe { GetCurrentProcess() }) {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return false;
    }
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(proc) => {
            let e = token_elevated(proc);
            unsafe {
                let _ = CloseHandle(proc);
            }
            e
        }
        Err(_) => false,
    }
}

fn modifiers_down() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|vk| unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 })
}

fn send_ctrl_v() {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn paste_blocking(app: AppHandle, dir: PathBuf, item: ClipItem, target: isize, own: isize, restore: Option<String>) -> Result<String, String> {
    let hwnd = HWND(target as *mut core::ffi::c_void);
    let (alive, visible, shell, elevated) = if target == 0 {
        (false, false, false, false)
    } else {
        let alive = unsafe { IsWindow(Some(hwnd)) }.as_bool();
        let visible = alive && unsafe { IsWindowVisible(hwnd) }.as_bool();
        let mut buf = [0u16; 64];
        let n = if alive { unsafe { GetClassNameW(hwnd, &mut buf) } } else { 0 };
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        let shell = matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                | "Xaml_WindowedPopupClass" | "Shell_LightDismissOverlay"
        );
        (alive, visible, shell, alive && target_elevated(hwnd))
    };
    let decision = classify_paste(&PasteInput { target, own, alive, visible, shell, elevated });
    // Copy first either way: paste and the copy-only fallback share it.
    copy_item(&app, &dir, &item)?;
    if let PasteDecision::CopyOnly(msg) = decision {
        return Ok(format!("copied:{msg}"));
    }
    crate::notch::collapse_and_restore(&app);
    // Held hotkey modifiers would turn Ctrl+V into Ctrl+Shift+V etc.
    let start = std::time::Instant::now();
    while modifiers_down() && start.elapsed() < Duration::from_millis(800) {
        thread::sleep(Duration::from_millis(15));
    }
    if modifiers_down() {
        return Ok("copied:Copied. Press Ctrl+V to paste.".into());
    }
    if unsafe { GetForegroundWindow() } != hwnd {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        thread::sleep(Duration::from_millis(60));
    }
    if unsafe { GetForegroundWindow() } != hwnd {
        return Ok("copied:Copied. Press Ctrl+V to paste.".into());
    }
    send_ctrl_v();
    if let Some(prev) = restore {
        // Snippet paste must not clobber the user's clipboard.
        thread::sleep(Duration::from_millis(150));
        suppress_next(&app);
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(prev);
        }
        mark_own(&app);
    }
    Ok("pasted".into())
}

/// Click an entry: copy it and paste into the app recorded when the
/// clipboard hotkey opened the panel. Any guard failure degrades to
/// plain copy with a short status the UI shows.
#[tauri::command]
pub async fn clip_paste(app: AppHandle, window: tauri::WebviewWindow, store: State<'_, ClipStore>, id: u64) -> Result<String, String> {
    if !matches!(window.label(), "notch" | "ask") {
        return Err("not allowed".into());
    }
    let item = store.items.lock().ok().and_then(|i| i.iter().find(|x| x.id == id).cloned()).ok_or("not found")?;
    // Ask only ever sees safe-list rows; re-check here so sequential
    // ids cannot enumerate filtered secrets (or non-text entries).
    if window.label() == "ask" && !ask_paste_allowed(&item.kind, &item.text) {
        return Err("not allowed".into());
    }
    let dir = store.dir.clone();
    let target = crate::notch::paste_target(&app);
    let own = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    tauri::async_runtime::spawn_blocking(move || paste_blocking(app, dir, item, target, own, None))
        .await
        .map_err(|e| e.to_string())?
}

/// Read clipboard text only if it is still the same, unmarked copy
/// after the read: a private copy landing mid-read is never used.
fn read_clipboard_text_safe() -> Option<String> {
    let seq = unsafe { GetClipboardSequenceNumber() };
    if excluded_by_source() {
        return None;
    }
    let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
    if unsafe { GetClipboardSequenceNumber() } != seq || excluded_by_source() {
        return None;
    }
    Some(text)
}

/// Paste plain text (a Quick Snippet) into the app that had focus
/// before the panel opened, same path as clip_paste. The text is not
/// recorded in clipboard history.
#[tauri::command]
pub async fn paste_text(
    app: AppHandle,
    window: tauri::WebviewWindow,
    store: State<'_, ClipStore>,
    text: String,
) -> Result<String, String> {
    if !matches!(window.label(), "notch" | "ask") {
        return Err("not allowed".into());
    }
    if text.len() > 64 * 1024 {
        return Err("snippet is too large".into());
    }
    // {clipboard} resolves here: the notch never activates, so the
    // webview cannot read the clipboard. Private-marked clipboard
    // content is never read (excluded_by_source fails closed).
    let prev = read_clipboard_text_safe();
    let (text, restore) = if text.contains("{clipboard}") {
        (text.replace("{clipboard}", prev.as_deref().unwrap_or("")), prev)
    } else {
        (text, prev)
    };
    let item = ClipItem {
        id: 0,
        kind: "text".into(),
        text,
        image: String::new(),
        width: 0,
        height: 0,
        hash: 0,
        ts: 0,
        pinned: false,
        files: Vec::new(),
    };
    let dir = store.dir.clone();
    let target = crate::notch::paste_target(&app);
    let own = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    tauri::async_runtime::spawn_blocking(move || paste_blocking(app, dir, item, target, own, restore))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn clip_delete(app: AppHandle, window: tauri::WebviewWindow, store: State<'_, ClipStore>, id: u64) -> Result<(), String> {
    if window.label() != "notch" {
        return Err("not allowed".into());
    }
    let mut items = store.items.lock().map_err(|_| "clipboard store unavailable".to_string())?;
    if let Some(i) = items.iter().position(|x| x.id == id) {
        let mut next = items.clone();
        let it = next.remove(i);
        store.save(&next)?;
        *items = next;
        if it.kind == "image" {
            remove_image(&store.dir, &it.image);
        }
    }
    drop(items);
    let _ = app.emit_to("notch", "clipboard-changed", ());
    Ok(())
}

#[tauri::command]
pub fn clip_pin(app: AppHandle, window: tauri::WebviewWindow, store: State<'_, ClipStore>, id: u64, pinned: bool) -> Result<(), String> {
    if window.label() != "notch" {
        return Err("not allowed".into());
    }
    let mut items = store.items.lock().map_err(|_| "clipboard store unavailable".to_string())?;
    let mut next = items.clone();
    if let Some(it) = next.iter_mut().find(|x| x.id == id) {
        it.pinned = pinned;
    }
    store.save(&next)?;
    *items = next;
    drop(items);
    let _ = app.emit_to("notch", "clipboard-changed", ());
    Ok(())
}

/// Clear everything except pinned items.
#[tauri::command]
pub fn clip_clear(app: AppHandle, window: tauri::WebviewWindow, store: State<'_, ClipStore>) -> Result<(), String> {
    if window.label() != "settings" && window.label() != "notch" {
        return Err("not allowed".into());
    }
    let mut items = store.items.lock().map_err(|_| "clipboard store unavailable".to_string())?;
    let drop_files: Vec<String> = items
        .iter()
        .filter(|x| !x.pinned && x.kind == "image")
        .map(|x| x.image.clone())
        .collect();
    let next: Vec<ClipItem> = items.iter().filter(|x| x.pinned).cloned().collect();
    store.save(&next)?;
    *items = next;
    drop(items);
    for f in drop_files {
        remove_image(&store.dir, &f);
    }
    let _ = app.emit_to("notch", "clipboard-changed", ());
    Ok(())
}

#[tauri::command]
pub fn copy_text(app: AppHandle, window: tauri::WebviewWindow, text: String, record: Option<bool>) -> Result<(), String> {
    if !matches!(window.label(), "notch" | "settings" | "ask") { return Err("not allowed".into()); }
    // Text copied from Paranoia itself (answers, translations) is recorded in history
    // like any other copy, unless record=false (OCR text is never recorded).
    if record == Some(false) {
        suppress_next(&app);
    }
    let mut cb = arboard::Clipboard::new().map_err(|e| { clear_suppress(&app); e.to_string() })?;
    cb.set_text(text).map_err(|e| { clear_suppress(&app); e.to_string() })?;
    if record == Some(false) {
        mark_own(&app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hash_is_stable_and_distinct() {
        assert_eq!(hash_bytes(b"paranoia"), hash_bytes(b"paranoia"));
        assert_ne!(hash_bytes(b"paranoia"), hash_bytes(b"Paranoia"));
    }
    #[test]
    fn image_inside_only_accepts_direct_children() {
        let base = std::env::temp_dir().join(format!("paranoia-clip-test-{}", std::process::id()));
        let dir = base.join("clipboard");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&dir).unwrap();
        let inside = dir.join("img-1.png");
        let outside = base.join("img-1.png");
        fs::write(&inside, b"x").unwrap();
        fs::write(&outside, b"x").unwrap();
        assert!(image_inside(&dir, &inside.to_string_lossy()));
        assert!(!image_inside(&dir, &outside.to_string_lossy()));
        assert!(!image_inside(&dir, &dir.join("missing.png").to_string_lossy()));
        remove_image(&dir, &outside.to_string_lossy());
        assert!(outside.exists());
        let _ = fs::remove_dir_all(&base);
    }
    #[test]
    fn privacy_markers_fail_closed() {
        assert!(!markers_exclude(&[]));
        assert!(markers_exclude(&[(Marker::Exclude, None)]));
        assert!(markers_exclude(&[(Marker::Ignore, None)]));
        assert!(markers_exclude(&[(Marker::CanHistory, Some(0))]));
        assert!(markers_exclude(&[(Marker::CanCloud, None)]));
        assert!(!markers_exclude(&[(Marker::CanHistory, Some(1)), (Marker::CanCloud, Some(1))]));
    }
    #[test]
    fn sanitize_files_caps_and_dedupes() {
        let many: Vec<String> = (0..600).map(|i| format!(r"C:\f{i}.txt")).collect();
        assert_eq!(sanitize_files(many).len(), MAX_FILES);
        assert_eq!(
            sanitize_files(vec![" C:\\a.txt ".into(), "c:\\A.txt".into(), "".into(), "C:\\b.txt".into()]),
            vec![r"C:\a.txt".to_string(), r"C:\b.txt".to_string()]
        );
    }
    #[test]
    fn sequence_gate_skips_own_suppressed_and_repeats() {
        assert!(should_capture(5, 4, 0, 0, 100));
        assert!(!should_capture(5, 5, 0, 0, 100));
        assert!(!should_capture(5, 4, 5, 0, 100));
        assert!(!should_capture(5, 4, 0, 200, 100));
        assert!(should_capture(5, 4, 0, 50, 100));
    }
    #[test]
    fn cida_offsets_point_at_pidls() {
        let parent = [1u8, 2, 3, 4];
        let child = [5u8, 6];
        let cida = build_cida(&parent, &[&child]);
        let rd = |i: usize| u32::from_le_bytes(cida[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(rd(0), 1);
        assert_eq!(&cida[rd(4)..rd(4) + 4], &parent);
        assert_eq!(&cida[rd(8)..rd(8) + 2], &child);
    }
    #[test]
    fn paste_guards_in_order() {
        let ok = PasteInput { target: 10, own: 20, alive: true, visible: true, shell: false, elevated: false };
        assert_eq!(classify_paste(&ok), PasteDecision::Paste);
        assert!(matches!(classify_paste(&PasteInput { target: 0, ..ok }), PasteDecision::CopyOnly(_)));
        assert!(matches!(classify_paste(&PasteInput { target: 20, ..ok }), PasteDecision::CopyOnly(_)));
        assert!(matches!(classify_paste(&PasteInput { alive: false, ..ok }), PasteDecision::CopyOnly(_)));
        assert!(matches!(classify_paste(&PasteInput { visible: false, ..ok }), PasteDecision::CopyOnly(_)));
        assert!(matches!(classify_paste(&PasteInput { shell: true, ..ok }), PasteDecision::CopyOnly(_)));
        assert!(matches!(classify_paste(&PasteInput { elevated: true, ..ok }), PasteDecision::CopyOnly(_)));
    }
    #[test]
    fn trim_drops_expired_unpinned_keeps_pinned() {
        let old = now_ms().saturating_sub(TTL_MS + 1);
        let mk = |pinned: bool| ClipItem { id: 1, kind: "text".into(), text: "x".into(), image: String::new(), width: 0, height: 0, hash: 0, pinned, ts: old, files: Vec::new() };
        let mut items = vec![mk(false), mk(true)];
        let removed = trim(&mut items);
        assert_eq!(removed.len(), 1);
        assert_eq!(items.len(), 1);
        assert!(items[0].pinned);
    }
    #[test]
    fn secret_classifier_blocks_command_rows() {
        assert!(looks_secret("Authorization: Bearer abcdefgh1234"));
        assert!(looks_secret("key sk-1234567890abcdef"));
        assert!(looks_secret("mail a@b.co hi"));
        assert!(looks_secret("4242 4242 4242 4242"));
        assert!(looks_secret("123456"));
        assert!(looks_secret("aaaaaaaa.bbbbbbbb.cccccccc"));
        assert!(!looks_secret("hello world notes"));
        assert!(!looks_secret("meeting at 1735689600000"));
    }
    #[test]
    fn capture_skips_high_confidence_secrets() {
        // Token prefixes with a real tail, assignments, JWT, card,
        // bearer header and private-key blocks never get recorded.
        assert!(capture_secret("sk-proj-1234567890abcdef"));
        assert!(capture_secret("ghp_1234567890abcdefghij"));
        assert!(capture_secret("AKIAIOSFODNN7EXAMPLE"));
        assert!(capture_secret("xoxb-1234567890-abcdefghij"));
        assert!(capture_secret("AIzaSyA1234567890abcdefghijklmnopqrstu"));
        assert!(capture_secret("Authorization: Bearer abcdefghij1234567890"));
        assert!(capture_secret("password=hunter2hunter2"));
        assert!(capture_secret("https://example.com/cb?token=abcdef123456"));
        assert!(capture_secret("aaaaaaaa.bbbbbbbb.cccccccc"));
        assert!(capture_secret("4242 4242 4242 4242"));
        assert!(capture_secret("-----BEGIN PRIVATE KEY-----"));
    }
    #[test]
    fn capture_keeps_ordinary_copies() {
        // Emails and bare OTP/PIN codes are recorded on purpose; only
        // the Command Bar display filter hides them.
        assert!(!capture_secret("mail a@b.co hi"));
        assert!(!capture_secret("123456"));
        assert!(!capture_secret("hello world notes"));
        assert!(!capture_secret("meeting at 1735689600000"));
        assert!(!capture_secret("trip to slovakia2024"));
        assert!(!capture_secret("Forgot password: reset here"));
        assert!(!capture_secret("token: see docs page"));
        assert!(capture_secret("password: hunter2x"));
        assert!(!capture_secret("the sk- prefix means secret key"));
        assert!(!capture_secret("bearer of bad news"));
    }
    #[test]
    fn ask_paste_rechecks_secret_filter() {
        assert!(ask_paste_allowed("text", "hello world notes"));
        assert!(!ask_paste_allowed("text", "token=abc123"));
        assert!(!ask_paste_allowed("image", ""));
        assert!(!ask_paste_allowed("files", "notes.txt"));
    }
    #[test]
    fn sealed_image_name() {
        assert!(is_sealed_image("img-1.png.dpapi"));
        assert!(!is_sealed_image("img-1.png"));
    }
    #[test]
    fn png_size_guard_rejects_before_allocating() {
        // Sane header passes and returns the decoded size.
        assert_eq!(checked_png_output_size(1920, 1080, || 1920 * 1080 * 4), Ok(1920 * 1080 * 4));
        // Exactly at both caps passes.
        assert_eq!(checked_png_output_size(5000, 4000, || MAX_PNG_OUTPUT_BYTES), Ok(MAX_PNG_OUTPUT_BYTES));
        // Zero, over-pixel-cap and huge dimensions reject without
        // ever evaluating the output size.
        for (w, h) in [(0, 1080), (1920, 0), (5001, 4000), (u32::MAX, u32::MAX)] {
            assert!(checked_png_output_size(w, h, || panic!("must not evaluate")).is_err(), "{w}x{h}");
        }
        // Decoded buffer over the byte cap rejects even under the pixel cap.
        assert!(checked_png_output_size(5000, 4000, || MAX_PNG_OUTPUT_BYTES + 1).is_err());
    }
}
