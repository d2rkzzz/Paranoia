// Local data shared by every Paranoia window. Values live in one JSON file in the app
// data folder (see src-tauri/src/kv.rs) and every change is broadcast to all windows.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

const cache = new Map<string, unknown>();
const subs = new Map<string, Set<(v: unknown) => void>>();
let listening = false;

function ensureListener() {
  if (listening) return;
  listening = true;
  listen<{ key: string; value: unknown }>("kv-changed", (e) => {
    cache.set(e.payload.key, e.payload.value);
    subs.get(e.payload.key)?.forEach((f) => f(e.payload.value));
  });
}

export async function kvGet<T>(key: string, fallback: T): Promise<T> {
  if (cache.has(key)) return (cache.get(key) ?? fallback) as T;
  const v = await invoke<unknown>("kv_get", { key });
  cache.set(key, v);
  return (v ?? fallback) as T;
}

export async function kvSet<T>(key: string, value: T): Promise<void> {
  cache.set(key, value);
  subs.get(key)?.forEach((f) => f(value));
  await invoke("kv_set", { key, value });
}

/** React state backed by the shared store. */
export function useKv<T>(key: string, fallback: T): [T, (v: T | ((old: T) => T)) => void, boolean] {
  const [value, setValue] = useState<T>(() => (cache.has(key) ? ((cache.get(key) ?? fallback) as T) : fallback));
  const [ready, setReady] = useState(cache.has(key));
  const ref = useRef(value);
  ref.current = value;
  const fallbackRef = useRef(fallback);

  useEffect(() => {
    ensureListener();
    let alive = true;
    kvGet<T>(key, fallbackRef.current).then((v) => {
      if (alive) {
        setValue(v);
        setReady(true);
      }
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
      ref.current = next;
      setValue(next);
      void kvSet(key, next);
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

export type IdleItemId = "time" | "prayer" | "focus" | "weather" | "moon" | "world" | "logo";
export type IdleTransition = "fade" | "slide-lr" | "slide-rl" | "slide-du" | "slide-ud" | "zoom";
export const IDLE_ITEMS: IdleItemId[] = ["time", "prayer", "focus", "weather", "moon", "world", "logo"];

export type Settings = {
  notchStyle: "classic" | "floating" | "glass";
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
  overlays: { volume: boolean; brightness: boolean; caps: boolean; lang: boolean };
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
  sections: { home: boolean; calendar: boolean; tasks: boolean; tools: boolean; shelf: boolean; clipboard: boolean };
  theme: { mode: "preset" | "solid" | "gradient"; preset: string; solid: string; gradA: string; gradB: string };
  font: string;
  customFonts: { id: string; name: string; dataUrl: string }[];
  widgetGradients: boolean;
  reduceGpu: boolean;
  winNotifications: boolean;
  karaoke: boolean;
  autoUpdateCheck: boolean;
  notchScale: number;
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
  notchStyle: "classic",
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
  overlays: { volume: true, brightness: true, caps: true, lang: true },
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
  pillTitleGlow: true,
  pillTitleGlowIntensity: 50,
  minimized: false,
  followPlayingApp: true,
  preferredMediaApp: "",
  sections: { home: true, calendar: true, tasks: true, tools: true, shelf: true, clipboard: true },
  theme: { mode: "preset", preset: "sunset", solid: "#ff7aa8", gradA: "#ffb06b", gradB: "#8a7dff" },
  font: "segoe",
  customFonts: [],
  widgetGradients: true,
  reduceGpu: false,
  winNotifications: false,
  karaoke: false,
  autoUpdateCheck: true,
  notchScale: 100,
  shortcuts: { ask: "Ctrl+Alt+Space", ocr: "Ctrl+Alt+O", clipboard: "Ctrl+Alt+V", panel: "Ctrl+Alt+D", hide: "Ctrl+Alt+H", mic: "Ctrl+Alt+M", mute: "Ctrl+Alt+Shift+M", shelf: "Ctrl+Alt+S", calendar: "Ctrl+Alt+C", tasks: "Ctrl+Alt+T" },
  ocrLang: "auto",
  use24h: true,
  // Off by default so the pill keeps its current behavior until turned on.
  idleRotation: {
    enabled: false,
    items: ["time", "logo"],
    durations: { time: 5, prayer: 5, focus: 5, weather: 5, moon: 5, world: 5, logo: 4 },
    transition: "fade",
    worldTz: "",
  },
};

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
    enabled: r.enabled === true,
    // At least one item must stay selected, whatever was stored.
    items: items.length ? items : ["time"],
    durations,
    transition: transitions.includes(r.transition as IdleTransition) ? (r.transition as IdleTransition) : d.transition,
    worldTz: typeof r.worldTz === "string" ? r.worldTz : "",
  };
}

export function useSettings(): [Settings, (patch: Partial<Settings>) => void, boolean] {
  const [s, set, ready] = useKv<Partial<Settings>>("settings", {});
  // Compat: the old "Today" section is now "Calendar"; a stored sections.today
  // carries over when sections.calendar was never written.
  const storedSections = s.sections as (Partial<Settings["sections"]> & { today?: boolean }) | undefined;
  const sections = { ...DEFAULT_SETTINGS.sections, ...(storedSections ?? {}) };
  if (storedSections?.calendar === undefined && typeof storedSections?.today === "boolean") sections.calendar = storedSections.today;
  delete (sections as { today?: boolean }).today;
  // Stored settings from older builds (or a hand-edited file) must never
  // leave the panel with no visible section or a broken widget pair.
  if (!Object.values(sections).some(Boolean)) sections.home = true;
  const rawWidgets = Array.isArray(s.widgets) ? s.widgets.filter((w) => WIDGET_IDS.includes(w)) : [];
  const widgets: [WidgetId, WidgetId] = [
    rawWidgets[0] ?? DEFAULT_SETTINGS.widgets[0],
    rawWidgets.find((w) => w !== rawWidgets[0]) ?? DEFAULT_SETTINGS.widgets.find((w) => w !== rawWidgets[0])!,
  ];
  const theme = { ...DEFAULT_SETTINGS.theme, ...(s.theme ?? {}) };
  theme.mode = ["preset", "solid", "gradient"].includes(theme.mode) ? theme.mode : "preset";
  theme.solid = hex(theme.solid, DEFAULT_SETTINGS.theme.solid);
  theme.gradA = hex(theme.gradA, DEFAULT_SETTINGS.theme.gradA);
  theme.gradB = hex(theme.gradB, DEFAULT_SETTINGS.theme.gradB);
  const shortcuts = { ...DEFAULT_SETTINGS.shortcuts };
  for (const [k, v] of Object.entries(s.shortcuts ?? {})) if (typeof v === "string" && v) shortcuts[k] = v;
  const merged: Settings = {
    ...DEFAULT_SETTINGS, ...s,
    widgets,
    countdown: { ...DEFAULT_SETTINGS.countdown, ...(s.countdown ?? {}) },
    overlays: { ...DEFAULT_SETTINGS.overlays, ...(s.overlays ?? {}) },
    sections,
    theme,
    shortcuts,
    coverSpinSeconds: clampNum(s.coverSpinSeconds, 4, 30, DEFAULT_SETTINGS.coverSpinSeconds),
    glitchIntensity: clampNum(s.glitchIntensity, 0, 100, DEFAULT_SETTINGS.glitchIntensity),
    gradientSeconds: clampNum(s.gradientSeconds, 1, 10, DEFAULT_SETTINGS.gradientSeconds),
    bouncyIntensity: clampNum(s.bouncyIntensity, 0, 100, DEFAULT_SETTINGS.bouncyIntensity),
    pillTitleGlowIntensity: clampNum(s.pillTitleGlowIntensity, 0, 100, DEFAULT_SETTINGS.pillTitleGlowIntensity),
    minimized: s.minimized === true,
    widgetGradients: s.widgetGradients !== false,
    reduceGpu: s.reduceGpu === true,
    winNotifications: s.winNotifications === true,
    karaoke: s.karaoke === true,
    autoUpdateCheck: s.autoUpdateCheck !== false,
    notchScale: clampNum(s.notchScale, 80, 105, 100),
    followPlayingApp: s.followPlayingApp !== false,
    preferredMediaApp: typeof s.preferredMediaApp === "string" ? s.preferredMediaApp : "",
    idleRotation: sanitizeIdleRotation(s.idleRotation),
    // Old/partial saved settings must never crash a window: every field
    // Settings touches is coerced to its expected type here.
    geminiKey: typeof s.geminiKey === "string" ? s.geminiKey : "",
    geminiModel: typeof s.geminiModel === "string" && s.geminiModel ? s.geminiModel : DEFAULT_SETTINGS.geminiModel,
    translateTarget: typeof s.translateTarget === "string" && s.translateTarget ? s.translateTarget : DEFAULT_SETTINGS.translateTarget,
    icalUrls: (Array.isArray(s.icalUrls) ? s.icalUrls : []).filter((u) => typeof u === "string"),
    clocks: (Array.isArray(s.clocks) ? s.clocks : DEFAULT_SETTINGS.clocks).filter((c) => typeof c === "string"),
    place: s.place && typeof s.place === "object" && typeof s.place.lat === "number" && typeof s.place.lon === "number" ? s.place : null,
    font: typeof s.font === "string" && s.font ? s.font : DEFAULT_SETTINGS.font,
    ocrLang: typeof s.ocrLang === "string" && s.ocrLang ? s.ocrLang : "auto",
    waterGoal: clampNum(s.waterGoal, 1, 30, DEFAULT_SETTINGS.waterGoal),
    waterGlassMl: clampNum(s.waterGlassMl, 50, 2000, DEFAULT_SETTINGS.waterGlassMl),
    focusMinutes: clampNum(s.focusMinutes, 1, 240, DEFAULT_SETTINGS.focusMinutes),
    breakMinutes: clampNum(s.breakMinutes, 1, 120, DEFAULT_SETTINGS.breakMinutes),
    customFonts: (Array.isArray(s.customFonts) ? s.customFonts : [])
      .filter((f) => f && typeof f.id === "string" && typeof f.name === "string" &&
        typeof f.dataUrl === "string" && f.dataUrl.startsWith("data:font/") && f.dataUrl.length < 4_500_000)
      .slice(0, 6),
  };
  useEffect(() => { applyAppearance(merged); }, [JSON.stringify(merged.theme), merged.font, merged.widgetGradients, merged.reduceGpu, JSON.stringify(merged.customFonts.map((f) => f.id))]); // eslint-disable-line react-hooks/exhaustive-deps
  const patch = useCallback((p: Partial<Settings>) => set((old) => ({ ...old, ...p })), [set]);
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
  root.style.setProperty("--grad", `linear-gradient(120deg, ${a}, ${b} 45%, ${c})`);
  root.dataset.widgetGradients = s.widgetGradients ? "1" : "0";
  root.dataset.reduceGpu = s.reduceGpu ? "1" : "0";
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

export type Note = { id: string; title: string; body: string; ts: number; kind: string };

export function uid() {
  return Math.random().toString(36).slice(2, 10) + Date.now().toString(36);
}

export async function pushNote(title: string, body: string, kind = "info") {
  const list = await kvGet<Note[]>("notifications", []);
  const next = [{ id: uid(), title, body, ts: Date.now(), kind }, ...list].slice(0, 200);
  await kvSet("notifications", next);
}
