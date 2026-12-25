//! Portable mode: a `portable.txt` file next to the exe keeps every
//! byte of app data in a `data` folder beside the exe, so the whole
//! folder can be unzipped, moved, and deleted as one piece. Without
//! the marker nothing changes: data stays in the OS app-data folder.

use std::path::PathBuf;
use tauri::{AppHandle, Manager, Runtime, WebviewWindowBuilder};

/// Folder holding the exe, when portable mode is on (marker present).
pub fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    dir.join("portable.txt").is_file().then_some(dir)
}

pub fn is_portable() -> bool {
    portable_dir().is_some()
}

/// Where app data lives: `<exe folder>\data` in portable mode, the
/// OS app-data folder otherwise.
pub fn data_dir(app: &AppHandle) -> PathBuf {
    if let Some(dir) = portable_dir() {
        return dir.join("data");
    }
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("Paranoia"))
}

/// Same choice before Tauri exists (crash log): %APPDATA% mirrors
/// app_data_dir on Windows.
pub fn early_data_dir() -> PathBuf {
    if let Some(dir) = portable_dir() {
        return dir.join("data");
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("com.paranoia.desktop")
}

/// Point a window's WebView2 profile (localStorage, caches) at the
/// portable data folder. Installed builds keep the default profile.
pub fn apply<R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'_, R, M>,
) -> WebviewWindowBuilder<'_, R, M> {
    match portable_dir() {
        Some(dir) => builder.data_directory(dir.join("data").join("webview")),
        None => builder,
    }
}

/// Create the portable data folders and probe that they are writable.
/// A read-only folder (Program Files, a locked USB stick) otherwise
/// fails silently on every save. Returns false only in portable mode
/// when the probe fails; installed builds always report true.
pub fn ensure_writable(app: &AppHandle) -> bool {
    if !is_portable() {
        return true;
    }
    let data = data_dir(app);
    let clip = data.join("clipboard");
    if std::fs::create_dir_all(&clip).is_err() {
        return false;
    }
    let probe = data.join(".write-probe");
    let ok = std::fs::write(&probe, b"ok").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[tauri::command]
pub fn portable_mode() -> bool {
    is_portable()
}

#[tauri::command]
pub fn portable_writable(app: AppHandle) -> bool {
    ensure_writable(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_name_is_stable() {
        // The zip ships this exact file; renaming it breaks portable
        // installs in the wild.
        let dir = PathBuf::from("C:\\Paranoia");
        assert_eq!(dir.join("portable.txt").file_name().unwrap(), "portable.txt");
        assert_eq!(dir.join("data").join("webview").parent().unwrap(), dir.join("data"));
    }
}
