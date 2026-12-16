//! Watches volume, brightness, Caps Lock and the keyboard language, and tells the notch
//! to show a short overlay when one of them changes.

use serde::{Deserialize, Serialize};
use std::{
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use windows::{
    core::Interface,
    Win32::{
        Foundation::BOOL,
        Globalization::{GetLocaleInfoEx, LCIDToLocaleName},
        Media::Audio::{
            eCapture, eConsole, eMultimedia, eRender, Endpoints::IAudioEndpointVolume,
            IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
            ISimpleAudioVolume, MMDeviceEnumerator,
        },
        System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, GetKeyboardLayout, VK_CAPITAL},
            WindowsAndMessaging::{
                GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
            },
        },
    },
};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Overlay {
    pub kind: String,
    pub value: f64,
    pub on: bool,
    pub label: String,
}

fn emit(app: &AppHandle, kind: &str, value: f64, on: bool, label: String) {
    let _ = app.emit_to("notch", "overlay", Overlay { kind: kind.into(), value, on, label });
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    endpoint_for(eRender)
}

fn endpoint_for(flow: windows::Win32::Media::Audio::EDataFlow) -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// Endpoint on the calling (command) thread. Sync Tauri commands run on the
/// main thread, which WebView2 has usually already COM-initialized as STA, so
/// CoInitializeEx(MULTITHREADED) may fail with RPC_E_CHANGED_MODE; that is
/// ignored, CoCreateInstance works in either apartment. A fresh endpoint per
/// call also means a changed default output device is picked up at once.
fn command_endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    endpoint()
}

/// Current system volume as (scalar 0.0-1.0, muted), same shape the
/// "overlay" volume event broadcasts.
#[tauri::command]
pub fn volume_get() -> (f32, bool) {
    let Some(ep) = command_endpoint() else { return (0.0, false) };
    let v = unsafe { ep.GetMasterVolumeLevelScalar() }.unwrap_or(0.0);
    let m = unsafe { ep.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
    (v, m)
}

/// Set system volume from a scalar 0.0-1.0 (the frontend slider sends v/100).
#[tauri::command]
pub fn volume_set(value: f64) {
    if let Some(ep) = command_endpoint() {
        let _ = unsafe { ep.SetMasterVolumeLevelScalar(value.clamp(0.0, 1.0) as f32, std::ptr::null()) };
    }
}

#[tauri::command]
pub fn volume_set_mute(muted: bool) {
    if let Some(ep) = command_endpoint() {
        let _ = unsafe { ep.SetMute(muted, std::ptr::null()) };
    }
}

// ------------------------------------------------------- per-app volume
//
// The Home slider controls the shown media app's own WASAPI session
// (Spotify, Brave, ...), like the Windows volume mixer, not the whole
// system output. When no session matches the app, it falls back to the
// system endpoint and says so (scope: "system").

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppVolume {
    pub value: f64, // 0.0-1.0
    pub muted: bool,
    pub scope: String, // "app" | "system"
    pub label: String, // app name, or "System"
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Tokens that can identify the media app's process, from its friendly name
/// and its SourceAppUserModelId.
fn app_tokens(app_id: &str, app_name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |t: String| {
        if t.len() >= 3 && !out.contains(&t) {
            out.push(t);
        }
    };
    push(norm(app_name));
    for part in app_id.split(|c: char| !c.is_alphanumeric()) {
        push(norm(part));
    }
    // Friendly name -> process name aliases.
    let joined = norm(&format!("{app_name} {app_id}"));
    for (needle, exe) in [
        ("spotify", "spotify"),
        ("brave", "brave"),
        ("chrome", "chrome"),
        ("edge", "msedge"),
        ("firefox", "firefox"),
        ("opera", "opera"),
        ("vivaldi", "vivaldi"),
        ("vlc", "vlc"),
        ("itunes", "itunes"),
        ("applemusic", "applemusic"),
        ("tidal", "tidal"),
        ("deezer", "deezer"),
        ("soundcloud", "soundcloud"),
    ] {
        if joined.contains(needle) {
            push(exe.to_string());
        }
    }
    out
}

fn exe_base(pid: u32) -> Option<String> {
    let path = crate::stats::process_path(pid)?;
    let base = path.rsplit('\\').next().unwrap_or("");
    Some(norm(base.strip_suffix(".exe").unwrap_or(base)))
}

/// Every WASAPI session volume belonging to the media app, on the default
/// multimedia device (console device as fallback). Browsers run one
/// session per tab/process, so all matches are returned and set together.
fn app_sessions(app_id: &str, app_name: &str) -> Vec<ISimpleAudioVolume> {
    let tokens = app_tokens(app_id, app_name);
    if tokens.is_empty() {
        return Vec::new();
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return Vec::new();
        };
        for role in [eMultimedia, eConsole] {
            let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, role) else { continue };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(list) = mgr.GetSessionEnumerator() else { continue };
            let Ok(count) = list.GetCount() else { continue };
            let mut found = Vec::new();
            for i in 0..count {
                let Ok(control) = list.GetSession(i) else { continue };
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = control2.GetProcessId() else { continue };
                if pid == 0 || pid == std::process::id() {
                    continue;
                }
                let Some(exe) = exe_base(pid) else { continue };
                let matched = tokens.iter().any(|t| {
                    exe == *t || (t.len() >= 4 && (exe.contains(t.as_str()) || t.contains(exe.as_str())))
                });
                if matched {
                    if let Ok(vol) = control.cast::<ISimpleAudioVolume>() {
                        found.push(vol);
                    }
                }
            }
            if !found.is_empty() {
                return found;
            }
        }
        Vec::new()
    }
}

#[tauri::command]
pub fn app_volume_get(app_id: String, app_name: String) -> AppVolume {
    let sessions = app_sessions(&app_id, &app_name);
    if let Some(first) = sessions.first() {
        let value = unsafe { first.GetMasterVolume() }.unwrap_or(0.0) as f64;
        let muted = unsafe { first.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
        return AppVolume {
            value,
            muted,
            scope: "app".into(),
            label: if app_name.is_empty() { "App".into() } else { app_name },
        };
    }
    let (v, m) = volume_get();
    AppVolume { value: v as f64, muted: m, scope: "system".into(), label: "System".into() }
}

/// Returns true when an app session was set; false means the caller should
/// use the system endpoint instead.
#[tauri::command]
pub fn app_volume_set(app_id: String, app_name: String, value: f64) -> bool {
    let sessions = app_sessions(&app_id, &app_name);
    for s in &sessions {
        let _ = unsafe { s.SetMasterVolume(value.clamp(0.0, 1.0) as f32, std::ptr::null()) };
    }
    !sessions.is_empty()
}

#[tauri::command]
pub fn app_volume_set_mute(app_id: String, app_name: String, muted: bool) -> bool {
    let sessions = app_sessions(&app_id, &app_name);
    for s in &sessions {
        let _ = unsafe { s.SetMute(BOOL(muted as i32), std::ptr::null()) };
    }
    !sessions.is_empty()
}

/// Microphone mute state of the default capture device. No mic -> false,
/// and the toggle then simply does nothing.
#[tauri::command]
pub fn mic_get() -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Some(ep) = endpoint_for(eCapture) else { return false };
    unsafe { ep.GetMute() }.map(|b| b.as_bool()).unwrap_or(false)
}

#[tauri::command]
pub fn mic_set_mute(muted: bool) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    if let Some(ep) = endpoint_for(eCapture) {
        let _ = unsafe { ep.SetMute(muted, std::ptr::null()) };
    }
}

/// Toggle microphone mute (global shortcut). Broadcasts a "mic" overlay so
/// the notch shows feedback and the Home toggle stays in sync.
pub fn mic_toggle(app: &AppHandle) {
    let muted = !mic_get();
    mic_set_mute(muted);
    emit(app, "mic", 0.0, muted, String::new());
}

/// Toggle output mute (global shortcut). The sysmon poller would broadcast
/// the volume change anyway; emitting now keeps the feedback instant.
pub fn output_toggle(app: &AppHandle) {
    let (v, muted) = volume_get();
    volume_set_mute(!muted);
    emit(app, "volume", v as f64, !muted, String::new());
}

fn lang_name(langid: u16) -> (String, String) {
    unsafe {
        let mut buf = [0u16; 85];
        let n = LCIDToLocaleName(langid as u32, Some(&mut buf), 0);
        if n <= 1 {
            return (format!("{langid:04X}"), String::new());
        }
        let code = String::from_utf16_lossy(&buf[..(n - 1) as usize]);
        let mut name = [0u16; 128];
        // LOCALE_SNATIVELANGUAGENAME = 0x04, so users see "Deutsch", "Bahasa Indonesia", ...
        let m = GetLocaleInfoEx(windows::core::PCWSTR(buf.as_ptr()), 0x04, Some(&mut name));
        let native = if m > 1 { String::from_utf16_lossy(&name[..(m - 1) as usize]) } else { String::new() };
        (code, native)
    }
}

pub fn start(app: AppHandle) {
    // Volume, Caps Lock and language: cheap calls, polled quickly.
    let a = app.clone();
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut ep = endpoint();
        let mut ep_at = Instant::now();
        let mut last_vol: Option<(f32, bool)> = None;
        let mut last_caps: Option<bool> = None;
        // Stable keyboard layout (full HKL, so same-language layout switches
        // count too) plus a pending candidate that must survive a few polls
        // before it is announced.
        let mut stable_hkl: Option<isize> = None;
        let mut pending_hkl: Option<(isize, u8)> = None;
        loop {
            thread::sleep(Duration::from_millis(150));

            // Re-acquire the endpoint rarely when healthy (device switches are
            // also caught by GetMasterVolumeLevelScalar failing -> ep = None).
            if ep_at.elapsed() > Duration::from_secs(if ep.is_some() { 15 } else { 4 }) {
                // The default output device can change (headphones plugged in).
                ep = endpoint();
                ep_at = Instant::now();
            }
            if let Some(e) = &ep {
                let v = unsafe { e.GetMasterVolumeLevelScalar() };
                let m = unsafe { e.GetMute() }.map(|b| b.as_bool());
                if let (Ok(v), Ok(m)) = (v, m) {
                    if let Some((lv, lm)) = last_vol {
                        if (lv - v).abs() > 0.004 || lm != m {
                            emit(&a, "volume", v as f64, m, String::new());
                        }
                    }
                    last_vol = Some((v, m));
                } else {
                    ep = None;
                }
            }

            let caps = unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 == 1;
            if let Some(lc) = last_caps {
                if lc != caps {
                    emit(&a, "caps", 0.0, caps, String::new());
                }
            }
            last_caps = Some(caps);

            unsafe {
                // The layout belongs to the thread with keyboard focus, which
                // is not always the thread that created the foreground window
                // (Chrome/Electron/UWP), so ask for the focus window first.
                let mut gui: GUITHREADINFO = std::mem::zeroed();
                gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
                let focus = if GetGUIThreadInfo(0, &mut gui).is_ok() && !gui.hwndFocus.0.is_null() {
                    gui.hwndFocus
                } else {
                    GetForegroundWindow()
                };
                if !focus.0.is_null() {
                    let tid = GetWindowThreadProcessId(focus, None);
                    let hkl = GetKeyboardLayout(tid).0 as isize;
                    let langid = (hkl as usize & 0xFFFF) as u16;
                    if langid != 0 {
                        match stable_hkl {
                            None => stable_hkl = Some(hkl),
                            Some(stable) if stable == hkl => pending_hkl = None,
                            Some(_) => {
                                // Announce once the new layout settles (~450 ms).
                                // No same-window requirement: Win+Space and the
                                // taskbar language menu steal foreground focus
                                // mid-switch, which used to swallow the change.
                                let count = match pending_hkl {
                                    Some((p, c)) if p == hkl => c + 1,
                                    _ => 1,
                                };
                                if count >= 3 {
                                    let (code, native) = lang_name(langid);
                                    emit(&a, "lang", 0.0, true, format!("{native}\u{1}{code}"));
                                    stable_hkl = Some(hkl);
                                    pending_hkl = None;
                                } else {
                                    pending_hkl = Some((hkl, count));
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    // Brightness: WMI, only available on laptops/tablets with an internal panel.
    thread::spawn(move || {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct WmiMonitorBrightness {
            current_brightness: u8,
        }
        let Ok(com) = wmi::COMLibrary::new() else { return };
        let Ok(conn) = wmi::WMIConnection::with_namespace_path("root\\WMI", com) else { return };
        let mut last: Option<u8> = None;
        let mut failures = 0;
        loop {
            thread::sleep(Duration::from_millis(1200));
            match conn.raw_query::<WmiMonitorBrightness>("SELECT CurrentBrightness FROM WmiMonitorBrightness") {
                Ok(v) if !v.is_empty() => {
                    failures = 0;
                    let b = v[0].current_brightness;
                    if let Some(lb) = last {
                        if lb != b {
                            emit(&app, "brightness", b as f64 / 100.0, false, String::new());
                        }
                    }
                    last = Some(b);
                }
                _ => {
                    failures += 1;
                    if failures > 5 {
                        return; // No internal display: stop polling.
                    }
                }
            }
        }
    });
}
