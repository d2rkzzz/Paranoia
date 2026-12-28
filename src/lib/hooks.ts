import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createContext, useContext, useEffect, useRef, useState } from "react";
import { mediaEqual } from "./media-equal";

/** False while the notch panel is closed: panel pages stay mounted for the
 *  morph, but their timers must not run behind the collapsed pill.
 *  Default true for windows that are not the panel (Alarm, Services). */
export const PanelOpen = createContext(true);
export const usePanelOpen = () => useContext(PanelOpen);

export function useNow(ms = 1000, enabled = true) {
  const [now, setNow] = useState(() => new Date());
  const open = usePanelOpen();
  useEffect(() => {
    if (!open || !enabled) return;
    setNow(new Date());
    const t = setInterval(() => setNow(new Date()), ms);
    return () => clearInterval(t);
  }, [ms, open, enabled]);
  return now;
}

/** Clock that only re-renders on the minute (idle audit), unless seconds are
 *  actually on screen (focus timer / open panel), then it ticks each second. */
export function useMinuteClock(seconds: boolean) {
  const [now, setNow] = useState(() => new Date());
  const open = usePanelOpen();
  useEffect(() => {
    if (!open) return;
    setNow(new Date());
    if (seconds) {
      const t = setInterval(() => setNow(new Date()), 1000);
      return () => clearInterval(t);
    }
    let t = 0;
    const arm = () => {
      const d = new Date();
      t = window.setTimeout(() => { setNow(new Date()); arm(); }, 60_000 - (d.getSeconds() * 1000 + d.getMilliseconds()) + 30);
    };
    arm();
    return () => window.clearTimeout(t);
  }, [seconds, open]);
  return now;
}

export function useEvent<T>(name: string, fn: (payload: T) => void) {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    // Own window only: an untargeted listener also receives events
    // addressed to other windows (media cover to notch AND dock,
    // per-window kv copies), duplicating work and mixing payloads.
    // Broadcast events still arrive.
    const un = listen<T>(name, (e) => ref.current(e.payload), {
      target: { kind: "WebviewWindow", label: getCurrentWindow().label },
    });
    return () => {
      un.then((f) => f());
    };
  }, [name]);
}

export type MediaSession = { id: string; app: string; title: string; artist: string; playing: boolean; selected: boolean };

export type Media = {
  has: boolean;
  sessionId: string;
  sessions: MediaSession[];
  title: string;
  artist: string;
  album: string;
  app: string;
  playing: boolean;
  position: number;
  duration: number;
  coverKey: string;
  playbackRate: number;
  canSeek: boolean;
  titleFallback: boolean;
  sampledAt: number;
};

const EMPTY: Media = { has: false, sessionId: "", sessions: [], title: "", artist: "", album: "", app: "", playing: false, position: 0, duration: 0, coverKey: "", playbackRate: 1, canSeek: true, titleFallback: false, sampledAt: 0 };

/** Cover art arrives full-size (up to 8MB data URL) but is shown at 92px
 *  (ambient blur aside). Keeping the original string + decoded bitmap per
 *  song ballooned the renderer past 400MB over a session of skips, so
 *  shrink once on arrival and keep only the small copy. */
async function shrinkCover(src: string): Promise<string> {
  if (src.length < 60_000) return src;
  try {
    const img = new Image();
    img.src = src;
    await img.decode();
    const scale = Math.min(1, 320 / Math.max(img.naturalWidth, img.naturalHeight));
    if (scale >= 1) return src;
    const c = document.createElement("canvas");
    c.width = Math.round(img.naturalWidth * scale);
    c.height = Math.round(img.naturalHeight * scale);
    c.getContext("2d")!.drawImage(img, 0, 0, c.width, c.height);
    return c.toDataURL("image/jpeg", 0.85);
  } catch {
    return src;
  }
}

/** Now Playing from Windows media controls, with a smoothly advancing position. */
export function useMedia(tickActive = true) {
  const [media, setMedia] = useState<Media>(EMPTY);
  const [cover, setCoverRaw] = useState<string | null>(null);
  const coverSeq = useRef(0);
  const setCover = (c: string | null) => {
    const seq = ++coverSeq.current;
    if (!c) return setCoverRaw(null);
    void shrinkCover(c).then((small) => {
      if (coverSeq.current === seq) setCoverRaw(small);
    });
  };
  const [tick, setTick] = useState(0);
  const gotEvent = useRef(false);
  useEffect(() => {
    invoke<[Media, string | null]>("media_get").then(([m, c]) => {
      // A live event that landed first is newer than this initial read.
      if (gotEvent.current) return;
      setMedia(m);
      setCover(c);
    }).catch(() => { /* events will fill it in */ });
  }, []);
  useEvent<Media>("media", (m) => { gotEvent.current = true; setMedia((prev) => (mediaEqual(prev, m) ? prev : m)); });
  useEvent<string | null>("media-cover", (c) => { gotEvent.current = true; setCover(c); });
  useEffect(() => {
    // Collapsed pill with no lyrics on screen needs no position updates:
    // ticking re-rendered the whole notch twice a second for a clock that
    // changes once a minute. Panel open / lyric pill still tick.
    if (!media.playing || !tickActive) return;
    // 500ms is plenty for progress + lyric line; 200ms re-rendered the whole notch 5x/s.
    const t = setInterval(() => setTick((x) => x + 1), 500);
    return () => clearInterval(t);
  }, [media.playing, tickActive]);
  void tick;
  const rate = media.playbackRate > 0 && Number.isFinite(media.playbackRate) ? media.playbackRate : 1;
  const elapsed = media.playing ? ((Date.now() - media.sampledAt) / 1000) * rate : 0;
  const position = media.duration > 0 ? Math.min(media.duration, media.position + elapsed) : media.position + elapsed;
  return { media, cover, position };
}

export function mediaControl(action: "toggle" | "next" | "prev" | "seek", value?: number) {
  return invoke("media_control", { action, value });
}

export function fmtDur(sec: number) {
  if (!isFinite(sec) || sec < 0) sec = 0;
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function fmtTime(d: Date, use24h: boolean, tz?: string, offMin?: number) {
  // Fixed offset (prayer times): format in that offset, not via the IANA
  // name — ICU tz data can disagree with the place's real clock.
  const raw = offMin !== undefined
    ? new Date(d.getTime() + offMin * 60000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", hour12: !use24h, timeZone: "UTC" })
    : d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", hour12: !use24h, timeZone: tz });
  // Always "03:18 AM": one space, uppercase, whatever the locale gives.
  return raw.replace(/\s*(am|pm)$/i, (_, ap: string) => `\u00A0${ap.toUpperCase()}`);
}

/** "HH:MM" (stored 24h) shown in the user's clock format. */
export function fmtHM(hm: string, use24h: boolean) {
  const [h, m] = hm.split(":").map(Number);
  if (!Number.isFinite(h) || !Number.isFinite(m)) return hm;
  const d = new Date(2000, 0, 1, h, m);
  return fmtTime(d, use24h);
}

export function ymd(d: Date) {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function startOfWeek(d = new Date()) {
  const s = new Date(d.getFullYear(), d.getMonth(), d.getDate());
  const dow = (s.getDay() + 6) % 7; // Monday first
  s.setDate(s.getDate() - dow);
  return s;
}

const HOTKEY_DEFAULTS: Record<string, string> = { ask: "Ctrl+Alt+Space", ocr: "Ctrl+Alt+O", clipboard: "Ctrl+Alt+V", panel: "Ctrl+Alt+D", hide: "Ctrl+Alt+H", mic: "Ctrl+Alt+M", mute: "Ctrl+Alt+Shift+M", shelf: "Ctrl+Alt+S", calendar: "Ctrl+Alt+C", tasks: "Ctrl+Alt+T", command: "Ctrl+Alt+K" };

/** The global hotkeys that are actually active (another app may own the default ones). */
export function useHotkeys() {
  const [keys, setKeys] = useState<Record<string, string>>(HOTKEY_DEFAULTS);
  useEffect(() => {
    invoke<[string, string][]>("hotkeys").then((list) => {
      if (list.length) setKeys(Object.fromEntries(list));
    }).catch(() => { /* defaults stay shown; Settings flags moved keys */ });
  }, []);
  const refresh = (list: [string, string][]) => {
    if (list.length) setKeys(Object.fromEntries(list));
  };
  return { keys, defaults: HOTKEY_DEFAULTS, refresh };
}

export function mediaSelect(id: string) {
  return invoke("media_select", { id });
}
export function mediaSetFollow(follow: boolean) {
  return invoke("media_set_follow", { follow });
}
export function mediaSetSpotifyOnly(value: boolean) {
  return invoke("media_set_spotify_only", { value });
}
