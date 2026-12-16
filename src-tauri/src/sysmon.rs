//! Watches volume, brightness, Caps Lock, the keyboard language and Bluetooth
//! audio connections, and tells the notch to show a short overlay when one
//! of them changes.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use windows::{
    core::{w, GUID},
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
                SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, DIGCF_ALLCLASSES,
                DIGCF_PRESENT, HDEVINFO, SP_DEVINFO_DATA,
            },
            Properties::{DEVPKEY_Device_FriendlyName, DEVPROP_TYPE_BYTE, DEVPROP_TYPE_STRING},
        },
        Foundation::DEVPROPKEY,
        Globalization::{GetLocaleInfoEx, LCIDToLocaleName},
        Media::Audio::{
            eCapture, eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator,
            MMDeviceEnumerator,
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

/// Battery percent Windows stores for Bluetooth devices (HFP / LE battery
/// reporting). Undocumented PnP property, usually on the Hands-Free node;
/// absent when the device never reports battery to Windows.
const DEVPKEY_BLUETOOTH_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};

fn dev_prop(set: HDEVINFO, data: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<(u32, Vec<u8>)> {
    let mut ty = Default::default();
    let mut buf = vec![0u8; 512];
    let mut need = 0u32;
    unsafe {
        SetupDiGetDevicePropertyW(set, data, key, &mut ty, Some(&mut buf), Some(&mut need), 0)
            .ok()?;
    }
    buf.truncate(need as usize);
    Some((ty.0, buf))
}

/// Present Bluetooth audio devices as (display name, battery percent).
/// A connected headset shows up as present BTHENUM service nodes: A2DP
/// ({0000110B-...}, music) and Hands-Free ({0000111E-...}, calls + battery).
/// Disconnected paired devices are not present, so a name appearing here is
/// a fresh connection. shortcut: classic Bluetooth only, LE Audio devices
/// enumerate elsewhere and are missed until one shows up to test against.
fn bt_audio_devices() -> Vec<(String, Option<u8>)> {
    let mut out: Vec<(String, Option<u8>)> = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(
            None,
            w!("BTHENUM"),
            None,
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        ) else {
            return out;
        };
        for i in 0..256 {
            let mut data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(set, i, &mut data).is_err() {
                break;
            }
            let mut id = [0u16; 256];
            if SetupDiGetDeviceInstanceIdW(set, &data, Some(&mut id), None).is_err() {
                continue;
            }
            let id = String::from_utf16_lossy(&id).to_uppercase();
            if !id.contains("0000110B") && !id.contains("0000111E") {
                continue; // Not an audio service (mouse, keyboard, ...).
            }
            let Some((ty, buf)) = dev_prop(set, &data, &DEVPKEY_Device_FriendlyName) else {
                continue;
            };
            if ty != DEVPROP_TYPE_STRING.0 {
                continue;
            }
            let wide: Vec<u16> = buf
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&c| c != 0)
                .collect();
            let name = String::from_utf16_lossy(&wide);
            let name = name
                .strip_suffix(" Hands-Free AG")
                .or_else(|| name.strip_suffix(" Hands-Free"))
                .unwrap_or(&name)
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let battery = dev_prop(set, &data, &DEVPKEY_BLUETOOTH_BATTERY)
                .filter(|(ty, buf)| *ty == DEVPROP_TYPE_BYTE.0 && !buf.is_empty() && buf[0] <= 100)
                .map(|(_, buf)| buf[0]);
            // A2DP and Hands-Free are one device: merge, keep any battery.
            match out.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                Some((_, b)) => *b = b.or(battery),
                None => out.push((name, battery)),
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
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

    // Bluetooth audio (TWS/headphones): poll present audio service nodes.
    // First poll is the baseline, so already-connected buds stay quiet on
    // launch; a name appearing after that is a fresh connection.
    let bt_app = app.clone();
    thread::spawn(move || {
        let mut known: Option<HashMap<String, Option<u8>>> = None;
        // Shown without battery: re-show once if battery lands within 10s
        // (the Hands-Free node often appears a beat after A2DP).
        let mut awaiting_battery: HashMap<String, Instant> = HashMap::new();
        loop {
            thread::sleep(Duration::from_secs(2));
            let devices = bt_audio_devices();
            let now: HashMap<String, Option<u8>> = devices
                .iter()
                .map(|(n, b)| (n.to_lowercase(), *b))
                .collect();
            let Some(prev) = known.replace(now.clone()) else { continue };
            for (name, battery) in devices {
                let key = name.to_lowercase();
                if !prev.contains_key(&key) {
                    // value: battery percent, or -1 when Windows has none.
                    emit(&bt_app, "bluetooth", battery.map_or(-1.0, |b| b as f64), true, name);
                    if battery.is_none() {
                        awaiting_battery.insert(key, Instant::now());
                    }
                } else if let Some(since) = awaiting_battery.get(&key) {
                    if since.elapsed() > Duration::from_secs(10) {
                        awaiting_battery.remove(&key);
                    } else if let Some(b) = battery {
                        awaiting_battery.remove(&key);
                        emit(&bt_app, "bluetooth", b as f64, true, name);
                    }
                }
            }
            awaiting_battery.retain(|k, _| now.contains_key(k));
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
