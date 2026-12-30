//! Now Playing through Windows System Media Transport Controls (SMTC).
//! Works with anything that publishes to SMTC: Spotify, Apple Music, browsers (YouTube), etc.

use base64::Engine;
use serde::Serialize;
use std::{
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use windows::{
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager_,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::DataReader,
    Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
};

#[derive(Serialize, Clone, PartialEq, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub selected: bool,
}

#[derive(Serialize, Clone, PartialEq, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub has: bool,
    pub session_id: String,
    pub sessions: Vec<SessionInfo>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub playback_rate: f64,
    pub can_seek: bool,
    /// Title is a "Playing in {app}" fallback, not a real track title.
    pub title_fallback: bool,
    pub cover_key: String,
    pub sampled_at: u64,
}

pub enum Cmd {
    Select(String),
    SetFollow(bool),
    SetSpotifyOnly(bool),
    Toggle,
    Play,
    Pause,
    Next,
    Prev,
    Seek(f64),
    /// OS event (session/playback/timeline changed): re-read now.
    Wake,
    Quit,
}

pub struct MediaCtl {
    pub tx: Mutex<Option<mpsc::SyncSender<Cmd>>>,
    pub last: Mutex<MediaState>,
    pub cover: Mutex<Option<String>>,
    /// App id the user picked in the session switcher ("" = none).
    pub selected: Mutex<String>,
    /// Follow whichever app is actually playing (default on).
    pub follow: Mutex<bool>,
    /// Minimalist mode: only Spotify sessions exist, others ignored.
    pub spotify_only: Mutex<bool>,
}

impl Default for MediaCtl {
    fn default() -> Self {
        MediaCtl { tx: Mutex::new(None), last: Mutex::new(MediaState::default()), cover: Mutex::new(None), selected: Mutex::new(String::new()), follow: Mutex::new(true), spotify_only: Mutex::new(false) }
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Current time as a WinRT DateTime (100 ns ticks since 1601-01-01).
fn now_ticks() -> i64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (d.as_nanos() / 100) as i64 + 116_444_736_000_000_000
}

fn friendly_app(aumid: &str) -> String {
    let a = aumid.to_lowercase();
    let name = if a.contains("spotify") {
        "Spotify"
    } else if a.contains("applemusic") || a.contains("apple music") || a.contains("itunes") {
        "Apple Music"
    } else if a.contains("chrome") {
        "Chrome"
    } else if a.contains("msedge") || a.contains("edge") {
        "Edge"
    } else if a.contains("firefox") {
        "Firefox"
    } else if a.contains("opera") {
        "Opera"
    } else if a.contains("brave") {
        "Brave"
    } else if a.contains("zunemusic") || a.contains("media player") {
        "Media Player"
    } else if a.contains("vlc") {
        "VLC"
    } else {
        ""
    };
    if name.is_empty() {
        aumid.trim_end_matches(".exe").split(['!', '\\', '_']).next().unwrap_or("").to_string()
    } else {
        name.to_string()
    }
}

/// Playback rate from GSMTC, normalized: invalid (0/negative/NaN/inf)
/// falls back to 1.0, absurd values clamp to 0.25..=4.0.
pub fn normalize_rate(rate: Option<f64>) -> f64 {
    match rate {
        Some(r) if r.is_finite() && r > 0.0 => r.clamp(0.25, 4.0),
        _ => 1.0,
    }
}

/// Whether a session is shown, and its display title. A playing session
/// with no title still shows as "Playing in {app}" (flagged so lyrics
/// lookup skips it); paused + title-less, or no app id, is a ghost.
pub fn session_title(title: &str, app: &str, app_id: &str, playing: bool) -> Option<(String, bool)> {
    if !title.is_empty() {
        Some((title.to_string(), false))
    } else if playing && !app_id.is_empty() && !app.is_empty() {
        Some((format!("Playing in {app}"), true))
    } else {
        None
    }
}

/// Backend seek guard: never seek a session that says position is off.
pub fn seek_allowed(can_seek: bool) -> bool { can_seek }

fn read_state(s: &Session) -> windows::core::Result<MediaState> {
    let props = s.TryGetMediaPropertiesAsync()?.join()?;
    let info = s.GetPlaybackInfo()?;
    let playing = info.PlaybackStatus()? == Status::Playing;
    let tl = s.GetTimelineProperties()?;
    let start = tl.StartTime()?.Duration as f64 / 1e7;
    let end = tl.EndTime()?.Duration as f64 / 1e7;
    let mut pos = tl.Position()?.Duration as f64 / 1e7 - start;
    let duration = (end - start).max(0.0);
    let playback_rate = normalize_rate(info.PlaybackRate().ok().and_then(|r| r.Value().ok()));
    let can_seek = info.Controls().and_then(|c| c.IsPlaybackPositionEnabled()).unwrap_or(true);
    if playing {
        let last = tl.LastUpdatedTime()?.UniversalTime;
        if last > 0 {
            let drift = (now_ticks() - last) as f64 / 1e7;
            if drift > 0.0 && drift < 6.0 * 3600.0 {
                pos += drift * playback_rate;
            }
        }
    }
    if duration > 0.0 {
        pos = pos.clamp(0.0, duration);
    }
    let title = props.Title()?.to_string();
    let artist = props.Artist()?.to_string();
    let album = props.AlbumTitle()?.to_string();
    let artist = if artist.is_empty() { props.AlbumArtist().map(|a| a.to_string()).unwrap_or_default() } else { artist };
    let session_id = s.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default();
    let app = friendly_app(&session_id);
    let (title, title_fallback) = session_title(&title, &app, &session_id, playing).unwrap_or_default();
    Ok(MediaState {
        has: !title.is_empty(),
        session_id,
        sessions: Vec::new(),
        cover_key: format!("{title}\u{1}{artist}\u{1}{album}"),
        title,
        artist,
        album,
        app,
        playing,
        position: pos.max(0.0),
        duration,
        playback_rate,
        can_seek,
        title_fallback,
        sampled_at: now_ms(),
    })
}

fn read_cover(s: &Session) -> Option<String> {
    let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let thumb = props.Thumbnail().ok()?;
    let stream = thumb.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()? as u32;
    if size == 0 || size > 8_000_000 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.join().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    let mime = if buf.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else { "image/jpeg" };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&buf)))
}

pub fn start(app: AppHandle) {
    // Bounded: a seek drag or a mashed Next key must not queue minutes of
    // stale commands behind the 500ms poll. Full queue drops the newest
    // seek (the next drag event supersedes it anyway).
    let (tx, rx) = mpsc::sync_channel::<Cmd>(32);
    let wake = tx.clone();
    if let Ok(mut t) = app.state::<MediaCtl>().tx.lock() {
        *t = Some(tx);
    }
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let manager = loop {
            match Manager_::RequestAsync().and_then(|op| op.join()) {
                Ok(m) => break m,
                Err(_) => thread::sleep(Duration::from_secs(3)),
            }
        };
        // Hybrid wake-ups: OS events re-read at once, polling is only the
        // relaxed fallback. Tokens are removed on Quit (see below).
        let poke = |w: &mpsc::SyncSender<Cmd>| {
            let w = w.clone();
            move || { let _ = w.try_send(Cmd::Wake); }
        };
        let (pa, pb) = (poke(&wake), poke(&wake));
        let tok_sessions = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| { pa(); Ok(()) })).ok();
        let tok_current = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| { pb(); Ok(()) })).ok();
        // (session id, session, playback token, media token, timeline token)
        let mut followed: Option<(String, Session, i64, i64, i64)> = None;
        let mut cover_key = String::new();
        let mut cover_tries = 0usize;
        let mut cover_done = false;
        let mut cover_prev: Option<String> = None;
        let mut cover_next = Instant::now();
        let mut last_emitted = MediaState::default();
        let mut poll_ms = 500u64;
        // Other sessions' title/artist for the switcher chips: fetching
        // media properties is a COM round trip per session, and doing it
        // every 500ms poll for apps that are not even shown was pure waste.
        // Cache by app id, refresh every ~4s or when the id set changes.
        let mut meta_cache: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
        let mut meta_age = 99u32;
        loop {
            // Commands/events wake us instantly; poll is a relaxed fallback:
            // playing 1s, paused/nothing 3s.
            let first = rx.recv_timeout(Duration::from_millis(poll_ms)).ok();
            // Drain whatever queued behind it and drop stale commands:
            // only the last Seek/Select/SetFollow in the batch still means
            // anything. Play/pause/next/prev keep their order and count.
            let mut cmds: Vec<Cmd> = Vec::new();
            if let Some(c) = first {
                cmds.push(c);
                while let Ok(c) = rx.try_recv() {
                    cmds.push(c);
                }
                let last_seek = cmds.iter().rposition(|c| matches!(c, Cmd::Seek(_)));
                let last_select = cmds.iter().rposition(|c| matches!(c, Cmd::Select(_)));
                let last_follow = cmds.iter().rposition(|c| matches!(c, Cmd::SetFollow(_)));
                let last_spotify = cmds.iter().rposition(|c| matches!(c, Cmd::SetSpotifyOnly(_)));
                let mut i = 0;
                cmds.retain(|c| {
                    let keep = match c {
                        Cmd::Seek(_) => Some(i) == last_seek,
                        Cmd::Select(_) => Some(i) == last_select,
                        Cmd::SetFollow(_) => Some(i) == last_follow,
                        Cmd::SetSpotifyOnly(_) => Some(i) == last_spotify,
                        _ => true,
                    };
                    i += 1;
                    keep
                });
            }
            if cmds.iter().any(|c| matches!(c, Cmd::Quit)) {
                if let Some(t) = tok_sessions { let _ = manager.RemoveSessionsChanged(t); }
                if let Some(t) = tok_current { let _ = manager.RemoveCurrentSessionChanged(t); }
                if let Some((_, sess, t1, t2, t3)) = followed.take() {
                    let _ = sess.RemovePlaybackInfoChanged(t1);
                    let _ = sess.RemoveMediaPropertiesChanged(t2);
                    let _ = sess.RemoveTimelinePropertiesChanged(t3);
                }
                return;
            }
            for c in &cmds {
                match c {
                    Cmd::Select(id) => {
                        if let Ok(mut s) = app.state::<MediaCtl>().selected.lock() { *s = id.clone(); }
                    }
                    Cmd::SetFollow(v) => {
                        if let Ok(mut f) = app.state::<MediaCtl>().follow.lock() { *f = *v; }
                    }
                    Cmd::SetSpotifyOnly(v) => {
                        if let Ok(mut f) = app.state::<MediaCtl>().spotify_only.lock() { *f = *v; }
                    }
                    _ => {}
                }
            }
            // Enumerate every SMTC session, deduped by app id (Chrome tabs share
            // one id; keep a playing one over a paused duplicate).
            // Playing cached beside each session: is_playing was re-asked
            // 3x per session per poll (dedup, pick, switcher list).
            let mut sessions: Vec<(String, Session, bool)> = Vec::new();
            if let Ok(list) = manager.GetSessions() {
                if let Ok(n) = list.Size() {
                    for i in 0..n {
                        let Ok(s) = list.GetAt(i) else { continue };
                        let id = s.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default();
                        if id.is_empty() { continue; }
                        let playing = s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).map(|st| st == Status::Playing).unwrap_or(false);
                        match sessions.iter().position(|(x, _, _)| *x == id) {
                            Some(idx) => {
                                if playing && !sessions[idx].2 { sessions[idx].1 = s; sessions[idx].2 = true; }
                            }
                            None => sessions.push((id, s, playing)),
                        }
                    }
                }
            }
            if app.state::<MediaCtl>().spotify_only.lock().map(|f| *f).unwrap_or(false) {
                sessions.retain(|(id, _, _)| id.to_lowercase().contains("spotify"));
            }
            let current_id = manager.GetCurrentSession().ok()
                .and_then(|s| s.SourceAppUserModelId().ok()).map(|a| a.to_string()).unwrap_or_default();
            let follow = app.state::<MediaCtl>().follow.lock().map(|f| *f).unwrap_or(true);
            let picked = app.state::<MediaCtl>().selected.lock().map(|s| s.clone()).unwrap_or_default();
            let is_playing = |t: &(String, Session, bool)| t.2;
            // Which session Paranoia shows and controls:
            // follow mode -> the playing one (prefer Windows' current session);
            // manual pick -> that app while it exists; else current / first.
            let picked_exists = sessions.iter().any(|(id, _, _)| *id == picked);
            let chosen_id = if follow {
                sessions.iter().find(|t| t.0 == current_id && is_playing(t))
                    .or_else(|| sessions.iter().find(|t| is_playing(t)))
                    .map(|t| t.0.clone())
                    .or_else(|| if picked_exists { Some(picked.clone()) } else { None })
                    .unwrap_or_else(|| current_id.clone())
            } else if picked_exists {
                picked.clone()
            } else {
                current_id.clone()
            };
            let session: Option<&Session> = sessions.iter().find(|(id, _, _)| *id == chosen_id)
                .or_else(|| sessions.first())
                .map(|(_, s, _)| s);

            // Follow the shown session's own events; re-register only when
            // the shown app changes, unregister the old one first.
            {
                let want_id = session.map(|_| chosen_id.clone()).unwrap_or_default();
                let have_id = followed.as_ref().map(|(id, ..)| id.clone()).unwrap_or_default();
                if want_id != have_id {
                    if let Some((_, sess, t1, t2, t3)) = followed.take() {
                        let _ = sess.RemovePlaybackInfoChanged(t1);
                        let _ = sess.RemoveMediaPropertiesChanged(t2);
                        let _ = sess.RemoveTimelinePropertiesChanged(t3);
                    }
                    if let Some(sess) = session {
                        let (pa, pb, pc) = (poke(&wake), poke(&wake), poke(&wake));
                        let t1 = sess.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { pa(); Ok(()) })).unwrap_or(0);
                        let t2 = sess.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { pb(); Ok(()) })).unwrap_or(0);
                        let t3 = sess.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| { pc(); Ok(()) })).unwrap_or(0);
                        followed = Some((want_id, sess.clone(), t1, t2, t3));
                    }
                }
            }
            // Controls always target the shown session, even mashing Next:
            // the session is re-resolved by app id on every poll above.
            // The whole drained batch runs against it, then one settle
            // sleep, instead of a full re-enumeration per command.
            if let Some(s) = session {
                let mut acted = false;
                for cmd in cmds {
                    let _ = match cmd {
                        Cmd::Toggle => { acted = true; s.TryTogglePlayPauseAsync().and_then(|o| o.join()) }
                        Cmd::Play => { acted = true; s.TryPlayAsync().and_then(|o| o.join()) }
                        Cmd::Pause => { acted = true; s.TryPauseAsync().and_then(|o| o.join()) }
                        Cmd::Next => { acted = true; s.TrySkipNextAsync().and_then(|o| o.join()) }
                        Cmd::Prev => { acted = true; s.TrySkipPreviousAsync().and_then(|o| o.join()) }
                        Cmd::Seek(sec) => {
                            let can = s.GetPlaybackInfo().and_then(|i| i.Controls()).and_then(|c| c.IsPlaybackPositionEnabled()).unwrap_or(true);
                            if !seek_allowed(can) { Ok(true) } else {
                            acted = true;
                            let start = s.GetTimelineProperties().and_then(|t| t.StartTime()).map(|t| t.Duration).unwrap_or(0);
                            s.TryChangePlaybackPositionAsync(start + (sec * 1e7) as i64).and_then(|o| o.join())
                            }
                        }
                        Cmd::Select(_) | Cmd::SetFollow(_) | Cmd::SetSpotifyOnly(_) | Cmd::Wake | Cmd::Quit => Ok(true),
                    };
                }
                if acted {
                    thread::sleep(Duration::from_millis(150));
                }
            }
            let mut state = session.and_then(|s| read_state(s).ok()).unwrap_or_default();
            // Session list for the switcher UI (only meaningful with >1 app).
            meta_age += 1;
            let ids_now: Vec<&String> = sessions.iter().map(|(id, _, _)| id).collect();
            if meta_age >= 8 || ids_now.iter().any(|id| !meta_cache.contains_key(*id)) {
                meta_age = 0;
                meta_cache.retain(|id, _| ids_now.contains(&id));
                for (id, s, _) in &sessions {
                    if *id == state.session_id { continue; }
                    if let Some(props) = s.TryGetMediaPropertiesAsync().ok().and_then(|op| op.join().ok()) {
                        meta_cache.insert(id.clone(), (
                            props.Title().map(|x| x.to_string()).unwrap_or_default(),
                            props.Artist().map(|x| x.to_string()).unwrap_or_default(),
                        ));
                    }
                }
            }
            let session_list: Vec<SessionInfo> = sessions.iter().map(|(id, _s, playing)| {
                let (title, artist) = if *id == state.session_id {
                    (state.title.clone(), state.artist.clone())
                } else {
                    meta_cache.get(id).cloned().unwrap_or_default()
                };
                SessionInfo { id: id.clone(), app: friendly_app(id), title, artist, playing: *playing, selected: *id == state.session_id }
            }).filter(|s| !s.title.is_empty() || s.playing).collect();
            state.sessions = session_list;
            // Events wake us for changes (play/pause/track/seek); the poll
            // is only a fallback and the frontend extrapolates position,
            // so playing needs 1s, not 500ms of full session enumeration.
            poll_ms = if state.playing { 1000 } else { 3000 };

            if state.has && state.cover_key != cover_key {
                cover_key = state.cover_key.clone();
                cover_tries = 0;
                cover_done = false;
                cover_next = Instant::now();
            }
            // Players can publish artwork well after the title. Retry on a
            // backoff (attempts at ~0/0.5/1/1.5/2/3/4/6/8/12/16/24s) inside
            // the existing poll — no extra timer, nothing once found. A
            // thumbnail identical to the previous song's is suspect (lagging
            // player) unless it survives to the last attempt (same album).
            const COVER_RETRY_MS: [u64; 11] = [500, 500, 500, 500, 1000, 1000, 2000, 2000, 4000, 4000, 8000];
            if state.has && !cover_done && cover_tries <= COVER_RETRY_MS.len() && Instant::now() >= cover_next {
                let cover = session.and_then(read_cover);
                let first = cover_tries == 0;
                cover_tries += 1;
                let last = cover_tries > COVER_RETRY_MS.len();
                if cover.is_some() && (cover != cover_prev || last) {
                    cover_done = true;
                    cover_prev = cover.clone();
                    if let Ok(mut c) = app.state::<MediaCtl>().cover.lock() {
                        *c = cover.clone();
                    }
                    let _ = app.emit_to("notch", "media-cover", cover.clone()); if crate::dock::is_on() { let _ = app.emit_to("dock", "media-cover", cover); }
                } else if first && cover.is_none() {
                    // Clear the previous song's art/colors immediately.
                    if let Ok(mut c) = app.state::<MediaCtl>().cover.lock() {
                        *c = None;
                    }
                    let _ = app.emit_to("notch", "media-cover", Option::<String>::None); if crate::dock::is_on() { let _ = app.emit_to("dock", "media-cover", Option::<String>::None); }
                }
                if !cover_done && cover_tries <= COVER_RETRY_MS.len() {
                    cover_next = Instant::now() + Duration::from_millis(COVER_RETRY_MS[cover_tries - 1]);
                }
            }
            if !state.has && !cover_key.is_empty() {
                cover_key.clear();
                cover_tries = 0;
                cover_done = false;
                cover_prev = None;
                if let Ok(mut c) = app.state::<MediaCtl>().cover.lock() {
                    *c = None;
                }
                let _ = app.emit_to("notch", "media-cover", Option::<String>::None); if crate::dock::is_on() { let _ = app.emit_to("dock", "media-cover", Option::<String>::None); }
            }

            let changed = {
                let mut a = state.clone();
                let mut b = last_emitted.clone();
                a.position = 0.0;
                b.position = 0.0;
                a.sampled_at = 0;
                b.sampled_at = 0;
                let expected = last_emitted.position
                    + if last_emitted.playing { (state.sampled_at.saturating_sub(last_emitted.sampled_at)) as f64 / 1000.0 * normalize_rate(Some(last_emitted.playback_rate)) } else { 0.0 };
                a != b || (state.position - expected).abs() > 1.5
            };
            if let Ok(mut l) = app.state::<MediaCtl>().last.lock() {
                *l = state.clone();
            }
            if changed {
                let _ = app.emit_to("notch", "media", state.clone()); if crate::dock::is_on() { let _ = app.emit_to("dock", "media", state.clone()); }
                last_emitted = state;
            }
        }
    });
}

#[tauri::command]
pub fn media_get(window: tauri::WebviewWindow, ctl: State<'_, MediaCtl>) -> (MediaState, Option<String>) {
    if !matches!(window.label(), "notch" | "dock") { return Default::default(); }
    let s = ctl.last.lock().map(|s| s.clone()).unwrap_or_default();
    let c = ctl.cover.lock().map(|c| c.clone()).unwrap_or_default();
    (s, c)
}

#[tauri::command]
pub fn media_control(window: tauri::WebviewWindow, ctl: State<'_, MediaCtl>, action: String, value: Option<f64>) {
    if !matches!(window.label(), "notch" | "ask" | "dock") { return; }
    let cmd = match action.as_str() {
        "toggle" => Cmd::Toggle,
        "play" => Cmd::Play,
        "pause" => Cmd::Pause,
        "next" => Cmd::Next,
        "prev" => Cmd::Prev,
        "seek" => Cmd::Seek(value.unwrap_or(0.0)),
        _ => return,
    };
    if let Ok(tx) = ctl.tx.lock() {
        if let Some(tx) = tx.as_ref() {
            let _ = tx.try_send(cmd);
        }
    }
}

#[tauri::command]
pub fn media_select(window: tauri::WebviewWindow, ctl: State<'_, MediaCtl>, id: String) {
    if window.label() != "notch" { return; }
    if let Ok(mut s) = ctl.selected.lock() { *s = id.clone(); }
    if let Ok(tx) = ctl.tx.lock() {
        if let Some(tx) = tx.as_ref() { let _ = tx.try_send(Cmd::Select(id)); }
    }
}

#[tauri::command]
pub fn media_set_follow(window: tauri::WebviewWindow, ctl: State<'_, MediaCtl>, follow: bool) {
    if window.label() != "notch" { return; }
    if let Ok(mut f) = ctl.follow.lock() { *f = follow; }
    if let Ok(tx) = ctl.tx.lock() {
        if let Some(tx) = tx.as_ref() { let _ = tx.try_send(Cmd::SetFollow(follow)); }
    }
}

#[tauri::command]
pub fn media_set_spotify_only(window: tauri::WebviewWindow, ctl: State<'_, MediaCtl>, value: bool) {
    if window.label() != "notch" { return; }
    if let Ok(mut f) = ctl.spotify_only.lock() { *f = value; }
    if let Ok(tx) = ctl.tx.lock() {
        if let Some(tx) = tx.as_ref() { let _ = tx.try_send(Cmd::SetSpotifyOnly(value)); }
    }
}

/// Clean shutdown: the worker unregisters its OS event handlers and exits.
pub fn stop(app: &AppHandle) {
    if let Ok(t) = app.state::<MediaCtl>().tx.lock() {
        if let Some(tx) = t.as_ref() {
            let _ = tx.try_send(Cmd::Quit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rate_normalization() {
        assert_eq!(normalize_rate(Some(1.0)), 1.0);
        assert_eq!(normalize_rate(Some(1.25)), 1.25);
        assert_eq!(normalize_rate(Some(1.5)), 1.5);
        assert_eq!(normalize_rate(Some(2.0)), 2.0);
        assert_eq!(normalize_rate(Some(0.0)), 1.0);
        assert_eq!(normalize_rate(Some(-1.0)), 1.0);
        assert_eq!(normalize_rate(Some(f64::NAN)), 1.0);
        assert_eq!(normalize_rate(Some(f64::INFINITY)), 1.0);
        assert_eq!(normalize_rate(Some(99.0)), 4.0);
        assert_eq!(normalize_rate(None), 1.0);
    }
    #[test]
    fn title_fallback_rules() {
        assert_eq!(session_title("", "Chrome", "chrome.exe", true), Some(("Playing in Chrome".into(), true)));
        assert_eq!(session_title("", "Chrome", "chrome.exe", false), None);
        assert_eq!(session_title("", "", "", true), None);
        assert_eq!(session_title("Song", "Chrome", "chrome.exe", true), Some(("Song".into(), false)));
    }
    #[test]
    fn seek_guard() {
        assert!(!seek_allowed(false));
        assert!(seek_allowed(true));
    }
}
