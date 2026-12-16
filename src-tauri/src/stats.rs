//! Game performance overlay: detects a foreground game and, only while the
//! overlay is on screen, reads CPU / GPU / RAM / temperature.
//!
//! Detection is heuristic, in order of strength:
//!   1. Known game executable, or an install path under a game library
//!      (Steam / Epic / Riot / Xbox / GOG / EA / Ubisoft), foreground.
//!   2. SHQueryUserNotificationState reporting a D3D full-screen app.
//!   3. A foreground window covering the whole primary monitor that is not
//!      maximized (borderless / exclusive full screen).
//! Browsers, office apps, media players, launchers, chat and similar are
//! excluded by executable name, so a full-screen video or slideshow never
//! counts. A false positive only ever shows a dismissible prompt.
//!
//! No FPS: measuring another app's frame rate honestly needs a
//! PresentMon-style hook into the game, which Paranoia does not ship.

use serde::{Deserialize, Serialize};
use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, RECT},
        Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
            MONITOR_DEFAULTTOPRIMARY,
        },
        System::{
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                GetSystemTimes, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN},
            WindowsAndMessaging::{
                GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
                IsIconic, IsWindowVisible, IsZoomed,
            },
        },
    },
};

// ------------------------------------------------------------------ state

#[derive(Default)]
struct State {
    enabled: bool,
    // (identity "pid:creation-time", exe base name). Pid alone can be
    // reused by an unrelated process after the game exits.
    game: Option<(String, String)>,
    dismissed: Option<String>, // identity the user said "No thanks" to
}

static STATE: Mutex<State> = Mutex::new(State { enabled: false, game: None, dismissed: None });

/// While a game the user has not dismissed is in front, the notch must stay
/// visible over it (prompt / overlay), so the hide-in-full-screen rule in
/// notch.rs is suppressed.
pub fn suppress_fullscreen_hide() -> bool {
    let st = STATE.lock().unwrap();
    st.enabled && matches!(&st.game, Some((id, _)) if st.dismissed.as_deref() != Some(id.as_str()))
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GameEvent {
    pub active: bool,
    pub id: String,
    pub name: String,
}

/// Returns the current game when enabling, so a game already in front is
/// picked up at once instead of waiting for the next change event.
#[tauri::command]
pub fn stats_set_enabled(enabled: bool) -> Option<GameEvent> {
    if !enabled {
        let mut st = STATE.lock().unwrap();
        st.enabled = false;
        st.game = None;
        st.dismissed = None;
        return None;
    }
    let game = detect_game();
    let mut st = STATE.lock().unwrap();
    st.enabled = true;
    st.game = game.clone();
    game.map(|(id, name)| GameEvent { active: true, id, name })
}

#[tauri::command]
pub fn stats_set_dismissed(id: Option<String>) {
    STATE.lock().unwrap().dismissed = id;
}

/// Poll the foreground window while enabled; emit only on change, so an
/// alt-tab away and back to the same pid is one inactive + one active.
pub fn start(app: AppHandle) {
    thread::spawn(move || {
        let mut last: Option<String> = None;
        let mut hold = 0u8;
        loop {
            thread::sleep(Duration::from_millis(1500));
            let enabled = STATE.lock().unwrap().enabled;
            let mut game = if enabled { detect_game() } else { None };
            // Hold through brief shell/self foreground (Alt-Tab UI, Game
            // Bar, clicking the prompt itself) so the strip does not
            // flicker and the prompt cannot unmount under its own click.
            if game.is_none() && enabled && last.is_some() && foreground_is_hold() && hold < 3 {
                hold += 1;
                game = STATE.lock().unwrap().game.clone();
            } else if game.is_some() {
                hold = 0;
            }
            let pid = game.as_ref().map(|(p, _)| p.clone());
            {
                let mut st = STATE.lock().unwrap();
                st.game = game.clone();
            }
            if pid != last {
                last = pid;
                let _ = app.emit_to(
                    "notch",
                    "stats-game",
                    GameEvent {
                        active: game.is_some(),
                        id: pid.unwrap_or_default(),
                        name: game.map(|(_, n)| n).unwrap_or_default(),
                    },
                );
            }
        }
    });
}

// -------------------------------------------------------------- detection

/// Executables that are never a game, even full screen (video, slides,
/// launchers, chat, remote play...). Lowercase, no ".exe".
const NOT_GAMES: &[&str] = &[
    "chrome", "msedge", "firefox", "brave", "opera", "opera_gx", "vivaldi", "arc",
    "explorer", "code", "cursor", "devenv", "rider64", "idea64", "obs64", "obs32",
    "vlc", "mpv", "potplayer64", "potplayermini64", "wmplayer", "microsoft.media.player",
    "powerpnt", "winword", "excel", "outlook", "onenote", "teams", "ms-teams", "zoom",
    "discord", "spotify", "telegram", "whatsapp", "slack", "signal", "skype", "webex",
    "steam", "steamwebhelper", "epicgameslauncher", "riotclientservices", "riotclientux",
    "battle.net", "eaapp", "eadesktop", "ubisoftconnect", "galaxyclient", "leagueclient",
    "notepad", "notepad++", "windowsterminal", "wt", "powershell", "pwsh", "cmd", "conhost",
    "searchhost", "startmenuexperiencehost", "shellexperiencehost", "textinputhost",
    "applicationframehost", "systemsettings", "taskmgr", "snippingtool", "photos",
    "microsoft.photos", "paint", "mspaint", "acrobat", "acrord32", "sumatrapdf",
    "foxitreader", "thunderbird", "vmware", "virtualbox", "parsec", "moonlight",
    "blender", "wallpaper32", "wallpaper64", "photoshop", "illustrator", "afterfx",
    "premiere pro", "capcut", "figma", "streamlabs obs", "xsplit.core", "unity", "godot",
];

/// Known game executables (windowed counts too). Lowercase, no ".exe".
const GAMES: &[&str] = &[
    "valorant", "valorant-win64-shipping", "league of legends", "cs2", "csgo",
    "overwatch", "r5apex", "fortniteclient-win64-shipping", "rocketleague", "deadlock",
    "dota2", "tslgame", "gta5", "rdr2", "eldenring", "minecraft", "minecraft.windows",
    "rainbow6", "rainbowsix", "destiny2", "warframe.x64", "pathofexile", "pathofexile2",
    "diablo iv", "wow", "wowclassic", "ffxiv_dx11", "genshinimpact", "starrail",
    "zenlesszonezero", "wutheringwaves", "marvel-win64-shipping", "helldivers2",
    "baldursgate3", "bg3", "cyberpunk2077", "witcher3", "skyrimse", "fallout4",
    "terraria", "stardew valley", "robloxplayerbeta", "haloinfinite", "seaofthieves",
    "rustclient", "dayz", "escapefromtarkov", "huntgame", "deadbydaylight-win64-shipping",
    "phasmophobia", "lethal company", "modernwarfare", "cod", "apex_legends",
];

/// Install-path fragments that mark a game library.
const GAME_PATHS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\gog galaxy\\games\\",
    "\\origin games\\",
    "\\ea games\\",
    "\\ubisoft game launcher\\games\\",
];

pub(crate) fn process_path(pid: u32) -> Option<String> {
    process_path_and_creation(pid).map(|(p, _)| p)
}

fn process_path_and_creation(pid: u32) -> Option<(String, u64)> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let (mut creation, mut exit, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let _ = windows::Win32::System::Threading::GetProcessTimes(
            handle, &mut creation, &mut exit, &mut kernel, &mut user,
        );
        let _ = CloseHandle(handle);
        ok.ok()?;
        Some((String::from_utf16_lossy(&buf[..len as usize]), ft(&creation)))
    }
}

/// Foreground is Paranoia itself or a shell surface (Alt-Tab, Start, tray):
/// a transition, not "the game closed".
fn foreground_is_hold() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return true;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return true;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                | "MultitaskingViewFrame" | "XamlExplorerHostIslandWindow"
        )
    }
}

/// True when the window covers the whole primary monitor (borderless or
/// exclusive full screen). Maximized windows do not count.
fn covers_primary_monitor(fg: HWND) -> bool {
    unsafe {
        if IsZoomed(fg).as_bool() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if mon != MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY) {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left + 2 && r.top <= m.top + 2 && r.right >= m.right - 2 && r.bottom >= m.bottom - 2
    }
}

fn on_primary_monitor(fg: HWND) -> bool {
    unsafe {
        MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
            == MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY)
    }
}

fn detect_game() -> Option<(String, String)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return None;
        }
        // The pill lives on the primary monitor; a game elsewhere would put
        // the prompt and strip on the wrong screen.
        if !on_primary_monitor(fg) {
            return None;
        }
        let (path, creation) = process_path_and_creation(pid)?;
        let identity = format!("{pid}:{creation}");
        let lower = path.to_lowercase();
        let exe = lower
            .rsplit('\\')
            .next()
            .unwrap_or("")
            .strip_suffix(".exe")
            .unwrap_or("")
            .to_string();
        if exe.is_empty()
            || NOT_GAMES.contains(&exe.as_str())
            || ["launcher", "updater", "crashhandler", "crashpad", "setup", "unins"]
                .iter()
                .any(|p| exe.contains(p))
        {
            return None;
        }
        let known_exe = GAMES.contains(&exe.as_str())
            // Minecraft Java runs under javaw; only with a Minecraft path.
            || (exe == "javaw" && lower.contains("minecraft"));
        // A library path alone also matches small tools/launchers shipped
        // with games, so those must at least look like a game window.
        let in_library = GAME_PATHS.iter().any(|p| lower.contains(p));
        let mut wr = RECT::default();
        let big_window = GetWindowRect(fg, &mut wr).is_ok()
            && wr.right - wr.left >= 800
            && wr.bottom - wr.top >= 450;
        if known_exe || (in_library && big_window) {
            return Some((identity, exe));
        }
        let d3d_fullscreen = {
            let mut state = QUNS_RUNNING_D3D_FULL_SCREEN;
            SHQueryUserNotificationState(&mut state).is_ok()
                && state.0 == QUNS_RUNNING_D3D_FULL_SCREEN.0
        };
        // QUNS is global, so bind it to this window actually filling the
        // primary monitor; rect-cover alone is the borderless case.
        if covers_primary_monitor(fg) || (d3d_fullscreen && covers_primary_monitor(fg)) {
            return Some((identity, exe));
        }
        None
    }
}

// ------------------------------------------------------------------- data

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub cpu: f64,               // percent, all cores
    pub gpu: Option<f64>,       // percent, None when the counter is unavailable
    pub ram: f64,               // percent used
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub temp: Option<f64>,      // Celsius, None when Windows exposes no thermal zone
}

fn ft(f: &FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

static LAST_CPU: Mutex<Option<(u64, u64, u64)>> = Mutex::new(None);

fn cpu_percent() -> f64 {
    unsafe {
        let (mut idle, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
            return 0.0;
        }
        let cur = (ft(&idle), ft(&kernel), ft(&user));
        let mut last = LAST_CPU.lock().unwrap();
        let pct = match *last {
            Some((i, k, u)) => {
                let total = (cur.1 - k) + (cur.2 - u);
                if total == 0 {
                    0.0
                } else {
                    100.0 * (1.0 - (cur.0 - i) as f64 / total as f64)
                }
            }
            None => 0.0,
        };
        *last = Some(cur);
        pct.clamp(0.0, 100.0)
    }
}

fn ram() -> (f64, f64, f64) {
    unsafe {
        let mut m = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut m).is_err() {
            return (0.0, 0.0, 0.0);
        }
        let gb = 1024.0 * 1024.0 * 1024.0;
        (
            m.dwMemoryLoad as f64,
            (m.ullTotalPhys - m.ullAvailPhys) as f64 / gb,
            m.ullTotalPhys as f64 / gb,
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GpuEngine {
    utilization_percentage: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ThermalZone {
    current_temperature: u32, // tenths of a Kelvin
}

// WMI queries are not free and stats_get runs on the command thread, so GPU
// is cached 2s and temperature 5s; CPU/RAM are cheap Win32 calls, always fresh.
static GPU_CACHE: Mutex<Option<(Instant, Option<f64>)>> = Mutex::new(None);
static TEMP_CACHE: Mutex<Option<(Instant, Option<f64>)>> = Mutex::new(None);

fn gpu_percent() -> Option<f64> {
    {
        let cache = GPU_CACHE.lock().unwrap();
        if let Some((at, g)) = *cache {
            if at.elapsed() < Duration::from_secs(2) {
                return g;
            }
        }
    }
    let mut gpu = None;
    if let Ok(com) = wmi::COMLibrary::new() {
        if let Ok(conn) = wmi::WMIConnection::new(com) {
            if let Ok(rows) = conn.raw_query::<GpuEngine>(
                "SELECT UtilizationPercentage FROM Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine",
            ) {
                if !rows.is_empty() {
                    // Sum of per-engine use, capped: engines overlap, so the
                    // raw sum can pass 100 on busy cards.
                    gpu = Some((rows.iter().map(|r| r.utilization_percentage).sum::<u32>() as f64).min(100.0));
                }
            }
        }
    }
    *GPU_CACHE.lock().unwrap() = Some((Instant::now(), gpu));
    gpu
}

/// Windows thermal zone temperature. This is the firmware zone Windows
/// exposes (on many laptops it tracks the CPU/GPU area); there is no
/// vendor-neutral GPU sensor API, so when no zone is exposed — most
/// desktops — the UI hides the temperature instead of inventing one.
fn temp_celsius() -> Option<f64> {
    {
        let cache = TEMP_CACHE.lock().unwrap();
        if let Some((at, t)) = *cache {
            if at.elapsed() < Duration::from_secs(5) {
                return t;
            }
        }
    }
    let mut temp = None;
    if let Ok(com) = wmi::COMLibrary::new() {
        if let Ok(conn) = wmi::WMIConnection::with_namespace_path("root\\WMI", com) {
            if let Ok(rows) = conn.raw_query::<ThermalZone>(
                "SELECT CurrentTemperature FROM MSAcpi_ThermalZoneTemperature",
            ) {
                temp = rows
                    .iter()
                    .map(|r| r.current_temperature as f64 / 10.0 - 273.15)
                    .filter(|c| (30.0..=110.0).contains(c))
                    .fold(None, |acc: Option<f64>, c| Some(acc.map_or(c, |a| a.max(c))));
            }
        }
    }
    *TEMP_CACHE.lock().unwrap() = Some((Instant::now(), temp));
    temp
}

#[tauri::command]
pub fn stats_get() -> Stats {
    let (ram_pct, ram_used_gb, ram_total_gb) = ram();
    Stats {
        cpu: cpu_percent(),
        gpu: gpu_percent(),
        ram: ram_pct,
        ram_used_gb,
        ram_total_gb,
        temp: temp_celsius(),
    }
}
