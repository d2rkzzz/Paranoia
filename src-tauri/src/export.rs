//! Screenshot export: an honest composite, not a Windows capture.
//! Live Glass hides the notch window from every capture, so no
//! screenshot tool can see the current look. Export builds the image
//! inside the app instead: the desktop behind the pill (captured with
//! the pill already excluded by the glass engine), frosted under the
//! island shape, with the pill's own rendered pixels (WebView2
//! CapturePreview) composited on top. Saved to Pictures/Screenshots.

use std::{path::PathBuf, sync::mpsc, time::Duration};
use tauri::{AppHandle, Manager};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, GetMonitorInfoW, MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, SRCCOPY,
    },
    System::{
        Com::{IStream, STATFLAG_NONAME, STREAM_SEEK_SET},
        SystemInformation::GetLocalTime,
    },
    UI::Shell::{SHCreateMemStream, SHGetKnownFolderPath, FOLDERID_Screenshots, KF_FLAG_DEFAULT},
};

/// Desktop pixels of the monitor the notch sits on, RGBA, plus the
/// monitor rect in screen coordinates. The glass engine's capture
/// exclusion keeps the pill itself out of this shot.
fn capture_desktop(hwnd: HWND) -> Option<(RECT, u32, u32, Vec<u8>)> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let r = mi.rcMonitor;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT).is_ok();
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !ok || lines == 0 {
            return None;
        }
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Some((r, w as u32, h as u32, buf))
    }
}

/// The notch window's own rendered pixels (pill/panel DOM, transparent
/// elsewhere) as PNG bytes, via WebView2 CapturePreview. This never
/// touches Windows screen capture, so the exclusion cannot hide it.
fn capture_webview(app: &AppHandle) -> Result<Vec<u8>, String> {
    let win = app.get_webview_window("notch").ok_or("notch window missing")?;
    let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
    win.with_webview(move |wv| {
        use webview2_com::{
            CapturePreviewCompletedHandler,
            Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
        };
        let tx2 = tx.clone();
        let start = (|| -> Result<IStream, String> {
            let stream = unsafe { SHCreateMemStream(None) }.ok_or("stream failed")?;
            let core = unsafe { wv.controller().CoreWebView2() }.map_err(|e| e.to_string())?;
            let stream2 = stream.clone();
            let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                let out = result.map_err(|e| e.to_string()).and_then(|()| read_stream(&stream2));
                let _ = tx2.send(out);
                Ok(())
            }));
            unsafe { core.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) }
                .map_err(|e| e.to_string())?;
            Ok(stream)
        })();
        if let Err(e) = start {
            let _ = tx.send(Err(e));
        }
    })
    .map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "export timed out".to_string())?
}

fn read_stream(stream: &IStream) -> Result<Vec<u8>, String> {
    unsafe {
        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).map_err(|e| e.to_string())?;
        let len = stat.cbSize as usize;
        if len == 0 || len > 64 * 1024 * 1024 {
            return Err("empty export".into());
        }
        stream.Seek(0, STREAM_SEEK_SET, None).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; len];
        let mut read = 0u32;
        stream
            .Read(buf.as_mut_ptr() as *mut _, len as u32, Some(&mut read))
            .ok()
            .map_err(|e| e.to_string())?;
        buf.truncate(read as usize);
        Ok(buf)
    }
}

fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut reader = png::Decoder::new(bytes).read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    Some((info.width, info.height, rgba))
}

/// Separable box blur over a crop, radius in px. Two passes read as
/// frost; exact shader parity is not the goal, the current look is.
fn box_blur(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let mut tmp = vec![0u8; src.len()];
    let mut out = vec![0u8; src.len()];
    for pass in 0..2 {
        let (from, to) = if pass == 0 { (src, &mut tmp) } else { (&tmp[..], &mut out) };
        for y in 0..h {
            for x in 0..w {
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for d in -(radius as i32)..=(radius as i32) {
                    let (sx, sy) = if pass == 0 {
                        ((x as i32 + d).clamp(0, w as i32 - 1) as usize, y)
                    } else {
                        (x, (y as i32 + d).clamp(0, h as i32 - 1) as usize)
                    };
                    let i = (sy * w + sx) * 4;
                    r += from[i] as u32;
                    g += from[i + 1] as u32;
                    b += from[i + 2] as u32;
                    n += 1;
                }
                let i = (y * w + x) * 4;
                to[i] = (r / n) as u8;
                to[i + 1] = (g / n) as u8;
                to[i + 2] = (b / n) as u8;
                to[i + 3] = 255;
            }
        }
    }
    out
}

/// Composite: frost the desktop under the island's alpha mask, then
/// alpha-over the pill pixels. Pure so the maths is unit-testable.
fn composite(
    desk: &mut [u8],
    dw: u32,
    dh: u32,
    pill: &[u8],
    pw: u32,
    ph: u32,
    ox: i32,
    oy: i32,
) {
    let (dw, dh, pw, ph) = (dw as usize, dh as usize, pw as usize, ph as usize);
    // Frost crop: the pill rect clipped to the desktop.
    let x0 = ox.max(0) as usize;
    let y0 = oy.max(0) as usize;
    let x1 = (ox + pw as i32).min(dw as i32).max(0) as usize;
    let y1 = (oy + ph as i32).min(dh as i32).max(0) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut crop = vec![0u8; cw * ch * 4];
    for y in 0..ch {
        let src = ((y0 + y) * dw + x0) * 4;
        crop[y * cw * 4..(y + 1) * cw * 4].copy_from_slice(&desk[src..src + cw * 4]);
    }
    let frost = box_blur(&crop, cw, ch, 14);
    for y in 0..ch {
        for x in 0..cw {
            let px = (x0 + x) as i32 - ox;
            let py = (y0 + y) as i32 - oy;
            if px < 0 || py < 0 || px >= pw as i32 || py >= ph as i32 {
                continue;
            }
            let pi = (py as usize * pw + px as usize) * 4;
            let a = pill[pi + 3] as u32;
            if a == 0 {
                continue;
            }
            let di = ((y0 + y) * dw + x0 + x) * 4;
            let fi = (y * cw + x) * 4;
            // Where the island paints, the backdrop is frosted glass,
            // not the sharp desktop; strength follows the mask so the
            // soft shadow edge stays soft.
            let m = (a.min(160) * 255 / 160) as u32;
            for c in 0..3 {
                let bg = (desk[di + c] as u32 * (255 - m) + frost[fi + c] as u32 * m) / 255;
                desk[di + c] = ((pill[pi + c] as u32 * a + bg * (255 - a)) / 255) as u8;
            }
            desk[di + 3] = 255;
        }
    }
}

pub fn screenshots_dir() -> PathBuf {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.as_ptr() as *const _));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    PathBuf::from(profile).join("Pictures").join("Screenshots")
}

pub fn export(app: &AppHandle) -> Result<String, String> {
    let win = app.get_webview_window("notch").ok_or("notch window missing")?;
    let hwnd = HWND(win.hwnd().map_err(|e| e.to_string())?.0);
    let pos = win.outer_position().map_err(|e| e.to_string())?;
    let (rect, dw, dh, mut desk) = capture_desktop(hwnd).ok_or("desktop capture failed")?;
    let png = capture_webview(app)?;
    let (pw, ph, pill) = decode_png(&png).ok_or("pill render failed")?;
    composite(&mut desk, dw, dh, &pill, pw, ph, pos.x - rect.left, pos.y - rect.top);
    let dir = screenshots_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "Paranoia {:04}-{:02}-{:02} {:02}{:02}{:02}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let path = dir.join(name);
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), dw, dh);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&desk).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// Developer mode gate: screenshot tools stay off for regular users.
pub fn developer_mode(app: &AppHandle) -> bool {
    app.try_state::<crate::kv::Kv>()
        .and_then(|kv| kv.get("settings"))
        .and_then(|s| s.get("developerMode").and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

/// Tray entry: export and peek the result in the pill, saved or failed.
pub fn export_peek(app: &AppHandle) {
    if !developer_mode(app) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let (label, icon) = match export(&app) {
            Ok(_) => ("Saved to Pictures / Screenshots", "check"),
            Err(_) => ("Screenshot export failed", "x"),
        };
        let _ = app.emit_to(
            "notch",
            "overlay",
            serde_json::json!({ "kind": "note", "value": 0, "on": true, "label": label, "icon": icon }),
        );
    });
}

#[tauri::command]
pub async fn notch_export_png(app: AppHandle, window: tauri::WebviewWindow) -> Result<String, String> {
    // Desktop capture is powerful: only the windows with an export
    // button (Settings, and the notch itself) may trigger it. The
    // tray entry calls export() directly in Rust, not this command.
    if !matches!(window.label(), "settings" | "notch") || !developer_mode(&app) {
        return Err("not allowed".into());
    }
    tauri::async_runtime::spawn_blocking(move || export(&app))
        .await
        .map_err(|e| e.to_string())?
}

use tauri::Emitter;

#[cfg(test)]
mod tests {
    use super::composite;

    #[test]
    fn composite_frosts_and_overlays() {
        // 4x1 desktop, 2x1 pill at x=1: opaque red, half white.
        let mut desk = vec![0u8; 4 * 4];
        for px in desk.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 0, 255, 255]);
        }
        let pill = [255, 0, 0, 255, 255, 255, 255, 128];
        composite(&mut desk, 4, 1, &pill, 2, 1, 1, 0);
        assert_eq!(&desk[0..4], &[0, 0, 255, 255], "outside pill untouched");
        assert_eq!(&desk[4..8], &[255, 0, 0, 255], "opaque pill pixel wins");
        assert!(desk[8] > 100 && desk[10] > 100, "half pixel blends over frost");
        assert_eq!(&desk[12..16], &[0, 0, 255, 255]);
    }

    #[test]
    fn composite_clips_offscreen() {
        let mut desk = vec![9u8; 2 * 2 * 4];
        let pill = [255u8; 4 * 4];
        composite(&mut desk, 2, 2, &pill, 2, 2, -1, -1);
        assert_eq!(&desk[0..4], &[255, 255, 255, 255]);
    }
}
