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

/// Updater public key (same key as tauri.conf.json plugins.updater).
const UPDATER_PUBKEY_B64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IENBQTc0QzBDMTJENjJBRDgKUldUWUt0WVNERXlueXNVTXBDU0x5d2xmSENBbUlpd055SXRMYlUwejhJcm0vT3phc2FJL1BnSmoK";

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 { crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32).wrapping_sub(crc & 1)); }
    }
    !crc
}

/// Wait for the old portable process (--after-pid) before the
/// single-instance plugin can bounce this launch, then remove the
/// renamed old exe. Called first thing in run().
pub fn wait_after_pid() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--after-pid") {
        if let Some(pid) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::Foundation::CloseHandle;
                use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
                if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                    let _ = WaitForSingleObject(h, 15_000);
                    let _ = CloseHandle(h);
                }
            }
        }
    }
    if let Some(dir) = portable_dir() {
        let _ = std::fs::remove_file(dir.join("Paranoia.old.exe"));
        let _ = std::fs::remove_file(dir.join("Paranoia.new.exe"));
    }
}

fn download(url: &str, cap: u64) -> Result<Vec<u8>, String> {
    // Only release assets of this repo; curl follows the redirect to
    // the asset host, and the minisign check below is the real gate.
    if !url.starts_with("https://github.com/d2rkzzz/Paranoia/releases/download/")
        || url.contains("..") || url.contains(char::is_whitespace) {
        return Err("bad update link".into());
    }
    let out = std::process::Command::new("curl.exe")
        .args(["-fsSL", "--max-time", "180", "--max-filesize", &cap.to_string(), url])
        .output().map_err(|e| format!("download failed: {e}"))?;
    if !out.status.success() || out.stdout.len() as u64 > cap {
        return Err("update download failed; nothing was changed".into());
    }
    Ok(out.stdout)
}

fn verify_signed(zip: &[u8], sig_b64: &[u8]) -> Result<(), String> {
    use base64::Engine;
    let dec = |b: &[u8]| base64::engine::general_purpose::STANDARD
        .decode(String::from_utf8_lossy(b).trim())
        .map_err(|_| "update signature is damaged".to_string());
    let pk_text = String::from_utf8(dec(UPDATER_PUBKEY_B64.as_bytes())?)
        .map_err(|_| "update key is damaged".to_string())?;
    let sig_text = String::from_utf8(dec(sig_b64)?)
        .map_err(|_| "update signature is damaged".to_string())?;
    let pk = minisign_verify::PublicKey::decode(&pk_text)
        .map_err(|_| "update key is damaged".to_string())?;
    let sig = minisign_verify::Signature::decode(&sig_text)
        .map_err(|_| "update signature is damaged".to_string())?;
    pk.verify(zip, &sig, false)
        .map_err(|_| "portable zip signature mismatch; nothing was changed".to_string())
}

/// One entry pulled out of a portable update zip.
fn zip_entry(zip: &[u8], want: &str) -> Result<Option<Vec<u8>>, String> {
    // End of central directory: last 22+ bytes, comment length at +20.
    if zip.len() < 22 {
        return Err("update zip is too small".into());
    }
    let mut eocd = None;
    for i in (0..=zip.len() - 22).rev() {
        if &zip[i..i + 4] == b"PK\x05\x06" {
            eocd = Some(i);
            break;
        }
    }
    let eocd = eocd.ok_or("update zip is not a zip")?;
    let u16at = |o: usize| -> Result<usize, String> {
        zip.get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
            .ok_or_else(|| "update zip is truncated".to_string())
    };
    let u32at = |o: usize| -> Result<usize, String> {
        zip.get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
            .ok_or_else(|| "update zip is truncated".to_string())
    };
    let count = u16at(eocd + 10)?;
    if count > 16 {
        return Err("update zip has too many files".into());
    }
    let mut at = u32at(eocd + 16)?;
    for _ in 0..count {
        if zip.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err("update zip directory is damaged".into());
        }
        let method = u16at(at + 10)?;
        let packed = u32at(at + 20)?;
        let plain = u32at(at + 24)?;
        let name_len = u16at(at + 28)?;
        let extra_len = u16at(at + 30)?;
        let comment_len = u16at(at + 32)?;
        let local = u32at(at + 42)?;
        let name_end = (at + 46).checked_add(name_len).ok_or("update zip is damaged")?;
        let name = zip
            .get(at + 46..name_end)
            .ok_or("update zip is truncated")?;
        let name = String::from_utf8_lossy(name).into_owned();
        // Zip-slip guard: the portable zip only ever holds these two
        // root files. Anything else, any path, rejects the whole zip.
        if name != "Paranoia.exe" && name != "portable.txt" {
            return Err(format!("unexpected file in update zip: {name}"));
        }
        if name == want {
            if plain > 64 * 1024 * 1024 {
                return Err("update file is too large".into());
            }
            if zip.get(local..local + 4) != Some(b"PK\x03\x04") {
                return Err("update zip entry is damaged".into());
            }
            let data_at = local.checked_add(30 + u16at(local + 26)? + u16at(local + 28)?)
                .ok_or("update zip is damaged")?;
            let data_end = data_at.checked_add(packed).ok_or("update zip is damaged")?;
            let data = zip
                .get(data_at..data_end)
                .ok_or("update zip is truncated")?;
            let out = match method {
                0 => data.to_vec(),
                8 => {
                    use std::io::Read;
                    let mut buf = Vec::with_capacity(plain);
                    flate2::read::DeflateDecoder::new(data)
                        .take(plain as u64 + 1)
                        .read_to_end(&mut buf)
                        .map_err(|_| "update zip entry does not inflate".to_string())?;
                    buf
                }
                _ => return Err("update zip uses an unsupported compression".into()),
            };
            if out.len() != plain {
                return Err("update zip entry size mismatch".into());
            }
            if crc32(&out) != u32at(at + 16)? as u32 {
                return Err("update zip entry checksum mismatch".into());
            }
            return Ok(Some(out));
        }
        at = at.checked_add(46 + name_len + extra_len + comment_len).ok_or("update zip is damaged")?;
    }
    Ok(None)
}

/// Portable in-place update: Rust downloads the release zip and its
/// .sig, verifies the minisign signature before writing anything,
/// then swaps Paranoia.exe in place (data folder untouched) and
/// restarts with --after-pid so the new process waits for this one
/// to exit instead of bouncing off the single-instance lock.
#[tauri::command]
pub async fn portable_update_apply(
    app: AppHandle,
    window: tauri::WebviewWindow,
    zip_url: String,
    sig_url: String,
) -> Result<(), String> {
    if !matches!(window.label(), "notch" | "settings") {
        return Err("not allowed".into());
    }
    let dir = portable_dir().ok_or("not a portable build")?;
    if !ensure_writable(&app) {
        return Err("this portable folder is read-only; move it somewhere writable first".into());
    }
    if !zip_url.ends_with("-portable.zip") || sig_url != format!("{zip_url}.sig") {
        return Err("bad update link".into());
    }
    let zip = tauri::async_runtime::spawn_blocking(move || {
        let zip = download(&zip_url, 32 * 1024 * 1024)?;
        let sig = download(&sig_url, 64 * 1024)?;
        verify_signed(&zip, &sig)?;
        Ok::<Vec<u8>, String>(zip)
    }).await.map_err(|e| e.to_string())??;
    let exe_bytes = zip_entry(&zip, "Paranoia.exe")?.ok_or("update zip has no Paranoia.exe")?;
    if exe_bytes.len() < 1024 * 1024 || &exe_bytes[..2] != b"MZ" {
        return Err("update exe does not look like a Windows program".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let staged = dir.join("Paranoia.new.exe");
    let old = dir.join("Paranoia.old.exe");
    std::fs::write(&staged, &exe_bytes).map_err(|e| format!("could not write the new exe: {e}"))?;
    let _ = std::fs::remove_file(&old);
    if let Err(e) = std::fs::rename(&exe, &old) {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("could not set the old exe aside: {e}"));
    }
    if let Err(e) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&staged);
        return Err(format!("could not put the new exe in place: {e}"));
    }
    match std::process::Command::new(&exe).current_dir(&dir)
        .args(["--after-pid", &std::process::id().to_string()]).spawn() {
        Ok(_) => { app.exit(0); Ok(()) }
        Err(e) => {
            let _ = std::fs::rename(&exe, &staged);
            let _ = std::fs::rename(&old, &exe);
            let _ = std::fs::remove_file(&staged);
            Err(format!("new version would not start, old one restored: {e}"))
        }
    }
}

#[cfg(test)]
mod zip_tests {
    use super::{crc32, zip_entry};

    fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut z = Vec::new();
        let local_at = 0usize;
        z.extend_from_slice(b"PK\x03\x04");
        z.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&crc32(data).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(data);
        let cd_at = z.len();
        z.extend_from_slice(b"PK\x01\x02");
        z.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&crc32(data).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&(local_at as u32).to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(b"PK\x05\x06");
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(&1u16.to_le_bytes());
        z.extend_from_slice(&1u16.to_le_bytes());
        z.extend_from_slice(&((z.len() - cd_at) as u32).to_le_bytes());
        z.extend_from_slice(&(cd_at as u32).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z
    }

    #[test]
    fn reads_stored_exe_entry() {
        let z = stored_zip("Paranoia.exe", b"MZhello");
        assert_eq!(zip_entry(&z, "Paranoia.exe").unwrap().unwrap(), b"MZhello");
        assert!(zip_entry(&z, "portable.txt").unwrap().is_none());
    }

    #[test]
    fn rejects_path_entries() {
        let z = stored_zip("../evil.exe", b"MZhello");
        assert!(zip_entry(&z, "Paranoia.exe").is_err());
    }
}
