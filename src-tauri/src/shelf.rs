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
    // Bounded, off the main thread: metadata + icon extraction per path is
    // disk work, and a UNC path can hang on a dead network share, so UNC
    // paths report as missing instead of being probed.
    let paths: Vec<String> = paths.into_iter().take(500).collect();
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                let unc = is_unc(&path);
                let md = if unc { None } else { std::fs::metadata(&path).ok() };
                ShelfMeta {
                    exists: md.is_some(),
                    is_dir: md.as_ref().map(|m| m.is_dir()).unwrap_or(false),
                    size: md.as_ref().filter(|m| m.is_file()).map(|m| m.len()),
                    icon: md.as_ref().and_then(|_| icon_data_url(&path)),
                    path,
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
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
fn icon_source_path(path: &str) -> String {
    if !path.to_lowercase().ends_with(".url") {
        return path.to_string();
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return path.to_string();
    };
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("IconFile") {
                let v = v.trim().trim_matches('"');
                if !v.is_empty() && !is_unc(v) && std::path::Path::new(v).exists() {
                    return v.to_string();
                }
            }
        }
    }
    path.to_string()
}

fn icon_data_url(path: &str) -> Option<String> {
    let resolved = icon_source_path(path);
    let path = resolved.as_str();
    use base64::Engine;
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BI_RGB, DIB_RGB_COLORS,
    };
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
            return None;
        }
        let hicon = info.hIcon;
        let mut ii = ICONINFO::default();
        if GetIconInfo(hicon, &mut ii).is_err() || ii.hbmColor.is_invalid() {
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask.into());
            }
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor.into());
            }
            let _ = DestroyIcon(hicon);
            return None;
        }
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            ii.hbmColor.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut BITMAP as *mut core::ffi::c_void),
        );
        let (w, h) = (bmp.bmWidth, bmp.bmHeight);
        let mut rgba: Option<Vec<u8>> = None;
        if got != 0 && (1..=256).contains(&w) && (1..=256).contains(&h) {
            let dc = CreateCompatibleDC(None);
            if !dc.is_invalid() {
                let mut bmi = BITMAPINFO::default();
                bmi.bmiHeader.biSize = std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = w;
                bmi.bmiHeader.biHeight = -h; // top-down
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB.0;
                let mut buf = vec![0u8; (w * h * 4) as usize];
                let lines = GetDIBits(
                    dc,
                    ii.hbmColor,
                    0,
                    h as u32,
                    Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                if lines != 0 {
                    // BGRA -> RGBA; icons without an alpha channel read
                    // back all-zero alpha, treat those as opaque.
                    let any_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
                    for px in buf.chunks_exact_mut(4) {
                        px.swap(0, 2);
                        if !any_alpha {
                            px[3] = 255;
                        }
                    }
                    rgba = Some(buf);
                }
                let _ = DeleteDC(dc);
            }
        }
        let _ = DeleteObject(ii.hbmMask.into());
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DestroyIcon(hicon);
        let rgba = rgba?;
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(png::Compression::Fast);
            enc.set_filter(png::FilterType::NoFilter);
            let mut wr = enc.write_header().ok()?;
            wr.write_image_data(&rgba).ok()?;
        }
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(out)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::is_unc;
    #[test]
    fn unc_paths_detected_local_paths_allowed() {
        assert!(is_unc(r"\\attacker\share\icon.ico"));
        assert!(is_unc("//attacker/share/icon.ico"));
        assert!(is_unc(r"\\?\UNC\attacker\share\icon.ico"));
        assert!(!is_unc(r"C:\Games\icon.ico"));
        assert!(!is_unc(r"\\?\C:\Games\icon.ico"));
        assert!(!is_unc("relative/icon.ico"));
    }
}
