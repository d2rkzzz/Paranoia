// Alarm (used when a focus session ends): a topmost window on the monitor
// under the cursor -- full-screen by default, or a small dismissible window
// when the user turned that off -- a looping chime played by Windows, and
// the music paused while it rings and resumed afterwards. Every way out
// (Stop, +5 min, the 5-minute safety net) goes through dismiss(), so the
// window always closes and paused music always resumes.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindowBuilder};
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_LOOP, SND_MEMORY, SND_NODEFAULT};

use crate::media::{Cmd, MediaCtl};

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AlarmInfo {
    pub kind: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub paused_music: bool,
    #[serde(default = "default_true")]
    pub fullscreen: bool,
    /// Ring generation: tells a re-ring apart from the ring it replaced,
    /// even inside the same millisecond.
    #[serde(default)]
    pub seq: u64,
}

impl Default for AlarmInfo {
    fn default() -> Self {
        Self { kind: String::new(), title: String::new(), body: String::new(), at: 0, paused_music: false, fullscreen: true, seq: 0 }
    }
}

static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub struct AlarmState(pub Mutex<Option<AlarmInfo>>);

/// An original three-note chime (rising major arpeggio with soft bell
/// overtones), then a pause. Built once as a 16-bit mono WAV in memory.
fn chime() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        let rate = 22_050u32;
        let notes = [(0.00, 659.25), (0.16, 830.61), (0.32, 987.77), (0.62, 1318.51)];
        let total = 1.75f32;
        let n = (rate as f32 * total) as usize;
        let mut buf = vec![0f32; n];
        for (start, f) in notes {
            let s0 = (start * rate as f32) as usize;
            let len = (0.9 * rate as f32) as usize;
            for i in 0..len {
                let k = s0 + i;
                if k >= n {
                    break;
                }
                let t = i as f32 / rate as f32;
                let attack = (t / 0.006).min(1.0);
                let env = attack * (-t * 5.5).exp();
                let w = std::f32::consts::TAU * f * t;
                buf[k] += env * (w.sin() * 0.62 + (2.0 * w).sin() * 0.22 + (3.01 * w).sin() * 0.08);
            }
        }
        let peak = buf.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-6);
        let pcm: Vec<i16> = buf.iter().map(|v| (v / peak * 0.85 * i16::MAX as f32) as i16).collect();

        let data_len = (pcm.len() * 2) as u32;
        let mut w = Vec::with_capacity(44 + data_len as usize);
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data_len).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes()); // PCM
        w.extend_from_slice(&1u16.to_le_bytes()); // mono
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * 2).to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data_len.to_le_bytes());
        for s in pcm {
            w.extend_from_slice(&s.to_le_bytes());
        }
        w
    })
}

fn sound(on: bool) {
    unsafe {
        if on {
            let wav = chime();
            let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_LOOP | SND_NODEFAULT);
        } else {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
        }
    }
}

fn send_media(app: &AppHandle, cmd: Cmd) {
    let ctl = app.state::<MediaCtl>();
    if let Ok(tx) = ctl.tx.lock() {
        if let Some(tx) = tx.as_ref() {
            let _ = tx.send(cmd);
        }
    };
}

/// Show the alarm. `pause_music` pauses whatever is playing until the alarm
/// is dismissed; `fullscreen` picks the full-screen screen vs a small
/// top-center window that still rings and dismisses the same way.
pub fn ring(app: &AppHandle, mut info: AlarmInfo, pause_music: bool, fullscreen: bool) {
    let playing = app.state::<MediaCtl>().last.lock().map(|m| m.has && m.playing).unwrap_or(false);
    // Re-ring while an alarm is up: the music may already be paused by the
    // previous ring (so `playing` reads false), and that resume duty must
    // carry over or dismissing would leave the music paused forever.
    let was_paused_by_us = app
        .state::<AlarmState>()
        .0
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|i| i.paused_music))
        .unwrap_or(false);
    info.paused_music = was_paused_by_us || (pause_music && playing);
    info.fullscreen = fullscreen;
    info.seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    info.at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if pause_music && playing && !was_paused_by_us {
        send_media(app, Cmd::Pause);
    }
    if let Ok(mut s) = app.state::<AlarmState>().0.lock() {
        *s = Some(info.clone());
    }
    sound(true);

    // Safety net: never ring for more than 5 minutes, even if the page fails
    // to load. Same dismiss as Stop: chime off, window closed, music resumed.
    let seq = info.seq;
    let app2 = app.clone();
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_secs(300));
        let same = app2.state::<AlarmState>().0.lock().ok().and_then(|s| s.as_ref().map(|i| i.seq)) == Some(seq);
        if same {
            dismiss(&app2);
        }
    });

    // Window work happens off the main thread (building a webview from a
    // command on the main thread deadlocks on Windows).
    let app = app.clone();
    thread::spawn(move || {
        let win = match app.get_webview_window("alarm") {
            Some(w) => w,
            None => match crate::portable::apply(WebviewWindowBuilder::new(&app, "alarm", WebviewUrl::App("index.html".into()))
                .title("Paranoia Alarm")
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
                    // No window to dismiss from: do not leave the chime
                    // ringing or the music paused with no way out.
                    dismiss(&app);
                    return;
                }
            },
        };
        let mon = app
            .cursor_position()
            .ok()
            .and_then(|p| win.monitor_from_point(p.x, p.y).ok().flatten())
            .or_else(|| win.primary_monitor().ok().flatten());
        if let Some(m) = mon {
            let (mx, my) = (m.position().x, m.position().y);
            let (mw, mh) = (m.size().width as i32, m.size().height as i32);
            if fullscreen {
                let _ = win.set_position(PhysicalPosition::new(mx, my));
                let _ = win.set_size(PhysicalSize::new(mw as u32, mh as u32));
            } else {
                // Small window, top-center of the same monitor.
                let sf = win.scale_factor().unwrap_or(1.0);
                let w = ((560.0 * sf) as i32).min(mw - 32).max(280);
                let h = ((430.0 * sf) as i32).min(mh - 32).max(280);
                let _ = win.set_size(PhysicalSize::new(w as u32, h as u32));
                let _ = win.set_position(PhysicalPosition::new(mx + (mw - w) / 2, my + (24.0 * sf) as i32));
            }
        }
        let _ = win.show();
        let _ = win.set_always_on_top(true);
        let _ = win.set_focus();
        let _ = app.emit_to("alarm", "alarm-ring", info);
    });
}

#[tauri::command]
pub fn alarm_ring(app: AppHandle, window: tauri::WebviewWindow, info: AlarmInfo, pause_music: bool, fullscreen: bool) {
    if window.label() != "notch" { return; }
    ring(&app, info, pause_music, fullscreen);
}

#[tauri::command]
pub fn alarm_info(window: tauri::WebviewWindow, state: State<'_, AlarmState>) -> Option<AlarmInfo> {
    if window.label() != "alarm" { return None; }
    state.0.lock().ok()?.clone()
}

/// Silence the chime only (the screen stays).
#[tauri::command]
pub fn alarm_silence(window: tauri::WebviewWindow) {
    if window.label() != "alarm" { return; }
    sound(false);
}

/// The one way out: stop the chime, hide the window, and resume music we
/// paused. Stop, +5 min and the safety net all land here.
fn dismiss(app: &AppHandle) {
    sound(false);
    let info = app.state::<AlarmState>().0.lock().ok().and_then(|mut s| s.take());
    if info.map(|i| i.paused_music).unwrap_or(false) {
        send_media(app, Cmd::Play);
    }
    if let Some(w) = app.get_webview_window("alarm") {
        let _ = w.hide();
    }
}

#[tauri::command]
pub fn alarm_stop(app: AppHandle, window: tauri::WebviewWindow) {
    if window.label() != "alarm" { return; }
    dismiss(&app);
}
