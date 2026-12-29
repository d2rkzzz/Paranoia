mod alarm;
mod awake;
mod clip;
mod filecard;
mod crash;
mod export;
mod dock;
mod guard;
mod kv;
mod media;
mod notch;
mod ocr;
mod portable;
mod radio;
mod shelf;
mod sys;
mod sysevents;
mod sysmon;
mod winnotify;

use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Listener, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

/// Size + position Ask on the cursor's monitor, clamped inside it so a
/// small/scaled display never pushes the card off-screen. Window only;
/// the card's internal layout is untouched.
fn clamp_ask(app: &AppHandle, w: &tauri::WebviewWindow) {
    if let Ok(pos) = app.cursor_position() {
        if let Ok(Some(m)) = w.monitor_from_point(pos.x, pos.y) {
            let scale = m.scale_factor();
            let max_w = (m.size().width as f64 / scale).floor();
            let max_h = (m.size().height as f64 / scale).floor();
            let _ = w.set_size(tauri::LogicalSize::new(760.0_f64.min(max_w), 560.0_f64.min(max_h)));
            let size = w.outer_size().unwrap_or_default();
            let x = m.position().x + (m.size().width as i32 - size.width as i32) / 2;
            let y = m.position().y + (m.size().height as f64 * 0.22) as i32;
            let (x, y) = notch::clamp_inside(
                m.position().x,
                m.position().y,
                m.size().width as i32,
                m.size().height as i32,
                x,
                y,
                size.width as i32,
                size.height as i32,
            );
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
}

fn toggle_ask(app: &AppHandle, mode: &str) { toggle_ask_prefill(app, mode, None) }
fn toggle_ask_prefill(app: &AppHandle, mode: &str, prefill: Option<String>) {
    // Ask window is created lazily on first open: a hidden 760x560 WebView
    // created up front cost a whole renderer process + GPU surface forever
    // for a window most sessions never open. Mode rides in the URL hash so
    // the first paint is already Ask/Translate; later opens use ask-open.
    if app.get_webview_window("ask").is_none() {
        let app2 = app.clone();
        let mode2 = if mode == "toggle" { "ask".to_string() } else if mode == "command-toggle" { "command".to_string() } else { mode.to_string() };
        // Prefill rides in the hash too, or the first (lazy) open drops it.
        let hash = match &prefill {
            Some(p) => format!("{mode2}?p={}", p.bytes().map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            }).collect::<String>()),
            None => mode2,
        };
        std::thread::spawn(move || {
            let built = portable::apply(WebviewWindowBuilder::new(&app2, "ask", WebviewUrl::App(format!("index.html#{hash}").into()))
                .title("Ask Paranoia")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(true)
                .inner_size(760.0, 560.0))
                .build();
            if let Ok(w) = built {
                notch::make_tool_window(&w);
                clamp_ask(&app2, &w);
                let _ = w.set_focus();
            }
        });
        return;
    }
    let Some(w) = app.get_webview_window("ask") else { return };
    let visible = w.is_visible().unwrap_or(false);
    let focused = w.is_focused().unwrap_or(false);
    if visible && focused && mode == "toggle" {
        let _ = w.hide();
        return;
    }
    // Full size before every show, so a collapsed window state from an
    // older build can never carry over. The frontend ResizeObserver
    // then shrinks height to the card.
    let _ = w.set_size(tauri::LogicalSize::new(760.0, 560.0));
    clamp_ask(app, &w);
    let _ = w.show();
    let _ = w.set_focus();
    let m = if mode == "toggle" { "ask" } else { mode };
    match prefill { Some(p) => { let _ = app.emit_to("ask", "ask-open", serde_json::json!({ "mode": m, "prefill": p })); } None => { let _ = app.emit_to("ask", "ask-open", m.to_string()); } }
}

#[tauri::command]
fn ask_open(app: AppHandle, window: tauri::WebviewWindow, mode: String, prefill: Option<String>) {
    if window.label() != "notch" { return; }
    toggle_ask_prefill(&app, &mode, prefill);
}

/// Command Bar 1A runner: closed allowlist, Ask window only. No
/// shell, no app launching, no arbitrary ids from the frontend.
#[tauri::command]
fn command_run(app: AppHandle, window: tauri::WebviewWindow, id: String) -> Result<(), String> {
    if window.label() != "ask" { return Err("not allowed".into()); }
    match id.as_str() {
        "panel:home" => notch::open_panel(&app, "home"),
        "panel:calendar" => notch::open_panel(&app, "calendar"),
        "panel:tasks" => notch::open_panel(&app, "tasks"),
        "panel:tools" => notch::open_panel(&app, "tools"),
        "panel:shelf" => notch::open_panel(&app, "shelf"),
        "panel:clipboard" => notch::open_panel(&app, "clipboard"),
        "ocr" => ocr::begin(&app),
        "snip" => ocr::begin_snip(&app),
        "media:toggle" | "media:next" | "media:prev" => {
            media::media_control(window.clone(), app.state::<media::MediaCtl>(), id[6..].to_string(), None);
        }
        "mic" => sysmon::mic_toggle(&app),
        "mute" => sysmon::output_toggle(&app),
        "awake:on" => {
            let mins = awake::preferred_minutes(&app.state::<kv::Kv>());
            awake::keep_awake_on(window.clone(), app.state::<awake::Awake>(), app.state::<kv::Kv>(), mins);
        }
        "awake:off" => awake::keep_awake_off(window.clone(), app.state::<awake::Awake>()),
        "hide" => { notch::toggle_hidden(&app); }
        _ => {
            if let Some(sec) = id.strip_prefix("settings:") {
                const SECTIONS: [&str; 12] = ["welcome", "general", "widgets", "media", "appearance", "sections", "ask", "calendar", "prayer", "tools", "shortcuts", "about"];
                if SECTIONS.contains(&sec) {
                    sys::open_settings(&app, Some(sec));
                    return Ok(());
                }
            }
            return Err("unknown command".into());
        }
    }
    Ok(())
}

#[tauri::command]
fn ask_hide(app: AppHandle, window: tauri::WebviewWindow) {
    if window.label() != "ask" { return; }
    if let Some(w) = app.get_webview_window("ask") {
        let _ = w.hide();
    }
}

/// Which global hotkeys are active: (action, keys). Keys is empty when every choice was taken.
#[derive(Default)]
pub struct Hotkeys(pub std::sync::Mutex<Vec<(String, String)>>);

#[tauri::command]
fn hotkeys(window: tauri::WebviewWindow, state: tauri::State<'_, Hotkeys>) -> Vec<(String, String)> {
    if !matches!(window.label(), "notch" | "settings") { return Vec::new(); }
    state.0.lock().map(|v| v.clone()).unwrap_or_default()
}

/// Currently registered shortcuts mapped to their action, so the global
/// shortcut handler can dispatch by the live mapping instead of fixed combos.
#[derive(Default)]
pub struct ShortcutMap(pub std::sync::Mutex<Vec<(Shortcut, String)>>);

/// (action, default combo). The defaults are exactly the combos Paranoia
/// shipped with; a custom combo from settings replaces the default for that
/// action, with the default (and its old fallbacks) as backup if the custom
/// combo is invalid or already taken by another app.
const SHORTCUT_ACTIONS: [(&str, &str); 14] = [
    ("ask", "Ctrl+Alt+Space"),
    ("ocr", "Ctrl+Alt+O"),
    ("clipboard", "Ctrl+Alt+V"),
    ("panel", "Ctrl+Alt+D"),
    ("hide", "Ctrl+Alt+H"),
    ("mic", "Ctrl+Alt+M"),
    ("mute", "Ctrl+Alt+Shift+M"),
    ("shelf", "Ctrl+Alt+S"),
    ("calendar", "Ctrl+Alt+C"),
    ("tasks", "Ctrl+Alt+T"),
    ("export", "Ctrl+Alt+P"),
    ("command", "Ctrl+Alt+K"),
    ("snip", "Ctrl+Alt+Shift+S"),
    // Developer-mode only, like export: ShellGuard kill-test toggle.
    ("guard", "Ctrl+Alt+Shift+G"),
];

/// Default combo plus the pre-existing fallbacks for an action, in order.
fn fallback_choices(action: &str) -> Vec<(Shortcut, String)> {
    let ca = Some(Modifiers::CONTROL | Modifiers::ALT);
    let cs = Some(Modifiers::CONTROL | Modifiers::SHIFT);
    let als = Some(Modifiers::ALT | Modifiers::SHIFT);
    match action {
        "ask" => vec![
            (Shortcut::new(ca, Code::Space), "Ctrl+Alt+Space".to_string()),
            (Shortcut::new(cs, Code::Space), "Ctrl+Shift+Space".to_string()),
            (Shortcut::new(als, Code::Space), "Alt+Shift+Space".to_string()),
        ],
        "ocr" => vec![
            (Shortcut::new(ca, Code::KeyO), "Ctrl+Alt+O".to_string()),
            (Shortcut::new(cs, Code::KeyO), "Ctrl+Shift+O".to_string()),
        ],
        "clipboard" => vec![
            (Shortcut::new(ca, Code::KeyV), "Ctrl+Alt+V".to_string()),
            (Shortcut::new(cs, Code::KeyV), "Ctrl+Shift+V".to_string()),
        ],
        "panel" => vec![
            (Shortcut::new(ca, Code::KeyD), "Ctrl+Alt+D".to_string()),
            (Shortcut::new(cs, Code::KeyD), "Ctrl+Shift+D".to_string()),
        ],
        "hide" => vec![
            (Shortcut::new(ca, Code::KeyH), "Ctrl+Alt+H".to_string()),
            (Shortcut::new(cs, Code::KeyH), "Ctrl+Shift+H".to_string()),
        ],
        "mic" => vec![
            (Shortcut::new(ca, Code::KeyM), "Ctrl+Alt+M".to_string()),
            (Shortcut::new(cs, Code::KeyM), "Ctrl+Shift+M".to_string()),
        ],
        "mute" => vec![(
            Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyM),
            "Ctrl+Alt+Shift+M".to_string(),
        )],
        "shelf" => vec![(Shortcut::new(ca, Code::KeyS), "Ctrl+Alt+S".to_string())],
        "calendar" => vec![(Shortcut::new(ca, Code::KeyC), "Ctrl+Alt+C".to_string())],
        "tasks" => vec![(Shortcut::new(ca, Code::KeyT), "Ctrl+Alt+T".to_string())],
        "export" => vec![
            (Shortcut::new(ca, Code::KeyP), "Ctrl+Alt+P".to_string()),
            (
                Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyP),
                "Ctrl+Alt+Shift+P".to_string(),
            ),
        ],
        "command" => vec![
            (Shortcut::new(ca, Code::KeyK), "Ctrl+Alt+K".to_string()),
            (Shortcut::new(cs, Code::KeyK), "Ctrl+Shift+K".to_string()),
        ],
        "snip" => vec![
            (Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyS), "Ctrl+Alt+Shift+S".to_string()),
            (Shortcut::new(cs, Code::KeyX), "Ctrl+Shift+X".to_string()),
        ],
        "guard" => vec![
            (Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyG), "Ctrl+Alt+Shift+G".to_string()),
        ],
        _ => Vec::new(),
    }
}

/// Parse e.g. "Ctrl+Alt+Space" into a Shortcut plus its canonical label
/// ("Ctrl+Alt+Space"). Returns None for anything unrecognized.
fn parse_shortcut(s: &str) -> Option<(Shortcut, String)> {
    let parts: Vec<&str> = s.split('+').map(|p| p.trim()).collect();
    if parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let (key_part, mod_parts) = parts.split_last()?;
    let key_part = *key_part;

    let mut mods: Option<Modifiers> = None;
    let (mut ctrl, mut alt, mut shift, mut meta) = (false, false, false, false);
    for part in mod_parts {
        let bit = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                ctrl = true;
                Modifiers::CONTROL
            }
            "alt" => {
                alt = true;
                Modifiers::ALT
            }
            "shift" => {
                shift = true;
                Modifiers::SHIFT
            }
            "super" | "win" | "windows" | "meta" | "cmd" | "command" => {
                meta = true;
                Modifiers::SUPER
            }
            _ => return None,
        };
        mods = Some(match mods {
            Some(m) => m | bit,
            None => bit,
        });
    }

    // Symbol keys first: normalizing below would strip some of them.
    let symbol = match key_part {
        "-" => Some((Code::Minus, "Minus")),
        "=" => Some((Code::Equal, "Equal")),
        "," => Some((Code::Comma, "Comma")),
        "." => Some((Code::Period, "Period")),
        "/" => Some((Code::Slash, "Slash")),
        "\\" => Some((Code::Backslash, "Backslash")),
        ";" => Some((Code::Semicolon, "Semicolon")),
        "'" => Some((Code::Quote, "Quote")),
        "[" => Some((Code::BracketLeft, "BracketLeft")),
        "]" => Some((Code::BracketRight, "BracketRight")),
        "`" => Some((Code::Backquote, "Backquote")),
        _ => None,
    };
    let (code, key_label): (Code, String) = if let Some((c, label)) = symbol {
        (c, label.to_string())
    } else {
        let norm: String = key_part
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
            .collect::<String>()
            .to_ascii_uppercase();
        let (c, label): (Code, &str) = match norm.as_str() {
            "A" | "KEYA" => (Code::KeyA, "A"),
            "B" | "KEYB" => (Code::KeyB, "B"),
            "C" | "KEYC" => (Code::KeyC, "C"),
            "D" | "KEYD" => (Code::KeyD, "D"),
            "E" | "KEYE" => (Code::KeyE, "E"),
            "F" | "KEYF" => (Code::KeyF, "F"),
            "G" | "KEYG" => (Code::KeyG, "G"),
            "H" | "KEYH" => (Code::KeyH, "H"),
            "I" | "KEYI" => (Code::KeyI, "I"),
            "J" | "KEYJ" => (Code::KeyJ, "J"),
            "K" | "KEYK" => (Code::KeyK, "K"),
            "L" | "KEYL" => (Code::KeyL, "L"),
            "M" | "KEYM" => (Code::KeyM, "M"),
            "N" | "KEYN" => (Code::KeyN, "N"),
            "O" | "KEYO" => (Code::KeyO, "O"),
            "P" | "KEYP" => (Code::KeyP, "P"),
            "Q" | "KEYQ" => (Code::KeyQ, "Q"),
            "R" | "KEYR" => (Code::KeyR, "R"),
            "S" | "KEYS" => (Code::KeyS, "S"),
            "T" | "KEYT" => (Code::KeyT, "T"),
            "U" | "KEYU" => (Code::KeyU, "U"),
            "V" | "KEYV" => (Code::KeyV, "V"),
            "W" | "KEYW" => (Code::KeyW, "W"),
            "X" | "KEYX" => (Code::KeyX, "X"),
            "Y" | "KEYY" => (Code::KeyY, "Y"),
            "Z" | "KEYZ" => (Code::KeyZ, "Z"),
            "0" | "DIGIT0" => (Code::Digit0, "0"),
            "1" | "DIGIT1" => (Code::Digit1, "1"),
            "2" | "DIGIT2" => (Code::Digit2, "2"),
            "3" | "DIGIT3" => (Code::Digit3, "3"),
            "4" | "DIGIT4" => (Code::Digit4, "4"),
            "5" | "DIGIT5" => (Code::Digit5, "5"),
            "6" | "DIGIT6" => (Code::Digit6, "6"),
            "7" | "DIGIT7" => (Code::Digit7, "7"),
            "8" | "DIGIT8" => (Code::Digit8, "8"),
            "9" | "DIGIT9" => (Code::Digit9, "9"),
            "SPACE" | "SPACEBAR" => (Code::Space, "Space"),
            "F1" => (Code::F1, "F1"),
            "F2" => (Code::F2, "F2"),
            "F3" => (Code::F3, "F3"),
            "F4" => (Code::F4, "F4"),
            "F5" => (Code::F5, "F5"),
            "F6" => (Code::F6, "F6"),
            "F7" => (Code::F7, "F7"),
            "F8" => (Code::F8, "F8"),
            "F9" => (Code::F9, "F9"),
            "F10" => (Code::F10, "F10"),
            "F11" => (Code::F11, "F11"),
            "F12" => (Code::F12, "F12"),
            "ENTER" | "RETURN" => (Code::Enter, "Enter"),
            "ESCAPE" | "ESC" => (Code::Escape, "Escape"),
            "TAB" => (Code::Tab, "Tab"),
            "BACKSPACE" => (Code::Backspace, "Backspace"),
            "DELETE" | "DEL" => (Code::Delete, "Delete"),
            "INSERT" | "INS" => (Code::Insert, "Insert"),
            "HOME" => (Code::Home, "Home"),
            "END" => (Code::End, "End"),
            "PAGEUP" | "PGUP" => (Code::PageUp, "PageUp"),
            "PAGEDOWN" | "PGDN" => (Code::PageDown, "PageDown"),
            "ARROWUP" | "UP" => (Code::ArrowUp, "ArrowUp"),
            "ARROWDOWN" | "DOWN" => (Code::ArrowDown, "ArrowDown"),
            "ARROWLEFT" | "LEFT" => (Code::ArrowLeft, "ArrowLeft"),
            "ARROWRIGHT" | "RIGHT" => (Code::ArrowRight, "ArrowRight"),
            "MINUS" => (Code::Minus, "Minus"),
            "EQUAL" | "EQUALS" => (Code::Equal, "Equal"),
            "COMMA" => (Code::Comma, "Comma"),
            "PERIOD" | "DOT" => (Code::Period, "Period"),
            "SLASH" => (Code::Slash, "Slash"),
            "BACKSLASH" => (Code::Backslash, "Backslash"),
            "SEMICOLON" => (Code::Semicolon, "Semicolon"),
            "QUOTE" | "APOSTROPHE" => (Code::Quote, "Quote"),
            "BRACKETLEFT" | "LEFTBRACKET" => (Code::BracketLeft, "BracketLeft"),
            "BRACKETRIGHT" | "RIGHTBRACKET" => (Code::BracketRight, "BracketRight"),
            "BACKQUOTE" | "BACKTICK" | "GRAVE" => (Code::Backquote, "Backquote"),
            _ => return None,
        };
        (c, label.to_string())
    };

    // A bare key (or Shift+key, which is just typing) must never become a
    // global shortcut; only F-keys may stand alone.
    let is_fkey = key_label.len() > 1
        && key_label.starts_with('F')
        && key_label[1..].chars().all(|c| c.is_ascii_digit());
    if !ctrl && !alt && !meta && !is_fkey {
        return None;
    }

    let mut label_parts: Vec<String> = Vec::new();
    if ctrl {
        label_parts.push("Ctrl".to_string());
    }
    if alt {
        label_parts.push("Alt".to_string());
    }
    if shift {
        label_parts.push("Shift".to_string());
    }
    if meta {
        label_parts.push("Super".to_string());
    }
    label_parts.push(key_label);
    Some((Shortcut::new(mods, code), label_parts.join("+")))
}

/// (Re)register all global shortcuts from the requested combos. Actions
/// missing from `requested`, or whose combo is invalid/taken, fall back to
/// their default and then the old fallback combos. Previously registered
/// shortcuts are unregistered first. Returns the active (action, keys) list,
/// keys empty when every choice was taken. Also updates Hotkeys/ShortcutMap.
fn register_shortcuts(
    app: &AppHandle,
    requested: &std::collections::HashMap<String, String>,
    developer: Option<bool>,
) -> Vec<(String, String)> {
    // The export hotkey only exists in Developer mode; registering it
    // while off hijacks Ctrl+Alt+P from other apps for a hidden tool.
    // The override covers the Settings toggle, whose kv write may not
    // have landed when it asks for re-registration.
    let developer = developer.unwrap_or_else(|| export::developer_mode(app));
    let gs = app.global_shortcut();

    // Unregister whatever we registered before (tracked in ShortcutMap).
    let mut old: Vec<Shortcut> = Vec::new();
    if let Some(st) = app.try_state::<ShortcutMap>() {
        if let Ok(mut map) = st.0.lock() {
            old = map.iter().map(|(sc, _)| sc.clone()).collect();
            map.clear();
        }
    }
    for sc in old {
        let _ = gs.unregister(sc);
    }

    let mut active: Vec<(String, String)> = Vec::new();
    let mut new_map: Vec<(Shortcut, String)> = Vec::new();
    for (action, _default) in SHORTCUT_ACTIONS {
        if matches!(action, "export" | "guard") && !developer {
            active.push((action.to_string(), String::new()));
            continue;
        }
        let mut choices: Vec<(Shortcut, String)> = Vec::new();
        if let Some(want) = requested.get(action) {
            match parse_shortcut(want) {
                Some(parsed) => choices.push(parsed),
                None => crash::warn(&format!("Hotkey combo for {action} is not valid, using default")),
            }
        }
        for choice in fallback_choices(action) {
            if !choices.iter().any(|(sc, _)| sc == &choice.0) {
                choices.push(choice);
            }
        }
        let mut got = String::new();
        for (sc, label) in choices {
            // Same combo requested for two actions: first action wins, the
            // second falls through to its defaults instead of erroring.
            if new_map.iter().any(|(taken, _)| taken == &sc) {
                continue;
            }
            match gs.register(sc.clone()) {
                Ok(()) => {
                    got = label;
                    new_map.push((sc, action.to_string()));
                    break;
                }
                Err(e) => crash::warn(&format!("Hotkey {label} for {action} is taken: {e}")),
            }
        }
        active.push((action.to_string(), got));
    }

    if let Some(st) = app.try_state::<ShortcutMap>() {
        if let Ok(mut map) = st.0.lock() {
            *map = new_map;
        }
    }
    if let Some(st) = app.try_state::<Hotkeys>() {
        if let Ok(mut h) = st.0.lock() {
            *h = active.clone();
        }
    }
    active
}

/// Apply new shortcut combos live. The frontend persists them itself in the
/// kv "settings" JSON under `shortcuts` (read back on startup); this only
/// re-registers and returns what actually became active. Note the tray menu
/// accelerator labels are built once at startup and do not live-update.
#[tauri::command]
fn set_shortcuts(
    app: AppHandle,
    window: tauri::WebviewWindow,
    shortcuts: std::collections::HashMap<String, String>,
    developer_mode: Option<bool>,
) -> Vec<(String, String)> {
    // Only Settings rebinds global shortcuts.
    if window.label() != "settings" {
        return Vec::new();
    }
    register_shortcuts(&app, &shortcuts, developer_mode)
}

fn key_for(app: &AppHandle, action: &str) -> Option<String> {
    let st = app.state::<Hotkeys>();
    let v = st.0.lock().ok()?;
    v.iter().find(|(a, k)| a == action && !k.is_empty()).map(|(_, k)| k.clone())
}


/// Tray icon: the transparent pill logo only (no squircle tile, unlike the
/// app/installer icon). Drawn as a 64x64 RGBA bitmap in code so no binary
/// asset has to ship; the pill fills the width and the dots are oversized
/// so both stay readable at 16px.
fn tray_icon() -> tauri::image::Image<'static> {
    const S: usize = 64;
    let mut rgba = vec![0u8; S * S * 4];
    // Rounded-rect signed distance for the pill (x 3..61, y 17..47, r 15).
    let pill_sdf = |x: f32, y: f32| -> f32 {
        let (cx, cy, hx, hy, r) = (32.0f32, 32.0f32, 30.0f32, 21.0f32, 21.0f32);
        let qx = (x - cx).abs() - (hx - r);
        let qy = (y - cy).abs() - (hy - r);
        let ax = qx.max(0.0);
        let ay = qy.max(0.0);
        (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r
    };
    let blend = |px: &mut [u8], c: (f32, f32, f32), a: f32| {
        let a = a.clamp(0.0, 1.0);
        for (i, v) in [c.0, c.1, c.2].iter().enumerate() {
            px[i] = (px[i] as f32 * (1.0 - a) + v * a) as u8;
        }
        px[3] = (px[3] as f32 + (255.0 - px[3] as f32) * a) as u8;
    };
    for y in 0..S {
        for x in 0..S {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let px = &mut rgba[(y * S + x) * 4..(y * S + x) * 4 + 4];
            let d = pill_sdf(fx, fy);
            if d < 1.0 {
                // Flat near-black pill, same mark as assets/icon.svg.
                blend(px, (13.0, 13.0, 18.0), (0.5 - d).clamp(0.0, 1.0));
                // Solid rim so the pill edge reads on dark taskbars.
                if d > -2.0 {
                    blend(px, (96.0, 96.0, 116.0), 0.8 * (1.0 - (d + 2.0).abs() / 2.0).clamp(0.0, 1.0));
                }
            }
            // Solid violet + gold eyes, oversized for 16px legibility.
            for (cx, col) in [
                (23.0f32, (139.0f32, 92.0f32, 246.0f32)),
                (41.0f32, (245.0f32, 185.0f32, 33.0f32)),
            ] {
                let dd = ((fx - cx).powi(2) + (fy - 32.0).powi(2)).sqrt();
                if dd < 12.5 {
                    blend(px, col, (12.0 - dd + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }
    tauri::image::Image::new_owned(rgba, S as u32, S as u32)
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let ask = MenuItem::with_id(app, "ask", "Ask Paranoia", true, key_for(app, "ask").as_deref())?;
    let translate = MenuItem::with_id(app, "translate", "Translate", true, None::<&str>)?;
    let ocr = MenuItem::with_id(app, "ocr", "Smart OCR", true, key_for(app, "ocr").as_deref())?;
    let snip = MenuItem::with_id(app, "snip", "Snip & Redact", true, key_for(app, "snip").as_deref())?;
    let shot = MenuItem::with_id(app, "shot", "Export screenshot PNG", true, key_for(app, "export").as_deref())?;
    let minimized_on = app
        .try_state::<kv::Kv>()
        .and_then(|kv| kv.get("settings"))
        .and_then(|s| s.get("minimized").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let minimize = CheckMenuItem::with_id(app, "minimize", "Minimize notch", true, minimized_on, None::<&str>)?;
    let hide = CheckMenuItem::with_id(app, "hide", "Hide notch", true, false, key_for(app, "hide").as_deref())?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    // Portable mode never touches the Run registry: the entry is
    // shown disabled so the tray stays honest about why.
    let portable = portable::is_portable();
    let auto_on = !portable && app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(app, "autostart", "Start with Windows", !portable, auto_on, None::<&str>)?;
    let about = MenuItem::with_id(app, "about", "About Paranoia", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Exit", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    // Menu items have no visibility toggle: build the menu with or
    // without the export entry, and rebuild it when Developer mode flips.
    let menu = if export::developer_mode(app) {
        Menu::with_items(app, &[&ask, &translate, &ocr, &snip, &shot, &minimize, &hide, &sep1, &settings, &autostart, &about, &sep2, &quit])?
    } else {
        Menu::with_items(app, &[&ask, &translate, &ocr, &snip, &minimize, &hide, &sep1, &settings, &autostart, &about, &sep2, &quit])?
    };
    let autostart_item = autostart.clone();
    let hide_item = hide.clone();
    // Keep the check mark in step when the hotkey or the panel shows/hides the notch.
    let hide_sync = hide.clone();
    app.listen_any("notch-hidden", move |e| {
        let _ = hide_sync.set_checked(e.payload() == "true");
    });
    // Same sync for Minimize: panel button / Settings toggle emit this.
    let minimize_sync = minimize.clone();
    app.listen_any("minimized-changed", move |e| {
        let _ = minimize_sync.set_checked(e.payload() == "true");
    });
    // And for Start with Windows when toggled from Settings (the tray's own
    // toggle emits this too; setting the same state again is harmless).
    let (m_ask, m_translate, m_ocr, m_snip, m_shot, m_min, m_hide, m_sep1, m_settings, m_auto, m_about, m_sep2, m_quit) =
        (ask.clone(), translate.clone(), ocr.clone(), snip.clone(), shot.clone(), minimize.clone(), hide.clone(), sep1.clone(), settings.clone(), autostart.clone(), about.clone(), sep2.clone(), quit.clone());
    let menu_app = app.clone();
    app.listen_any("kv-changed", move |e| {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(e.payload()) {
            if v.get("key").and_then(|k| k.as_str()) == Some("settings") {
                let on = v.get("value").and_then(|s| s.get("developerMode")).and_then(|d| d.as_bool()).unwrap_or(false);
                let menu = if on {
                    Menu::with_items(&menu_app, &[&m_ask, &m_translate, &m_ocr, &m_snip, &m_shot, &m_min, &m_hide, &m_sep1, &m_settings, &m_auto, &m_about, &m_sep2, &m_quit])
                } else {
                    Menu::with_items(&menu_app, &[&m_ask, &m_translate, &m_ocr, &m_snip, &m_min, &m_hide, &m_sep1, &m_settings, &m_auto, &m_about, &m_sep2, &m_quit])
                };
                if let (Some(tray), Ok(menu)) = (menu_app.tray_by_id("main"), menu) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
        }
    });
    let autostart_sync = autostart.clone();
    app.listen_any("autostart-changed", move |e| {
        let _ = autostart_sync.set_checked(e.payload() == "true");
    });

    TrayIconBuilder::with_id("main")
        .icon(tray_icon())
        .tooltip("Paranoia")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, ev| match ev.id().as_ref() {
            "ask" => toggle_ask(app, "ask"),
            "translate" => toggle_ask(app, "translate"),
            "ocr" => ocr::begin(app),
            "snip" => ocr::begin_snip(app),
            "shot" => export::export_peek(app),
            "minimize" => {
                // Frontend owns settings.minimized; ask it to flip and it
                // emits minimized-changed back to sync the check mark.
                let _ = app.emit_to("notch", "toggle-minimized", ());
            }
            "about" => sys::open_about(app),
            "hide" => {
                let h = notch::toggle_hidden(app);
                let _ = hide_item.set_checked(h);
            }
            "settings" => sys::open_settings(app, None),
            "autostart" => {
                if portable::is_portable() {
                    return;
                }
                let al = app.autolaunch();
                let on = al.is_enabled().unwrap_or(false);
                let _ = if on { al.disable() } else { al.enable() };
                let _ = autostart_item.set_checked(al.is_enabled().unwrap_or(!on));
                let _ = app.emit("autostart-changed", al.is_enabled().unwrap_or(!on));
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                notch::open_panel(tray.app_handle(), "home");
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // ShellGuard re-invokes this exe; that process never starts Tauri.
    if guard::maybe_run_guard() {
        return;
    }
    portable::wait_after_pid();
    crash::init_early();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            sys::open_settings(app, None);
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, sc, ev| {
                    if ev.state != ShortcutState::Pressed {
                        return;
                    }
                    // Dispatch by the live mapping, so combos changed in
                    // Settings (set_shortcuts) take effect without a restart.
                    let action = {
                        let Some(st) = app.try_state::<ShortcutMap>() else { return };
                        let Ok(map) = st.0.lock() else { return };
                        map.iter().find(|(s, _)| s == sc).map(|(_, a)| a.clone())
                    };
                    match action.as_deref() {
                        Some("ask") => toggle_ask(app, "toggle"),
                        Some("ocr") => ocr::begin(app),
                        Some("snip") => ocr::begin_snip(app),
                        Some("clipboard") => notch::open_panel(app, "clipboard"),
                        Some("panel") => notch::open_panel(app, "home"),
                        Some("hide") => {
                            notch::toggle_hidden(app);
                        }
                        Some("mic") => sysmon::mic_toggle(app),
                        Some("mute") => sysmon::output_toggle(app),
                        Some("shelf") => notch::open_panel(app, "shelf"),
                        Some("calendar") => notch::open_panel(app, "calendar"),
                        Some("tasks") => notch::open_panel(app, "tasks"),
                        Some("export") => export::export_peek(app),
                        Some("command") => { notch::record_paste_target(app); toggle_ask(app, "command-toggle"); }
                        Some("guard") => guard::toggle(app),
                        _ => {}
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--autostart"])))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(notch::NotchState::default())
        .manage(Hotkeys::default())
        .manage(ShortcutMap::default())
        .manage(media::MediaCtl::default())
        .manage(ocr::OcrState::default())
        .manage(alarm::AlarmState::default())
        .manage(awake::Awake::default())
        .manage(radio::Radios::default())
        .manage(filecard::FileCards::default())
        .setup(move |app| {
            crash::init(portable::data_dir(app.handle()));
            if portable::is_portable() {
                // Create data/clipboard and probe writability: a
                // read-only portable folder must say so instead of
                // failing every save quietly.
                if !portable::ensure_writable(app.handle()) {
                    crash::warn("Portable folder is read-only: settings and clipboard history cannot be saved. Move Paranoia to a writable folder.");
                }
            }
            let handle = app.handle().clone();
            // A killed ShellGuard leaves the taskbar hidden; put it
            // back before anything else touches the desktop.
            guard::sweep_stale(&handle);
            app.manage(kv::Kv::load(&handle));
            // Keep awake boots Off; only the preferred duration persists.
            awake::start(
                handle.clone(),
                &app.state::<awake::Awake>(),
                awake::preferred_minutes(&app.state::<kv::Kv>()),
            );
            if let Some(s) = app.state::<kv::Kv>().get("settings") {
                sysmon::set_overlay_gates(&s);
                // Off by default: this spawns no thread unless the
                // user turned screenshot/download cards on.
                filecard::apply_settings(&handle, &s);
            }
            app.manage(clip::ClipStore::load(&handle));

            // The notch: transparent, click-through until the pointer reaches the pill.
            let notch = portable::apply(WebviewWindowBuilder::new(app, "notch", WebviewUrl::App("index.html".into()))
                .title("Paranoia")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                // Built visible (offscreen) so wry registers its WebView2
                // child drop targets at creation; visible(false) left Shelf
                // drag-enter never firing. place() moves it on screen next.
                .visible(true)
                .position(-10000.0, -10000.0)
                .focused(false)
                .focusable(false)
                .drag_and_drop(true)
                .inner_size(notch::NOTCH_W, notch::NOTCH_H))
                .build()?;
            notch::make_tool_window(&notch);
            // Browsing clicks never steal foreground; text entry lifts it.
            notch::set_no_activate(&notch, true);
            notch::set_click_through(&notch, true);
            {
                let state = app.state::<notch::NotchState>();
                let hide_fs = app
                    .state::<kv::Kv>()
                    .get("settings")
                    .and_then(|s| s.get("hideFullscreen").and_then(|v| v.as_bool()))
                    .unwrap_or(true);
                if let Ok(mut st) = state.0.lock() {
                    notch_init(&mut st, hide_fs);
                    let peek = app
                        .state::<kv::Kv>()
                        .get("settings")
                        .and_then(|s| s.get("peekKey").and_then(|v| v.as_str().map(String::from)))
                        .unwrap_or_default();
                    st.set_peek_key(notch::PeekKey::parse(&peek));
                    // Monitor pick from Settings ("" = primary). place()
                    // falls back to primary if it is not connected.
                    let monitor = app
                        .state::<kv::Kv>()
                        .get("settings")
                        .and_then(|s| s.get("monitor").and_then(|v| v.as_str().map(String::from)))
                        .unwrap_or_default();
                    st.set_monitor(monitor);
                    let scale = app
                        .state::<kv::Kv>()
                        .get("settings")
                        .and_then(|s| s.get("notchScale").and_then(|v| v.as_f64()))
                        .unwrap_or(100.0);
                    st.set_scale(scale / 100.0);
                };
            }
            {
                let state = app.state::<notch::NotchState>();
                let (picked, scale, pill_bottom) = state
                    .0
                    .lock()
                    .map(|st| (st.monitor().to_string(), st.scale(), st.pill_bottom()))
                    .unwrap_or_else(|_| (String::new(), 1.0, 0.0));
                notch::place(&notch, &picked, false, scale, pill_bottom);
            }
            notch::show_no_activate(&notch);

            // Dock alpha window: created hidden; shown only when the
            // user turns Dock on (Settings > Dock). Guard hides the
            // taskbar in step via dock::apply.
            let dock_win = portable::apply(WebviewWindowBuilder::new(app, "dock", WebviewUrl::App("index.html".into()))
                .title("Paranoia Dock")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .focused(false)
                .focusable(false)
                .inner_size(dock::DOCK_W, dock::DOCK_H))
                .build()?;
            notch::make_tool_window(&dock_win);
            notch::set_no_activate(&dock_win, true);
            // Re-place the Dock on DPI/scale changes too, not just
            // the notch: stale coordinates clipped it off-screen.
            {
                let dw = dock_win.clone();
                dock_win.on_window_event(move |e| {
                    if matches!(e, tauri::WindowEvent::ScaleFactorChanged { .. })
                        && dw.is_visible().unwrap_or(false)
                    {
                        dock::place(&dw);
                    }
                });
            }
            {
                let enabled = app.state::<kv::Kv>().get("settings")
                    .and_then(|s| s.get("dockEnabled").and_then(|v| v.as_bool()))
                    .unwrap_or(false);
                if enabled {
                    dock::apply(&handle, true);
                }
            }
            // Re-center when the display layout or scaling changes.
            let n2 = notch.clone();
            let h2 = handle.clone();
            notch.on_window_event(move |e| match e {
                tauri::WindowEvent::ScaleFactorChanged { .. } => {
                    let state = h2.state::<notch::NotchState>();
                    let (picked, open, scale, pill_bottom) = state
                        .0
                        .lock()
                        .map(|st| (st.monitor().to_string(), st.expanded(), st.scale(), st.pill_bottom()))
                        .unwrap_or_else(|_| (String::new(), false, 1.0, 0.0));
                    notch::place(&n2, &picked, open, scale, pill_bottom);
                }
                // Shelf drops saved here only; the JS onDragDropEvent
                // handler gets the same drop but must not save/flash.
                tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Enter { .. })
                | tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Over { .. }) => {
                    shelf::on_drag_over(&h2)
                }
                tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
                    shelf::on_drop(&h2, paths.clone())
                }
                tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Leave) => {
                    shelf::on_drag_leave(&h2)
                }
                _ => {}
            });

            // Ask Paranoia window: lazy (see toggle_ask), not created here.

            // Register each hotkey: the custom combo from settings.shortcuts
            // when present, otherwise (or when invalid/taken) the default,
            // then the old fallbacks. Must run before build_tray so the tray
            // labels show the active combos.
            let mut requested: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for (action, _default) in SHORTCUT_ACTIONS {
                let custom = app.state::<kv::Kv>().get("settings").and_then(|s| {
                    s.get("shortcuts")
                        .and_then(|sc| sc.get(action))
                        .and_then(|v| v.as_str().map(String::from))
                });
                if let Some(combo) = custom {
                    requested.insert(action.to_string(), combo);
                }
            }
            register_shortcuts(&handle, &requested, None);

            // One-time defaults migration: turn these on once after update,
            // later user choices are never overridden.
            {
                let kv = app.state::<kv::Kv>();
                if kv.get("defaultsV2").is_none() {
                    let mut settings = kv.get("settings").and_then(|v| v.as_object().cloned()).unwrap_or_default();
                    for k in ["autoUpdateCheck", "spotlight"] {
                        settings.insert(k.into(), serde_json::Value::Bool(true));
                    }
                    let mut idle = settings.get("idleRotation").and_then(|v| v.as_object().cloned()).unwrap_or_default();
                    idle.insert("enabled".into(), serde_json::Value::Bool(true));
                    settings.insert("idleRotation".into(), serde_json::Value::Object(idle));
                    kv.set_and_emit(&handle, "settings", serde_json::Value::Object(settings));
                    let saved = true;
                    // Portable: never write the Run registry key.
                    let auto = portable::is_portable()
                        || handle.autolaunch().is_enabled().unwrap_or(false)
                        || handle.autolaunch().enable().is_ok();
                    if saved && auto {
                        let _ = kv.set("defaultsV2", serde_json::Value::Bool(true));
                        let _ = kv.set("autostartInitialized", serde_json::Value::Bool(true));
                    }
                }
            }

            // Minimalist is opt-in only: an earlier defaults pass forced
            // it on, so turn it back off once for those installs. The
            // user can enable it themselves in Settings > Appearance.
            {
                let kv = app.state::<kv::Kv>();
                if kv.get("defaultsV3").is_none() {
                    if kv.get("defaultsV2").is_some() {
                        let mut settings = kv.get("settings").and_then(|v| v.as_object().cloned()).unwrap_or_default();
                        settings.insert("minimal".into(), serde_json::Value::Bool(false));
                        kv.set_and_emit(&handle, "settings", serde_json::Value::Object(settings));
                    }
                    let _ = kv.set("defaultsV3", serde_json::Value::Bool(true));
                }
            }

            // Notification mirroring is opt-in (README/PRIVACY), but
            // the defaultsV2 pass forced it on and could re-force it
            // on every launch while autostart kept failing. Turn it
            // back off once for those installs; the user can enable
            // it themselves in Settings > General.
            {
                let kv = app.state::<kv::Kv>();
                if kv.get("defaultsV4").is_none() {
                    if kv.get("defaultsV2").is_some() {
                        let mut settings = kv.get("settings").and_then(|v| v.as_object().cloned()).unwrap_or_default();
                        settings.insert("winNotifications".into(), serde_json::Value::Bool(false));
                        kv.set_and_emit(&handle, "settings", serde_json::Value::Object(settings));
                    }
                    let _ = kv.set("defaultsV4", serde_json::Value::Bool(true));
                }
            }

            // Start with Windows by default on first install, so Paranoia is
            // just there every day. Runs once: the flag is persisted, so if
            // the user later turns it off (tray or Settings) it is never
            // re-enabled. Existing installs (already onboarded) keep
            // whatever they chose; they only get the flag. Must run before
            // build_tray so the tray check mark shows the real state.
            {
                let kv = app.state::<kv::Kv>();
                if kv.get("autostartInitialized").is_none() {
                    let first_install = kv.get("onboarded").is_none();
                    let al = handle.autolaunch();
                    // Portable folder: no registry write, ever. The flag
                    // still lands so this never retries.
                    let done = portable::is_portable()
                        || !first_install
                        || al.is_enabled().unwrap_or(false)
                        || al.enable().is_ok();
                    if done {
                        let _ = kv.set("autostartInitialized", serde_json::Value::Bool(true));
                    }
                }
            }

            build_tray(&handle)?;

            notch::start_poller(handle.clone());
            // System events: layout/wake re-place the notch, foreground
            // triggers an instant fullscreen recheck. The frontend
            // monitor re-send and 1s poll stay as fallbacks until the
            // event path is screen-proven.
            {
                let h = handle.clone();
                sysevents::start(move |ev| {
                    use sysevents::SysEvent::*;
                    match ev {
                        Foreground => {
                            notch::request_fs_recheck();
                            // Instant smart-hide, not up to 2s late.
                            dock::refresh_smart_hide(&h);
                        }
                        PowerGate(gated) => {
                            // Runtime overlay only; stored motion untouched.
                            let _ = h.emit("power-gate", gated);
                            if !gated && !notch::is_hidden(&h) {
                                if let Some(win) = h.get_webview_window("notch") {
                                    // Fresh glass frame on return.
                                    notch::show_no_activate(&win);
                                }
                            }
                        }
                        Layout | Wake | ShellRestart => {
                            let state = h.state::<notch::NotchState>();
                            let info = state.0.lock().ok().and_then(|st| {
                                (!st.dragging()).then(|| (st.monitor().to_string(), st.expanded(), st.scale(), st.pill_bottom()))
                            });
                            if let (Some((picked, open, scale, pill_bottom)), Some(win)) =
                                (info, h.get_webview_window("notch"))
                            {
                                notch::place(&win, &picked, open, scale, pill_bottom);
                                if matches!(ev, Wake) && !notch::is_hidden(&h) {
                                    // Fresh glass frame after sleep.
                                    notch::show_no_activate(&win);
                                }
                            }
                            notch::request_fs_recheck();
                            // Dock re-place + re-raise on layout,
                            // wake and Explorer restart (the
                            // recreated taskbar can cover it).
                            if let Some(dw) = h.get_webview_window("dock") {
                                if dw.is_visible().unwrap_or(false) {
                                    dock::place(&dw);
                                    notch::show_no_activate(&dw);
                                }
                            }
                        }
                    }
                });
            }
            // Radio worker parks on its channel; it asks Windows for
            // nothing until the Tools tab first opens.
            radio::start(handle.clone(), &app.state::<radio::Radios>());
            media::start(handle.clone());
            sysmon::start(handle.clone());
            clip::start(handle.clone());

            // First run: open Settings so people can add a Gemini key and a location.
            let first = app.state::<kv::Kv>().get("onboarded").is_none();
            let autostarted = std::env::args().any(|a| a == "--autostart");
            if first && !autostarted {
                sys::open_settings(&handle, Some("welcome"));
            }
            // Setup finished: after 30s alive this build is proven,
            // and the portable fallback exe can be dropped.
            portable::mark_healthy();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            portable::portable_mode,
            portable::portable_writable,
            portable::portable_update_apply,
            kv::kv_get,
            kv::kv_set,
            kv::kv_patch,
            sysevents::power_gate_get,
            awake::keep_awake_get,
            awake::keep_awake_on,
            awake::keep_awake_off,
            radio::radio_refresh,
            radio::radio_set,
            notch::notch_set_rects,
            notch::notch_set_glass,
            notch::notch_set_glass_look,
            notch::notch_glass_capture_mode,
            export::notch_export_png,
            notch::notch_set_pinned,
            notch::notch_set_dragging,
            notch::notch_set_hold,
            notch::notch_set_hide_fullscreen,
            notch::notch_collapse,
            notch::notch_expand,
            notch::notch_set_peek_key,
            notch::notch_list_monitors,
            notch::notch_set_monitor,
            media::media_get,
            media::media_control,
            media::media_select,
            media::media_set_follow,
            media::media_set_spotify_only,
            sysmon::volume_get,
            sysmon::volume_set,
            sysmon::volume_set_mute,
            sysmon::mic_get,
            sysmon::mic_set_mute,
            sysmon::audio_outputs,
            sysmon::audio_output_set,
            clip::clip_list,
            clip::clip_safe_list,
            clip::clip_image_data,
            clip::clip_copy,
            clip::clip_paste,
            clip::clip_delete,
            clip::clip_pin,
            clip::clip_clear,
            clip::copy_text,
            clip::paste_text,
            ocr::ocr_start,
            ocr::ocr_image,
            ocr::ocr_cancel,
            ocr::ocr_recognize,
            ocr::ocr_languages,
            ocr::snip_start,
            ocr::snip_finish,
            sys::battery,
            winnotify::win_notifications_status,
            winnotify::win_notifications_recent,
            winnotify::win_notifications_remove,
            sys::geolocate,
            sys::open_path,
            sys::reveal_path,
            sys::open_url,
            sys::copy_files,
            shelf::shelf_add_files,
            shelf::shelf_meta,
            filecard::file_card_open,
            filecard::file_card_reveal,
            filecard::file_card_copy,
            sys::show_settings,
            sys::quit,
            ask_open,
            command_run,
            hotkeys,
            set_shortcuts,
            ask_hide,
            alarm::alarm_ring,
            alarm::alarm_info,
            alarm::alarm_silence,
            alarm::alarm_stop,
            dock::dock_apply,
            dock::dock_recent,
            dock::dock_state,
            dock::dock_icons,
            dock::dock_focus,
            dock::dock_launch,
            dock::dock_start,
            dock::dock_trash,
            dock::dock_tray_reveal,
            dock::dock_taskbar_pins,
            dock::dock_agents,
            dock::dock_preview,
            dock::dock_open_settings,
            guard::guard_restore_wait,
            dock::dock_edit_state,
            dock::dock_hit_rects,
            kv::settings_list_op,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Paranoia")
        .run(|app, event| {
            // Closing Settings must not quit: Paranoia lives in the tray until "Exit".
            if let RunEvent::ExitRequested { ref api, code, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            if let RunEvent::Exit = event {
                dock::guard_wanted_off(app);
                guard::signal_own_restore();
                awake::stop(&app.state::<awake::Awake>());
                radio::stop(&app.state::<radio::Radios>());
                filecard::stop(&app.state::<filecard::FileCards>());
                sysevents::stop();
                clip::stop();
                media::stop(app);
                sysmon::stop();
            }
        });
}

fn notch_init(st: &mut notch::Inner, hide_fs: bool) {
    st.set_hide_fullscreen(hide_fs);
}
