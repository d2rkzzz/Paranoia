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
pub fn battery(window: tauri::WebviewWindow) -> Battery {
    if !matches!(window.label(), "notch" | "dock") {
        return Battery { has_battery: false, percent: 0, charging: false, plugged: true, saver: false, seconds_left: -1 };
    }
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
pub async fn geolocate(window: tauri::WebviewWindow) -> Result<(f64, f64), String> {
    if !matches!(window.label(), "notch" | "dock") && window.label() != "settings" {
        return Err("not allowed".into());
    }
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

/// Lowercase extension of a path or file name, with the disguises
/// Windows itself strips removed first: drive-relative "C:evil.exe",
/// alternate-data-stream "evil.exe.:$DATA" and trailing dots/spaces
/// all report "exe". Empty when there is no extension.
pub(crate) fn file_ext(path: &str) -> String {
    let base = path.rsplit(['\\', '/']).next().unwrap_or(path);
    // Drive-relative "C:evil.exe" keeps its name after the drive colon.
    let base = match base.as_bytes() {
        [a, b':', ..] if a.is_ascii_alphabetic() => &base[2..],
        _ => base,
    };
    // Windows treats name:stream as ADS and strips trailing dots/spaces
    // from the name part: cut the stream first, then trim, or
    // "evil.exe.:$DATA" hides its extension behind the dot.
    let base = base.split(':').next().unwrap_or(base).trim_end_matches(['.', ' ']);
    base.rsplit_once('.').map(|(_, e)| e.trim().to_ascii_lowercase()).unwrap_or_default()
}

/// True only for a network share path. Mixed slashes count: Windows
/// treats \/server and /\server as UNC too, so normalize before
/// judging. The verbatim/device prefixes on a local drive or volume
/// mount (\\?\C:\, \\.\C:\) are not a share; \\?\UNC\... is.
pub(crate) fn is_unc(path: &str) -> bool {
    let s = path.replace('/', "\\").to_lowercase();
    s.starts_with(r"\\?\unc\")
        || s.starts_with(r"\\.\unc\")
        || s.starts_with(r"\\?\globalroot\device\mup\")
        || (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
}

/// Executables and scripts never launch from the Shelf: a dropped file is
/// for opening documents, and a stray double-click must not run code.
/// Shortcuts (.lnk) still work, they are how apps get shelved on purpose.
/// UNC paths are refused too: opening one can hang on a dead share and
/// leak credentials to a server the user did not name.
pub(crate) fn open_refused(path: &str) -> Option<&'static str> {
    if is_unc(path) {
        return Some("Network paths cannot be opened from the Shelf. Use Show in Explorer instead.");
    }
    let ext = file_ext(path);
    if matches!(
        ext.as_str(),
        "exe" | "com" | "bat" | "cmd" | "ps1" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "wsh"
            | "scr" | "msi" | "msp" | "jar" | "hta" | "cpl" | "inf" | "reg" | "scf" | "pif" | "msc" | "url"
            | "appref-ms" | "application" | "chm" | "iso" | "img" | "vhd" | "vhdx" | "ps1xml" | "sct" | "wsc" | "settingcontent-ms" | "search-ms"
            | "library-ms" | "diagcab" | "jnlp" | "py" | "pyw"
    ) {
        return Some("Programs and scripts do not launch from the Shelf. Shelve a shortcut (.lnk) instead.");
    }
    None
}

#[tauri::command]
pub fn open_path(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    if !matches!(window.label(), "notch" | "dock") {
        return Err("not allowed".into());
    }
    if let Some(why) = open_refused(&path) {
        return Err(why.into());
    }
    // A symlink/junction named like a document must not smuggle a
    // program or a network share past the checks above.
    if let Ok(real) = std::fs::canonicalize(&path) {
        let real = real.to_string_lossy();
        if is_unc(&real) || (file_ext(&path) != "lnk" && open_refused(&real).is_some()) {
            return Err("That file cannot be opened from the Shelf.".into());
        }
    }
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_path(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    if !matches!(window.label(), "notch" | "dock") {
        return Err("not allowed".into());
    }
    // Same UNC refusal as open_path: revealing a share can hang and leak
    // credentials to a server the user did not name.
    if is_unc(&path)
        || std::fs::canonicalize(&path).map(|r| is_unc(&r.to_string_lossy())).unwrap_or(false)
    {
        return Err("Network paths cannot be shown from the Shelf.".into());
    }
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_url(window: tauri::WebviewWindow, url: String) -> Result<(), String> {
    // The notch may only open strict meeting links (Meeting Radar Join);
    // other windows keep the general https rule below.
    if window.label() == "notch" && !is_meeting_url(&url) {
        return Err("not allowed".into());
    }
    if !matches!(window.label(), "ask" | "settings" | "about" | "notch") {
        return Err("not allowed".into());
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Put files from the Shelf on the clipboard so they can be pasted in Explorer.
#[tauri::command]
pub fn copy_files(app: AppHandle, window: tauri::WebviewWindow, paths: Vec<String>) -> Result<(), String> {
    if !matches!(window.label(), "notch" | "dock") {
        return Err("not allowed".into());
    }
    if paths.len() > 500 || paths.iter().any(|p| is_unc(p)) {
        return Err("Those files cannot be copied from the Shelf.".into());
    }
    crate::clip::set_clipboard_files(&paths)?;
    crate::clip::mark_own(&app);
    Ok(())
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
    // Clamp to the monitor work area in logical pixels: at 125/150%
    // DPI a 900x640 window (760x520 minimum) can overflow a small
    // display and push its own close button off-screen.
    let (mut w, mut h) = (900.0_f64, 640.0_f64);
    if let Ok(Some(mon)) = app.primary_monitor() {
        let scale = mon.scale_factor().max(1.0);
        let size = mon.size();
        w = w.min((size.width as f64 / scale - 32.0).max(480.0));
        h = h.min((size.height as f64 / scale - 64.0).max(420.0));
    }
    let app = app.clone();
    // Building a window from a synchronous context can block on Windows, so do it off-thread.
    std::thread::spawn(move || {
        let _ = crate::portable::apply(WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url.into()))
            .title("Paranoia Settings")
            .inner_size(w, h)
            .min_inner_size(760.0_f64.min(w), 520.0_f64.min(h))
            // Integrated titlebar in the Settings UI (drag region + close
            // only); no native bar, no minimize/maximize buttons.
            .decorations(false)
            .minimizable(false)
            .maximizable(false)
            .theme(Some(tauri::Theme::Dark))
            .center())
            .build();
    });
}

#[tauri::command]
pub fn show_settings(app: AppHandle, window: tauri::WebviewWindow, section: Option<String>) {
    if !matches!(window.label(), "notch" | "dock") { return; }
    open_settings(&app, section.as_deref());
}

#[tauri::command]
pub fn quit(app: AppHandle, window: tauri::WebviewWindow) {
    // About page lives in its own window and inside Settings.
    if !matches!(window.label(), "about" | "settings") { return; }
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
        let _ = crate::portable::apply(WebviewWindowBuilder::new(&app, "about", WebviewUrl::App("index.html".into()))
            .title("About Paranoia")
            .inner_size(430.0, 300.0)
            .resizable(false)
            .theme(Some(tauri::Theme::Light))
            .center())
            .build();
    });
}

#[cfg(test)]
mod tests {
    use super::{is_meeting_url, open_refused};

    #[test]
    fn open_refused_table() {
        // Refused: programs, scripts, network paths, disguised extensions.
        for p in [
            r"C:\Users\dark\evil.exe",
            r"C:\Users\dark\evil.EXE",
            "evil.bat",
            "evil.ps1",
            "evil.js",
            "evil.msi",
            "evil.url",
            "evil.py",
            r"\\server\share\file.txt",
            "//server/share/file.txt",
            r"\/server\share\file.txt",
            r"/\server/share/file.txt",
            r"\\?\UNC\server\share\file.txt",
            r"\\.\UNC\server\share\file.txt",
            r"\\?\GLOBALROOT\Device\Mup\server\share\file.txt",
            r"\/?/UNC/server/share/file.txt",
            r"C:\x\disk.vhd",
            r"C:\x\disk.VHDX",
            r"C:\x\evil.ps1xml",
            r"C:\x\evil.sct",
            r"C:\x\evil.wsc",
            r"C:\x\evil.chm",
            r"C:\x\evil.hta",
            r"C:\x\evil.exe.:$DATA",
            r"C:\x\evil.exe ",
            r"C:\x\evil.exe.",
            "C:evil.exe",
            r"C:\x\archive.iso",
        ] {
            assert!(open_refused(p).is_some(), "should refuse {p}");
        }
        // Allowed: documents and shortcuts.
        for p in [
            r"C:\Users\dark\notes.txt",
            r"C:\Users\dark\photo.png",
            r"C:\Users\dark\Steam.lnk",
            r"C:\Users\dark\report.pdf",
            "song.mp3",
            r"C:\x\noextension",
            r"C:\x\file.txt.exe.txt",
            // Local verbatim/device forms are not network shares.
            r"\\?\C:\Users\dark\photo.png",
            "//?/C:/Users/dark/photo.png",
            r"\\.\C:\Users\dark\photo.png",
        ] {
            assert!(open_refused(p).is_none(), "should allow {p}");
        }
    }
    #[test]
    fn meeting_url_table() {
        for u in [
            "https://meet.google.com/abc-defg-hij",
            "https://us02web.zoom.us/j/123",
            "https://teams.microsoft.com/l/meetup-join/x",
            "https://meet.google.com:443/abc",
        ] {
            assert!(is_meeting_url(u), "should allow {u}");
        }
        for u in [
            "https://meet.google.com:443@evil.com/",
            "https://meet.google.com@evil.com/",
            "https://evilmeet.google.com/",
            "https://meet.google.com.evil.com/",
            "http://meet.google.com/abc",
            "https://meet.google.com:abc/abc",
            "https://meet.google.com\\@evil.com/",
        ] {
            assert!(!is_meeting_url(u), "should refuse {u}");
        }
    }
}

/// Strict meeting-host check mirroring src/lib/meeting.ts: https only,
/// exact host or subdomain of a known meeting service.
fn is_meeting_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    // Authority ends at the first path/query/fragment mark. Userinfo
    // ("meet.google.com:443@evil.com") would make a browser open
    // evil.com while a naive host split sees meet.google.com: refuse
    // any "@", backslash or whitespace in the authority, and require
    // a numeric port when one is present.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || authority.contains(['@', '\\'])
        || authority.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if port.map(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())).unwrap_or(false) {
        return false;
    }
    let host = host.to_ascii_lowercase();
    ["meet.google.com", "teams.microsoft.com", "teams.live.com", "discord.com", "zoom.us", "webex.com"]
        .iter()
        .any(|base| host == *base || host.ends_with(&format!(".{base}")))
}
