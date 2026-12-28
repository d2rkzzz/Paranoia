//! Tiny local key/value store. One JSON file in the app data folder.
//! Changes are broadcast to all windows so the notch, Ask and Settings stay
//! in sync, except secrets: the Gemini key only ever goes to Ask and
//! Settings, calendar links only to the notch and Settings. Other windows
//! (OCR, Alarm, About) get those fields blanked.

use serde_json::{Map, Value};
use std::{fs, path::PathBuf, sync::Mutex, time::{SystemTime, UNIX_EPOCH}};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

pub struct Kv {
    path: PathBuf,
    data: Mutex<Map<String, Value>>,
    /// Corrupt file could not be backed up: refuse writes so the original
    /// bytes are never overwritten.
    blocked: bool,
}

/// Copy an unreadable/corrupt file aside before anything overwrites it, so the
/// user's original bytes survive for manual recovery. Best effort: a failed
/// backup must not stop the app from starting.
pub fn backup_corrupt(path: &std::path::Path) -> bool {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let bak = path.with_extension(format!("json.corrupt-{ts}.bak"));
    fs::copy(path, bak).is_ok()
}

/// DPAPI (per-user) protection for secrets at rest. Stored form is
/// "dpapi:v1:<base64>"; anything else is legacy plaintext and is
/// upgraded on the next persist. None if protection fails: callers
/// must refuse the write, never fall back to plaintext on disk.
pub(crate) fn protect(plain: &str) -> Option<String> {
    use base64::Engine;
    dpapi(plain.as_bytes(), true)
        .map(|bytes| format!("dpapi:v1:{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

pub(crate) fn unprotect(stored: &str) -> Option<String> {
    use base64::Engine;
    let b64 = stored.strip_prefix("dpapi:v1:")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    String::from_utf8(dpapi(&bytes, false)?).ok()
}

/// Raw DPAPI seal for binary payloads (clipboard PNGs). None on
/// failure: callers that promise encryption must fail closed.
pub(crate) fn protect_bytes(plain: &[u8]) -> Option<Vec<u8>> { dpapi(plain, true) }
pub(crate) fn unprotect_bytes(sealed: &[u8]) -> Option<Vec<u8>> { dpapi(sealed, false) }

fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB},
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, windows::core::PCWSTR::null(), None, None, None, 0, &mut output)
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut output)
        }
    };
    if ok.is_err() || output.pbData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(output.pbData as *mut core::ffi::c_void)));
    }
    Some(bytes)
}

/// Settings copy safe to write to disk: the Gemini key and calendar
/// links (secret URLs) are DPAPI-encrypted; memory keeps plaintext.
fn for_disk(map: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut out = map.clone();
    let parked: Vec<(&str, Option<String>)> = [("geminiKey", "__sealedGeminiKey"), ("icalUrls", "__sealedIcalUrls")]
        .iter()
        .map(|(field, key)| (*field, out.get(*key).and_then(|v| v.as_str()).map(str::to_string)))
        .collect();
    if let Some(settings) = out.get_mut("settings").and_then(|v| v.as_object_mut()) {
        if let Some(key) = settings.get("geminiKey").and_then(|v| v.as_str()) {
            if !key.is_empty() && !key.starts_with("dpapi:v1:") {
                let sealed = protect(key).ok_or("could not seal Gemini key; save refused")?;
                settings.insert("geminiKey".into(), Value::String(sealed));
            }
        }
        if let Some(urls) = settings.get("icalUrls") {
            if urls.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                // Fail closed: a DPAPI failure refuses the whole save
                // instead of writing secret calendar links in plain.
                let sealed = protect(&urls.to_string())
                    .ok_or("could not seal calendar links; save refused")?;
                settings.insert("icalUrls".into(), Value::String(sealed));
            }
        }
        // Secrets sealed by another Windows user (portable folder moved
        // PCs) cannot be unsealed here. from_disk parks the ciphertext
        // under hidden keys; write it back untouched while the visible
        // field stays blank, so a save never wipes it for good. Setting
        // a new key/links in Settings replaces it (kv_set/kv_patch drop
        // the parked copy then).
        for (field, blob) in &parked {
            let blank = match settings.get(*field) {
                Some(Value::String(s)) => s.is_empty(),
                Some(Value::Array(a)) => a.is_empty(),
                _ => true,
            };
            if blank {
                if let Some(blob) = blob {
                    settings.insert(field.to_string(), Value::String(blob.clone()));
                }
            }
        }
    }
    // The parked copies live in memory only; on disk the ciphertext
    // sits in its normal field (merged above) or nowhere.
    out.remove("__sealedGeminiKey");
    out.remove("__sealedIcalUrls");
    Ok(out)
}

/// Inverse of for_disk, applied once at load. A value that cannot be
/// unsealed (different Windows user, corrupt) is blanked in the UI but
/// parked under a hidden key, so the next save writes the ciphertext
/// back instead of wiping it. Moving the folder back to the original
/// PC/user makes it readable again.
fn from_disk(map: &mut Map<String, Value>) {
    let mut park: Vec<(&str, String)> = Vec::new();
    if let Some(settings) = map.get_mut("settings").and_then(|v| v.as_object_mut()) {
        if let Some(key) = settings.get("geminiKey").and_then(|v| v.as_str()).map(str::to_string) {
            if key.starts_with("dpapi:v1:") {
                match unprotect(&key) {
                    Some(plain) => {
                        settings.insert("geminiKey".into(), Value::String(plain));
                    }
                    None => {
                        park.push(("__sealedGeminiKey", key));
                        settings.insert("geminiKey".into(), Value::String(String::new()));
                    }
                }
            }
        }
        if let Some(urls) = settings.get("icalUrls").and_then(|v| v.as_str()).map(str::to_string) {
            // Sealed form, or a plaintext JSON array string left by a
            // failed DPAPI protect on an older build: both load.
            let parsed = unprotect(&urls)
                .or_else(|| (!urls.starts_with("dpapi:v1:")).then(|| urls.clone()))
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .filter(|v| v.is_array());
            match parsed {
                Some(v) => {
                    settings.insert("icalUrls".into(), v);
                }
                None => {
                    if urls.starts_with("dpapi:v1:") {
                        park.push(("__sealedIcalUrls", urls));
                    }
                    settings.insert("icalUrls".into(), Value::Array(Vec::new()));
                }
            }
        }
    }
    for (key, blob) in park {
        map.insert(key.into(), Value::String(blob));
    }
}

/// Meeting dismiss/snooze keys are per occurrence and would grow
/// forever: drop ones whose occurrence (id is "uid@startMs") is more
/// than a week past, and snoozes that already expired.
pub(crate) fn prune_meeting_keys(map: &mut Map<String, Value>) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    map.retain(|key, value| {
        let Some(rest) = key.strip_prefix("meetingDismiss:").or_else(|| key.strip_prefix("meetingSnooze:")) else {
            return true;
        };
        if key.starts_with("meetingSnooze:") {
            if value.as_i64().map(|until| until <= now).unwrap_or(true) {
                return false;
            }
        }
        match rest.rsplit_once('@').and_then(|(_, ms)| ms.parse::<i64>().ok()) {
            Some(start) => start > now - 7 * 24 * 3600 * 1000,
            None => false,
        }
    });
}

impl Kv {
    pub fn load(app: &AppHandle) -> Self {
        let dir = crate::portable::data_dir(app);
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("data.json");
        let mut blocked = false;
        let mut data = match fs::read_to_string(&path) {
            Ok(s) => match serde_json::from_str::<Map<String, Value>>(s.trim_start_matches('\u{feff}')) {
                Ok(map) => map,
                Err(_) => {
                    // Never let the next persist silently destroy a corrupt file.
                    blocked = !backup_corrupt(&path);
                    Map::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
            Err(_) => {
                blocked = !backup_corrupt(&path);
                Map::new()
            }
        };
        from_disk(&mut data);
        prune_meeting_keys(&mut data);
        Kv { path, data: Mutex::new(data), blocked }
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.data.lock().ok()?.get(key).cloned()
    }

    /// Internal write (no broadcast): used at startup before windows exist.
    /// Returns false when the write did not reach disk.
    pub fn set(&self, key: &str, value: Value) -> bool {
        let Ok(mut map) = self.data.lock() else { return false };
        let prev = map.insert(key.to_string(), value);
        if self.persist(&map).is_err() {
            restore(&mut map, key, prev);
            return false;
        }
        true
    }

    /// Internal write with broadcast (Rust-side shelf drops).
    /// False when the write did not reach disk (nothing broadcast).
    pub fn set_and_emit(&self, app: &AppHandle, key: &str, value: Value) -> bool {
        let Ok(mut map) = self.data.lock() else { return false };
        let prev = map.insert(key.to_string(), value.clone());
        if self.persist(&map).is_err() {
            restore(&mut map, key, prev);
            return false; // do not broadcast a value that was not saved
        }
        // Emit while holding the lock so broadcast order matches persist order.
        emit_change(app, key, &value, None);
        true
    }

    /// Read-modify-write under one lock hold: concurrent updaters cannot
    /// clobber each other with a stale copy. The closure returns the new
    /// value, or None to leave the stored value untouched. False when
    /// nothing was saved (no change, or persist failed and rolled back).
    pub fn update_and_emit<F: FnOnce(Option<&Value>) -> Option<Value>>(
        &self, app: &AppHandle, key: &str, f: F,
    ) -> bool {
        let Ok(mut map) = self.data.lock() else { return false };
        let Some(value) = f(map.get(key)) else { return false };
        let prev = map.insert(key.to_string(), value.clone());
        if self.persist(&map).is_err() {
            restore(&mut map, key, prev);
            return false;
        }
        emit_change(app, key, &value, None);
        true
    }

    fn persist(&self, map: &Map<String, Value>) -> Result<(), String> {
        if self.blocked { return Err("data file could not be backed up; writes paused to protect it".into()); }
        let s = serde_json::to_string_pretty(&for_disk(map)?).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, s).map_err(|e| format!("could not save data: {e}"))?;
        fs::rename(&tmp, &self.path).map_err(|e| format!("could not save data: {e}"))
    }
}

fn restore(map: &mut Map<String, Value>, key: &str, prev: Option<Value>) {
    match prev {
        Some(v) => {
            map.insert(key.to_string(), v);
        }
        None => {
            map.remove(key);
        }
    }
}

#[derive(Clone, serde::Serialize)]
struct Change {
    key: String,
    value: Value,
    /// Write id from the originating window, so it can ignore its own echo.
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
}

/// Blank the settings fields a window has no business holding.
fn redacted(key: &str, value: &Value, label: &str) -> Value {
    if key != "settings" {
        return value.clone();
    }
    let mut v = value.clone();
    if let Some(obj) = v.as_object_mut() {
        if label != "ask" && label != "settings" {
            obj.insert("geminiKey".into(), Value::String(String::new()));
        }
        if label != "notch" && label != "settings" {
            obj.insert("icalUrls".into(), Value::Array(Vec::new()));
        }
        // Font dataUrls are megabytes: only Settings (manage) and the
        // window using the selected font need them.
        if label != "settings" {
            let selected = obj.get("font").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if let Some(fonts) = obj.get_mut("customFonts").and_then(|v| v.as_array_mut()) {
                for f in fonts.iter_mut() {
                    let keep = f.get("id").and_then(|v| v.as_str()).map(|id| format!("custom:{id}") == selected).unwrap_or(false);
                    if !keep {
                        if let Some(o) = f.as_object_mut() { o.insert("dataUrl".into(), Value::String(String::new())); }
                    }
                }
            }
        }
    }
    v
}

/// Which windows may read/write which keys. Anything unlisted —
/// including the parked "__sealed*" ciphertext — is Rust-only, so a
/// stray window (OCR, Alarm, About) can never read todos/snippets/
/// shelf paths or plant a sealed blob. Settings reads stay redacted
/// per window (see redacted()).
fn key_allowed(label: &str, key: &str, write: bool) -> bool {
    match key {
        // Every window renders from settings; only these three write it.
        "settings" => !write || matches!(label, "notch" | "settings" | "ask" | "dock"),
        // The About page renders inside the settings window (the "about"
        // window is only the tray dialog), so settings owns the badge
        // claim; notch stamps first run too.
        "badgeToken" => matches!(label, "settings" | "about"),
        "firstRunUtc" => matches!(label, "notch" | "settings" | "about"),
        // Settings shows these two; writes stay with their owners.
        "onboarded" => label == "settings",
        "updateLaterVersion" => matches!(label, "notch" | "settings"),
        "focus" | "water" | "todos" | "notifications" | "shelf" | "winNoteStatus"
        | "lastUpdateCheck" | "notifiedUpdateVersion" => label == "notch",
        _ if key.starts_with("meetingDismiss:") || key.starts_with("meetingSnooze:") => {
            label == "notch"
        }
        _ => false,
    }
}

/// Per-value size cap so one window cannot disk-fill data.json.
/// Settings legitimately holds up to 6 custom fonts at 3 MB each
/// (base64-inflated); every other value is small by design.
fn value_fits(key: &str, value: &Value) -> bool {
    let cap = if key == "settings" { 32 * 1024 * 1024 } else { 1024 * 1024 };
    serde_json::to_string(value).map(|s| s.len() <= cap).unwrap_or(false)
}

fn emit_change(app: &AppHandle, key: &str, value: &Value, origin: Option<String>) {
    if key == "settings" {
        crate::sysmon::set_overlay_gates(value);
        crate::filecard::apply_settings(app, value);
    }
    for (label, _) in app.webview_windows() {
        if !key_allowed(&label, key, false) {
            continue; // never broadcast a key to a window that may not read it
        }
        let _ = app.emit_to(
            label.as_str(),
            "kv-changed",
            Change { key: key.to_string(), value: redacted(key, value, &label), origin: origin.clone() },
        );
    }
}

#[tauri::command]
pub fn kv_get(window: WebviewWindow, kv: State<'_, Kv>, key: String) -> Value {
    if !key_allowed(window.label(), &key, false) {
        return Value::Null;
    }
    redacted(&key, &kv.get(&key).unwrap_or(Value::Null), window.label())
}

/// A fresh key/links typed in Settings replaces any parked ciphertext
/// from another Windows user; a blank field keeps it parked.
fn drop_parked(map: &mut Map<String, Value>, settings: &Value) {
    if settings.get("geminiKey").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false) {
        map.remove("__sealedGeminiKey");
    }
    if settings.get("icalUrls").and_then(|v| v.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
        map.remove("__sealedIcalUrls");
    }
}

/// A window only ever holds a redacted copy of settings (see redacted()):
/// writing that copy back must not blank the fields it was never shown.
/// Restore them from the stored value; only Settings may change them all,
/// Ask may set geminiKey, the notch may set icalUrls.
fn preserve_redacted(label: &str, prev: Option<&Value>, value: &mut Value) {
    let (Some(prev), Some(obj)) = (prev.and_then(|v| v.as_object()), value.as_object_mut()) else { return };
    if label != "ask" && label != "settings" {
        match prev.get("geminiKey") { Some(v) => { obj.insert("geminiKey".into(), v.clone()); } None => { obj.remove("geminiKey"); } }
    }
    if label != "notch" && label != "settings" {
        match prev.get("icalUrls") { Some(v) => { obj.insert("icalUrls".into(), v.clone()); } None => { obj.remove("icalUrls"); } }
    }
    if label != "settings" {
        match prev.get("customFonts") { Some(v) => { obj.insert("customFonts".into(), v.clone()); } None => { obj.remove("customFonts"); } }
    }
}

#[tauri::command]
pub fn kv_set(app: AppHandle, window: WebviewWindow, kv: State<'_, Kv>, key: String, mut value: Value, origin: Option<String>) -> Result<(), String> {
    if !key_allowed(window.label(), &key, true) { return Err("not allowed".into()); }
    if key == "settings" && value.is_null() && window.label() != "settings" { return Err("not allowed".into()); }
    if !value_fits(&key, &value) { return Err("value too large".into()); }
    let mut map = kv.data.lock().map_err(|_| "data store unavailable".to_string())?;
    if key == "settings" { preserve_redacted(window.label(), map.get(&key), &mut value); drop_parked(&mut map, &value); }
    let prev = if value.is_null() {
        map.remove(&key)
    } else {
        map.insert(key.clone(), value.clone())
    };
    if key.starts_with("meetingDismiss:") || key.starts_with("meetingSnooze:") {
        prune_meeting_keys(&mut map);
    }
    if let Err(e) = kv.persist(&map) {
        restore(&mut map, &key, prev);
        return Err(e);
    }
    emit_change(&app, &key, &value, origin);
    Ok(())
}

/// Merge top-level fields into a stored object under the lock, so two windows
/// patching different settings fields cannot clobber each other with a stale
/// whole-blob write. Returns the merged object as stored.
#[tauri::command]
pub fn kv_patch(app: AppHandle, window: WebviewWindow, kv: State<'_, Kv>, key: String, patch: Value, origin: Option<String>) -> Result<Value, String> {
    if !key_allowed(window.label(), &key, true) { return Err("not allowed".into()); }
    let mut patch = patch.as_object().ok_or("patch must be an object")?.clone();
    // Same redaction rule as kv_set: a window cannot blank (or replace)
    // fields it is never shown, including via a null-delete patch.
    if key == "settings" {
        if window.label() != "ask" && window.label() != "settings" { patch.remove("geminiKey"); }
        if window.label() != "notch" && window.label() != "settings" { patch.remove("icalUrls"); }
        if window.label() != "settings" { patch.remove("customFonts"); }
        // Calendars/fonts change only via settings_list_op, which
        // edits the stored list under the lock. A whole-list patch
        // from a stale (or once-redacted) copy must never replace it.
        patch.remove("icalUrls");
        patch.remove("customFonts");
    }
    let mut map = kv.data.lock().map_err(|_| "data store unavailable".to_string())?;
    let prev = map.get(&key).cloned();
    let mut obj = prev.as_ref().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    for (k, v) in patch {
        if v.is_null() {
            obj.remove(&k);
        } else {
            obj.insert(k, v);
        }
    }
    let merged = Value::Object(obj);
    if !value_fits(&key, &merged) { return Err("value too large".into()); }
    map.insert(key.clone(), merged.clone());
    if let Err(e) = kv.persist(&map) {
        restore(&mut map, &key, prev);
        return Err(e);
    }
    if key == "settings" { drop_parked(&mut map, &merged); }
    emit_change(&app, &key, &merged, origin);
    Ok(redacted(&key, &merged, window.label()))
}

/// Add/remove one calendar link or custom font in the stored
/// settings, under the lock, instead of the frontend rewriting the
/// whole list from its copy. Settings window only. `item` is the
/// URL string (icalUrls add/remove), a font object (customFonts
/// add) or a font id string (customFonts remove). `index` restores
/// a removed calendar at its old position (Undo); `select` also
/// makes an added font the active one. Removing the active font
/// falls back to the default, matching the old UI behaviour.
#[tauri::command]
pub fn settings_list_op(
    app: AppHandle,
    window: WebviewWindow,
    kv: State<'_, Kv>,
    field: String,
    op: String,
    item: Value,
    index: Option<usize>,
    select: Option<bool>,
    origin: Option<String>,
) -> Result<Value, String> {
    if window.label() != "settings" {
        return Err("not allowed".into());
    }
    let cap = match field.as_str() {
        "icalUrls" => 20,
        "customFonts" => 6,
        _ => return Err("unknown list".into()),
    };
    let mut map = kv.data.lock().map_err(|_| "data store unavailable".to_string())?;
    let prev = map.get("settings").cloned();
    let mut settings = prev
        .as_ref()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut list: Vec<Value> = settings
        .get(&field)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let key_of = |v: &Value| -> Option<String> {
        if field == "icalUrls" {
            v.as_str().map(str::to_string)
        } else {
            v.get("id").and_then(|i| i.as_str()).map(str::to_string)
        }
    };
    match op.as_str() {
        "add" => {
            let key = key_of(&item).ok_or("bad item")?;
            if field == "icalUrls" && (key.is_empty() || key.len() > 2048) {
                return Err("bad calendar link".into());
            }
            if field == "customFonts" {
                let ok = item.get("name").and_then(|v| v.as_str()).is_some()
                    && item
                        .get("dataUrl")
                        .and_then(|v| v.as_str())
                        .map(|d| d.starts_with("data:font/") && d.len() < 4_500_000)
                        .unwrap_or(false);
                if !ok {
                    return Err("bad font".into());
                }
            }
            if !list.iter().any(|v| key_of(v).as_deref() == Some(key.as_str())) {
                if list.len() >= cap {
                    return Err("list is full".into());
                }
                let at = index.unwrap_or(list.len()).min(list.len());
                list.insert(at, item);
            }
            if field == "customFonts" && select.unwrap_or(false) {
                settings.insert("font".into(), Value::String(format!("custom:{key}")));
            }
        }
        "remove" => {
            let key = item.as_str().ok_or("bad item")?.to_string();
            list.retain(|v| key_of(v).as_deref() != Some(key.as_str()));
            if field == "customFonts"
                && settings.get("font").and_then(|v| v.as_str())
                    == Some(format!("custom:{key}").as_str())
            {
                settings.insert("font".into(), Value::String("segoe".into()));
            }
        }
        _ => return Err("unknown op".into()),
    }
    settings.insert(field, Value::Array(list));
    let merged = Value::Object(settings);
    if !value_fits("settings", &merged) {
        return Err("value too large".into());
    }
    map.insert("settings".into(), merged.clone());
    if let Err(e) = kv.persist(&map) {
        restore(&mut map, "settings", prev);
        return Err(e);
    }
    drop_parked(&mut map, &merged);
    emit_change(&app, "settings", &merged, origin);
    Ok(redacted("settings", &merged, window.label()))
}

#[cfg(test)]
mod tests {
    use super::{for_disk, key_allowed, redacted, value_fits};
    use serde_json::{json, Value};

    fn settings() -> serde_json::Value {
        json!({
            "geminiKey": "secret-key",
            "icalUrls": ["https://example.com/cal.ics"],
            "font": "custom:abc",
            "customFonts": [
                { "id": "abc", "dataUrl": "data:font/abc" },
                { "id": "xyz", "dataUrl": "data:font/xyz" }
            ],
            "theme": "dark"
        })
    }

    #[test]
    fn redaction_table() {
        // (window label, geminiKey visible, icalUrls visible, unselected font data visible)
        let cases = [
            ("settings", true, true, true),
            ("ask", true, false, false),
            ("notch", false, true, false),
            ("ocr", false, false, false),
            ("alarm", false, false, false),
            ("about", false, false, false),
        ];
        for (label, key, ical, font) in cases {
            let v = redacted("settings", &settings(), label);
            assert_eq!(v["geminiKey"] == "secret-key", key, "{label} geminiKey");
            assert_eq!(v["icalUrls"].as_array().map(|a| !a.is_empty()).unwrap_or(false), ical, "{label} icalUrls");
            assert_eq!(v["customFonts"][1]["dataUrl"] == "data:font/xyz", font, "{label} font");
            // Selected font stays usable everywhere; plain fields untouched.
            if label != "settings" {
                assert_eq!(v["customFonts"][0]["dataUrl"], "data:font/abc", "{label} selected font");
            }
            assert_eq!(v["theme"], "dark", "{label} theme");
        }
        // Non-settings keys pass through unchanged for every window.
        let other = json!({ "geminiKey": "x" });
        assert_eq!(redacted("todos", &other, "ocr"), other);
    }

    #[test]
    fn key_allowlist_table() {
        // Settings: read everywhere, write only notch/settings/ask.
        for label in ["notch", "settings", "ask", "ocr", "alarm", "about"] {
            assert!(key_allowed(label, "settings", false), "{label} read settings");
        }
        for label in ["ocr", "alarm", "about"] {
            assert!(!key_allowed(label, "settings", true), "{label} write settings");
        }
        // Private keys never reach stray windows, read or write.
        for key in ["todos", "shelf", "notifications", "focus", "meetingDismiss:x@1"] {
            assert!(key_allowed("notch", key, true), "notch {key}");
            for label in ["ask", "ocr", "alarm", "about", "settings"] {
                assert!(!key_allowed(label, key, false), "{label} read {key}");
            }
        }
        // About page lives in the settings window: it owns its two keys
        // there (badge was silently refused under the "about" label).
        assert!(key_allowed("settings", "badgeToken", true));
        assert!(key_allowed("settings", "firstRunUtc", true));
        assert!(key_allowed("settings", "firstRunUtc", false));
        assert!(!key_allowed("notch", "badgeToken", false));
        assert!(!key_allowed("ask", "badgeToken", false));
        assert!(!key_allowed("ask", "firstRunUtc", false));
        // Parked ciphertext and unknown keys are Rust-only for everyone.
        for label in ["notch", "settings", "ask", "about"] {
            assert!(!key_allowed(label, "__sealedGeminiKey", false));
            assert!(!key_allowed(label, "__sealedGeminiKey", true));
            assert!(!key_allowed(label, "anythingElse", true));
        }
    }

    #[test]
    fn value_size_caps() {
        assert!(value_fits("todos", &json!([{ "text": "x" }])));
        let big = Value::String("x".repeat(1024 * 1024 + 1));
        assert!(!value_fits("todos", &big));
        // Same blob fits settings (custom-font headroom).
        assert!(value_fits("settings", &big));
    }

    #[test]
    fn for_disk_never_writes_plain_secrets() {
        let mut map = serde_json::Map::new();
        map.insert("settings".into(), settings());
        let out = for_disk(&map).expect("DPAPI seal");
        let st = &out["settings"];
        assert!(st["geminiKey"].as_str().unwrap().starts_with("dpapi:v1:"));
        assert!(st["icalUrls"].as_str().unwrap().starts_with("dpapi:v1:"));
    }
}
