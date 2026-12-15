//! Small system helpers: battery, location, files on the Shelf, links.

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::{
    Devices::Geolocation::{GeolocationAccessStatus, Geolocator},
    Win32::System::{
        Com::{CoInitializeEx, COINIT_MULTITHREADED},
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    },
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub has_battery: bool,
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub saver: bool,
    pub seconds_left: i64,
}

#[tauri::command]
pub fn battery() -> Battery {
    let mut s = SYSTEM_POWER_STATUS::default();
    let ok = unsafe { GetSystemPowerStatus(&mut s) }.is_ok();
    if !ok {
        return Battery { has_battery: false, percent: 0, charging: false, plugged: true, saver: false, seconds_left: -1 };
    }
    Battery {
        has_battery: s.BatteryFlag != 128 && s.BatteryFlag != 255,
        percent: if s.BatteryLifePercent == 255 { 0 } else { s.BatteryLifePercent },
        charging: s.BatteryFlag & 8 != 0,
        plugged: s.ACLineStatus == 1,
        saver: s.SystemStatusFlag == 1,
        seconds_left: if s.BatteryLifeTime == u32::MAX { -1 } else { s.BatteryLifeTime as i64 },
    }
}

/// "My location" through Windows Location services. Nothing leaves the PC here.
#[tauri::command]
pub async fn geolocate() -> Result<(f64, f64), String> {
    tauri::async_runtime::spawn_blocking(|| {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let access = Geolocator::RequestAccessAsync().and_then(|o| o.join()).map_err(|e| e.message())?;
        if access != GeolocationAccessStatus::Allowed {
            return Err("Location access is off. Turn on Settings > Privacy & security > Location (and 'Let desktop apps access your location'), or pick a city.".to_string());
        }
        let g = Geolocator::new().map_err(|e| e.message())?;
        let pos = g.GetGeopositionAsync().and_then(|o| o.join()).map_err(|e| e.message())?;
        let p = pos.Coordinate().and_then(|c| c.Point()).and_then(|p| p.Position()).map_err(|e| e.message())?;
        Ok((p.Latitude, p.Longitude))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn open_path(path: String) -> Result<(), String> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Put files from the Shelf on the clipboard so they can be pasted in Explorer.
#[tauri::command]
pub fn copy_files(app: AppHandle, paths: Vec<String>) -> Result<(), String> {
    let _clip = clipboard_win::Clipboard::new_attempts(10).map_err(|e| e.to_string())?;
    clipboard_win::raw::empty().map_err(|e| e.to_string())?;
    clipboard_win::raw::set_file_list(&paths).map_err(|e| e.to_string())?;
    crate::clip::mark_own(&app);
    Ok(())
}

#[tauri::command]
pub fn file_exists(path: String) -> bool {
    std::path::Path::new(&path).exists()
}

pub fn open_settings(app: &AppHandle, section: Option<&str>) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        if let Some(s) = section {
            use tauri::Emitter;
            let _ = app.emit_to("settings", "settings-section", s.to_string());
        }
        return;
    }
    let url = match section {
        Some(s) => format!("index.html#{s}"),
        None => "index.html".into(),
    };
    let app = app.clone();
    // Building a window from a synchronous context can block on Windows, so do it off-thread.
    std::thread::spawn(move || {
        let _ = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url.into()))
            .title("Paranoia Settings")
            .inner_size(900.0, 640.0)
            .min_inner_size(760.0, 520.0)
            // Integrated titlebar in the Settings UI (drag region + close
            // only); no native bar, no minimize/maximize buttons.
            .decorations(false)
            .minimizable(false)
            .maximizable(false)
            .theme(Some(tauri::Theme::Dark))
            .center()
            .build();
    });
}

#[tauri::command]
pub fn show_settings(app: AppHandle, section: Option<String>) {
    open_settings(&app, section.as_deref());
}

#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}


pub fn open_about(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("about") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = WebviewWindowBuilder::new(&app, "about", WebviewUrl::App("index.html".into()))
            .title("About Paranoia")
            .inner_size(430.0, 300.0)
            .resizable(false)
            .theme(Some(tauri::Theme::Light))
            .center()
            .build();
    });
}
