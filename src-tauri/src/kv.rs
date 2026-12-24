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

impl Kv {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("Paranoia"));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("data.json");
        let mut blocked = false;
        let data = match fs::read_to_string(&path) {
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
    pub fn set_and_emit(&self, app: &AppHandle, key: &str, value: Value) {
        let Ok(mut map) = self.data.lock() else { return };
        let prev = map.insert(key.to_string(), value.clone());
        if self.persist(&map).is_err() {
            restore(&mut map, key, prev);
            return; // do not broadcast a value that was not saved
        }
        // Emit while holding the lock so broadcast order matches persist order.
        emit_change(app, key, &value, None);
    }

    fn persist(&self, map: &Map<String, Value>) -> Result<(), String> {
        if self.blocked { return Err("data file could not be backed up; writes paused to protect it".into()); }
        let s = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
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

fn emit_change(app: &AppHandle, key: &str, value: &Value, origin: Option<String>) {
    if key == "settings" {
        crate::sysmon::set_overlay_gates(value);
        crate::filecard::apply_settings(app, value);
    }
    for (label, _) in app.webview_windows() {
        let _ = app.emit_to(
            label.as_str(),
            "kv-changed",
            Change { key: key.to_string(), value: redacted(key, value, &label), origin: origin.clone() },
        );
    }
}

#[tauri::command]
pub fn kv_get(window: WebviewWindow, kv: State<'_, Kv>, key: String) -> Value {
    redacted(&key, &kv.get(&key).unwrap_or(Value::Null), window.label())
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
    if !matches!(window.label(), "notch" | "settings" | "ask") { return Err("not allowed".into()); }
    if key == "settings" && value.is_null() && window.label() != "settings" { return Err("not allowed".into()); }
    let mut map = kv.data.lock().map_err(|_| "data store unavailable".to_string())?;
    if key == "settings" { preserve_redacted(window.label(), map.get(&key), &mut value); }
    let prev = if value.is_null() {
        map.remove(&key)
    } else {
        map.insert(key.clone(), value.clone())
    };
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
    if !matches!(window.label(), "notch" | "settings" | "ask") { return Err("not allowed".into()); }
    let mut patch = patch.as_object().ok_or("patch must be an object")?.clone();
    // Same redaction rule as kv_set: a window cannot blank (or replace)
    // fields it is never shown, including via a null-delete patch.
    if key == "settings" {
        if window.label() != "ask" && window.label() != "settings" { patch.remove("geminiKey"); }
        if window.label() != "notch" && window.label() != "settings" { patch.remove("icalUrls"); }
        if window.label() != "settings" { patch.remove("customFonts"); }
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
    map.insert(key.clone(), merged.clone());
    if let Err(e) = kv.persist(&map) {
        restore(&mut map, &key, prev);
        return Err(e);
    }
    emit_change(&app, &key, &merged, origin);
    Ok(redacted(&key, &merged, window.label()))
}

#[cfg(test)]
mod tests {
    use super::redacted;
    use serde_json::json;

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
}
