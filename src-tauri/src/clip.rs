//! Clipboard history: text and images, unlimited, stored only on this PC.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

const MAX_TEXT: usize = 200_000;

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
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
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
        let items = fs::read_to_string(dir.join("history.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        ClipStore { dir, items: Mutex::new(items), own_seq: AtomicU32::new(0) }
    }

    fn save(&self, items: &[ClipItem]) {
        if let Ok(s) = serde_json::to_string(items) {
            let tmp = self.dir.join("history.json.tmp");
            if fs::write(&tmp, s).is_ok() {
                let _ = fs::rename(tmp, self.dir.join("history.json"));
            }
        }
    }

    fn push(&self, mut item: ClipItem) -> bool {
        let Ok(mut items) = self.items.lock() else { return false };
        // Same content again: move the old entry to the top instead of duplicating it.
        if let Some(i) = items.iter().position(|x| x.kind == item.kind && x.hash == item.hash) {
            let mut old = items.remove(i);
            old.ts = item.ts;
            if item.kind == "image" && !item.image.is_empty() && item.image != old.image {
                let _ = fs::remove_file(&item.image);
            }
            items.insert(0, old);
        } else {
            item.id = items.iter().map(|x| x.id).max().unwrap_or(0) + 1;
            items.insert(0, item);
        }
        self.save(&items);
        true
    }
}

/// Password managers and other apps mark private copies with these standard formats.
/// Paranoia honors them and does not record such copies.
fn excluded_by_source() -> bool {
    use clipboard_win::raw;
    let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) else { return false };
    for name in ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"] {
        if let Some(f) = raw::register_format(name) {
            if raw::is_format_avail(f.get()) {
                return true;
            }
        }
    }
    for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        if let Some(f) = raw::register_format(name) {
            if raw::is_format_avail(f.get()) {
                let mut buf = [0u8; 4];
                if raw::get(f.get(), &mut buf).is_ok() && u32::from_le_bytes(buf) == 0 {
                    return true;
                }
            }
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
            if store.own_seq.load(Ordering::SeqCst) == seq {
                continue;
            }
            // Give the source app a moment to finish writing all formats.
            thread::sleep(Duration::from_millis(60));
            if excluded_by_source() {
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
                let hash = hash_bytes(&img.bytes);
                let path = store.dir.join(format!("img-{ts}.png"));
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
    wr.write_image_data(rgba).map_err(|e| e.to_string())
}

/// Mark the clipboard change we are about to cause as ours, so it is not re-recorded.
pub fn mark_own(app: &AppHandle) {
    let seq = unsafe { GetClipboardSequenceNumber() };
    app.state::<ClipStore>().own_seq.store(seq, Ordering::SeqCst);
}

#[tauri::command]
pub fn clip_list(store: State<'_, ClipStore>, query: String, limit: usize) -> (Vec<ClipItem>, usize) {
    let items = store.items.lock().map(|i| i.clone()).unwrap_or_default();
    let total = items.len();
    let q = query.to_lowercase();
    let mut out: Vec<ClipItem> = items
        .into_iter()
        .filter(|x| q.is_empty() || (x.kind == "text" && x.text.to_lowercase().contains(&q)))
        .collect();
    out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.ts.cmp(&a.ts)));
    out.truncate(limit.max(1));
    // Keep payloads small: long texts are trimmed in the list view.
    for x in out.iter_mut() {
        if x.text.len() > 2000 {
            x.text = x.text.chars().take(2000).collect();
        }
    }
    (out, total)
}

#[tauri::command]
pub fn clip_copy(app: AppHandle, store: State<'_, ClipStore>, id: u64) -> Result<(), String> {
    let item = store.items.lock().ok().and_then(|i| i.iter().find(|x| x.id == id).cloned()).ok_or("not found")?;
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    if item.kind == "text" {
        cb.set_text(item.text).map_err(|e| e.to_string())?;
    } else {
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
    mark_own(&app);
    Ok(())
}

#[tauri::command]
pub fn clip_delete(app: AppHandle, store: State<'_, ClipStore>, id: u64) {
    if let Ok(mut items) = store.items.lock() {
        if let Some(i) = items.iter().position(|x| x.id == id) {
            let it = items.remove(i);
            if it.kind == "image" {
                let _ = fs::remove_file(it.image);
            }
            store.save(&items);
        }
    }
    let _ = app.emit("clipboard-changed", ());
}

#[tauri::command]
pub fn clip_pin(app: AppHandle, store: State<'_, ClipStore>, id: u64, pinned: bool) {
    if let Ok(mut items) = store.items.lock() {
        if let Some(it) = items.iter_mut().find(|x| x.id == id) {
            it.pinned = pinned;
        }
        store.save(&items);
    }
    let _ = app.emit("clipboard-changed", ());
}

/// Clear everything except pinned items.
#[tauri::command]
pub fn clip_clear(app: AppHandle, store: State<'_, ClipStore>) {
    if let Ok(mut items) = store.items.lock() {
        for it in items.iter().filter(|x| !x.pinned && x.kind == "image") {
            let _ = fs::remove_file(&it.image);
        }
        items.retain(|x| x.pinned);
        store.save(&items);
    }
    let _ = app.emit("clipboard-changed", ());
}

/// Delete all clipboard history, pinned items included (delete-all-data).
#[tauri::command]
pub fn clip_clear_all(app: AppHandle, store: State<'_, ClipStore>) {
    if let Ok(mut items) = store.items.lock() {
        for it in items.iter().filter(|x| x.kind == "image") {
            let _ = fs::remove_file(&it.image);
        }
        items.clear();
        store.save(&items);
    }
    let _ = app.emit("clipboard-changed", ());
}

#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    // Text copied from Paranoia itself (answers, translations) is recorded in history
    // like any other copy.
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(text).map_err(|e| e.to_string())
}
