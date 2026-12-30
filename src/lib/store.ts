// Local data shared by every Paranoia window. Values live in one JSON file in the app
// data folder (see src-tauri/src/kv.rs) and every change is broadcast to all windows.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";
import { GLASS_DEFAULT, sanitizeGlass } from "./glass";
import { sanitizeSnippets, type Snippet } from "./snippets";
export type { Snippet };

const cache = new Map<string, unknown>();
const persisted = new Map<string, unknown>(); // last value known to be on disk
const rev = new Map<string, number>(); // bumped on every local/remote change
const queues = new Map<string, Promise<unknown>>(); // writes per key, in call order
const inflightGet = new Map<string, Promise<unknown>>();
const pendingWrites = new Map<string, number>();
const ownWrites = new Set<string>();
let writeSeq = 0;
const subs = new Map<string, Set<(v: unknown) => void>>();
let listening = false;
// Runtime power gate (Energy Saver / display off / session lock): a
// temporary data-reduce-gpu overlay. Never persisted; the stored motion
// setting below stays exactly as the user chose it.
let powerGate = false;
let manualReduceGpu = false;
const syncReduceGpu = () => {
  document.documentElement.dataset.reduceGpu = manualReduceGpu || powerGate ? "1" : "0";
};

const bump = (key: string) => rev.set(key, (rev.get(key) ?? 0) + 1);
const notify = (key: string, v: unknown) => subs.get(key)?.forEach((f) => f(v));

function ensureListener() {
  if (listening) return;
  listening = true;
  // Targeted at this window only: Rust sends each window its own
  // redacted copy, and an untargeted listener receives every copy
  // (blanked calendars/key included), last one wins.
  const target = { kind: "WebviewWindow", label: getCurrentWindow().label } as const;
  listen<{ key: string; value: unknown; origin?: string }>("kv-changed", (e) => {
    const { key, value, origin } = e.payload;
    persisted.set(key, value);
    // Own echo, or a remote write landing while a newer local write is queued:
    // the optimistic cache is already ahead; applying this would roll it back.
    // (The queued write persists last; on its failure rollback uses persisted.)
    if ((origin && ownWrites.has(origin)) || (pendingWrites.get(key) ?? 0) > 0) return;
    bump(key);
    cache.set(key, value);
    notify(key, value);
  }, { target });
  listen<boolean>("power-gate", (e) => {
    powerGate = e.payload === true;
    syncReduceGpu();
  }, { target });
  // Baseline may have fired before this window listened; read it back.
  invoke<boolean>("power_gate_get").then((g) => { powerGate = g === true; syncReduceGpu(); }).catch(() => {});
}

export async function kvGet<T>(key: string, fallback: T): Promise<T> {
  if (cache.has(key)) return (cache.get(key) ?? fallback) as T;
  const pending = inflightGet.get(key);
  if (pending) return ((await pending) ?? fallback) as T;
  const rev0 = rev.get(key) ?? 0;
  const load = (async () => {
    const v = await invoke<unknown>("kv_get", { key });
    // A set/broadcast landed while loading: it is newer than this read and
    // must not be overwritten by it.
    if ((rev.get(key) ?? 0) !== rev0 || cache.has(key)) return cache.get(key);
    cache.set(key, v);
    persisted.set(key, v);
    return v;
  })();
  inflightGet.set(key, load);
  try {
    return ((await load) ?? fallback) as T;
  } finally {
    if (inflightGet.get(key) === load) inflightGet.delete(key);
  }
}

/** Optimistic write, serialized per key. On persist failure the optimistic
 *  value rolls back to the last persisted one (unless a newer set already
 *  superseded it) and the error is thrown, never reported as success. */
function enqueueWrite(key: string, optimistic: unknown, write: (origin: string) => Promise<unknown>): Promise<unknown> {
  // Debounced patches already notified optimistically; do not notify twice.
  if (cache.get(key) !== optimistic) {
    bump(key);
    cache.set(key, optimistic);
    notify(key, optimistic);
  }
  const origin = `${Math.random().toString(36).slice(2)}-${++writeSeq}`;
  ownWrites.add(origin);
  pendingWrites.set(key, (pendingWrites.get(key) ?? 0) + 1);
  const run = async () => {
    try {
      const saved = await write(origin);
      persisted.set(key, saved);
      if (cache.get(key) === optimistic && saved !== optimistic) {
        cache.set(key, saved);
        notify(key, saved);
      }
      return saved;
    } catch (e) {
      if (cache.get(key) === optimistic) {
        if (persisted.has(key)) {
          cache.set(key, persisted.get(key));
          notify(key, persisted.get(key));
        } else {
          cache.delete(key);
          notify(key, undefined);
        }
      }
      throw e;
    } finally {
      ownWrites.delete(origin);
      pendingWrites.set(key, (pendingWrites.get(key) ?? 1) - 1);
    }
  };
  const q = (queues.get(key) ?? Promise.resolve()).catch(() => {}).then(run);
  queues.set(key, q);
  return q;
}

export async function kvSet<T>(key: string, value: T): Promise<void> {
  await enqueueWrite(key, value, async (origin) => {
    await invoke("kv_set", { key, value, origin });
    return value;
  });
}

/** Merge fields into a stored object in Rust (under its lock), so windows
 *  patching different fields cannot clobber each other with stale blobs. */
let pendingPatch: Record<string, unknown> | null = null;
let patchTimer = 0;
let patchWaiters: { ok: () => void; bad: (e: unknown) => void }[] = [];
export async function kvPatch(key: string, patch: Record<string, unknown>): Promise<void> {
  // Cold cache: load first, or the optimistic value is a partial object
  // that blanks every other field until the merged reply lands.
  if (!cache.has(key)) await kvGet(key, {}).catch(() => {});
  const base = cache.get(key);
  const optimistic = { ...(base && typeof base === "object" ? (base as object) : {}), ...patch };
  if (key !== "settings") {
    await enqueueWrite(key, optimistic, (origin) => invoke<unknown>("kv_patch", { key, patch, origin }));
    return;
  }
  // Coalesce slider/typing bursts: optimistic now, one disk write per 250ms.
  bump(key); cache.set(key, optimistic); notify(key, optimistic);
  // Count as a pending write during the debounce too, or a remote
  // broadcast in that window rolls the optimistic value back.
  if (!pendingPatch) pendingWrites.set(key, (pendingWrites.get(key) ?? 0) + 1);
  pendingPatch = { ...(pendingPatch ?? {}), ...patch };
  window.clearTimeout(patchTimer);
  return new Promise<void>((ok, bad) => {
    patchWaiters.push({ ok, bad });
    patchTimer = window.setTimeout(() => {
      const merged = pendingPatch ?? {}; pendingPatch = null;
      pendingWrites.set(key, (pendingWrites.get(key) ?? 1) - 1);
      const waiters = patchWaiters; patchWaiters = [];
      const opt = cache.get(key);
      enqueueWrite(key, opt, (origin) => invoke<unknown>("kv_patch", { key, patch: merged, origin }))
        .then(() => waiters.forEach((w) => w.ok()), (e) => waiters.forEach((w) => w.bad(e)));
    }, 250);
  });
}

/** Add/remove one calendar link or custom font in Rust, which edits
 *  the stored list under its lock. Rewriting the whole list from this
 *  window's copy lost entries whenever that copy was stale. The
 *  optimistic value is display-only; Rust's merged reply replaces it. */
export async function settingsListOp(
  field: "icalUrls" | "customFonts",
  op: "add" | "remove",
  item: unknown,
  opts: { index?: number; select?: boolean } = {},
): Promise<void> {
  if (!cache.has("settings")) await kvGet("settings", {}).catch(() => {});
  const base = cache.get("settings");
  const obj = base && typeof base === "object" ? { ...(base as Record<string, unknown>) } : {};
  const list = Array.isArray(obj[field]) ? [...(obj[field] as unknown[])] : [];
  const keyOf = (v: unknown) =>
    field === "icalUrls" ? v : (v as { id?: unknown } | null)?.id;
  if (op === "add") {
    if (!list.some((v) => keyOf(v) === keyOf(item)))
      list.splice(Math.min(opts.index ?? list.length, list.length), 0, item);
    if (field === "customFonts" && opts.select)
      obj.font = `custom:${String(keyOf(item))}`;
  } else {
    const next = list.filter((v) => keyOf(v) !== item);
    list.length = 0;
    list.push(...next);
    if (field === "customFonts" && obj.font === `custom:${String(item)}`) obj.font = "segoe";
  }
  obj[field] = list;
  await enqueueWrite("settings", obj, (origin) =>
    invoke<unknown>("settings_list_op", {
      field, op, item, index: opts.index ?? null, select: opts.select ?? null, origin,
    }));
}

/** React state backed by the shared store. */
export function useKv<T>(key: string, fallback: T): [T, (v: T | ((old: T) => T)) => void, boolean] {
  const [value, setValue] = useState<T>(() => (cache.has(key) ? ((cache.get(key) ?? fallback) as T) : fallback));
  const [ready, setReady] = useState(cache.has(key));
  const ref = useRef(value);
  ref.current = value;
  const fallbackRef = useRef(fallback);
  const dirty = useRef(false); // a local set happened; the initial load must not win

  useEffect(() => {
    ensureListener();
    let alive = true;
    kvGet<T>(key, fallbackRef.current)
      .then((v) => {
        if (alive && !dirty.current) setValue(v);
        if (alive) setReady(true);
      })
      .catch((e) => {
        console.error(`kv load failed for ${key}`, e);
        if (alive) setReady(true);
      });
    const f = (v: unknown) => setValue((v ?? fallbackRef.current) as T);
    if (!subs.has(key)) subs.set(key, new Set());
    subs.get(key)!.add(f);
    return () => {
      alive = false;
      subs.get(key)!.delete(f);
    };
  }, [key]);

  const update = useCallback(
    (v: T | ((old: T) => T)) => {
      const next = typeof v === "function" ? (v as (o: T) => T)(ref.current) : v;
      dirty.current = true;
      ref.current = next;
      setValue(next);
      // Rollback on failure arrives via the subscription; log so it is visible.
      void kvSet(key, next).catch((e) => console.error(`kv save failed for ${key}`, e));
    },
    [key],
  );
  return [value, update, ready];
}

// ---------------------------------------------------------------- settings

export type WidgetId =
  | "weather"
  | "prayer"
  | "clock"
  | "moon"
  | "focus"
  | "battery"
  | "countdown"
  | "week"
  | "water";

export type Place = { name: string; lat: number; lon: number; country: string; tz?: string };

export type IdleItemId = "time" | "prayer" | "weather" | "moon" | "world" | "logo";
export type IdleTransition = "fade" | "slide-lr" | "slide-rl" | "slide-du" | "slide-ud" | "zoom";
export const IDLE_ITEMS: IdleItemId[] = ["time", "prayer", "weather", "moon", "world", "logo"];

export type SectionId = "home" | "calendar" | "tasks" | "tools" | "shelf";
export const SECTION_IDS: SectionId[] = ["home", "calendar", "tasks", "tools", "shelf"];

export type DockCat = "ai" | "pinned" | "recent" | "media" | "tray";
export const DOCK_CATS: DockCat[] = ["ai", "recent", "pinned", "media", "tray"];
export type DockPin = { name: string; path: string };
export const DOCK_DEFAULT_PINS: DockPin[] = [
  { name: "Explorer", path: "C:\\Windows\\explorer.exe" },
  { name: "Notepad", path: "C:\\Windows\\System32\\notepad.exe" },
  { name: "Calculator", path: "C:\\Windows\\System32\\calc.exe" },
];

export type Settings = {
  /** Dock alpha: single floating bar, taskbar hidden by ShellGuard. Off by default. */
  dockEnabled: boolean;
  dockEdit: boolean;
  dockOrder: DockCat[];
  dockPins: DockPin[];
  dockPinsImported: boolean;
  notchStyle: "classic" | "floating" | "glass";
  /** Glass look, 0..100 each (see lib/glass.ts). Only used by the Glass style. */
  glassFrost: number;
  glassTint: number;
  glassOpacity: number;
  /** Screenshot mode: pause the live glass backdrop so Paranoia shows
   * in screenshots, recordings and screen sharing (frosted wash look). */
  glassScreenshot: boolean;
  /** Developer mode: reveals screenshot/export tools. Off for regular users. */
  developerMode: boolean;
  /** Monitor id the notch lives on (see notch_list_monitors). "" = primary. */
  monitor: string;
  hideFullscreen: boolean;
  widgets: [WidgetId, WidgetId];
  geminiKey: string;
  geminiModel: string;
  translateTarget: string;
  icalUrls: string[];
  place: Place | null;
  useMyLocation: boolean;
  prayerMethod: number | "auto";
  prayerSchool: 0 | 1;
  tempUnit: "celsius" | "fahrenheit";
  clocks: string[];
  countdown: { label: string; date: string };
  waterGoal: number;
  waterGlassMl: number;
  focusMinutes: number;
  breakMinutes: number;
  focusAlarm: boolean;
  peekKey: "ctrl" | "alt" | "shift" | "off";
  alarmPauseMusic: boolean;
  /** Full-screen alarm (default) or a small dismissible window. */
  alarmFullscreen: boolean;
  overlays: { volume: boolean; brightness: boolean; caps: boolean; lang: boolean; bluetooth: boolean };
  /** Screenshot/download live card. Opt-in: off spawns no watcher thread. */
  fileCards: boolean;
  lyrics: boolean;
  lyricsInPill: boolean;
  coverStyle: "default" | "rounded" | "spin" | "bouncy" | "off";
  titleEffect: "default" | "glow" | "flicker" | "neon" | "glitch" | "gradient" | "off";
  showSourceApp: boolean;
  showArtist: boolean;
  showAlbum: boolean;
  coverSpinSeconds: number;
  glitchIntensity: number;
  gradientSeconds: number;
  bouncyIntensity: number;
  pillTitleGlow: boolean;
  pillTitleGlowIntensity: number;
  minimized: boolean;
  followPlayingApp: boolean;
  preferredMediaApp: string;
  sections: Record<SectionId, boolean>;
  /** Panel tab order; always a permutation of SECTION_IDS after sanitize. */
  sectionOrder: SectionId[];
  theme: { mode: "preset" | "solid" | "gradient"; preset: string; solid: string; gradA: string; gradB: string };
  dynamicBg: boolean;
  /** Album-art living palette: pill accents follow the track cover. */
  albumPalette: boolean;
  font: string;
  customFonts: { id: string; name: string; dataUrl: string }[];
  widgetGradients: boolean;
  spotlight: boolean;
  reduceGpu: boolean;
  winNotifications: boolean;
  clipboardHistory: boolean;
  clipboardClearOnRestart: boolean;
  waterReminder: boolean;
  waterReminderMinutes: number;
  autoUpdateCheck: boolean;
  /** Quick Snippets pasted from the Clipboard tab. */
  snippets: Snippet[];
  notchScale: number;
  openScale: number;
  motion: "fluid" | "balanced" | "battery";
  minimal: boolean;
  shortcuts: Record<string, string>;
  ocrLang: string;
  use24h: boolean;
  idleRotation: {
    enabled: boolean;
    items: IdleItemId[];
    durations: Record<IdleItemId, number>;
    transition: IdleTransition;
    worldTz: string;
  };
};

export const DEFAULT_SETTINGS: Settings = {
  dockEnabled: false,
  dockEdit: false,
  dockOrder: [...DOCK_CATS],
  dockPins: DOCK_DEFAULT_PINS,
  dockPinsImported: false,
  notchStyle: "classic",
  glassFrost: GLASS_DEFAULT.frost,
  glassTint: GLASS_DEFAULT.tint,
  glassOpacity: GLASS_DEFAULT.opacity,
  glassScreenshot: false,
  developerMode: false,
  monitor: "",
  hideFullscreen: true,
  widgets: ["weather", "prayer"],
  geminiKey: "",
  geminiModel: "gemini-flash-latest",
  translateTarget: "English",
  icalUrls: [],
  place: null,
  useMyLocation: false,
  prayerMethod: "auto",
  prayerSchool: 0,
  tempUnit: "celsius",
  clocks: ["Europe/London", "America/New_York", "Asia/Tokyo"],
  countdown: { label: "New Year", date: `${new Date().getFullYear() + 1}-01-01` },
  waterGoal: 8,
  waterGlassMl: 250,
  focusMinutes: 25,
  breakMinutes: 5,
  focusAlarm: true,
  peekKey: "ctrl",
  alarmPauseMusic: true,
  alarmFullscreen: true,
  overlays: { volume: true, brightness: true, caps: true, lang: true, bluetooth: true },
  fileCards: false,
  lyrics: false,
  lyricsInPill: true,
  coverStyle: "default",
  titleEffect: "default",
  showSourceApp: true,
  showArtist: true,
  showAlbum: true,
  coverSpinSeconds: 14,
  glitchIntensity: 50,
  gradientSeconds: 4,
  bouncyIntensity: 50,
  pillTitleGlow: false,
  pillTitleGlowIntensity: 50,
  minimized: false,
  followPlayingApp: true,
  preferredMediaApp: "",
  sections: { home: true, calendar: true, tasks: true, tools: true, shelf: true },
  sectionOrder: [...SECTION_IDS],
  theme: { mode: "preset", preset: "sunset", solid: "#ff7aa8", gradA: "#ffb06b", gradB: "#8a7dff" },
  dynamicBg: true,
  albumPalette: true,
  font: "segoe",
  customFonts: [],
  widgetGradients: false,
  spotlight: true,
  reduceGpu: false,
  // Off by default, as README/PRIVACY promise: mirroring only
  // runs after the user enables it in Settings.
  winNotifications: false,
  clipboardHistory: true,
  clipboardClearOnRestart: true,
  waterReminder: false,
  waterReminderMinutes: 60,
  autoUpdateCheck: true,
  snippets: [],
  notchScale: 100,
  openScale: 100,
  motion: "fluid",
  minimal: false,
  shortcuts: { ask: "Ctrl+Alt+Space", ocr: "Ctrl+Alt+O", clipboard: "Ctrl+Alt+V", panel: "Ctrl+Alt+D", hide: "Ctrl+Alt+H", mic: "Ctrl+Alt+M", mute: "Ctrl+Alt+Shift+M", shelf: "Ctrl+Alt+S", calendar: "Ctrl+Alt+C", tasks: "Ctrl+Alt+T", export: "Ctrl+Alt+P", command: "Ctrl+Alt+K", snip: "Ctrl+Alt+Shift+S", guard: "Ctrl+Alt+Shift+G" },
  ocrLang: "auto",
  use24h: true,
  // Off by default so the pill keeps its current behavior until turned on.
  idleRotation: {
    enabled: true,
    items: ["time", "logo"],
    durations: { time: 5, prayer: 5, weather: 5, moon: 5, world: 5, logo: 4 },
    transition: "fade",
    worldTz: "",
  },
};

const validDate = (v: string) => { const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(v); if (!m) return false; const dt = new Date(+m[1], +m[2] - 1, +m[3]); return dt.getFullYear() === +m[1] && dt.getMonth() === +m[2] - 1 && dt.getDate() === +m[3]; };
const WIDGET_IDS: WidgetId[] = ["weather", "prayer", "clock", "moon", "focus", "battery", "countdown", "week", "water"];
const clampNum = (v: unknown, min: number, max: number, fallback: number) =>
  typeof v === "number" && Number.isFinite(v) ? Math.min(max, Math.max(min, v)) : fallback;
const hex = (v: unknown, fallback: string) => (typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v) ? v : fallback);

function sanitizeIdleRotation(raw: unknown): Settings["idleRotation"] {
  const d = DEFAULT_SETTINGS.idleRotation;
  const r = (raw && typeof raw === "object" ? raw : {}) as Partial<Settings["idleRotation"]>;
  const items = Array.isArray(r.items)
    ? IDLE_ITEMS.filter((id) => r.items!.includes(id))
    : [...d.items];
  const durations = { ...d.durations };
  for (const id of IDLE_ITEMS) durations[id] = clampNum(r.durations?.[id], 2, 30, d.durations[id]);
  const transitions: IdleTransition[] = ["fade", "slide-lr", "slide-rl", "slide-du", "slide-ud", "zoom"];
  return {
    enabled: bool(r.enabled, d.enabled),
    // At least one item must stay selected, whatever was stored.
    items: items.length ? items : ["time"],
    durations,
    transition: transitions.includes(r.transition as IdleTransition) ? (r.transition as IdleTransition) : d.transition,
    worldTz: typeof r.worldTz === "string" ? r.worldTz : "",
  };
}

const str = (v: unknown, fallback = "") => (typeof v === "string" ? v : fallback);
const bool = (v: unknown, fallback: boolean) => (typeof v === "boolean" ? v : fallback);
const oneOf = <T extends string>(v: unknown, allowed: readonly T[], fallback: T): T =>
  allowed.includes(v as T) ? (v as T) : fallback;
export const isTimeZone = (v: unknown): v is string => {
  if (typeof v !== "string" || !v) return false;
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: v });
    return true;
  } catch {
    return false;
  }
};

function sanitizePlace(raw: unknown): Place | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Partial<Place>;
  if (typeof r.lat !== "number" || !Number.isFinite(r.lat) || r.lat < -90 || r.lat > 90) return null;
  if (typeof r.lon !== "number" || !Number.isFinite(r.lon) || r.lon < -180 || r.lon > 180) return null;
  return { name: str(r.name), lat: r.lat, lon: r.lon, country: str(r.country), ...(isTimeZone(r.tz) ? { tz: r.tz } : {}) };
}

/** Every field type/range-checked: stored settings from older builds (or a
 *  hand-edited/corrupt file) must never crash a window or poison a number. */
export function sanitizeSettings(raw: unknown): Settings {
  const s = (raw && typeof raw === "object" ? raw : {}) as Partial<Settings>;
  const d = DEFAULT_SETTINGS;
  // Compat: the old "Today" section is now "Calendar"; a stored sections.today
  // carries over when sections.calendar was never written.
  const storedSections = (s.sections && typeof s.sections === "object" ? s.sections : {}) as Partial<Settings["sections"]> & { today?: unknown; clipboard?: unknown };
  const sections: Settings["sections"] = {
    home: bool(storedSections.home, d.sections.home),
    calendar: bool(storedSections.calendar, bool(storedSections.today, d.sections.calendar)),
    tasks: bool(storedSections.tasks, d.sections.tasks),
    tools: bool(storedSections.tools, d.sections.tools),
    // Clipboard merged into Shelf: visible if either old section was.
    shelf: bool(storedSections.shelf, d.sections.shelf) || bool(storedSections.clipboard, false),
  };
  if (!Object.values(sections).some(Boolean)) sections.home = true;
  // Order from older/corrupt settings: keep known ids once, append any
  // missing (new sections land at the end instead of vanishing).
  const rawOrder = Array.isArray(s.sectionOrder) ? s.sectionOrder : [];
  // Old "clipboard" order slot maps onto the merged Shelf section.
  const mappedOrder = (rawOrder as string[]).map((id) => (id === "clipboard" ? "shelf" : id));
  const sectionOrder: SectionId[] = [...new Set(mappedOrder.filter((id): id is SectionId => SECTION_IDS.includes(id as SectionId)))];
  for (const id of SECTION_IDS) if (!sectionOrder.includes(id)) sectionOrder.push(id);
  const rawWidgets = Array.isArray(s.widgets) ? s.widgets.filter((w) => WIDGET_IDS.includes(w)) : [];
  const widgets: [WidgetId, WidgetId] = [
    rawWidgets[0] ?? d.widgets[0],
    rawWidgets.find((w) => w !== rawWidgets[0]) ?? d.widgets.find((w) => w !== rawWidgets[0])!,
  ];
  const rawTheme = (s.theme && typeof s.theme === "object" ? s.theme : {}) as Partial<Settings["theme"]>;
  const theme: Settings["theme"] = {
    mode: oneOf(rawTheme.mode, ["preset", "solid", "gradient"] as const, "preset"),
    preset: str(rawTheme.preset, d.theme.preset),
    solid: hex(rawTheme.solid, d.theme.solid),
    gradA: hex(rawTheme.gradA, d.theme.gradA),
    gradB: hex(rawTheme.gradB, d.theme.gradB),
  };
  const shortcuts = { ...d.shortcuts };
  if (s.shortcuts && typeof s.shortcuts === "object")
    for (const [k, v] of Object.entries(s.shortcuts)) if (typeof v === "string" && v) shortcuts[k] = v;
  const rawOverlays = (s.overlays && typeof s.overlays === "object" ? s.overlays : {}) as Partial<Settings["overlays"]>;
  const rawCountdown = (s.countdown && typeof s.countdown === "object" ? s.countdown : {}) as Partial<Settings["countdown"]>;
  const idle = sanitizeIdleRotation(s.idleRotation);
  const rawDockOrder = Array.isArray(s.dockOrder) ? s.dockOrder : [];
  const dockOrder: DockCat[] = [...new Set(rawDockOrder.filter((id): id is DockCat => DOCK_CATS.includes(id as DockCat)))];
  for (const id of DOCK_CATS) if (!dockOrder.includes(id)) dockOrder.push(id);
  const dockPins: DockPin[] = (Array.isArray(s.dockPins) ? s.dockPins : d.dockPins)
    .filter((x): x is DockPin => !!x && typeof x.name === "string" && typeof x.path === "string" && /\.(exe|lnk)$/i.test(x.path))
    .slice(0, 12)
    .map((x) => ({ name: x.name.slice(0, 40), path: x.path.slice(0, 512) }));
  const glass = sanitizeGlass({ frost: s.glassFrost, tint: s.glassTint, opacity: s.glassOpacity });
  return {
    dockEnabled: bool(s.dockEnabled, d.dockEnabled),
    dockEdit: bool(s.dockEdit, d.dockEdit),
    dockOrder,
    dockPins,
    dockPinsImported: bool(s.dockPinsImported, d.dockPinsImported),
    notchStyle: oneOf(s.notchStyle, ["classic", "floating", "glass"] as const, d.notchStyle),
    glassFrost: glass.frost,
    glassTint: glass.tint,
    glassOpacity: glass.opacity,
    glassScreenshot: bool(s.developerMode, d.developerMode) && bool(s.glassScreenshot, d.glassScreenshot),
    developerMode: bool(s.developerMode, d.developerMode),
    monitor: str(s.monitor),
    hideFullscreen: bool(s.hideFullscreen, d.hideFullscreen),
    widgets,
    geminiKey: str(s.geminiKey).slice(0, 512),
    geminiModel: str(s.geminiModel) || d.geminiModel,
    translateTarget: str(s.translateTarget) || d.translateTarget,
    // Type only (crash-safety); URL validity stays with the calendar loader.
    icalUrls: (Array.isArray(s.icalUrls) ? s.icalUrls.filter((u): u is string => typeof u === "string") : []).slice(0, 20),
    place: sanitizePlace(s.place),
    useMyLocation: bool(s.useMyLocation, d.useMyLocation),
    prayerMethod: typeof s.prayerMethod === "number" && Number.isFinite(s.prayerMethod) ? clampNum(s.prayerMethod, 0, 23, 3) : "auto",
    prayerSchool: s.prayerSchool === 1 ? 1 : 0,
    tempUnit: oneOf(s.tempUnit, ["celsius", "fahrenheit"] as const, d.tempUnit),
    clocks: [...new Set((Array.isArray(s.clocks) ? s.clocks : d.clocks).filter(isTimeZone))].slice(0, 12),
    countdown: { label: str(rawCountdown.label, d.countdown.label), date: validDate(str(rawCountdown.date)) ? str(rawCountdown.date) : d.countdown.date },
    waterGoal: clampNum(s.waterGoal, 1, 30, d.waterGoal),
    waterGlassMl: clampNum(s.waterGlassMl, 50, 1000, d.waterGlassMl),
    focusMinutes: clampNum(s.focusMinutes, 1, 180, d.focusMinutes),
    breakMinutes: clampNum(s.breakMinutes, 1, 60, d.breakMinutes),
    focusAlarm: bool(s.focusAlarm, d.focusAlarm),
    peekKey: oneOf(s.peekKey, ["ctrl", "alt", "shift", "off"] as const, d.peekKey),
    alarmPauseMusic: bool(s.alarmPauseMusic, d.alarmPauseMusic),
    alarmFullscreen: bool(s.alarmFullscreen, d.alarmFullscreen),
    overlays: {
      volume: bool(rawOverlays.volume, d.overlays.volume),
      brightness: bool(rawOverlays.brightness, d.overlays.brightness),
      caps: bool(rawOverlays.caps, d.overlays.caps),
      lang: bool(rawOverlays.lang, d.overlays.lang),
      bluetooth: bool(rawOverlays.bluetooth, d.overlays.bluetooth),
    },
    fileCards: bool(s.fileCards, d.fileCards),
    lyrics: bool(s.lyrics, d.lyrics),
    lyricsInPill: bool(s.lyricsInPill, d.lyricsInPill),
    coverStyle: oneOf(s.coverStyle, ["default", "rounded", "spin", "bouncy", "off"] as const, d.coverStyle),
    titleEffect: oneOf(s.titleEffect, ["default", "glow", "flicker", "neon", "glitch", "gradient", "off"] as const, d.titleEffect),
    showSourceApp: bool(s.showSourceApp, d.showSourceApp),
    showArtist: bool(s.showArtist, d.showArtist),
    showAlbum: bool(s.showAlbum, d.showAlbum),
    coverSpinSeconds: clampNum(s.coverSpinSeconds, 4, 30, d.coverSpinSeconds),
    glitchIntensity: clampNum(s.glitchIntensity, 0, 100, d.glitchIntensity),
    gradientSeconds: clampNum(s.gradientSeconds, 1, 10, d.gradientSeconds),
    bouncyIntensity: clampNum(s.bouncyIntensity, 0, 100, d.bouncyIntensity),
    pillTitleGlow: bool(s.pillTitleGlow, d.pillTitleGlow),
    pillTitleGlowIntensity: clampNum(s.pillTitleGlowIntensity, 0, 100, d.pillTitleGlowIntensity),
    minimized: bool(s.minimized, d.minimized),
    followPlayingApp: bool(s.followPlayingApp, d.followPlayingApp),
    preferredMediaApp: str(s.preferredMediaApp),
    sections,
    sectionOrder,
    theme,
    dynamicBg: bool(s.dynamicBg, d.dynamicBg),
    albumPalette: bool(s.albumPalette, d.albumPalette),
    font: str(s.font) || d.font,
    customFonts: (Array.isArray(s.customFonts) ? s.customFonts : [])
      .filter((f) => f && typeof f.id === "string" && typeof f.name === "string" &&
        typeof f.dataUrl === "string" && f.dataUrl.startsWith("data:font/") && f.dataUrl.length < 4_500_000)
      .slice(0, 6),
    widgetGradients: bool(s.widgetGradients, d.widgetGradients),
    spotlight: bool(s.spotlight, d.spotlight),
    reduceGpu: oneOf(s.motion, ["fluid", "balanced", "battery"] as const, bool(s.reduceGpu, false) ? "battery" : "fluid") === "battery",
    winNotifications: bool(s.winNotifications, d.winNotifications),
    clipboardHistory: bool(s.clipboardHistory, d.clipboardHistory),
    clipboardClearOnRestart: bool(s.clipboardClearOnRestart, d.clipboardClearOnRestart),
    waterReminder: bool(s.waterReminder, d.waterReminder),
    waterReminderMinutes: clampNum(s.waterReminderMinutes, 15, 240, d.waterReminderMinutes),
    autoUpdateCheck: bool(s.autoUpdateCheck, d.autoUpdateCheck),
    snippets: sanitizeSnippets(s.snippets),
    notchScale: clampNum(s.notchScale, 80, 150, 100),
    openScale: clampNum(s.openScale, 70, 130, 100),
    minimal: bool(s.minimal, d.minimal),
    motion: oneOf(s.motion, ["fluid", "balanced", "battery"] as const, bool(s.reduceGpu, false) ? "battery" : "fluid"),
    shortcuts,
    ocrLang: str(s.ocrLang) || d.ocrLang,
    use24h: bool(s.use24h, d.use24h),
    idleRotation: { ...idle, worldTz: isTimeZone(idle.worldTz) ? idle.worldTz : "" },
  };
}

export function useSettings(): [Settings, (patch: Partial<Settings>) => void, boolean] {
  const [s, , ready] = useKv<Partial<Settings>>("settings", {});
  const merged = sanitizeSettings(s);
  useEffect(() => { applyAppearance(merged); }, [JSON.stringify(merged.theme), merged.font, merged.widgetGradients, merged.spotlight, merged.reduceGpu, merged.motion, merged.minimal, merged.dynamicBg, JSON.stringify(merged.customFonts.map((f) => f.id))]); // eslint-disable-line react-hooks/exhaustive-deps
  const patch = useCallback((p: Partial<Settings>) => {
    void kvPatch("settings", p as Record<string, unknown>).catch(() => window.dispatchEvent(new CustomEvent("paranoia-overlay", { detail: { kind: "note", value: 0, on: true, label: "Settings could not be saved", icon: "bell" } })));
  }, []);
  return [merged, patch, ready];
}


// ---------------------------------------------------------------- appearance
export const THEME_PRESETS: { id: string; name: string; a: string; b: string; c?: string }[] = [
  { id: "sunset", name: "Sunset", a: "#ffb06b", b: "#ff6fae", c: "#8a7dff" },
  { id: "ocean", name: "Ocean", a: "#38e1ff", b: "#3b82f6", c: "#2563eb" },
  { id: "violet", name: "Violet", a: "#c084fc", b: "#8b5cf6", c: "#6d28d9" },
  { id: "mint", name: "Mint", a: "#6ee7b7", b: "#14b8a6", c: "#0f766e" },
  { id: "rose", name: "Rose", a: "#fda4af", b: "#f43f5e", c: "#881337" },
  { id: "gold", name: "Gold", a: "#fde68a", b: "#f59e0b", c: "#d97706" },
  { id: "mono", name: "Mono", a: "#f5f5f5", b: "#a3a3a3", c: "#525252" },
  { id: "crimson", name: "Crimson", a: "#fca5a5", b: "#ef4444", c: "#b91c1c" },
];
export const FONTS: { id: string; name: string; stack: string }[] = [
  { id: "segoe", name: "Segoe UI Variable", stack: '"Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif' },
  { id: "bahnschrift", name: "Bahnschrift", stack: 'Bahnschrift, "Segoe UI", sans-serif' },
  { id: "corbel", name: "Corbel", stack: 'Corbel, "Segoe UI", sans-serif' },
  { id: "candara", name: "Candara", stack: 'Candara, "Segoe UI", sans-serif' },
  { id: "georgia", name: "Georgia", stack: 'Georgia, "Times New Roman", serif' },
  { id: "cambria", name: "Cambria", stack: 'Cambria, Georgia, serif' },
  { id: "cascadia", name: "Cascadia Code", stack: '"Cascadia Code", Consolas, monospace' },
  { id: "consolas", name: "Consolas", stack: 'Consolas, "Cascadia Mono", monospace' },
  { id: "trebuchet", name: "Trebuchet MS", stack: '"Trebuchet MS", "Segoe UI", sans-serif' },
  { id: "franklin", name: "Franklin Gothic", stack: '"Franklin Gothic Medium", "Arial Narrow", sans-serif' },
  { id: "palatino", name: "Palatino Linotype", stack: '"Palatino Linotype", "Book Antiqua", Georgia, serif' },
  { id: "lucida", name: "Lucida Console", stack: '"Lucida Console", Consolas, monospace' },
  { id: "narrow", name: "Arial Narrow", stack: '"Arial Narrow", Bahnschrift, sans-serif' },
];
export const customFontFamily = (id: string) => `ParanoiaCustom-${id.replace(/[^a-z0-9-]/gi, "")}`;
const registeredFonts = new Set<string>();
/** Register a user-added font in this window (idempotent). Returns false if the file is not a usable font. */
export async function registerCustomFont(f: { id: string; dataUrl: string }): Promise<boolean> {
  const family = customFontFamily(f.id);
  if (registeredFonts.has(family)) return true;
  try {
    const face = new FontFace(family, `url(${f.dataUrl})`);
    await face.load();
    document.fonts.add(face);
    registeredFonts.add(family);
    return true;
  } catch {
    return false;
  }
}
/** Accent as text/icon colour must stay readable on the darkest card
 *  (#1e1e28) whatever custom colour the user picks: lighten toward white
 *  until it clears WCAG AA 4.5:1. The raw accent still drives gradients,
 *  borders and glows, where contrast rules differ. */
export function readableAccent(hexColor: string): string {
  const m = /^#([0-9a-f]{6})$/i.exec(hexColor);
  if (!m) return hexColor;
  let [r, g, b] = [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16));
  const lum = (v: number) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  const bg = 0.2126 * lum(0x1e) + 0.7152 * lum(0x1e) + 0.0722 * lum(0x28);
  for (let i = 0; i < 40; i++) {
    const l = 0.2126 * lum(r) + 0.7152 * lum(g) + 0.0722 * lum(b);
    if ((l + 0.05) / (bg + 0.05) >= 4.5) break;
    r += Math.ceil((255 - r) * 0.12); g += Math.ceil((255 - g) * 0.12); b += Math.ceil((255 - b) * 0.12);
  }
  const h = (v: number) => v.toString(16).padStart(2, "0");
  return `#${h(r)}${h(g)}${h(b)}`;
}

export function applyAppearance(s: Settings) {
  const root = document.documentElement;
  let a = s.theme.gradA, b = s.theme.gradB, c = s.theme.gradB;
  if (s.theme.mode === "solid") { a = b = c = s.theme.solid; }
  if (s.theme.mode === "preset") {
    const p = THEME_PRESETS.find((x) => x.id === s.theme.preset) ?? THEME_PRESETS[0];
    a = p.a; b = p.b; c = p.c ?? p.b;
  }
  root.style.setProperty("--accent", b);
  root.style.setProperty("--accent2", c);
  root.style.setProperty("--accent-text", readableAccent(b));
  root.style.setProperty("--accent2-text", readableAccent(c));
  root.style.setProperty("--grad", `linear-gradient(120deg, ${a}, ${b} 45%, ${c})`);
  root.dataset.widgetGradients = s.widgetGradients ? "1" : "0";
  root.dataset.spotlight = s.spotlight ? "1" : "0";
  delete root.dataset.colorMode;
  root.dataset.dynamicBg = s.dynamicBg ? "1" : "0";
  manualReduceGpu = s.motion === "battery";
  syncReduceGpu();
  root.dataset.motion = s.motion;
  root.dataset.minimal = s.minimal ? "1" : "0";
  const custom = s.customFonts.find((x) => `custom:${x.id}` === s.font);
  if (custom) {
    // Fallback stack first paint, custom family swaps in once registered.
    root.style.setProperty("--font", `"${customFontFamily(custom.id)}", ${FONTS[0].stack}`);
    void registerCustomFont(custom);
  } else {
    const f = FONTS.find((x) => x.id === s.font) ?? FONTS[0];
    root.style.setProperty("--font", f.stack);
  }
}

// ---------------------------------------------------------------- data types

export type Todo = {
  id: string;
  text: string;
  done: boolean;
  date?: string; // YYYY-MM-DD
  time?: string; // HH:MM
  remind?: boolean;
  reminded?: boolean;
  created: number;
};

export type Note = { id: string; title: string; body: string; ts: number; kind: string; winId?: number };

export function uid() {
  return Math.random().toString(36).slice(2, 10) + Date.now().toString(36);
}

/** Serialized read-modify-write for todos, merged by id by callers:
 *  reminder checks, snooze and panel edits must not clobber each other
 *  with whole-array writes computed from a stale list. */
let todoQueue: Promise<unknown> = Promise.resolve();
export function updateTodos(fn: (list: Todo[]) => Todo[]): Promise<Todo[]> {
  const run = todoQueue.catch(() => {}).then(async () => {
    const list = await kvGet<Todo[]>("todos", []);
    const safe = Array.isArray(list) ? list : [];
    const next = fn(safe);
    if (next !== safe) await kvSet("todos", next);
    return next;
  });
  todoQueue = run;
  return run;
}

/** Serialized like updateTodos: concurrent notes (Windows mirror +
 *  reminder/focus) must not read the same list and overwrite each other.
 *  A failed note rejects its own caller only; the queue keeps going. */
let noteQueue: Promise<unknown> = Promise.resolve();
export function pushNote(title: string, body: string, kind = "info", ts?: number, winId?: number): Promise<void> {
  const run = noteQueue.catch(() => {}).then(async () => {
    const list = await kvGet<Note[]>("notifications", []);
    const safe = Array.isArray(list) ? list : [];
    const next = [{ id: uid(), title, body, ts: ts ?? Date.now(), kind, ...(winId !== undefined ? { winId } : {}) }, ...safe].slice(0, 200);
    await kvSet("notifications", next);
  });
  noteQueue = run;
  return run;
}
