//! Bounded crash/warn log in app-data (`crash.log`, 1MB cap, 2 backups).
//! Release builds have no console (windows_subsystem), so panics and the
//! few warn/error paths were invisible. Privacy: callers log internal
//! failures only — never clipboard contents, keys, tokens, note/task text,
//! or URLs with query strings (sanitize() strips query strings anyway).

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const CAP: u64 = 1024 * 1024;
static DIR: OnceLock<PathBuf> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

/// Set the log directory and install the panic hook. First call wins;
/// safe to call again from setup() with the exact app-data dir.
pub fn init(dir: PathBuf) {
    if DIR.set(dir.clone()).is_err() {
        return;
    }
    let _ = fs::create_dir_all(&dir);
    std::panic::set_hook(Box::new(|info| {
        // Synchronous + non-panicking: runs before panic="abort".
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let bt = std::backtrace::Backtrace::force_capture();
        write(&format!(
            "PANIC v{} at {loc}: {}\n{bt}",
            env!("CARGO_PKG_VERSION"),
            sanitize(&msg)
        ));
    }));
}

/// Init before Tauri exists, from %APPDATA% (== app_data_dir on Windows).
pub fn init_early() {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    init(base.join("com.paranoia.desktop"));
}

pub fn warn(msg: &str) {
    write(&format!("WARN {}", sanitize(msg)));
}

#[allow(dead_code)]
pub fn error(msg: &str) {
    write(&format!("ERROR {}", sanitize(msg)));
}

/// Strip URL query strings and cap length: a log line must never carry
/// tokens or user text even if a caller passes something careless.
fn sanitize(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len().min(512));
    let mut chars = msg.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '?' {
            // Drop until whitespace (query string), keep the rest.
            for n in chars.by_ref() {
                if n.is_whitespace() {
                    out.push(n);
                    break;
                }
            }
            continue;
        }
        out.push(if c == '\n' || c == '\r' { ' ' } else { c });
        if out.len() >= 512 {
            out.push_str("…");
            break;
        }
    }
    out
}

fn write(line: &str) {
    let Some(dir) = DIR.get() else { return };
    let Ok(_guard) = LOCK.lock() else { return };
    let path = dir.join("crash.log");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let entry = format!("[{ts}] {line}\n");
    rotate_if_needed(&path, entry.len() as u64);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(entry.as_bytes());
        let _ = f.flush();
    }
}

fn rotate_if_needed(path: &PathBuf, incoming: u64) {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size + incoming <= CAP {
        return;
    }
    let b1 = path.with_extension("log.1");
    let b2 = path.with_extension("log.2");
    let _ = fs::remove_file(&b2);
    let _ = fs::rename(&b1, &b2);
    let _ = fs::rename(path, &b1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_query_and_newlines() {
        assert_eq!(
            sanitize("fetch https://x.test/a?token=secret&b=1 failed\nretry"),
            "fetch https://x.test/a failed retry"
        );
        assert!(sanitize(&"x".repeat(2000)).len() <= 520);
    }

    #[test]
    fn rotation_caps_and_keeps_two_backups() {
        let dir = std::env::temp_dir().join(format!("paranoia-crash-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crash.log");
        fs::write(&path, vec![b'x'; (CAP - 10) as usize]).unwrap();
        rotate_if_needed(&path, 100);
        assert!(!path.exists());
        assert_eq!(fs::metadata(dir.join("crash.log.1")).unwrap().len(), CAP - 10);
        // Second rotation shifts .1 -> .2, never a .3.
        fs::write(&path, vec![b'y'; CAP as usize]).unwrap();
        rotate_if_needed(&path, 100);
        assert!(dir.join("crash.log.2").exists());
        assert!(!dir.join("crash.log.3").exists());
        // Under cap: no rotation.
        fs::write(&path, b"small").unwrap();
        rotate_if_needed(&path, 10);
        assert_eq!(fs::read(&path).unwrap(), b"small");
        let _ = fs::remove_dir_all(&dir);
    }
}
