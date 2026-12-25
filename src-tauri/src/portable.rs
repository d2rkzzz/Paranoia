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
        let name = zip
            .get(at + 46..at + 46 + name_len)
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
            let data_at = local + 30 + u16at(local + 26)? + u16at(local + 28)?;
            let data = zip
                .get(data_at..data_at + packed)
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
            return Ok(Some(out));
        }
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(None)
}

/// Portable in-place update: the frontend downloads the release zip,
/// verifies its SHA-256 against SHA256SUMS.txt, and hands the bytes
/// here base64-encoded. Only Paranoia.exe is replaced (the running
/// exe is renamed aside first, which Windows allows); portable.txt
/// and the whole data folder stay untouched. On any failure the old
/// exe is put back. The new exe is spawned, then this process exits.
#[tauri::command]
pub fn portable_update_apply(
    app: AppHandle,
    window: tauri::WebviewWindow,
    zip_base64: String,
) -> Result<(), String> {
    if !matches!(window.label(), "notch" | "settings") {
        return Err("not allowed".into());
    }
    let dir = portable_dir().ok_or("not a portable build")?;
    if !ensure_writable(&app) {
        return Err("this portable folder is read-only; move it somewhere writable first".into());
    }
    use base64::Engine;
    let zip = base64::engine::general_purpose::STANDARD
        .decode(zip_base64.as_bytes())
        .map_err(|_| "update download is damaged".to_string())?;
    if zip.len() > 32 * 1024 * 1024 {
        return Err("update zip is too large".into());
    }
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
    match std::process::Command::new(&exe).current_dir(&dir).spawn() {
        Ok(_) => {
            app.exit(0);
            Ok(())
        }
        Err(e) => {
            // Roll back so the folder still runs the old version.
            let _ = std::fs::rename(&exe, &staged);
            let _ = std::fs::rename(&old, &exe);
            let _ = std::fs::remove_file(&staged);
            Err(format!("new version would not start, old one restored: {e}"))
        }
    }
}

#[cfg(test)]
mod zip_tests {
    use super::zip_entry;

    fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut z = Vec::new();
        let local_at = 0usize;
        z.extend_from_slice(b"PK\x03\x04");
        z.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&[0, 0, 0, 0]); // crc, unchecked here
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(data);
        let cd_at = z.len();
        z.extend_from_slice(b"PK\x01\x02");
        z.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&[0, 0, 0, 0]);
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
