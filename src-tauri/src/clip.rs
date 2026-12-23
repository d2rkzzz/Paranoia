//! Clipboard history: text and images, capped, stored only on this PC.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use windows::Win32::System::{DataExchange::GetClipboardSequenceNumber, SystemInformation::GetTickCount64};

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

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: u64,
    pub kind: String, // "text" | "image"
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
}

pub struct ClipStore {
    dir: PathBuf,
    items: Mutex<Vec<ClipItem>>,
    own_seq: AtomicU32,
    suppress_until: AtomicU64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Image paths come back from history.json on disk. Only ever open or
/// delete a file that canonicalizes to directly inside the clipboard
/// directory, so a tampered history cannot point at arbitrary files.
fn image_inside(dir: &std::path::Path, image: &str) -> bool {
    let (Ok(dir), Ok(file)) = (fs::canonicalize(dir), fs::canonicalize(image)) else {
        return false;
    };
    file.parent() == Some(dir.as_path())
}

fn remove_image(dir: &std::path::Path, image: &str) {
    if image_inside(dir, image) {
        let _ = fs::remove_file(image);
    }
}

fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

impl ClipStore {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("Paranoia")).join("clipboard");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("history.json");
        let mut items: Vec<ClipItem> = match fs::read_to_string(&path) {
            Ok(s) => match serde_json::from_str(&s) {
                Ok(v) => v,
                Err(_) => {
                    // Back the corrupt file up before any save overwrites it.
                    crate::kv::backup_corrupt(&path);
                    Vec::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => {
                crate::kv::backup_corrupt(&path);
                Vec::new()
            }
        };
        // Clear after PC restart (default on): boot time from uptime.
        // Store last boot in clipboard dir; new boot + setting on clears
        // unpinned only, pinned stay.
        {
            let boot_ms = now_ms().saturating_sub(unsafe { GetTickCount64() });
            let boot_path = dir.join("boot.json");
            let last_boot: u64 = fs::read_to_string(&boot_path).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            let clear_on = app.try_state::<crate::kv::Kv>()
                .and_then(|kv| kv.get("settings"))
                .and_then(|s| s.get("clipboardClearOnRestart").and_then(|v| v.as_bool()))
                .unwrap_or(true);
            if clear_on && last_boot != 0 && boot_ms.abs_diff(last_boot) > 120_000 {
                let removed: Vec<ClipItem> = items.iter().filter(|x| !x.pinned).cloned().collect();
                items.retain(|x| x.pinned);
                for it in removed.iter().filter(|x| x.kind == "image") { remove_image(&dir, &it.image); }
            }
            let _ = fs::write(&boot_path, boot_ms.to_string());
        }
        let store = ClipStore { dir, items: Mutex::new(Vec::new()), own_seq: AtomicU32::new(0), suppress_until: AtomicU64::new(0) };
        let trimmed = trim(&mut items);
        if !trimmed.is_empty() && store.save(&items).is_ok() {
            for it in trimmed.iter().filter(|x| x.kind == "image") {
                remove_image(&store.dir, &it.image);
            }
        }
        let _ = store.save(&items);
        if let Ok(mut slot) = store.items.lock() {
            *slot = items;
        }
        store
    }

    fn save(&self, items: &[ClipItem]) -> Result<(), String> {
        let s = serde_json::to_string(items).map_err(|e| e.to_string())?;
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
fn excluded_by_source() -> bool {
    use clipboard_win::raw;
    // Fail closed: if the privacy markers cannot be checked, do not record.
    let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) else { return true };
    for name in ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"] {
        match raw::register_format(name) {
            Some(f) if raw::is_format_avail(f.get()) => return true,
            Some(_) => {}
            None => return true,
        }
    }
    for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        match raw::register_format(name) {
            Some(f) if raw::is_format_avail(f.get()) => {
                let mut buf = [0u8; 4];
                match raw::get(f.get(), &mut buf) {
                    Ok(_) if u32::from_le_bytes(buf) != 0 => {}
                    // Explicit 0, or unreadable marker: do not record.
                    _ => return true,
                }
            }
            Some(_) => {}
            None => return true,
        }
    }
    false
}

pub fn start(app: AppHandle) {
    thread::spawn(move || {
        let mut last_seq = unsafe { GetClipboardSequenceNumber() };
        loop {
            thread::sleep(Duration::from_millis(700));
            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq == last_seq {
                continue;
            }
            last_seq = seq;
            let store = app.state::<ClipStore>();
            // Suppress window expires: a set that produced no sequence
            // change must not eat the next genuine copy minutes later.
            if store.suppress_until.swap(0, Ordering::SeqCst) > now_ms() {
                continue;
            }
            if store.own_seq.load(Ordering::SeqCst) == seq {
                continue;
            }
            // Settings off switch: clipboardHistory=false stops recording
            // (existing history is kept until the user clears it).
            let recording_off = app
                .state::<crate::kv::Kv>()
                .get("settings")
                .and_then(|s| s.get("clipboardHistory").and_then(|v| v.as_bool()))
                == Some(false);
            if recording_off {
                continue;
            }
            // Give the source app a moment to finish writing all formats.
            thread::sleep(Duration::from_millis(60));
            if excluded_by_source() {
                continue;
            }
            // A newer copy landed while we checked: let the next pass handle
            // it under its own privacy markers instead of recording it here.
            if unsafe { GetClipboardSequenceNumber() } != seq {
                continue;
            }
            let Ok(mut cb) = arboard::Clipboard::new() else { continue };
            let ts = now_ms();
            let mut added = false;
            if let Ok(text) = cb.get_text() {
                if !text.trim().is_empty() {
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
                    });
                }
            } else if let Ok(img) = cb.get_image() {
                if (img.width as u64) * (img.height as u64) > MAX_IMAGE_PIXELS || img.bytes.len() > MAX_IMAGE_BYTES {
                    continue;
                }
                let hash = hash_bytes(&img.bytes);
                // Fresh name only: never overwrite (or later delete) a file an
                // existing history entry already references.
                let mut path = store.dir.join(format!("img-{ts}.png"));
                let mut n = 1;
                while path.exists() {
                    path = store.dir.join(format!("img-{ts}-{n}.png"));
                    n += 1;
                }
                if write_png(&path, img.width as u32, img.height as u32, &img.bytes).is_ok() {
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
                    });
                    if !added {
                        // Save failed: the new file has no history entry.
                        let _ = fs::remove_file(&path);
                    }
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
            if added {
                let _ = app.emit("clipboard-changed", ());
            }
        }
    });
}

fn write_png(path: &PathBuf, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let f = fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgba).map_err(|e| e.to_string())?;
    // finish() writes IEND and flushes; without it WebView2 can reject
    // the PNG as truncated and show a broken thumbnail.
    wr.finish().map_err(|e| e.to_string())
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
        "link" => {
            let t = x.text.trim_start().to_lowercase();
            x.kind == "text" && (t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www."))
        }
        "pinned" => x.pinned,
        _ => true,
    };
    let mut out: Vec<ClipItem> = items
        .into_iter()
        .filter(|x| keep(x) && (q.is_empty() || (x.kind == "text" && x.text.to_lowercase().contains(&q))))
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

#[tauri::command]
pub fn clip_copy(app: AppHandle, window: tauri::WebviewWindow, store: State<'_, ClipStore>, id: u64) -> Result<(), String> {
    if window.label() != "notch" {
        return Err("not allowed".into());
    }
    let item = store.items.lock().ok().and_then(|i| i.iter().find(|x| x.id == id).cloned()).ok_or("not found")?;
    suppress_next(&app);
    let result = (|| -> Result<(), String> {
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        if item.kind == "text" {
            cb.set_text(item.text).map_err(|e| e.to_string())?;
        } else {
            if !image_inside(&store.dir, &item.image) { return Err("image outside clipboard folder".into()); }
            let dec = png::Decoder::new(std::io::BufReader::new(fs::File::open(&item.image).map_err(|e| e.to_string())?));
            let mut reader = dec.read_info().map_err(|e| e.to_string())?;
            let mut buf = vec![0; reader.output_buffer_size()];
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
            mark_own(&app);
            Ok(())
        }
        Err(e) => {
            clear_suppress(&app);
            Err(e)
        }
    }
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
    let _ = app.emit("clipboard-changed", ());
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
    let _ = app.emit("clipboard-changed", ());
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
    let _ = app.emit("clipboard-changed", ());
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
    fn trim_drops_expired_unpinned_keeps_pinned() {
        let old = now_ms().saturating_sub(TTL_MS + 1);
        let mk = |pinned: bool| ClipItem { id: 1, kind: "text".into(), text: "x".into(), image: String::new(), width: 0, height: 0, hash: 0, pinned, ts: old };
        let mut items = vec![mk(false), mk(true)];
        let removed = trim(&mut items);
        assert_eq!(removed.len(), 1);
        assert_eq!(items.len(), 1);
        assert!(items[0].pinned);
    }
}
