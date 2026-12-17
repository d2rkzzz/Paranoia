//! Tiny local key/value store. One JSON file in the app data folder.
//! Every change is broadcast to all windows so the notch, Ask and Settings stay in sync.

use serde_json::{Map, Value};
use std::{fs, path::PathBuf, sync::Mutex, time::{SystemTime, UNIX_EPOCH}};
use tauri::{AppHandle, Emitter, Manager, State};

pub struct Kv {
    path: PathBuf,
    data: Mutex<Map<String, Value>>,
}

/// Copy an unreadable/corrupt file aside before anything overwrites it, so the
/// user's original bytes survive for manual recovery. Best effort: a failed
/// backup must not stop the app from starting.
pub fn backup_corrupt(path: &std::path::Path) {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let bak = path.with_extension(format!("json.corrupt-{ts}.bak"));
    let _ = fs::copy(path, bak);
}

impl Kv {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("Paranoia"));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("data.json");
        let data = match fs::read_to_string(&path) {
            Ok(s) => match serde_json::from_str::<Map<String, Value>>(s.trim_start_matches('\u{feff}')) {
                Ok(map) => map,
                Err(_) => {
                    // Never let the next persist silently destroy a corrupt file.
                    backup_corrupt(&path);
                    Map::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
            Err(_) => {
                backup_corrupt(&path);
                Map::new()
            }
        };
        Kv { path, data: Mutex::new(data) }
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
        let _ = app.emit("kv-changed", Change { key: key.to_string(), value, origin: None });
    }

    fn persist(&self, map: &Map<String, Value>) -> Result<(), String> {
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

#[tauri::command]
pub fn kv_get(kv: State<'_, Kv>, key: String) -> Value {
    kv.get(&key).unwrap_or(Value::Null)
}

#[tauri::command]
pub fn kv_set(app: AppHandle, kv: State<'_, Kv>, key: String, value: Value, origin: Option<String>) -> Result<(), String> {
    let mut map = kv.data.lock().map_err(|_| "data store unavailable".to_string())?;
    let prev = if value.is_null() {
        map.remove(&key)
    } else {
        map.insert(key.clone(), value.clone())
    };
    if let Err(e) = kv.persist(&map) {
        restore(&mut map, &key, prev);
        return Err(e);
    }
    let _ = app.emit("kv-changed", Change { key, value, origin });
    Ok(())
}

/// Merge top-level fields into a stored object under the lock, so two windows
/// patching different settings fields cannot clobber each other with a stale
/// whole-blob write. Returns the merged object as stored.
#[tauri::command]
pub fn kv_patch(app: AppHandle, kv: State<'_, Kv>, key: String, patch: Value, origin: Option<String>) -> Result<Value, String> {
    let patch = patch.as_object().ok_or("patch must be an object")?.clone();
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
    let _ = app.emit("kv-changed", Change { key, value: merged.clone(), origin });
    Ok(merged)
}
