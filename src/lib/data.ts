// Shared app data hooks: calendar events, focus timer, water.
import { useEffect, useState } from "react";
import { loadCalendars, type CalEvent } from "./ical";
import { ymd, startOfWeek, usePanelOpen } from "./hooks";
import { kvGet, kvPatch, useKv, type Todo } from "./store";

// ---------------------------------------------------------------- calendar

type Stored = { at: number; urls: string; events: (Omit<CalEvent, "start" | "end"> & { start: string; end: string })[]; errors: string[] };

function revive(s: Stored): CalEvent[] {
  return s.events.map((e) => ({ ...e, start: new Date(e.start), end: new Date(e.end) }));
}

/** Events from the iCal links, from 7 days ago to ~6 weeks ahead. Refreshed every 15 minutes. */
/** Non-reversible fingerprint of the calendar links for the cache:
 *  the links themselves are secret URLs and must not sit in
 *  localStorage in plaintext. */
function urlsFingerprint(urls: string[]): string {
  const s = urls.join("\n");
  let h1 = 0xdeadbeef, h2 = 0x41c6ce57;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 2654435761);
    h2 = Math.imul(h2 ^ c, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return `h:${(h2 >>> 0).toString(16)}${(h1 >>> 0).toString(16)}`;
}

/** One in-flight calendar fetch per link set: Notch and Services both
 *  call useCalendar, and a cache check alone cannot stop the race. */
const calInflight = new Map<string, Promise<{ events: CalEvent[]; errors: string[] }>>();
function loadCalendarsOnce(urls: string[], from: Date, to: Date) {
  const k = urlsFingerprint(urls);
  let pending = calInflight.get(k);
  if (!pending) {
    pending = loadCalendars(urls, from, to).finally(() => calInflight.delete(k));
    calInflight.set(k, pending);
  }
  return pending;
}

export function useCalendar(urls: string[]) {
  const key = urlsFingerprint(urls);
  const [state, setState] = useState<{ events: CalEvent[]; errors: string[]; loading: boolean }>(() => {
    try {
      const raw = localStorage.getItem("c:cal");
      if (raw) {
        const s = JSON.parse(raw) as Stored;
        if (s.urls === key) return { events: revive(s), errors: s.errors, loading: false };
      }
    } catch {
      /* ignore */
    }
    return { events: [], errors: [], loading: urls.length > 0 };
  });
  const [nonce, setNonce] = useState(0);
  const panelOpen = usePanelOpen();

  useEffect(() => {
    if (!urls.length) {
      setState({ events: [], errors: [], loading: false });
      return;
    }
    let alive = true;
    const load = async (force: boolean) => {
      try {
        const raw = localStorage.getItem("c:cal");
        if (!force && raw) {
          const s = JSON.parse(raw) as Stored;
          if (s.urls === key && Date.now() - s.at < 15 * 60_000) return;
        }
      } catch {
        /* ignore */
      }
      setState((s) => ({ ...s, loading: true }));
      const from = new Date();
      from.setDate(from.getDate() - 7);
      from.setHours(0, 0, 0, 0);
      const to = new Date();
      to.setDate(to.getDate() + 45);
      const { events, errors } = await loadCalendarsOnce(urls, from, to);
      if (!alive) return;
      const stored: Stored = { at: Date.now(), urls: key, errors, events: events.map((e) => ({ ...e, start: e.start.toISOString(), end: e.end.toISOString() })) };
      try {
        localStorage.setItem("c:cal", JSON.stringify(stored));
      } catch {
        /* ignore */
      }
      setState({ events, errors, loading: false });
    };
    load(nonce > 0);
    // Keep ticking with the panel closed: Meeting Radar reads these
    // events in the background all day. load(false) returns early
    // while the 15-minute cache is fresh, so the minute tick is just
    // a cache check until a real refresh is due.
    const t = setInterval(() => load(false), 60_000);
    return () => {
      alive = false;
      clearInterval(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, nonce, panelOpen]);
  return { ...state, refresh: () => setNonce((n) => n + 1) };
}

export type WeekItem = { id: string; title: string; when: Date; allDay: boolean; kind: "event" | "todo"; source?: string; done?: boolean };

export function weekItems(events: CalEvent[], todos: Todo[], from = startOfWeek()): WeekItem[] {
  const to = new Date(from);
  to.setDate(to.getDate() + 7);
  const out: WeekItem[] = [];
  for (const e of events) if (e.start < to && e.end > from) out.push({ id: e.id, title: e.title, when: e.start, allDay: e.allDay, kind: "event", source: e.source });
  for (const t of todos) {
    if (!t.date) continue;
    const [y, m, d] = t.date.split("-").map(Number);
    const [hh, mm] = (t.time ?? "00:00").split(":").map(Number);
    const when = new Date(y, m - 1, d, hh, mm);
    if (when >= from && when < to) out.push({ id: t.id, title: t.text, when, allDay: !t.time, kind: "todo", done: t.done });
  }
  return out.sort((a, b) => a.when.getTime() - b.when.getTime());
}

// ---------------------------------------------------------------- focus

export type Focus = { mode: "idle" | "focus" | "break"; endsAt: number | null; left: number | null; sessions: number; date: string; total?: number };
export const FOCUS0: Focus = { mode: "idle", endsAt: null, left: null, sessions: 0, date: "" };

const finiteOrNull = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** Stored focus/water can hold NaN or wrong types (older builds, hand edits);
 *  never let that reach timers or counters. */
export function sanitizeFocus(raw: unknown): Focus {
  const f = (raw && typeof raw === "object" ? raw : {}) as Partial<Focus>;
  const mode = f.mode === "focus" || f.mode === "break" ? f.mode : "idle";
  const endsAt = finiteOrNull(f.endsAt);
  const left = finiteOrNull(f.left);
  return {
    mode: mode !== "idle" && endsAt === null && left === null ? "idle" : mode,
    endsAt,
    left: left === null ? null : Math.max(0, left),
    sessions: typeof f.sessions === "number" && Number.isFinite(f.sessions) ? Math.max(0, Math.floor(f.sessions)) : 0,
    date: typeof f.date === "string" ? f.date : "",
    total: finiteOrNull(f.total) ?? undefined,
  };
}

export function sanitizeWater(raw: unknown): Water {
  const w = (raw && typeof raw === "object" ? raw : {}) as Partial<Water>;
  return {
    date: typeof w.date === "string" ? w.date : "",
    count: typeof w.count === "number" && Number.isFinite(w.count) ? Math.max(0, Math.floor(w.count)) : 0,
  };
}

export function useFocus(): [Focus, (v: Focus | ((old: Focus) => Focus)) => void, boolean] {
  const [f, set, ready] = useKv<Focus>("focus", FOCUS0);
  return [sanitizeFocus(f), set, ready];
}

// Serialized in-process: two rapid actions (double-click, alarm + panel)
// must not both compute from the same stale state. kvPatch then merges
// fields in Rust instead of a whole-blob write. Cross-window simultaneity
// can still race, but each write now lands as one merged object.
let focusQueue: Promise<unknown> = Promise.resolve();
export function focusAction(action: "start" | "pause" | "resume" | "reset" | "skip" | "break" | "extend", focusMin: number, breakMin: number): Promise<void> {
  const run = focusQueue.catch(() => {}).then(() => focusActionInner(action, focusMin, breakMin));
  focusQueue = run;
  return run;
}
async function focusActionInner(action: "start" | "pause" | "resume" | "reset" | "skip" | "break" | "extend", focusMin: number, breakMin: number) {
  const f = sanitizeFocus(await kvGet<Focus>("focus", FOCUS0));
  focusMin = Number.isFinite(focusMin) && focusMin > 0 ? focusMin : 25;
  breakMin = Number.isFinite(breakMin) && breakMin > 0 ? breakMin : 5;
  const today = ymd(new Date());
  const sessions = f.date === today ? f.sessions : 0;
  let next: Focus = f;
  if (action === "start") next = { mode: "focus", endsAt: Date.now() + focusMin * 60_000, left: null, sessions, date: today, total: focusMin * 60_000 };
  if (action === "break") next = { mode: "break", endsAt: Date.now() + breakMin * 60_000, left: null, sessions, date: today, total: breakMin * 60_000 };
  // "+5 min" on the alarm: back to focus for a few more minutes. The session that
  // just ended was already counted, so take it back; it is counted again at the end.
  if (action === "extend")
    next = { mode: "focus", endsAt: Date.now() + focusMin * 60_000, left: null, sessions: f.mode === "break" ? Math.max(0, sessions - 1) : sessions, date: today, total: focusMin * 60_000 };
  if (action === "pause" && f.endsAt) next = { ...f, left: Math.max(0, f.endsAt - Date.now()), endsAt: null };
  if (action === "resume" && f.left !== null) next = { ...f, endsAt: Date.now() + f.left, left: null };
  if (action === "reset") next = { ...FOCUS0, sessions, date: today };
  if (action === "skip") {
    next = f.mode === "focus"
      ? { mode: "break", endsAt: Date.now() + breakMin * 60_000, left: null, sessions: sessions + 1, date: today, total: breakMin * 60_000 }
      : { ...FOCUS0, sessions, date: today };
  }
  await kvPatch("focus", { ...next, total: next.total ?? null });
}

export function focusRemaining(raw: Focus, now = Date.now()) {
  const f = sanitizeFocus(raw);
  if (f.left !== null) return f.left;
  if (f.endsAt) return Math.max(0, f.endsAt - now);
  return 0;
}

// ---------------------------------------------------------------- water

export type Water = { date: string; count: number };

export function useWater(): [number, (delta: number) => void] {
  const [raw, setW] = useKv<Water>("water", { date: "", count: 0 });
  const w = sanitizeWater(raw);
  // Re-render at midnight, or yesterday's count stays on screen all day
  // in a panel/widget that never otherwise re-renders.
  const [dayTick, setDayTick] = useState(0);
  useEffect(() => {
    const now = new Date();
    const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime();
    const t = setTimeout(() => setDayTick((x) => x + 1), midnight - now.getTime() + 50);
    return () => clearTimeout(t);
  }, [dayTick]);
  const today = ymd(new Date());
  const count = w.date === today ? w.count : 0;
  return [count, (delta: number) => setW((oldRaw) => {
    const old = sanitizeWater(oldRaw);
    const d = Number.isFinite(delta) ? delta : 0;
    const day = ymd(new Date());
    return { date: day, count: Math.max(0, (old.date === day ? old.count : 0) + d) };
  })];
}
