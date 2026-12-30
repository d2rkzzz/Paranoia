//! Watches volume, brightness, Caps Lock, the keyboard language and Bluetooth
//! device connections, and tells the notch to show a short overlay when one
//! of them changes.

use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use windows::{
    core::{implement, interface, w, GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR},
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::{DeviceInformation, DeviceWatcher},
    },
    Foundation::TypedEventHandler,
    Win32::{
        Devices::{
            Bluetooth::{BluetoothGetDeviceInfo, BLUETOOTH_DEVICE_INFO},
            DeviceAndDriverInstallation::{
                SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
                SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, DIGCF_ALLCLASSES,
                DIGCF_PRESENT, HDEVINFO, SP_DEVINFO_DATA,
            },
            Properties::{
                DEVPKEY_Device_FriendlyName, DEVPROP_TYPE_BYTE, DEVPROP_TYPE_STRING,
                DEVPROP_TYPE_UINT32,
            },
        },
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{DEVPROPKEY, PROPERTYKEY},
        Globalization::{GetLocaleInfoEx, LCIDToLocaleName},
        Media::Audio::{
            eCapture, eCommunications, eConsole, eMultimedia, eRender, Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl}, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
            MMDeviceEnumerator,
        },
        System::{
            Com::{
                StructuredStorage::{PropVariantClear, PROPVARIANT},
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
                STGM_READ,
            },
            Variant::VT_LPWSTR,
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, GetKeyboardLayout, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP},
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

/// Set on app exit: every sysmon thread checks it and unregisters its
/// OS listeners before returning (no hung threads).
static STOP: AtomicBool = AtomicBool::new(false);
/// Audio endpoint volume/mute changed (callback), or default device churn.
static VOL_DIRTY: AtomicBool = AtomicBool::new(true);
static DEV_DIRTY: AtomicBool = AtomicBool::new(false);

pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// Volume callback: only flags dirtiness; the poller thread does the read.
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents;

#[allow(non_snake_case)]
impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, _notify: *mut windows::Win32::Media::Audio::AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        VOL_DIRTY.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// Default-device churn: flag re-acquire of the endpoint.
#[implement(IMMNotificationClient)]
struct DeviceEvents;

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> { DEV_DIRTY.store(true, Ordering::SeqCst); Ok(()) }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> { DEV_DIRTY.store(true, Ordering::SeqCst); Ok(()) }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> { DEV_DIRTY.store(true, Ordering::SeqCst); Ok(()) }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {
        if flow == eRender && role == eConsole { DEV_DIRTY.store(true, Ordering::SeqCst); }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &windows::Win32::Foundation::PROPERTYKEY) -> windows::core::Result<()> { Ok(()) }
}

#[derive(Serialize, Clone, PartialEq)]
struct BtState {
    battery: u8,
    name: String,
}

/// Overlay toggles from settings, as a bitmask the pollers read without
/// cloning the whole settings blob (custom fonts make it megabytes).
/// kv writes call set_overlay_gates; defaults match DEFAULT_SETTINGS.
pub const GATE_VOLUME: u8 = 1;
pub const GATE_BRIGHTNESS: u8 = 2;
pub const GATE_CAPS: u8 = 4;
pub const GATE_LANG: u8 = 8;
pub const GATE_BLUETOOTH: u8 = 16;
static GATES: AtomicU8 = AtomicU8::new(31);

pub fn set_overlay_gates(settings: &serde_json::Value) {
    let ov = settings.get("overlays");
    let on = |k: &str| ov.and_then(|o| o.get(k)).and_then(|v| v.as_bool()).unwrap_or(true);
    let mut g = 0;
    if on("volume") { g |= GATE_VOLUME; }
    if on("brightness") { g |= GATE_BRIGHTNESS; }
    if on("caps") { g |= GATE_CAPS; }
    if on("lang") { g |= GATE_LANG; }
    if on("bluetooth") { g |= GATE_BLUETOOTH; }
    GATES.store(g, Ordering::Relaxed);
}

/// A poller runs only while its toggle is on and the pill can be seen.
fn gate_on(app: &AppHandle, gate: u8) -> bool {
    GATES.load(Ordering::Relaxed) & gate != 0 && !crate::notch::is_hidden(app)
}

/// Next sleep for a sysmon poller. While power-gated (Energy Saver,
/// display off or session locked; battery alone never gates) the loop
/// does no work and only re-checks the gate every 300ms, the cursor
/// poller's gated rate, so ungating resumes within 300ms instead of
/// waiting out a full poll interval.
fn poll_sleep(base_ms: u64, gated: bool) -> Duration {
    Duration::from_millis(if gated { 300 } else { base_ms })
}

/// Brightness overlay decision. The baseline is kept across a
/// power-gated stretch, so a change made while gated still emits on
/// the first read after ungating; no baseline yet means no flash.
fn brightness_changed(last: Option<u8>, now: u8) -> bool {
    matches!(last, Some(lb) if lb != now)
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    endpoint_for(eRender)
}

fn endpoint_for(flow: windows::Win32::Media::Audio::EDataFlow) -> Option<IAudioEndpointVolume> {
    endpoint_for_role(flow, eConsole)
}

fn endpoint_for_role(
    flow: windows::Win32::Media::Audio::EDataFlow,
    role: ERole,
) -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(flow, role).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

// Endpoint on the calling (command) thread. Sync Tauri commands run on the
// main thread, which WebView2 has usually already COM-initialized as STA, so
// CoInitializeEx(MULTITHREADED) may fail with RPC_E_CHANGED_MODE; that is
// ignored, CoCreateInstance works in either apartment.
//
// Cached per thread for a few seconds: a volume-slider drag fires dozens of
// calls, and enumerator + device + Activate per call is three COM round
// trips each. The short TTL still picks up a changed default device, and
// any failed call drops the cache at once.
thread_local! {
    static EP_CACHE: RefCell<[Option<(Instant, IAudioEndpointVolume)>; 2]> =
        const { RefCell::new([None, None]) };
}

fn command_endpoint_for(flow: windows::Win32::Media::Audio::EDataFlow) -> Option<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let slot = if flow.0 == eCapture.0 { 1 } else { 0 };
    EP_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((at, ep)) = &c[slot] {
            if at.elapsed() < Duration::from_secs(3) {
                return Some(ep.clone());
            }
        }
        let ep = endpoint_for(flow)?;
        c[slot] = Some((Instant::now(), ep.clone()));
        Some(ep)
    })
}

fn command_endpoint() -> Option<IAudioEndpointVolume> {
    command_endpoint_for(eRender)
}

fn drop_cached_endpoint(flow: windows::Win32::Media::Audio::EDataFlow) {
    let slot = if flow.0 == eCapture.0 { 1 } else { 0 };
    EP_CACHE.with(|c| c.borrow_mut()[slot] = None);
}

/// Current system volume as (scalar 0.0-1.0, muted), same shape the
/// "overlay" volume event broadcasts.
#[tauri::command]
pub fn volume_get(window: tauri::WebviewWindow) -> (f32, bool) {
    if !matches!(window.label(), "notch" | "dock") { return (0.0, false); }
    volume_get_inner()
}

fn volume_get_inner() -> (f32, bool) {
    let Some(ep) = command_endpoint() else { return (0.0, false) };
    let v = unsafe { ep.GetMasterVolumeLevelScalar() }.unwrap_or(0.0);
    let m = unsafe { ep.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
    (v, m)
}

/// Set system volume from a scalar 0.0-1.0 (the frontend slider sends v/100).
#[tauri::command]
pub fn volume_set(window: tauri::WebviewWindow, value: f64) {
    if !matches!(window.label(), "notch" | "dock") { return; }
    if let Some(ep) = command_endpoint() {
        if unsafe { ep.SetMasterVolumeLevelScalar(value.clamp(0.0, 1.0) as f32, std::ptr::null()) }.is_err() {
            drop_cached_endpoint(eRender);
        } else if value > 0.0 {
            // Slider above zero means audible; don't lie unmuted.
            let _ = unsafe { ep.SetMute(false, std::ptr::null()) };
        }
    }
}

#[tauri::command]
pub fn volume_set_mute(window: tauri::WebviewWindow, muted: bool) {
    if !matches!(window.label(), "notch" | "dock") { return; }
    volume_set_mute_inner(muted);
}

fn volume_set_mute_inner(muted: bool) {
    if let Some(ep) = command_endpoint() {
        if unsafe { ep.SetMute(muted, std::ptr::null()) }.is_err() {
            drop_cached_endpoint(eRender);
        }
    }
}

/// Default capture endpoints for both roles: a call app can sit
/// on the communications default while the console default is a
/// different mic, and muting only one left the other live.
fn mic_endpoints() -> Vec<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    [eConsole, eCommunications]
        .iter()
        .filter_map(|role| endpoint_for_role(eCapture, *role))
        .collect()
}

/// Honest microphone state: Some(true) only when every default
/// capture endpoint reads back muted, Some(false) when any is
/// live, None when there is no microphone to read. The notch
/// must never say "muted" on intent alone.
fn mic_get_inner() -> Option<bool> {
    let eps = mic_endpoints();
    if eps.is_empty() {
        return None;
    }
    let mut all_muted = true;
    for ep in &eps {
        match unsafe { ep.GetMute() } {
            Ok(b) => all_muted &= b.as_bool(),
            Err(_) => return None,
        }
    }
    Some(all_muted)
}

#[tauri::command]
pub fn mic_get(window: tauri::WebviewWindow) -> Option<bool> {
    if !matches!(window.label(), "notch" | "dock") { return None; }
    mic_get_inner()
}

/// Set mute on every default capture endpoint, then read it back.
/// Ok(actual) only when the readback matches; Err carries the
/// actual state so callers show the truth, not the intent.
fn mic_set_mute_inner(muted: bool) -> Result<bool, Option<bool>> {
    let eps = mic_endpoints();
    if eps.is_empty() {
        return Err(None);
    }
    for ep in &eps {
        if unsafe { ep.SetMute(muted, std::ptr::null()) }.is_err() {
            drop_cached_endpoint(eCapture);
        }
    }
    match mic_get_inner() {
        Some(actual) if actual == muted => Ok(actual),
        actual => Err(actual),
    }
}

#[tauri::command]
pub fn mic_set_mute(window: tauri::WebviewWindow, muted: bool) -> Result<bool, String> {
    if !matches!(window.label(), "notch" | "dock") { return Err("not allowed".into()); }
    mic_set_mute_inner(muted).map_err(|actual| match actual {
        None => "No microphone".to_string(),
        Some(true) => "Microphone is still muted".to_string(),
        Some(false) => "Mute failed: microphone is on".to_string(),
    })
}

/// Toggle microphone mute (global shortcut). Broadcasts a "mic"
/// overlay with the read-back state so the notch shows feedback
/// and the Home toggle stays in sync; no mic and failed mutes
/// say so instead of showing the intended state.
pub fn mic_toggle(app: &AppHandle) {
    let Some(current) = mic_get_inner() else {
        emit(app, "note", 0.0, true, "No microphone".into());
        return;
    };
    match mic_set_mute_inner(!current) {
        Ok(actual) => emit(app, "mic", 0.0, actual, String::new()),
        Err(None) => emit(app, "note", 0.0, true, "No microphone".into()),
        Err(Some(actual)) => emit(
            app,
            "mic",
            0.0,
            actual,
            if actual {
                "Microphone is still muted".into()
            } else {
                "Mute failed: microphone is on".into()
            },
        ),
    }
}

/// Toggle output mute (global shortcut). The sysmon poller would broadcast
/// the volume change anyway; emitting now keeps the feedback instant.
pub fn output_toggle(app: &AppHandle) {
    let (v, muted) = volume_get_inner();
    volume_set_mute_inner(!muted);
    emit(app, "volume", v as f64, !muted, String::new());
}

/// One active playback endpoint for the Home quick switcher.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AudioOutput {
    pub id: String,
    pub name: String,
    /// True for the console-role default (the device the volume slider drives).
    pub is_default: bool,
}

// Windows has no public API to change the default endpoint. The Sound
// control panel uses this undocumented COM interface, whose vtable layout
// has been stable since Windows 7. Only SetDefaultEndpoint is called; the
// ten methods before it are declared so its slot index lines up.
// Method names keep their Windows casing; the interface macro rejects
// non-doc attributes, so no #[allow] here (warnings only).
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    unsafe fn GetMixFormat(&self, id: PCWSTR, format: *mut *mut std::ffi::c_void) -> HRESULT;
    unsafe fn GetDeviceFormat(&self, id: PCWSTR, is_default: i32, format: *mut *mut std::ffi::c_void) -> HRESULT;
    unsafe fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
    unsafe fn SetDeviceFormat(&self, id: PCWSTR, endpoint: *const std::ffi::c_void, mix: *const std::ffi::c_void) -> HRESULT;
    unsafe fn GetProcessingPeriod(&self, id: PCWSTR, is_default: i32, default_period: *mut i64, min_period: *mut i64) -> HRESULT;
    unsafe fn SetProcessingPeriod(&self, id: PCWSTR, period: *const i64) -> HRESULT;
    unsafe fn GetShareMode(&self, id: PCWSTR, mode: *mut std::ffi::c_void) -> HRESULT;
    unsafe fn SetShareMode(&self, id: PCWSTR, mode: *const std::ffi::c_void) -> HRESULT;
    unsafe fn GetPropertyValue(&self, id: PCWSTR, key: *const PROPERTYKEY, value: *mut PROPVARIANT) -> HRESULT;
    unsafe fn SetPropertyValue(&self, id: PCWSTR, key: *const PROPERTYKEY, value: *const PROPVARIANT) -> HRESULT;
    unsafe fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    unsafe fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
}

/// CPolicyConfigClient, the class behind IPolicyConfig.
const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Every role moves together: a switch that left communications on the old
/// headset would read as half-broken in calls.
const OUTPUT_ROLES: [ERole; 3] = [eConsole, eMultimedia, eCommunications];

fn device_id(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let raw = dev.GetId().ok()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0 as *const std::ffi::c_void));
        if id.is_empty() { None } else { Some(id) }
    }
}

fn device_name(dev: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
            return "Unknown output".into();
        };
        let Ok(mut value) = store.GetValue(&PKEY_Device_FriendlyName) else {
            return "Unknown output".into();
        };
        let inner = &value.Anonymous.Anonymous;
        let name = if inner.vt == VT_LPWSTR {
            inner.Anonymous.pwszVal.to_string().unwrap_or_default()
        } else {
            String::new()
        };
        let _ = PropVariantClear(&mut value);
        if name.trim().is_empty() { "Unknown output".into() } else { name }
    }
}

fn audio_outputs_inner() -> Result<Vec<AudioOutput>, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|_| "Audio devices are unavailable.".to_string())?;
        let default_id = en
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| device_id(&d));
        let collection = en
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|_| "Audio devices are unavailable.".to_string())?;
        let count = collection.GetCount().unwrap_or(0);
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            // A device unplugged mid-enumeration is skipped, not an error.
            let Ok(dev) = collection.Item(i) else { continue };
            let Some(id) = device_id(&dev) else { continue };
            out.push(AudioOutput {
                is_default: default_id.as_deref() == Some(id.as_str()),
                name: device_name(&dev),
                id,
            });
        }
        // Default first so the chip and the check agree at a glance; the
        // rest keep Windows' own order.
        out.sort_by_key(|d| !d.is_default);
        Ok(out)
    }
}

#[tauri::command]
pub fn audio_outputs(window: tauri::WebviewWindow) -> Result<Vec<AudioOutput>, String> {
    if !matches!(window.label(), "notch" | "dock") {
        return Err("Audio devices are unavailable.".into());
    }
    audio_outputs_inner()
}

fn set_default_all_roles(policy: &IPolicyConfig, id: &str) -> Result<(), ()> {
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    for role in OUTPUT_ROLES {
        unsafe { policy.SetDefaultEndpoint(PCWSTR(wide.as_ptr()), role) }
            .ok()
            .map_err(|_| ())?;
    }
    Ok(())
}

/// Switch the default playback device for console, multimedia and
/// communications together. Clean failure: the id must be an active render
/// endpoint, and if any role refuses, the previous default is restored for
/// every role before the error reaches the UI, so the optimistic check in
/// Home can simply revert.
#[tauri::command]
pub fn audio_output_set(
    window: tauri::WebviewWindow,
    id: String,
) -> Result<Vec<AudioOutput>, String> {
    if !matches!(window.label(), "notch" | "dock") {
        return Err("Audio devices are unavailable.".into());
    }
    let before = audio_outputs_inner()?;
    let previous = before.iter().find(|d| d.is_default).map(|d| d.id.clone());
    if !before.iter().any(|d| d.id == id) {
        return Err("That output is no longer available.".into());
    }
    if previous.as_deref() == Some(id.as_str()) {
        return Ok(before);
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let policy: IPolicyConfig = unsafe {
        CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
            .map_err(|_| "Windows refused the output switch.".to_string())?
    };
    if set_default_all_roles(&policy, &id).is_err() {
        // Half-applied is worse than not applied: put every role back.
        if let Some(prev) = &previous {
            let _ = set_default_all_roles(&policy, prev);
        }
        drop_cached_endpoint(eRender);
        return Err("Windows refused the output switch.".into());
    }
    // The volume slider must drive the new device, not the cached old one.
    drop_cached_endpoint(eRender);
    DEV_DIRTY.store(true, Ordering::SeqCst);
    audio_outputs_inner()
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

/// DEVPKEY_Bluetooth_DeviceAddress (string, e.g. "F44EFD00C255") and
/// DEVPKEY_Bluetooth_ClassOfDevice (u32) from devpkey.h: the exact address
/// merges a device's nodes, and the class says mouse/keyboard/gamepad/
/// headset even when the name does not.
const DEVPKEY_BLUETOOTH_ADDRESS: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 1,
};
const DEVPKEY_BLUETOOTH_CLASS: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 4,
};

fn dev_prop_string(set: HDEVINFO, data: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let (ty, buf) = dev_prop(set, data, key)?;
    if ty != DEVPROP_TYPE_STRING.0 {
        return None;
    }
    let wide: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}

/// Icon kind from the Bluetooth Class of Device: major class in bits 8-12,
/// minor class in bits 2-7. Peripheral minor high bits flag keyboard /
/// pointing device; low bits name joystick/gamepad. Audio/Video is a
/// headset for icon purposes.
fn bt_kind_from_class(cod: u32) -> Option<&'static str> {
    let major = (cod >> 8) & 0x1f;
    let minor = (cod >> 2) & 0x3f;
    match major {
        4 => Some("headset"),
        5 => match minor & 0x30 {
            0x10 | 0x30 => Some("keyboard"),
            0x20 => Some("mouse"),
            _ => match minor & 0x0f {
                1 | 2 => Some("gamepad"),
                _ => None,
            },
        },
        _ => None,
    }
}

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

/// Clean a Bluetooth node name: service nodes append their profile
/// ("AirPods Hands-Free AG", "WH-1000XM5 Avrcp Transport", ...).
fn bt_clean_name(name: &str) -> String {
    let mut n = name.trim();
    for suf in [
        " Hands-Free AG", " Hands-Free", " Avrcp Transport", " Stereo",
        " A2DP", " Audio", " HID", " LE",
    ] {
        if let Some(stripped) = n.strip_suffix(suf) {
            n = stripped.trim();
        }
    }
    n.to_string()
}

/// Placeholder names Windows gives nodes whose real device name lives on a
/// sibling node. A group with only these names is not a real device peek.
fn bt_generic_name(lower: &str) -> bool {
    lower.is_empty()
        || matches!(
            lower,
            "bluetooth"
                | "bluetooth device"
                | "bluetooth le device"
                | "bluetooth hid device"
                | "bluetooth audio device"
                | "bluetooth peripheral device"
                | "bluetooth low energy device"
                | "generic bluetooth adapter"
        )
        || lower.contains("enumerator")
        || lower.contains("personal area network")
        || lower.contains("serial port")
        || lower.contains("gatt compliant")
        || lower.contains("hid-compliant")
        || lower.contains("bluetooth low energy")
        || lower.contains("adapter")
        || lower.contains("radio")
        || lower == "hid-compliant device"
        || lower == "hid-compliant mouse"
        || lower == "hid-compliant keyboard"
        || lower == "hid-compliant game controller"
}

/// Device kind for the peek icon, from the name first (mouse/keyboard/
/// controller all share the HID profile), then the service UUID in the
/// instance id. Rank lets a specific kind win over a generic sibling node.
fn bt_kind(id: &str, lower: &str) -> (&'static str, u8) {
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["controller", "gamepad", "xbox", "dualsense", "dualshock", "8bitdo", "joy-con"]) {
        ("gamepad", 3)
    } else if has(&["mouse", "mx master", "mx anywhere", "trackball"]) {
        ("mouse", 3)
    } else if has(&["keyboard", "keychron", "mx keys", "k380", "k480"]) {
        ("keyboard", 3)
    } else if has(&[
        "airpods", "buds", "headphone", "headset", "earbud", "earphone",
        "quietcomfort", "soundcore", "beats", "wh-1000", "wf-1000",
    ]) || ["0000110B", "0000110A", "00001108", "0000111E", "0000111F"]
        .iter()
        .any(|u| id.contains(u))
    {
        ("headset", 2)
    } else {
        ("bluetooth", 0)
    }
}

/// Bluetooth address (12 hex digits) from an instance id, used to merge a
/// device's many service nodes into one. GUIDs in braces are skipped so a
/// service UUID segment is never mistaken for the address.
fn bt_address(id: &str) -> Option<String> {
    let mut rest = id;
    let mut cleaned = String::new();
    while let Some(open) = rest.find('{') {
        cleaned.push_str(&rest[..open]);
        match rest[open..].find('}') {
            Some(close) => rest = &rest[open + close + 1..],
            None => break,
        }
    }
    cleaned.push_str(rest);
    cleaned
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|run| run.len() == 12 && run.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|run| run.to_string())
}

/// True connection state for a classic Bluetooth address, from the stack
/// itself. Present PnP nodes alone lie: paired-but-disconnected devices
/// (a phone, say) keep DEV_ / profile nodes that flicker in and out of
/// enumeration when the radio wakes, which used to peek as a fresh
/// connection. None when the stack does not know the address (BLE-only
/// devices), so the caller falls back to stable-presence instead.
fn bt_connected(key: &str) -> Option<bool> {
    let addr = u64::from_str_radix(key, 16).ok()?;
    if key.len() != 12 || addr == 0 {
        return None;
    }
    let mut info = BLUETOOTH_DEVICE_INFO::default();
    info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
    info.Address.Anonymous.ullLong = addr;
    let ret = unsafe { BluetoothGetDeviceInfo(None, &mut info) };
    (ret == 0).then(|| info.fConnected.as_bool())
}

/// Present Bluetooth devices as (key, display name, kind, battery percent,
/// connected state). Classic devices show up under BTHENUM (a DEV_ node
/// plus one node per profile: audio, HID, ...), BLE devices under BTHLE /
/// BTHLEDEVICE. Presence is not connection (see bt_connected), so the
/// state rides along and the poller peeks only on a real transition.
/// Nodes are merged by Bluetooth address, keeping the best name, the most
/// specific kind and any battery Windows reports.
fn bt_devices() -> Vec<(String, String, &'static str, Option<u8>, Option<bool>)> {
    // key -> (name, name score, kind, kind rank, battery)
    let mut groups: HashMap<String, (String, u8, &'static str, u8, Option<u8>)> = HashMap::new();
    for enumerator in [w!("BTHENUM"), w!("BTHLE"), w!("BTHLEDEVICE")] {
        unsafe {
            let Ok(set) = SetupDiGetClassDevsW(
                None,
                enumerator,
                None,
                DIGCF_ALLCLASSES | DIGCF_PRESENT,
            ) else {
                continue;
            };
            for i in 0..512 {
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
                let id = String::from_utf16_lossy(&id)
                    .trim_end_matches('\0')
                    .to_uppercase();
                let raw_name =
                    dev_prop_string(set, &data, &DEVPKEY_Device_FriendlyName).unwrap_or_default();
                let name = bt_clean_name(&raw_name);
                let lower = name.to_lowercase();
                if lower.contains("enumerator") || lower.contains("microsoft bluetooth") {
                    continue; // The radio / LE enumerator itself, not a device.
                }
                let key = dev_prop_string(set, &data, &DEVPKEY_BLUETOOTH_ADDRESS)
                    .map(|a| a.to_uppercase())
                    .filter(|a| a.len() == 12)
                    .or_else(|| bt_address(&id))
                    .unwrap_or_else(|| lower.clone());
                if key.is_empty() {
                    continue;
                }
                // The DEV_ node carries the real name; service nodes may
                // repeat it or carry a placeholder.
                let score = if bt_generic_name(&lower) {
                    1
                } else if id.contains("\\DEV_") {
                    3
                } else {
                    2
                };
                let (mut kind, mut rank) = bt_kind(&id, &lower);
                if rank < 3 {
                    // Name did not say what it is; the class of device does.
                    if let Some(cod) = dev_prop(set, &data, &DEVPKEY_BLUETOOTH_CLASS)
                        .filter(|(ty, buf)| *ty == DEVPROP_TYPE_UINT32.0 && buf.len() >= 4)
                        .map(|(_, buf)| u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]))
                    {
                        if let Some(k) = bt_kind_from_class(cod) {
                            kind = k;
                            rank = 3;
                        }
                    }
                }
                let battery = dev_prop(set, &data, &DEVPKEY_BLUETOOTH_BATTERY)
                    .filter(|(ty, buf)| {
                        *ty == DEVPROP_TYPE_BYTE.0 && !buf.is_empty() && buf[0] <= 100
                    })
                    .map(|(_, buf)| buf[0]);
                let entry = groups
                    .entry(key)
                    .or_insert_with(|| (String::new(), 0, "bluetooth", 0, None));
                if score > entry.1 {
                    entry.0 = name;
                    entry.1 = score;
                }
                if rank > entry.3 {
                    entry.2 = kind;
                    entry.3 = rank;
                }
                entry.4 = entry.4.or(battery);
            }
            let _ = SetupDiDestroyDeviceInfoList(set);
        }
    }
    // A node whose id carried no address grouped by name instead; fold it
    // into the addressed group of the same device so it peeks only once.
    let mut out: Vec<(String, String, &'static str, Option<u8>, Option<bool>)> = Vec::new();
    for (key, (name, score, kind, _, battery)) in groups {
        // Only placeholder names seen: not a device worth peeking.
        if score <= 1 || name.is_empty() {
            continue;
        }
        let connected = bt_connected(&key);
        match out.iter_mut().find(|(_, n, _, _, _)| n.eq_ignore_ascii_case(&name)) {
            Some((_, _, k, b, c)) => {
                if *k == "bluetooth" {
                    *k = kind;
                }
                *b = b.or(battery);
                // A verified state from any node of the device wins.
                *c = c.or(connected);
            }
            None => out.push((key, name, kind, battery, connected)),
        }
    }
    out
}

/// Pure lock-state diff (caps, num, scroll). No baseline yet (startup
/// or toggle just re-enabled) means nothing changed: no false overlay.
fn lock_diff(prev: Option<[bool; 3]>, now: [bool; 3]) -> [bool; 3] {
    match prev {
        None => [false; 3],
        Some(p) => [p[0] != now[0], p[1] != now[1], p[2] != now[2]],
    }
}

pub fn start(app: AppHandle) {
    // Volume, Caps Lock and language: cheap calls, polled quickly.
    let a = app.clone();
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // Device-churn callback flags re-acquire; volume callback flags a
        // read. Both unregistered on STOP below.
        let enumerator: Option<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        let dev_events: IMMNotificationClient = DeviceEvents.into();
        if let Some(en) = &enumerator {
            let _ = unsafe { en.RegisterEndpointNotificationCallback(&dev_events) };
        }
        let vol_events: IAudioEndpointVolumeCallback = VolumeEvents.into();
        let mut ep = endpoint();
        if let Some(e) = &ep {
            let _ = unsafe { e.RegisterControlChangeNotify(&vol_events) };
        }
        let mut ep_at = Instant::now();
        let mut vol_read_at = Instant::now() - Duration::from_secs(10);
        let mut vol_key_at: Option<Instant> = None;
        let mut last_vol: Option<(f32, bool)> = None;
        let mut last_locks: Option<[bool; 3]> = None; // caps, num, scroll
        // Stable keyboard layout (full HKL, so same-language layout switches
        // count too) plus a pending candidate that must survive a few polls
        // before it is announced.
        let mut stable_hkl: Option<isize> = None;
        let mut pending_hkl: Option<(isize, u8)> = None;
        let mut was_on = [false; 3]; // volume, caps, lang
        loop {
            thread::sleep(poll_sleep(150, crate::sysevents::power_gated()));
            if STOP.load(Ordering::SeqCst) {
                if let Some(e) = &ep {
                    let _ = unsafe { e.UnregisterControlChangeNotify(&vol_events) };
                }
                if let Some(en) = &enumerator {
                    let _ = unsafe { en.UnregisterEndpointNotificationCallback(&dev_events) };
                }
                return;
            }
            // Power-gated: no key/layout/volume reads and no overlays.
            // was_on resets so the first ungated poll re-baselines
            // instead of flashing for a change made while gated;
            // VOL_DIRTY/DEV_DIRTY stay set and are consumed on return.
            if crate::sysevents::power_gated() {
                was_on = [false; 3];
                continue;
            }
            // A hardware volume key recently down is what may peek; a
            // background app changing volume must not flash the pill.
            let vol_key = [VK_VOLUME_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE]
                .iter()
                .any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
            if vol_key {
                vol_key_at = Some(Instant::now());
            }
            let on = [
                gate_on(&a, GATE_VOLUME),
                gate_on(&a, GATE_CAPS),
                gate_on(&a, GATE_LANG),
            ];
            if on == [false; 3] {
                was_on = on;
                continue;
            }
            // A check that just turned back on re-baselines instead of
            // flashing for a change that happened while it was off/hidden.
            if on[0] && !was_on[0] { last_vol = None; }
            if on[1] && !was_on[1] { last_locks = None; }
            if on[2] && !was_on[2] { stable_hkl = None; pending_hkl = None; }
            was_on = on;

            // Re-acquire the endpoint rarely when healthy (device switches are
            // also caught by GetMasterVolumeLevelScalar failing -> ep = None).
            let dev_dirty = DEV_DIRTY.swap(false, Ordering::SeqCst);
            if on[0] && (dev_dirty || ep_at.elapsed() > Duration::from_secs(if ep.is_some() { 15 } else { 4 })) {
                // The default output device can change (headphones plugged in).
                if let Some(old) = &ep {
                    let _ = unsafe { old.UnregisterControlChangeNotify(&vol_events) };
                }
                ep = endpoint();
                if let Some(e) = &ep {
                    let _ = unsafe { e.RegisterControlChangeNotify(&vol_events) };
                }
                ep_at = Instant::now();
                VOL_DIRTY.store(true, Ordering::SeqCst);
            }
            // Read volume on callback/key, with a 2s relaxed fallback.
            let vol_dirty = VOL_DIRTY.swap(false, Ordering::SeqCst);
            if on[0] && (vol_dirty || vol_key || vol_read_at.elapsed() > Duration::from_secs(2)) {
                vol_read_at = Instant::now();
              if let Some(e) = &ep {
                let v = unsafe { e.GetMasterVolumeLevelScalar() };
                let m = unsafe { e.GetMute() }.map(|b| b.as_bool());
                if let (Ok(v), Ok(m)) = (v, m) {
                    if let Some((lv, lm)) = last_vol {
                        // Peek strictly for user volume keys (600ms window
                        // covers the key repeat + callback lag). Own slider
                        // and hotkey mute already show their own feedback.
                        let keyed = vol_key_at.map(|t| t.elapsed() < Duration::from_millis(600)).unwrap_or(false);
                        if keyed && ((lv - v).abs() > 0.004 || lm != m) {
                            emit(&a, "volume", v as f64, m, String::new());
                        }
                    }
                    last_vol = Some((v, m));
                } else {
                    ep = None;
                }
              }
            }

            if on[1] {
                let locks = [
                    unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 == 1,
                    unsafe { GetKeyState(VK_NUMLOCK.0 as i32) } & 1 == 1,
                    unsafe { GetKeyState(VK_SCROLL.0 as i32) } & 1 == 1,
                ];
                for (i, changed) in lock_diff(last_locks, locks).iter().enumerate() {
                    if *changed {
                        emit(&a, ["caps", "num", "scroll"][i], 0.0, locks[i], String::new());
                    }
                }
                last_locks = Some(locks);
            }

            if on[2] { unsafe {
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
            } }
        }
    });

    // Bluetooth devices (headphones, controllers, mice, keyboards, ...):
    // poll present device nodes, but peek only on a verified transition
    // to connected. Paired-but-disconnected devices keep stale nodes that
    // flicker as the radio wakes (connecting a controller once peeked a
    // disconnected phone), so presence alone never peeks: classic devices
    // must report fConnected, BLE devices the stack cannot verify must be
    // present two polls in a row. The first three polls are the baseline,
    // so devices already connected stay quiet on launch even while the
    // first enumerations are still settling.
    let bt_app = app.clone();
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // DeviceWatcher wake-ups for connected BT devices; the 10s recv
        // timeout is only the relaxed fallback poll.
        let (wake_tx, wake_rx) = std::sync::mpsc::channel::<()>();
        let mut watchers: Vec<(DeviceWatcher, i64, i64, i64)> = Vec::new();
        let selectors = [
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected),
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected),
        ];
        for sel in selectors.into_iter().flatten() {
            let Ok(w) = DeviceInformation::CreateWatcherAqsFilter(&sel) else { continue };
            let poke = |tx: &std::sync::mpsc::Sender<()>| {
                let tx = tx.clone();
                move || { let _ = tx.send(()); }
            };
            let (pa, pb, pc) = (poke(&wake_tx), poke(&wake_tx), poke(&wake_tx));
            let tokens = (
                w.Added(&TypedEventHandler::new(move |_, _| { pa(); Ok(()) })),
                w.Updated(&TypedEventHandler::new(move |_, _| { pb(); Ok(()) })),
                w.Removed(&TypedEventHandler::new(move |_, _| { pc(); Ok(()) })),
            );
            if let (Ok(a), Ok(b), Ok(c)) = tokens {
                if w.Start().is_ok() {
                    watchers.push((w, a, b, c));
                }
            }
        }
        // key -> (was connected / already peeked, last seen present)
        let mut known: HashMap<String, (bool, Instant)> = HashMap::new();
        // Unverified (BLE) devices seen once, awaiting a second poll.
        let mut pending: HashMap<String, u8> = HashMap::new();
        let mut baseline_polls = 0u8;
        // Shown without battery: re-show once if battery lands within 10s
        // (the battery node often appears a beat after the device).
        let mut awaiting_battery: HashMap<String, Instant> = HashMap::new();
        // Last peek per device name: nodes can arrive staggered under
        // different keys, and a flapping connection must not spam peeks.
        let mut last_shown: HashMap<String, Instant> = HashMap::new();
        let mut was_on = false;
        let mut last_bt_state: Option<Option<BtState>> = None;
        loop {
            // Wake on watcher events; 1s slices so STOP is prompt, full
            // enumeration at most every 10s without an event.
            let mut waited = Duration::ZERO;
            loop {
                match wake_rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(()) => break,
                    Err(_) => {
                        waited += Duration::from_secs(1);
                        if STOP.load(Ordering::SeqCst) || waited >= Duration::from_secs(10) {
                            break;
                        }
                    }
                }
            }
            while wake_rx.try_recv().is_ok() {}
            if STOP.load(Ordering::SeqCst) {
                for (w, a, b, c) in watchers.drain(..) {
                    let _ = w.Stop();
                    let _ = w.RemoveAdded(a);
                    let _ = w.RemoveUpdated(b);
                    let _ = w.RemoveRemoved(c);
                }
                return;
            }
            // Power-gated: no enumeration, no overlay/ring emits while
            // locked/display-off/Energy Saver. Re-baseline on return so
            // a device that connected while gated does not peek as fresh.
            if crate::sysevents::power_gated() {
                was_on = false;
                if last_bt_state != Some(None) {
                    last_bt_state = Some(None);
                    let _ = bt_app.emit_to("notch", "bluetooth-state", Option::<BtState>::None);
                }
                continue;
            }
            if !gate_on(&bt_app, GATE_BLUETOOTH) {
                was_on = false;
                if last_bt_state != Some(None) {
                    last_bt_state = Some(None);
                    let _ = bt_app.emit_to("notch", "bluetooth-state", Option::<BtState>::None);
                }
                continue;
            }
            if !was_on {
                // Back on: re-baseline so devices that connected while the
                // toggle was off (or the pill hidden) do not peek as fresh.
                was_on = true;
                baseline_polls = 0;
                known.clear();
                pending.clear();
                awaiting_battery.clear();
            }
            let devices = bt_devices();
            // Pill ring state: lowest-battery verified-connected device,
            // null when none, so beatwaves return on disconnect.
            let bt_state = devices
                .iter()
                .filter(|(_, _, _, battery, connected)| *connected == Some(true) && battery.is_some())
                .min_by_key(|(_, _, _, battery, _)| battery.unwrap_or(100))
                .map(|(_, name, _, battery, _)| BtState { battery: battery.unwrap_or(0), name: name.clone() });
            // Equality gate: enumeration runs on watcher events / 10s
            // fallback, but an unchanged ring must not re-render the notch.
            if last_bt_state.as_ref() != Some(&bt_state) {
                last_bt_state = Some(bt_state.clone());
                let _ = bt_app.emit_to("notch", "bluetooth-state", bt_state);
            }
            let present: std::collections::HashSet<String> =
                devices.iter().map(|(k, _, _, _, _)| k.clone()).collect();
            if baseline_polls < 3 {
                baseline_polls += 1;
                for (key, _, _, _, connected) in &devices {
                    // Stale paired nodes baseline as not connected, so a
                    // later real connection still peeks.
                    known.insert(key.clone(), (*connected != Some(false), Instant::now()));
                }
                continue;
            }
            for (key, name, kind, battery, connected) in devices {
                // Label carries the icon kind after a unit separator,
                // same trick as the language overlay.
                let label = format!("{name}\u{1}{kind}");
                let was = known.get(&key).map(|(c, _)| *c).unwrap_or(false);
                // Fresh connection: verified connected now and not before,
                // or unverified but stably present (second poll running).
                let fresh = match connected {
                    Some(true) => !was,
                    Some(false) => false,
                    None => {
                        if was {
                            false
                        } else {
                            let n = pending.entry(key.clone()).or_insert(0);
                            *n += 1;
                            *n >= 2
                        }
                    }
                };
                if fresh {
                    pending.remove(&key);
                    let name_key = name.to_lowercase();
                    let cooled = last_shown
                        .get(&name_key)
                        .is_none_or(|t| t.elapsed() > Duration::from_secs(20));
                    if cooled {
                        last_shown.insert(name_key, Instant::now());
                        // value: battery percent, or -1 when Windows has none.
                        emit(&bt_app, "bluetooth", battery.map_or(-1.0, |b| b as f64), true, label.clone());
                        if battery.is_none() {
                            awaiting_battery.insert(key.clone(), Instant::now());
                        }
                    }
                } else if let Some(since) = awaiting_battery.get(&key) {
                    if since.elapsed() > Duration::from_secs(10) {
                        awaiting_battery.remove(&key);
                    } else if let Some(b) = battery {
                        awaiting_battery.remove(&key);
                        emit(&bt_app, "bluetooth", b as f64, true, label);
                    }
                }
                // Verified disconnected resets at once so the next real
                // connection peeks; unverified presence counts as connected
                // only once it has peeked (or baselined).
                let now_connected = match connected {
                    Some(c) => c,
                    None => was || fresh,
                };
                known.insert(key, (now_connected, Instant::now()));
            }
            // A device missing for a poll or two is enumeration flicker,
            // not a disconnect: keep it known for 15s so its return does
            // not peek again. Longer absence is a real disconnect.
            known.retain(|k, (_, seen)| {
                present.contains(k) || seen.elapsed() <= Duration::from_secs(15)
            });
            pending.retain(|k, _| present.contains(k));
            awaiting_battery.retain(|k, _| present.contains(k));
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
        let mut gated = crate::sysevents::power_gated();
        loop {
            thread::sleep(poll_sleep(1200, gated));
            if STOP.load(Ordering::SeqCst) {
                return;
            }
            // Power-gated: no WMI query, and `last` is kept (unlike the
            // toggle-off path below) so a brightness change made while
            // gated emits on the first ungated read, which runs at
            // once instead of after another 1200ms sleep.
            if crate::sysevents::power_gated() {
                gated = true;
                continue;
            }
            gated = false;
            if !gate_on(&app, GATE_BRIGHTNESS) {
                last = None; // re-baseline on return, no stale flash
                continue;
            }
            match conn.raw_query::<WmiMonitorBrightness>("SELECT CurrentBrightness FROM WmiMonitorBrightness") {
                Ok(v) if !v.is_empty() => {
                    failures = 0;
                    let b = v[0].current_brightness;
                    if brightness_changed(last, b) {
                        emit(&app, "brightness", b as f64 / 100.0, false, String::new());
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

#[cfg(test)]
mod lock_tests {
    use super::{brightness_changed, lock_diff, poll_sleep, OUTPUT_ROLES};
    use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia};

    #[test]
    fn output_switch_moves_every_role() {
        assert_eq!(OUTPUT_ROLES, [eConsole, eMultimedia, eCommunications]);
    }
    use std::time::Duration;

    #[test]
    fn poll_sleep_scales_only_while_gated() {
        assert_eq!(poll_sleep(150, false), Duration::from_millis(150));
        assert_eq!(poll_sleep(1200, false), Duration::from_millis(1200));
        // Gated re-check is prompt for both loops, never a full interval.
        assert_eq!(poll_sleep(150, true), Duration::from_millis(300));
        assert_eq!(poll_sleep(1200, true), Duration::from_millis(300));
    }

    #[test]
    fn brightness_baseline_survives_gate() {
        // Change made while gated: preserved baseline still emits.
        assert!(brightness_changed(Some(50), 80));
        assert!(!brightness_changed(Some(50), 50));
        // No baseline yet (startup gated): first read stays quiet.
        assert!(!brightness_changed(None, 80));
    }

    #[test]
    fn baseline_suppressed() {
        assert_eq!(lock_diff(None, [true, true, false]), [false; 3]);
    }

    #[test]
    fn single_and_simultaneous_toggles() {
        assert_eq!(lock_diff(Some([false, true, false]), [true, true, false]), [true, false, false]);
        assert_eq!(lock_diff(Some([false, true, false]), [true, false, true]), [true, true, true]);
    }

    #[test]
    fn unchanged_is_noop() {
        assert_eq!(lock_diff(Some([true, false, true]), [true, false, true]), [false; 3]);
    }
}
