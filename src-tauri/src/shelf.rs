//! Shelf file drops, saved in Rust.
//!
//! Delivery is Tauri's own drag-drop: the `WindowEvent::DragDrop` handler
//! in lib.rs (Enter/Over/Drop/Leave) plus the JS `onDragDropEvent`
//! fallback in Notch.tsx. Both end up saving through the same kv schema,
//! and dedupe in add_paths (and in the JS handler) makes a double
//! delivery harmless. No custom COM drop target: that broke the build
//! four times running, green build first.

use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, serde::Serialize)]
struct ShelfDrag {
    over: bool,
    added: Option<usize>,
}

fn emit_drag(app: &AppHandle, over: bool, added: Option<usize>) {
    let _ = app.emit_to("notch", "shelf-drag", ShelfDrag { over, added });
}

/// Add paths to the shelf kv (schema: [{path, name, added}], newest first).
/// Returns how many were actually added (case-insensitive dedupe).
pub fn add_paths(app: &AppHandle, paths: &[std::path::PathBuf]) -> usize {
    let kv = app.state::<crate::kv::Kv>();
    let mut list: Vec<serde_json::Value> = kv
        .get("shelf")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let mut known: std::collections::HashSet<String> = list
        .iter()
        .filter_map(|i| i.get("path").and_then(|p| p.as_str()).map(|p| p.to_lowercase()))
        .collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut add: Vec<serde_json::Value> = Vec::new();
    for path in paths {
        let s = path.to_string_lossy().trim().to_string();
        if s.is_empty() || !known.insert(s.to_lowercase()) {
            continue;
        }
        // Full name kept; the tile strips the extension once for display
        // (stripping here too ate "My.App" from "My.App.lnk").
        let base = s.rsplit(['\\', '/']).next().unwrap_or(&s).to_string();
        add.push(serde_json::json!({ "path": s, "name": base, "added": now }));
    }
    let added = add.len();
    if added > 0 {
        add.append(&mut list);
        kv.set_and_emit(app, "shelf", serde_json::Value::Array(add));
    }
    added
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
    let added = add_paths(app, &paths);
    emit_drag(app, false, Some(added));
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
                let added = add_paths(&handle, &paths);
                emit_drag(&handle, false, Some(added));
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
enum ThumbKind {
    Picture,
    Video,
    Pdf,
}

fn thumb_kind(path: &str) -> Option<ThumbKind> {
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

fn thumbnail_data_url(path: &str, md: &std::fs::Metadata) -> Option<String> {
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
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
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
        CoUninitialize();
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

/// UNC paths (\\server\share, //server/share, \\?\UNC\...) can hang on a
/// dead share or leak an SMB auth attempt, so they are never probed.
/// \\?\C:\... is a local device path, not UNC.
fn is_unc(path: &str) -> bool {
    let lower = path.to_lowercase();
    if lower.starts_with("//") {
        return true;
    }
    if lower.starts_with("\\\\?\\unc\\") {
        return true;
    }
    lower.starts_with("\\\\") && !lower.starts_with("\\\\?\\")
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

fn icon_source_path(path: &str) -> String {
    if !path.to_lowercase().ends_with(".url") {
        return path.to_string();
    }
    // .url files are often ANSI, not UTF-8: lossy read so one accented
    // byte cannot drop the whole IconFile line.
    let Ok(bytes) = std::fs::read(path) else {
        return path.to_string();
    };
    let text = String::from_utf8_lossy(&bytes);
    parse_icon_file(&text, std::path::Path::new(path).parent())
        .unwrap_or_else(|| path.to_string())
}
fn icon_data_url(path: &str) -> Option<String> {
    // Shortcuts: let the shell resolve the Explorer icon (.url IconFile
    // and .lnk target alike); SHGetFileInfo on the shortcut itself can
    // return a generic document. Fall through on any failure.
    let lower = path.to_lowercase();
    if lower.ends_with(".url") || lower.ends_with(".lnk") {
        if let Some(url) = shell_item_image(path, false) {
            return Some(url);
        }
    }
    let resolved = icon_source_path(path);
    let path = resolved.as_str();
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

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
            return shell_item_image(path, false);
        }
        let hicon = info.hIcon;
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
    .or_else(|| shell_item_image(path, false))
}

/// Copy-only drag-out: drag a Shelf tile into Explorer/other apps.
/// DROPEFFECT_COPY is the only effect offered, so the original can
/// never be moved or deleted by the drop target. Runs the shell drag
/// loop on a dedicated STA thread; resolves when the drop ends.
#[tauri::command]
pub async fn shelf_drag_out(app: AppHandle, window: tauri::WebviewWindow, paths: Vec<String>) -> Result<(), String> {
    if window.label() != "notch" {
        return Err("not allowed".into());
    }
    if paths.is_empty() || paths.len() > 500 {
        return Err("Nothing to drag.".into());
    }
    for path in &paths {
        if is_unc(path) {
            return Err("Network paths cannot be dragged from the Shelf.".into());
        }
        if let Some(why) = crate::sys::open_refused(path) {
            return Err(why.into());
        }
        if !std::path::Path::new(path).exists() {
            return Err("That file moved or was deleted.".into());
        }
    }
    // Keep the panel open while the drag is outside it.
    crate::notch::set_dragging(&app, true);
    let hwnd = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    let result = tauri::async_runtime::spawn_blocking(move || drag_out_blocking(hwnd, &paths))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    crate::notch::set_dragging(&app, false);
    result
}

#[windows_core::implement(windows::Win32::System::Ole::IDropSource)]
struct DragSource;

impl windows::Win32::System::Ole::IDropSource_Impl for DragSource_Impl {
    fn QueryContinueDrag(
        &self,
        escape: windows::core::BOOL,
        keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        use windows::Win32::System::SystemServices::MK_LBUTTON;
        if escape.as_bool() {
            return windows::core::HRESULT(0x0004_0101u32 as i32); // DRAGDROP_S_CANCEL
        }
        // Real button state too: a stale MK_LBUTTON flag (capture held
        // by the WebView) must not keep the drag loop alive forever.
        let down = unsafe {
            (windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON.0 as i32,
            ) as u16
                & 0x8000)
                != 0
        };
        if !keys.contains(MK_LBUTTON) || !down {
            return windows::core::HRESULT(0x0004_0100u32 as i32); // DRAGDROP_S_DROP
        }
        windows::core::HRESULT(0)
    }
    fn GiveFeedback(&self, _effect: windows::Win32::System::Ole::DROPEFFECT) -> windows::core::HRESULT {
        windows::core::HRESULT(0x0004_0102u32 as i32) // DRAGDROP_S_USEDEFAULTCURSORS
    }
}

fn drag_out_blocking(hwnd: isize, paths: &[String]) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, DROPEFFECT_COPY};
    use windows::Win32::UI::Shell::{
        ILCreateFromPathW, ILFree, ILRemoveLastID, SHCreateDataObject, SHDoDragDrop,
    };
    // Shell data object needs one parent folder + relative children.
    let parent_of = |p: &str| std::path::Path::new(p).parent().map(|x| x.to_string_lossy().to_lowercase());
    let parent = parent_of(&paths[0]).ok_or("That file cannot be dragged.")?;
    if paths.iter().any(|p| parent_of(p).as_deref() != Some(parent.as_str())) {
        return Err("Drag files from one folder at a time.".into());
    }
    unsafe {
        OleInitialize(None).map_err(|e| e.message())?;
        let result = (|| -> Result<(), String> {
            let mut full = Vec::new();
            for p in paths {
                let wide: Vec<u16> = p.encode_utf16().chain(std::iter::once(0)).collect();
                let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
                if pidl.is_null() {
                    for q in full {
                        ILFree(Some(q));
                    }
                    return Err("That file cannot be dragged.".into());
                }
                full.push(pidl);
            }
            let parent_pidl = windows::Win32::UI::Shell::ILClone(full[0]);
            let children: Vec<*const windows::Win32::UI::Shell::Common::ITEMIDLIST> = full
                .iter()
                .map(|pidl| windows::Win32::UI::Shell::ILFindLastID(*pidl) as *const _)
                .collect();
            let out = if parent_pidl.is_null() || !ILRemoveLastID(Some(parent_pidl)).as_bool() {
                Err("That file cannot be dragged.".into())
            } else {
                match SHCreateDataObject::<_, IDataObject>(Some(parent_pidl), Some(&children), None) {
                    Ok(data) => {
                        let source: windows::Win32::System::Ole::IDropSource = DragSource.into();
                        // Copy only: MOVE/DELETE are never offered.
                        // Source HWND lets the shell obtain a drag
                        // image instead of a stuck/generic ghost.
                        let owner = (hwnd != 0).then_some(windows::Win32::Foundation::HWND(hwnd as *mut _));
                        SHDoDragDrop(owner, &data, &source, DROPEFFECT_COPY)
                            .map(|_| ())
                            .map_err(|e| e.message())
                    }
                    Err(e) => Err(e.message()),
                }
            };
            if !parent_pidl.is_null() {
                ILFree(Some(parent_pidl));
            }
            for pidl in full {
                ILFree(Some(pidl));
            }
            out
        })();
        OleUninitialize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{cache_fresh, expand_env, is_unc, parse_icon_file, path_root, thumb_kind, ThumbKind};
    #[test]
    fn unc_paths_detected_local_paths_allowed() {
        assert!(is_unc(r"\\attacker\share\icon.ico"));
        assert!(is_unc("//attacker/share/icon.ico"));
        assert!(is_unc(r"\\?\UNC\attacker\share\icon.ico"));
        assert!(!is_unc(r"C:\Games\icon.ico"));
        assert!(!is_unc(r"\\?\C:\Games\icon.ico"));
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
    fn path_root_for_stuck_cutoff() {
        assert_eq!(path_root(r"D:\media\a.mp4"), "d:");
        assert_eq!(path_root(r"\\nas\share\a.mp4"), "nas");
    }
}
