//! Tiny local key/value store. One JSON file in the app data folder.
//! Every change is broadcast to all windows so the notch, Ask and Settings stay in sync.

use serde_json::{Map, Value};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

pub struct Kv {
    path: PathBuf,
    data: Mutex<Map<String, Value>>,
}

impl Kv {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("Paranoia"));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("data.json");
        let data = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Map<String, Value>>(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        Kv { path, data: Mutex::new(data) }
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.data.lock().ok()?.get(key).cloned()
    }

    /// Internal write (no broadcast): used at startup before windows exist.
    pub fn set(&self, key: &str, value: Value) {
        if let Ok(mut map) = self.data.lock() {
            map.insert(key.to_string(), value);
            self.persist(&map);
        }
    }

    /// Internal write with broadcast (Rust-side shelf drops).
    pub fn set_and_emit(&self, app: &AppHandle, key: &str, value: Value) {
        if let Ok(mut map) = self.data.lock() {
            map.insert(key.to_string(), value.clone());
            self.persist(&map);
        }
        let _ = app.emit("kv-changed", Change { key: key.to_string(), value });
    }

    fn persist(&self, map: &Map<String, Value>) {
        if let Ok(s) = serde_json::to_string_pretty(map) {
            let tmp = self.path.with_extension("json.tmp");
            if fs::write(&tmp, s).is_ok() {
                let _ = fs::rename(&tmp, &self.path);
            }
        }
    }
}

#[derive(Clone, serde::Serialize)]
struct Change {
    key: String,
    value: Value,
}

#[tauri::command]
pub fn kv_get(kv: State<'_, Kv>, key: String) -> Value {
    kv.get(&key).unwrap_or(Value::Null)
}

#[tauri::command]
pub fn kv_set(app: AppHandle, kv: State<'_, Kv>, key: String, value: Value) {
    if let Ok(mut map) = kv.data.lock() {
        if value.is_null() {
            map.remove(&key);
        } else {
            map.insert(key.clone(), value.clone());
        }
        kv.persist(&map);
    }
    let _ = app.emit("kv-changed", Change { key, value });
}

/// Delete every stored key (settings, to-dos, Gemini key, calendar links, shelf).
/// The file is removed too; the next kv_set recreates it.
#[tauri::command]
pub fn kv_clear(app: AppHandle, kv: State<'_, Kv>) {
    if let Ok(mut map) = kv.data.lock() {
        map.clear();
    }
    let _ = fs::remove_file(&kv.path);
    let _ = fs::remove_file(kv.path.with_extension("json.tmp"));
    let _ = app.emit("kv-cleared", ());
}
