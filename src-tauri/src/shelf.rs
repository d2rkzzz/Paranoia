//! Shelf file drops, saved in Rust.
//!
//! Delivery is Tauri's own drag-drop: the `WindowEvent::DragDrop` handler
//! in lib.rs (Enter/Over/Drop/Leave) plus the JS `onDragDropEvent`
//! fallback in Notch.tsx. Both end up saving through the same kv schema,
//! and dedupe in add_paths (and in the JS handler) makes a double
//! delivery harmless. No custom COM drop target: that broke the build
//! four times running, green build first.

use std::time::{SystemTime, UNIX_EPOCH};
use crate::sys::is_unc;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, serde::Serialize)]
struct ShelfDrag {
    over: bool,
    added: Option<usize>,
    /// Why nothing was added: "network" | "full" | "duplicate" | "save".
    reason: Option<&'static str>,
    /// Drop carried no usable path: flash "Nothing to add", not the
    /// duplicate-drop label added == 0 would otherwise pick.
    empty: bool,
}

fn emit_drag(app: &AppHandle, over: bool, added: Option<usize>) {
    emit_drag_empty(app, over, added, false, None);
}

fn emit_drag_empty(app: &AppHandle, over: bool, added: Option<usize>, empty: bool, reason: Option<&'static str>) {
    let _ = app.emit_to("notch", "shelf-drag", ShelfDrag { over, added, empty, reason });
}

/// True when a drop carried no usable path at all.
fn drop_empty(paths: &[std::path::PathBuf]) -> bool {
    paths.iter().all(|p| p.to_string_lossy().trim().is_empty())
}

/// Shelf size cap: oldest entries stay until removed; new drops past
/// the cap are refused (added count says so) instead of growing forever.
const SHELF_CAP: usize = 200;

/// Add paths to the shelf kv (schema: [{path, name, added}], newest first).
/// Returns how many were actually added (case-insensitive dedupe, UNC
/// refused, cap enforced). 0 also when the save failed: success is
/// never reported for a write that did not reach disk.
pub fn add_paths(app: &AppHandle, paths: &[std::path::PathBuf]) -> (usize, Option<&'static str>) {
    let kv = app.state::<crate::kv::Kv>();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    // Whole read-modify-write under the kv lock: a concurrent drop or
    // picker add cannot clobber this one with a stale list.
    let mut added = 0usize;
    let mut reason: Option<&'static str> = None;
    let saved = kv.update_and_emit(app, "shelf", |current| {
        let mut list: Vec<serde_json::Value> = current
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let mut known: std::collections::HashSet<String> = list
            .iter()
            .filter_map(|i| i.get("path").and_then(|p| p.as_str()).map(|p| p.to_lowercase()))
            .collect();
        let mut add: Vec<serde_json::Value> = Vec::new();
        for path in paths {
            if list.len() + add.len() >= SHELF_CAP {
                reason = Some("full");
                break;
            }
            let s = path.to_string_lossy().trim().to_string();
            // UNC never enters the shelf: probing/opening it later would
            // reach out to a network host the dropper chose.
            if s.is_empty() {
                continue;
            }
            if is_unc(&s) {
                reason = Some("network");
                continue;
            }
            if !known.insert(s.to_lowercase()) {
                if reason.is_none() { reason = Some("duplicate"); }
                continue;
            }
            // Full name kept; the tile strips the extension once for display
            // (stripping here too ate "My.App" from "My.App.lnk").
            let base = s.rsplit(['\\', '/']).next().unwrap_or(&s).to_string();
            add.push(serde_json::json!({ "path": s, "name": base, "added": now }));
        }
        added = add.len();
        if added == 0 {
            return None;
        }
        add.append(&mut list);
        Some(serde_json::Value::Array(add))
    });
    if saved {
        (added, if added > 0 { None } else { reason })
    } else if added > 0 {
        (0, Some("save"))
    } else {
        (0, reason)
    }
}

pub fn on_drag_over(app: &AppHandle) {
    crate::notch::set_dragging(app, true);
    // Land on the Shelf section no matter where the drag started (Home,
    // collapsed pill): no pre-selecting Shelf before dragging.
    let _ = app.emit_to("notch", "notch-open", "shelf".to_string());
    emit_drag(app, true, None);
}

pub fn on_drag_leave(app: &AppHandle) {
    emit_drag(app, false, None);
    crate::notch::set_dragging(app, false);
}

pub fn on_drop(app: &AppHandle, paths: Vec<std::path::PathBuf>) {
    let empty = drop_empty(&paths);
    let (added, reason) = add_paths(app, &paths);
    emit_drag_empty(app, false, Some(added), empty, reason);
    crate::notch::set_dragging(app, false);
}

/// Guaranteed path onto the Shelf: native file picker (all files, .lnk
/// included). Non-blocking callback; picked paths save through add_paths.
#[tauri::command]
pub fn shelf_add_files(app: AppHandle, window: tauri::WebviewWindow) {
    if window.label() != "notch" {
        return;
    }
    use tauri_plugin_dialog::DialogExt;
    let handle = app.clone();
    app.dialog()
        .file()
        .set_title("Add to Shelf")
        .pick_files(move |paths| {
            if let Some(paths) = paths {
                let paths: Vec<std::path::PathBuf> =
                    paths.into_iter().filter_map(|p| p.into_path().ok()).collect();
                let (added, reason) = add_paths(&handle, &paths);
                emit_drag_empty(&handle, false, Some(added), false, reason);
            }
        });
}

/// Tile metadata for the Shelf grid: size, folder?, exists?, and the real
/// Windows icon as a PNG data URL (None -> frontend generic tile).
#[derive(Clone, serde::Serialize)]
pub struct ShelfMeta {
    path: String,
    size: Option<u64>,
    is_dir: bool,
    exists: bool,
    icon: Option<String>,
}

#[tauri::command]
pub async fn shelf_meta(window: tauri::WebviewWindow, paths: Vec<String>) -> Vec<ShelfMeta> {
    if window.label() != "notch" {
        return Vec::new();
    }
    // Bounded, off the main thread: 4 workers, each item in its own
    // thread with an 8s cap so a hung drive cannot block the queue.
    // A root (drive) that times out once is marked stuck: later items on
    // it skip shell image work. UNC paths are never probed at all.
    let paths: Vec<String> = paths.into_iter().take(500).collect();
    tauri::async_runtime::spawn_blocking(move || {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Arc, Mutex};
        let paths = Arc::new(paths);
        let next = Arc::new(AtomicUsize::new(0));
        let stuck: Arc<Mutex<std::collections::HashSet<String>>> = Arc::new(Mutex::new(Default::default()));
        let results: Arc<Mutex<Vec<Option<ShelfMeta>>>> =
            Arc::new(Mutex::new((0..paths.len()).map(|_| None).collect()));
        let workers = 4.min(paths.len().max(1));
        let mut handles = Vec::new();
        for _ in 0..workers {
            let (paths, next, stuck, results) = (paths.clone(), next.clone(), stuck.clone(), results.clone());
            handles.push(std::thread::spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = paths.get(i).cloned() else { break };
                let root = path_root(&path);
                let skip_shell = stuck.lock().map(|g| g.contains(&root)).unwrap_or(false);
                let (tx, rx) = mpsc::channel();
                let item_path = path.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(meta_for(&item_path, skip_shell));
                });
                let meta = match rx.recv_timeout(std::time::Duration::from_secs(8)) {
                    Ok(m) => m,
                    Err(_) => {
                        if let Ok(mut g) = stuck.lock() {
                            g.insert(root);
                        }
                        ShelfMeta { path, size: None, is_dir: false, exists: false, icon: None }
                    }
                };
                if let Ok(mut r) = results.lock() {
                    r[i] = Some(meta);
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
        let mut out = Vec::new();
        if let Ok(mut r) = results.lock() {
            for slot in r.iter_mut() {
                if let Some(m) = slot.take() {
                    out.push(m);
                }
            }
        }
        out
    })
    .await
    .unwrap_or_default()
}

/// Drive/root prefix used for the stuck-root cutoff ("c:", "\\server").
fn path_root(path: &str) -> String {
    let lower = path.to_lowercase();
    if let Some(rest) = lower.strip_prefix("\\\\") {
        return rest.split('\\').next().unwrap_or("").to_string();
    }
    lower.chars().take(2).collect()
}

fn meta_for(path: &str, skip_shell: bool) -> ShelfMeta {
    let unc = is_unc(path);
    let md = if unc { None } else { std::fs::metadata(path).ok() };
    let icon = if skip_shell {
        None
    } else {
        md.as_ref().and_then(|m| {
            if m.is_file() && thumb_kind(path).is_some() {
                thumbnail_data_url(path, m).or_else(|| icon_data_url(path))
            } else {
                icon_data_url(path)
            }
        })
    };
    ShelfMeta {
        exists: md.is_some(),
        is_dir: md.as_ref().map(|m| m.is_dir()).unwrap_or(false),
        size: md.as_ref().filter(|m| m.is_file()).map(|m| m.len()),
        icon,
        path: path.to_string(),
    }
}

/// Real thumbnails only for picture/video/PDF; everything else keeps the
/// Explorer icon. Routing is by extension, shell decides the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ThumbKind {
    Picture,
    Video,
    Pdf,
}

pub(crate) fn thumb_kind(path: &str) -> Option<ThumbKind> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    if path.len() == ext.len() {
        return None;
    }
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "heic" | "heif" | "avif" => Some(ThumbKind::Picture),
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "mpg" | "mpeg" => Some(ThumbKind::Video),
        "pdf" => Some(ThumbKind::Pdf),
        _ => None,
    }
}

/// Backend thumbnail cache keyed by canonical path, validated against
/// (mtime, size) so an edited file re-thumbnails. Byte-capped; a full
/// cache clears instead of growing (frontend LRU holds the hot set).
struct ThumbEntry {
    mtime_ms: u64,
    size: u64,
    url: String,
}

static THUMB_CACHE: std::sync::Mutex<Option<std::collections::HashMap<String, ThumbEntry>>> =
    std::sync::Mutex::new(None);
const THUMB_CACHE_CAP: usize = 32 * 1024 * 1024;

fn cache_fresh(entry_mtime: u64, entry_size: u64, mtime: u64, size: u64) -> bool {
    entry_mtime == mtime && entry_size == size
}

pub(crate) fn thumbnail_data_url(path: &str, md: &std::fs::Metadata) -> Option<String> {
    let mtime_ms = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let size = md.len();
    let key = std::fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| path.to_string());
    if let Ok(mut guard) = THUMB_CACHE.lock() {
        let cache = guard.get_or_insert_with(Default::default);
        if let Some(e) = cache.get(&key) {
            if cache_fresh(e.mtime_ms, e.size, mtime_ms, size) {
                return Some(e.url.clone());
            }
        }
    }
    let url = shell_thumbnail(path)?;
    if let Ok(mut guard) = THUMB_CACHE.lock() {
        let cache = guard.get_or_insert_with(Default::default);
        let total: usize = cache.values().map(|e| e.url.len()).sum();
        if total + url.len() > THUMB_CACHE_CAP {
            cache.clear();
        }
        cache.insert(key, ThumbEntry { mtime_ms, size, url: url.clone() });
    }
    Some(url)
}

/// IShellItemImageFactory thumbnail (96px, thumbnail-only so a missing
/// thumbnail falls back to the icon instead of a generic shell image).
fn shell_thumbnail(path: &str) -> Option<String> {
    shell_item_image(path, true)
}

/// IShellItemImageFactory image: thumbnail-only for media, icon-only
/// for shortcuts (.url/.lnk) so the shell resolves the same icon
/// Explorer shows instead of a generic document/FILE tile.
fn shell_item_image(path: &str, thumbnail_only: bool) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY};
    unsafe {
        // Only uninitialize when init succeeded (S_OK/S_FALSE): on
        // RPC_E_CHANGED_MODE this thread is STA and an unconditional
        // CoUninitialize decremented the UI thread's COM refcount.
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let factory: windows::core::Result<IShellItemImageFactory> =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None);
        let out = factory.ok().and_then(|f| {
            let flags = if thumbnail_only { SIIGBF_THUMBNAILONLY } else { SIIGBF_ICONONLY };
            let hbm = f.GetImage(SIZE { cx: 96, cy: 96 }, flags).ok()?;
            let url = hbitmap_png(hbm, thumbnail_only);
            let _ = DeleteObject(hbm.into());
            url
        });
        if com_ok {
            CoUninitialize();
        }
        out
    }
}

/// HBITMAP (32bpp) -> PNG data URL. Thumbnails arrive premultiplied;
/// un-premultiply so edges do not darken on the panel.
fn hbitmap_png(hbm: windows::Win32::Graphics::Gdi::HBITMAP, unpremultiply: bool) -> Option<String> {
    use base64::Engine;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BI_RGB, DIB_RGB_COLORS,
    };
    unsafe {
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            hbm.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut BITMAP as *mut core::ffi::c_void),
        );
        let (w, h) = (bmp.bmWidth, bmp.bmHeight);
        if got == 0 || !(1..=512).contains(&w) || !(1..=512).contains(&h) {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            dc,
            hbm,
            0,
            h as u32,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if lines == 0 {
            return None;
        }
        let any_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2); // BGRA -> RGBA
            if !any_alpha {
                px[3] = 255;
            } else if unpremultiply && px[3] > 0 && px[3] < 255 {
                let a = px[3] as u32;
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255) / a).min(255) as u8;
                }
            }
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(png::Compression::Fast);
            enc.set_filter(png::FilterType::NoFilter);
            let mut wr = enc.write_header().ok()?;
            wr.write_image_data(&buf).ok()?;
        }
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(out)
        ))
    }
}

/// The icon Explorer shows for this path, via SHGetFileInfoW (large icon),
/// converted HICON -> 32bpp BGRA -> PNG. Signatures verified against the
/// windows 0.62.2 crate source; every failure path returns None so the
/// frontend falls back to a generic tile instead of breaking the Shelf.
/// Steam game shortcuts are .url files: the real icon lives in the
/// IconFile= line inside, and asking Windows for the .url itself returns
/// a generic white document. Resolve that line first when it exists.
fn expand_env(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut rest = v;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(val) => out.push_str(&val),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// IconFile= value from .url text, resolved against the shortcut's
/// folder when relative; None when missing/UNC/not on disk.
fn parse_icon_file(text: &str, base_dir: Option<&std::path::Path>) -> Option<String> {
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("IconFile") {
                let v = expand_env(v.trim().trim_matches('"'));
                if v.is_empty() || is_unc(&v) {
                    return None;
                }
                let p = std::path::Path::new(&v);
                let full = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    base_dir?.join(p)
                };
                if full.exists() && !is_unc(&full.to_string_lossy()) {
                    return Some(full.to_string_lossy().into_owned());
                }
                return None;
            }
        }
    }
    None
}

/// IconIndex= value from .url text (0 when missing/invalid).
fn parse_icon_index(text: &str) -> i32 {
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("IconIndex") {
                return v.trim().parse::<i32>().ok().filter(|i| (0..=1024).contains(i)).unwrap_or(0);
            }
        }
    }
    0
}

/// .url text: usually ANSI, sometimes UTF-16LE. Lossy either way so one
/// accented byte cannot drop the whole IconFile line.
fn decode_url_text(bytes: &[u8]) -> String {
    let utf16 = bytes.starts_with(&[0xFF, 0xFE])
        || (bytes.len() > 3 && bytes[1] == 0 && bytes[3] == 0 && bytes[0] != 0);
    if utf16 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .skip_while(|u| *u == 0xFEFF)
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// For a .url, the (IconFile, IconIndex) it points at; the path itself
/// and 0 when there is no usable IconFile on disk.
fn icon_source_path(path: &str) -> (String, i32) {
    if !path.to_lowercase().ends_with(".url") {
        return (path.to_string(), 0);
    }
    let Ok(bytes) = std::fs::read(path) else {
        return (path.to_string(), 0);
    };
    let text = decode_url_text(&bytes);
    match parse_icon_file(&text, std::path::Path::new(path).parent()) {
        Some(icon) => (icon, parse_icon_index(&text)),
        None => (path.to_string(), 0),
    }
}

/// HICON -> PNG data URL; consumes and destroys the icon.
fn hicon_png(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<String> {
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};
    unsafe {
        let mut ii = ICONINFO::default();
        let out = if GetIconInfo(hicon, &mut ii).is_ok() && !ii.hbmColor.is_invalid() {
            hbitmap_png(ii.hbmColor, false)
        } else {
            None
        };
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        let _ = DestroyIcon(hicon);
        out
    }
}

/// Icon at `index` straight out of an .ico/.exe/.dll (ExtractIconExW).
fn extract_icon_data_url(path: &str, index: i32) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ExtractIconExW;
    use windows::Win32::UI::WindowsAndMessaging::HICON;
    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut large = HICON::default();
        let count = ExtractIconExW(PCWSTR(wide.as_ptr()), index, Some(&mut large), None, 1);
        if count == 0 || large.is_invalid() {
            return None;
        }
        hicon_png(large)
    }
}

/// SHGetFileInfoW large icon for a path.
fn shget_icon_data_url(path: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut info = SHFILEINFOW::default();
        let res = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res == 0 || info.hIcon.is_invalid() {
            return None;
        }
        hicon_png(info.hIcon)
    }
}

pub(crate) fn icon_data_url(path: &str) -> Option<String> {
    let lower = path.to_lowercase();
    if lower.ends_with(".url") {
        // Asking the shell for a .url itself SUCCEEDS with a generic
        // blank page (Steam game shortcuts: Wallpaper Engine, Deadlock),
        // so the real icon must come from IconFile= first; shell on the
        // shortcut is only the fallback when IconFile is unusable.
        let (resolved, index) = icon_source_path(path);
        if resolved != path {
            if let Some(url) = extract_icon_data_url(&resolved, index)
                .or_else(|| extract_icon_data_url(&resolved, 0))
                .or_else(|| shget_icon_data_url(&resolved))
                .or_else(|| shell_item_image(&resolved, false))
            {
                return Some(url);
            }
        }
        return shell_item_image(path, false).or_else(|| shget_icon_data_url(path));
    }
    if lower.ends_with(".lnk") {
        // .lnk: shell resolves the target icon Explorer shows.
        if let Some(url) = shell_item_image(path, false) {
            return Some(url);
        }
    }
    shget_icon_data_url(path).or_else(|| shell_item_image(path, false))
}

#[cfg(test)]
mod tests {
    use super::{
        cache_fresh, decode_url_text, drop_empty, expand_env, is_unc, parse_icon_file, parse_icon_index,
        path_root, thumb_kind, ThumbKind,
    };
    #[test]
    fn unc_paths_detected_local_paths_allowed() {
        assert!(is_unc(r"\\attacker\share\icon.ico"));
        assert!(is_unc("//attacker/share/icon.ico"));
        assert!(is_unc(r"\\?\UNC\attacker\share\icon.ico"));
        assert!(is_unc(r"\/attacker\share\icon.ico"));
        assert!(is_unc(r"/\attacker/share/icon.ico"));
        assert!(!is_unc(r"C:\Games\icon.ico"));
        assert!(!is_unc(r"\\?\C:\Games\icon.ico"));
        assert!(!is_unc("//?/C:/Games/icon.ico"));
        assert!(!is_unc(r"\\.\C:\Games\icon.ico"));
        assert!(!is_unc("relative/icon.ico"));
    }
    #[test]
    fn icon_file_parsing_env_relative_and_unc() {
        // SAFETY: single-threaded test env set, unique name.
        std::env::set_var("PARANOIA_TEST_ICON_DIR", r"C:\Games");
        assert_eq!(expand_env(r"%PARANOIA_TEST_ICON_DIR%\a.ico"), r"C:\Games\a.ico");
        assert_eq!(expand_env(r"%NOPE_MISSING_VAR%\a.ico"), r"%NOPE_MISSING_VAR%\a.ico");
        // UNC IconFile never probed, missing file rejected.
        assert_eq!(parse_icon_file(r"IconFile=\\attacker\share\a.ico", None), None);
        assert_eq!(parse_icon_file(r"IconFile=C:\nope\missing.ico", None), None);
        assert_eq!(parse_icon_file("[InternetShortcut]\nURL=steam://x", None), None);
    }
    #[test]
    fn icon_index_and_url_text_decoding() {
        assert_eq!(parse_icon_index("[InternetShortcut]\nIconIndex=3"), 3);
        assert_eq!(parse_icon_index("IconIndex=0"), 0);
        assert_eq!(parse_icon_index("URL=steam://rungameid/431960"), 0);
        assert_eq!(parse_icon_index("IconIndex=-1"), 0);
        assert_eq!(parse_icon_index("IconIndex=junk"), 0);
        // UTF-16LE .url (BOM) still yields its IconFile line.
        let text = "[InternetShortcut]\r\nIconFile=C:\\Games\\we.ico\r\nIconIndex=0";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(decode_url_text(&bytes), text);
        assert_eq!(decode_url_text(text.as_bytes()), text);
    }
    #[test]
    fn thumb_routing_only_picture_video_pdf() {
        assert_eq!(thumb_kind(r"C:\a\photo.JPG"), Some(ThumbKind::Picture));
        assert_eq!(thumb_kind(r"C:\a\clip.mkv"), Some(ThumbKind::Video));
        assert_eq!(thumb_kind(r"C:\a\doc.pdf"), Some(ThumbKind::Pdf));
        assert_eq!(thumb_kind(r"C:\a\game.url"), None);
        assert_eq!(thumb_kind(r"C:\a\app.exe"), None);
        assert_eq!(thumb_kind(r"C:\a\notes"), None);
    }
    #[test]
    fn thumb_cache_key_invalidates_on_mtime_or_size() {
        assert!(cache_fresh(10, 100, 10, 100));
        assert!(!cache_fresh(10, 100, 11, 100));
        assert!(!cache_fresh(10, 100, 10, 101));
    }
    #[test]
    fn drop_empty_only_when_no_usable_path() {
        use std::path::PathBuf;
        assert!(drop_empty(&[]));
        assert!(drop_empty(&[PathBuf::from("  ")]));
        assert!(!drop_empty(&[PathBuf::from(r"C:\a.txt")]));
        assert!(!drop_empty(&[PathBuf::from(""), PathBuf::from(r"C:\a.txt")]));
    }
    #[test]
    fn path_root_for_stuck_cutoff() {
        assert_eq!(path_root(r"D:\media\a.mp4"), "d:");
        assert_eq!(path_root(r"\\nas\share\a.mp4"), "nas");
    }
}
