//! Smart OCR: freeze the screen under the cursor, let the user drag a box, then read the
//! text offline with the built-in Windows OCR engine (Windows.Media.Ocr).

use base64::Engine;
use std::{sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex}, thread};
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
pub struct OcrState(pub Mutex<Option<Arc<Capture>>>, pub AtomicU64);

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

/// Start an OCR selection (hotkey, tray or the notch button).
pub fn begin(app: &AppHandle) {
    let app = app.clone();
    let gen = app.state::<OcrState>().1.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        // Collapse the open panel first and let the close animation finish so
        // Paranoia itself is not frozen into the snapshot.
        let _ = app.emit_to("notch", "ocr-collapse", ());
        thread::sleep(std::time::Duration::from_millis(500));
        if app.state::<OcrState>().1.load(Ordering::SeqCst) != gen { return; }
        let Some(cap) = capture_monitor_at_cursor() else {
            fail(&app, "OCR could not capture the screen");
            return;
        };
        let rect = cap.rect;
        if let Ok(mut s) = app.state::<OcrState>().0.lock() {
            *s = Some(Arc::new(cap));
        }
        let win = match app.get_webview_window("ocr") {
            Some(w) => w,
            None => match WebviewWindowBuilder::new(&app, "ocr", WebviewUrl::App("index.html".into()))
                .title("Paranoia OCR")
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .shadow(false)
                .build()
            {
                Ok(w) => w,
                Err(_) => {
                    fail(&app, "OCR could not open");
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
pub fn ocr_image(window: tauri::WebviewWindow, state: State<'_, OcrState>) -> Option<String> {
    if window.label() != "ocr" { return None; }
    state.0.lock().ok()?.as_ref().map(|c| c.png.clone())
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

fn recognize(cap: &Capture, x: u32, y: u32, w: u32, h: u32, lang: &str) -> windows::core::Result<String> {
    let x = x.min(cap.w.saturating_sub(1));
    let y = y.min(cap.h.saturating_sub(1));
    let w = w.clamp(1, cap.w - x);
    let h = h.clamp(1, cap.h - y);
    // Small selections read better when enlarged.
    let scale: u32 = if h < 40 { 3 } else if h < 90 { 2 } else { 1 };
    let max = OcrEngine::MaxImageDimension()?;
    let scale = if w * scale > max || h * scale > max { 1 } else { scale };
    let (ow, oh) = (w * scale, h * scale);
    let mut crop = vec![0u8; (ow * oh * 4) as usize];
    for oy in 0..oh {
        let sy = y + oy / scale;
        for ox in 0..ow {
            let sx = x + ox / scale;
            let si = ((sy * cap.w + sx) * 4) as usize;
            let di = ((oy * ow + ox) * 4) as usize;
            crop[di..di + 4].copy_from_slice(&cap.bgra[si..si + 4]);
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
        lines.push(line.Text()?.to_string());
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
    .map_err(|e| e.to_string())??;
    if app.state::<OcrState>().1.load(Ordering::SeqCst) != gen {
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
    crate::notch::open_panel(&app, "tools");
    let _ = app.emit_to("notch", "ocr-result", serde_json::json!({ "text": text.clone(), "copied": copied }));
    Ok(text)
}
