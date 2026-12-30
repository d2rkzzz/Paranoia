//! Smart OCR: freeze the screen under the cursor, let the user drag a box, then read the
//! text offline with the built-in Windows OCR engine (Windows.Media.Ocr).

use base64::Engine;
use std::{sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex}, thread};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindowBuilder};
use windows::{
    core::HSTRING,
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Security::Cryptography::CryptographicBuffer,
    Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
            GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
        },
        System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
        UI::WindowsAndMessaging::GetCursorPos,
    },
};

pub struct Capture {
    pub rect: RECT,
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
    pub png: String,
}

#[derive(Default)]
pub struct OcrState(pub Mutex<Option<Arc<Capture>>>, pub AtomicU64, pub AtomicBool);

fn capture_monitor_at_cursor() -> Option<Capture> {
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let r = mi.rcMonitor;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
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
            px[3] = 255;
        }
        let png = encode_png(w as u32, h as u32, &buf)?;
        Some(Capture { rect: r, w: w as u32, h: h as u32, bgra: buf, png })
    }
}

fn encode_png(w: u32, h: u32, bgra: &[u8]) -> Option<String> {
    let mut rgba = bgra.to_vec();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::FilterType::NoFilter);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(&rgba).ok()?;
    }
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out)))
}

/// OCR could not start: say so in the notch instead of doing nothing
/// (or leaving a black selection screen up).
fn fail(app: &AppHandle, label: &str) {
    crate::dock::restore_after_capture(app);
    // A failed capture must not keep the frozen screen (tens of MB
    // at 4K) alive in OcrState until the next OCR run.
    if let Ok(mut s) = app.state::<OcrState>().0.lock() {
        *s = None;
    }
    if let Some(w) = app.get_webview_window("ocr") {
        let _ = w.hide();
    }
    crate::notch::open_panel(app, "tools");
    let _ = app.emit_to(
        "notch",
        "overlay",
        serde_json::json!({ "kind": "note", "value": 0, "on": true, "label": label, "icon": "scan" }),
    );
}

pub fn begin(app: &AppHandle) { begin_mode(app, false); }
pub fn begin_snip(app: &AppHandle) { begin_mode(app, true); }

/// Start a selection (hotkey, tray or the notch button). Snip mode
/// reuses the same frozen snapshot; the page edits instead of OCRing.
fn begin_mode(app: &AppHandle, snip: bool) {
    app.state::<OcrState>().2.store(snip, Ordering::SeqCst);
    let app = app.clone();
    let gen = app.state::<OcrState>().1.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        // Collapse the open panel first and let the close animation finish so
        // Paranoia itself is not frozen into the snapshot.
        let _ = app.emit_to("notch", "ocr-collapse", ());
        crate::dock::hide_for_capture(&app);
        thread::sleep(std::time::Duration::from_millis(500));
        if app.state::<OcrState>().1.load(Ordering::SeqCst) != gen { return; }
        let Some(cap) = capture_monitor_at_cursor() else {
            fail(&app, if snip { "Snip could not capture the screen" } else { "OCR could not capture the screen" });
            return;
        };
        let rect = cap.rect;
        if let Ok(mut s) = app.state::<OcrState>().0.lock() {
            *s = Some(Arc::new(cap));
        }
        let win = match app.get_webview_window("ocr") {
            Some(w) => w,
            None => match crate::portable::apply(WebviewWindowBuilder::new(&app, "ocr", WebviewUrl::App("index.html".into()))
                .title("Paranoia OCR")
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .shadow(false))
                .build()
            {
                Ok(w) => w,
                Err(_) => {
                    fail(&app, if snip { "Snip could not open" } else { "OCR could not open" });
                    return;
                }
            },
        };
        let _ = win.set_position(PhysicalPosition::new(rect.left, rect.top));
        let _ = win.set_size(PhysicalSize::new((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32));
        // The page shows itself once the snapshot has been painted.
        let _ = app.emit_to("ocr", "ocr-ready", ());
    });
}

#[tauri::command]
pub fn ocr_start(app: AppHandle, window: tauri::WebviewWindow) {
    if !matches!(window.label(), "notch" | "settings") { return; }
    begin(&app);
}

#[tauri::command]
pub fn snip_start(app: AppHandle, window: tauri::WebviewWindow) {
    if !matches!(window.label(), "notch" | "settings") { return; }
    begin_snip(&app);
}

#[tauri::command]
pub fn ocr_image(window: tauri::WebviewWindow, state: State<'_, OcrState>) -> Option<serde_json::Value> {
    if window.label() != "ocr" { return None; }
    let image = state.0.lock().ok()?.as_ref().map(|c| c.png.clone())?;
    Some(serde_json::json!({ "mode": if state.2.load(Ordering::SeqCst) { "snip" } else { "ocr" }, "image": image }))
}

#[tauri::command]
pub fn ocr_cancel(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, OcrState>) {
    if window.label() != "ocr" { return; }
    state.1.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut s) = state.0.lock() {
        *s = None;
    }
    if let Some(w) = app.get_webview_window("ocr") {
        let _ = w.hide();
    }
    crate::dock::restore_after_capture(&app);
    crate::notch::open_panel(&app, "tools");
}

#[tauri::command]
pub async fn ocr_languages(window: tauri::WebviewWindow) -> Vec<(String, String)> {
    if window.label() != "settings" { return Vec::new(); }
    // spawn_blocking, not thread::join on the command thread: listing
    // recognizer languages must not freeze the Settings window.
    tauri::async_runtime::spawn_blocking(|| {
    let run = || -> windows::core::Result<Vec<(String, String)>> {
        let langs = OcrEngine::AvailableRecognizerLanguages()?;
        let mut v = Vec::new();
        for l in langs {
            v.push((l.LanguageTag()?.to_string(), l.DisplayName()?.to_string()));
        }
        Ok(v)
    };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        run().unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

/// Output size for a selection: small text enlarges ~2.5x, anything that
/// would pass the engine limit shrinks proportionally to fit instead of
/// falling back to 1x and erroring on huge selections.
fn ocr_output_size(w: u32, h: u32, max: u32) -> (u32, u32) {
    let want: f64 = if h < 90 { 2.5 } else { 1.0 };
    let fit = (max as f64 / w.max(1) as f64).min(max as f64 / h.max(1) as f64);
    let scale = want.min(fit).max(0.01);
    let ow = ((w as f64 * scale).round() as u32).clamp(1, max.max(1));
    let oh = ((h as f64 * scale).round() as u32).clamp(1, max.max(1));
    (ow, oh)
}

/// Japanese/Chinese words join with no ASCII space; other languages keep
/// the spaces. Auto-detect from the words themselves when lang is unset.
fn join_words(words: &[String], lang: &str) -> String {
    let tag = lang.to_ascii_lowercase();
    let cjk_lang = tag.starts_with("ja") || tag.starts_with("zh");
    let cjk_text = words.iter().any(|w| w.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)));
    if cjk_lang || cjk_text {
        words.concat()
    } else {
        words.join(" ")
    }
}

fn recognize(cap: &Capture, x: u32, y: u32, w: u32, h: u32, lang: &str) -> windows::core::Result<String> {
    recognize_bgra(&cap.bgra, cap.w, cap.h, x, y, w, h, lang)
}

fn recognize_bgra(bgra: &[u8], cap_w: u32, cap_h: u32, x: u32, y: u32, w: u32, h: u32, lang: &str) -> windows::core::Result<String> {
    let x = x.min(cap_w.saturating_sub(1));
    let y = y.min(cap_h.saturating_sub(1));
    let w = w.clamp(1, cap_w - x);
    let h = h.clamp(1, cap_h - y);
    let max = OcrEngine::MaxImageDimension()?;
    let (ow, oh) = ocr_output_size(w, h, max);
    // Bilinear resample (nearest-neighbor made enlarged text jagged).
    let mut crop = vec![0u8; (ow * oh * 4) as usize];
    for oy in 0..oh {
        let fy = (oy as f64 + 0.5) * h as f64 / oh as f64 - 0.5;
        let y0 = fy.floor().clamp(0.0, (h - 1) as f64) as u32;
        let y1 = (y0 + 1).min(h - 1);
        let ty = (fy - y0 as f64).clamp(0.0, 1.0);
        for ox in 0..ow {
            let fx = (ox as f64 + 0.5) * w as f64 / ow as f64 - 0.5;
            let x0 = fx.floor().clamp(0.0, (w - 1) as f64) as u32;
            let x1 = (x0 + 1).min(w - 1);
            let tx = (fx - x0 as f64).clamp(0.0, 1.0);
            let di = ((oy * ow + ox) * 4) as usize;
            for ch in 0..4 {
                let p = |sx: u32, sy: u32| bgra[(((y + sy) * cap_w + (x + sx)) * 4) as usize + ch] as f64;
                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let bot = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                crop[di + ch] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let buffer = CryptographicBuffer::CreateFromByteArray(&crop)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, ow as i32, oh as i32)?;
    let engine = if lang.is_empty() || lang == "auto" {
        OcrEngine::TryCreateFromUserProfileLanguages()?
    } else {
        OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(lang))?)
            .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages())?
    };
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        // Word-level join so ja/zh lines get no stray ASCII spaces.
        let words: Vec<String> = match line.Words() {
            Ok(ws) => ws.into_iter().filter_map(|wd| wd.Text().ok().map(|t| t.to_string())).collect(),
            Err(_) => Vec::new(),
        };
        if words.is_empty() {
            lines.push(line.Text()?.to_string());
        } else {
            lines.push(join_words(&words, lang));
        }
    }
    Ok(lines.join("\n"))
}

/// Read the text inside the selected box (physical pixels of the snapshot).
#[tauri::command]
pub async fn ocr_recognize(app: AppHandle, window: tauri::WebviewWindow, x: f64, y: f64, w: f64, h: f64, lang: String) -> Result<String, String> {
    if window.label() != "ocr" { return Err("not allowed".into()); }
    let gen = app.state::<OcrState>().1.load(Ordering::SeqCst);
    let app2 = app.clone();
    let text = tauri::async_runtime::spawn_blocking(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let st = app2.state::<OcrState>();
        // Clone the Arc and drop the lock before blocking recognition, so
        // Esc/cancel never freezes on this mutex.
        let cap = st.0.lock().map_err(|e| e.to_string())?.clone().ok_or("No snapshot")?;
        recognize(&cap, x.max(0.0) as u32, y.max(0.0) as u32, w.max(1.0) as u32, h.max(1.0) as u32, &lang)
            .map_err(|e| format!("Windows OCR failed: {}", e.message()))
    })
    .await
    .map_err(|e| e.to_string())?;
    // Clear the snapshot on every exit path (error, cancel, success),
    // not only success: it is a full-screen bitmap.
    if let Ok(mut s) = app.state::<OcrState>().0.lock() {
        *s = None;
    }
    let text = match text {
        Ok(t) => t,
        Err(e) => {
            crate::dock::restore_after_capture(&app);
            return Err(e);
        }
    };
    if app.state::<OcrState>().1.load(Ordering::SeqCst) != gen {
        crate::dock::restore_after_capture(&app);
        return Err("cancelled".into());
    }
    if let Ok(mut s) = app.state::<OcrState>().0.lock() {
        *s = None;
    }
    if let Some(wn) = app.get_webview_window("ocr") {
        let _ = wn.hide();
    }
    let mut copied = false;
    if !text.trim().is_empty() {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            // OCR text (often read off private screens) is never recorded
            // in clipboard history.
            crate::clip::suppress_next(&app);
            if cb.set_text(text.clone()).is_ok() {
                crate::clip::mark_own(&app);
                copied = true;
            } else {
                crate::clip::clear_suppress(&app);
            }
        }
    }
    crate::dock::restore_after_capture(&app);
    crate::notch::open_panel(&app, "tools");
    let _ = app.emit_to("notch", "ocr-result", serde_json::json!({ "text": text.clone(), "copied": copied }));
    Ok(text)
}

/// Decode an edited snip PNG from the page. Caps keep a hostile or
/// buggy page from handing Rust a decompression bomb.
fn decode_snip(png_b64: &str) -> Result<(u32, u32, Vec<u8>, Vec<u8>), String> {
    if png_b64.len() > 48_000_000 { return Err("image too large".into()); }
    let bytes = base64::engine::general_purpose::STANDARD.decode(png_b64).map_err(|_| "bad image".to_string())?;
    let mut reader = png::Decoder::new(&bytes[..]).read_info().map_err(|_| "bad image".to_string())?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || (w as u64) * (h as u64) > 40_000_000 {
        return Err("image too large".into());
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|_| "bad image".to_string())?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        _ => return Err("bad image".into()),
    };
    if rgba.len() != (w * h * 4) as usize { return Err("bad image".into()); }
    Ok((w, h, rgba, bytes))
}

/// Finish a snip: copy, save, or OCR the edited pixels. Redaction is
/// baked into the canvas before this runs, so OCR only ever sees the
/// edited image, never the original under a blur box.
#[tauri::command]
pub async fn snip_finish(app: AppHandle, window: tauri::WebviewWindow, png: String, action: String, lang: String) -> Result<String, String> {
    if window.label() != "ocr" { return Err("not allowed".into()); }
    if !matches!(action.as_str(), "copy" | "save" | "ocr") { return Err("unknown action".into()); }
    let app2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let (w, h, rgba, bytes) = decode_snip(&png)?;
        match action.as_str() {
            "copy" => {
                let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
                crate::clip::suppress_next(&app2);
                let img = arboard::ImageData { width: w as usize, height: h as usize, bytes: std::borrow::Cow::Owned(rgba) };
                match cb.set_image(img) {
                    Ok(()) => { crate::clip::mark_own(&app2); Ok("Snip copied".into()) }
                    Err(e) => { crate::clip::clear_suppress(&app2); Err(e.to_string()) }
                }
            }
            "save" => {
                let dir = crate::export::screenshots_dir();
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                let name = format!("Paranoia Snip {:04}-{:02}-{:02} {:02}{:02}{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
                std::fs::write(dir.join(name), &bytes).map_err(|e| e.to_string())?;
                Ok("Saved to Pictures / Screenshots".into())
            }
            _ => {
                unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
                let mut bgra = rgba;
                for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); px[3] = 255; }
                let text = recognize_bgra(&bgra, w, h, 0, 0, w, h, &lang)
                    .map_err(|e| format!("Windows OCR failed: {}", e.message()))?;
                let mut copied = false;
                if !text.trim().is_empty() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        crate::clip::suppress_next(&app2);
                        if cb.set_text(text.clone()).is_ok() { crate::clip::mark_own(&app2); copied = true; }
                        else { crate::clip::clear_suppress(&app2); }
                    }
                }
                let _ = app2.emit_to("notch", "ocr-result", serde_json::json!({ "text": text, "copied": copied }));
                Ok("Text copied".into())
            }
        }
    }).await.map_err(|e| e.to_string())?;
    if let Ok(mut s) = app.state::<OcrState>().0.lock() { *s = None; }
    let label = match out {
        Ok(l) => l,
        Err(e) => {
            crate::dock::restore_after_capture(&app);
            return Err(e);
        }
    };
    if let Some(wn) = app.get_webview_window("ocr") { let _ = wn.hide(); }
    crate::dock::restore_after_capture(&app);
    crate::notch::open_panel(&app, "tools");
    let _ = app.emit_to("notch", "overlay", serde_json::json!({ "kind": "note", "value": 0, "on": true, "label": label, "icon": "check" }));
    Ok(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_selection_enlarges_two_and_half() {
        assert_eq!(ocr_output_size(200, 40, 4000), (500, 100));
        assert_eq!(ocr_output_size(200, 200, 4000), (200, 200));
    }

    #[test]
    fn huge_selection_downscales_to_max() {
        let (ow, oh) = ocr_output_size(8000, 4000, 4000);
        assert_eq!((ow, oh), (4000, 2000));
        let (ow, oh) = ocr_output_size(10000, 10, 4000);
        assert!(ow <= 4000 && oh >= 1);
    }

    #[test]
    fn snip_decode_rejects_garbage_and_accepts_png() {
        assert!(decode_snip("not base64!!").is_err());
        assert!(decode_snip("aGVsbG8=").is_err());
        let data = encode_png(2, 1, &[10, 20, 30, 255, 40, 50, 60, 255]).unwrap();
        let b64 = data.strip_prefix("data:image/png;base64,").unwrap();
        let (w, h, rgba, _) = decode_snip(b64).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(&rgba[..4], &[30, 20, 10, 255]);
    }

    #[test]
    fn cjk_words_join_without_spaces() {
        let ja = vec!["こん".to_string(), "にちは".to_string()];
        assert_eq!(join_words(&ja, "ja"), "こんにちは");
        assert_eq!(join_words(&ja, "auto"), "こんにちは");
        let zh = vec!["你好".to_string(), "世界".to_string()];
        assert_eq!(join_words(&zh, "zh-Hans"), "你好世界");
        let en = vec!["hello".to_string(), "world".to_string()];
        assert_eq!(join_words(&en, "en"), "hello world");
        assert_eq!(join_words(&en, "auto"), "hello world");
    }
}
