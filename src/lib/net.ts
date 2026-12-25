// All network calls go through the Tauri HTTP plugin (requests are made by the Rust side,
// limited to the free services listed in src-tauri/capabilities/default.json).
import { fetch as pluginFetch } from "@tauri-apps/plugin-http";

export type NetInit = RequestInit & { timeoutMs?: number };

const TOTAL_TIMEOUT = 20_000; // whole request, not just connect
const MAX_BODY = 10 * 1024 * 1024; // iCal feeds and JSON APIs are far smaller

// Timer/caller-abort cleanup for a response whose body is still unread.
// readCapped (the only body reader) runs it in a finally, so a finished
// request frees its timer at once instead of holding it until the timeout
// fires. A body nobody reads still self-cleans when the timeout fires.
const bodyDone = new WeakMap<Response, () => void>();
const finish = (r: Response) => {
  bodyDone.get(r)?.();
  bodyDone.delete(r);
};

/** fetch with a total timeout (connectTimeout alone lets a slow-drip body hang
 *  forever). A caller signal still aborts as before. */
export async function fetch(url: string, init: NetInit = {}): Promise<Response> {
  const { timeoutMs = TOTAL_TIMEOUT, signal, ...rest } = init;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(new Error("request timed out")), timeoutMs);
  const onAbort = () => ctl.abort(signal?.reason);
  const cleanup = () => {
    clearTimeout(timer);
    signal?.removeEventListener("abort", onAbort);
  };
  // Timer and caller-abort stay attached after headers arrive: both must
  // also bound reading the body, which happens after this returns. They
  // detach on abort/timeout, on a body-less reply, or when readCapped
  // finishes the body — clearing them here in a finally would leave a
  // slow-drip body unbounded.
  ctl.signal.addEventListener("abort", cleanup, { once: true });
  if (signal?.aborted) onAbort();
  else signal?.addEventListener("abort", onAbort, { once: true });
  try {
    const r = await pluginFetch(url, { ...rest, signal: ctl.signal, connectTimeout: 15000 } as RequestInit);
    if (r.body) bodyDone.set(r, cleanup);
    else cleanup();
    return r;
  } catch (e) {
    cleanup();
    throw e;
  }
}

/** Read a body with a hard size cap, streaming when the platform allows it.
 *  Finishing (or failing) the body frees the fetch timer in a finally. */
export async function readCapped(r: Response, maxBytes: number): Promise<string> {
  try {
    return await readCappedInner(r, maxBytes);
  } finally {
    finish(r);
  }
}

async function readCappedInner(r: Response, maxBytes: number): Promise<string> {
  const declared = Number(r.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) {
    void r.body?.cancel().catch(() => {});
    throw new Error("response too large");
  }
  if (!r.body?.getReader) {
    const text = await r.text();
    if (text.length > maxBytes) throw new Error("response too large");
    return text;
  }
  const reader = r.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > maxBytes) {
      await reader.cancel().catch(() => {});
      throw new Error("response too large");
    }
    chunks.push(value);
  }
  const buf = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) {
    buf.set(c, off);
    off += c.byteLength;
  }
  return new TextDecoder().decode(buf);
}

export async function getJson<T>(url: string, init?: NetInit): Promise<T> {
  const r = await fetch(url, init);
  try {
    if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
    return JSON.parse(await readCapped(r, MAX_BODY)) as T;
  } finally {
    // Error status never reads the body: cancel it and free the timer
    // now instead of leaving both until the timeout fires.
    if (!r.ok) void r.body?.cancel().catch(() => {});
    finish(r);
  }
}

export async function getText(url: string, maxBytes = MAX_BODY): Promise<string> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return readCapped(r, maxBytes);
}

// Cache entries outlive their TTL on purpose (offline fallback below), so
// expiry alone must not delete them. But dated keys (prayer pr3:<date>:…)
// are never read again once their day passes and nothing ever removed
// them: one key per day/place/method, forever. Cap age well past the
// longest TTL (prayer, 7 days) so growth is bounded while a month-old
// stale fallback still works.
const CACHE_MAX_AGE = 30 * 86400_000;
let lastPrune = 0;

/** Drop c:* entries older than CACHE_MAX_AGE or unreadable. Never touches
 *  other keys, and never c:cal: the calendar cache has its own shape
 *  ({at, urls, events}) and refresh, so the {t, v} rule would misread it. */
export function pruneCache(now = Date.now()) {
  try {
    const dead: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (!k || !k.startsWith("c:") || k === "c:cal") continue;
      try {
        const e = JSON.parse(localStorage.getItem(k) ?? "null") as { t?: unknown } | null;
        if (!e || typeof e.t !== "number" || !Number.isFinite(e.t) || now - e.t > CACHE_MAX_AGE) dead.push(k);
      } catch {
        dead.push(k); // broken JSON: cached() could never use it either
      }
    }
    // Remove after the scan: removing mid-scan shifts key(i) indices.
    for (const k of dead) localStorage.removeItem(k);
  } catch {
    /* storage unavailable: skip pruning */
  }
}

/** Small time-based cache in localStorage (shared by all windows of the app). */
export async function cached<T>(key: string, maxAgeMs: number, load: () => Promise<T>): Promise<T> {
  const now = Date.now();
  if (now - lastPrune >= 3600_000) {
    lastPrune = now;
    pruneCache(now);
  }
  let stale: { t: number; v: T } | null = null;
  try {
    const raw = localStorage.getItem("c:" + key);
    if (raw) {
      stale = JSON.parse(raw) as { t: number; v: T };
      if (Date.now() - stale.t < maxAgeMs) return stale.v;
    }
  } catch {
    /* ignore broken cache */
  }
  let v: T;
  try {
    v = await load();
  } catch (e) {
    // Offline after expiry: yesterday's weather/prayer beats an error.
    if (stale) return stale.v;
    throw e;
  }
  try {
    localStorage.setItem("c:" + key, JSON.stringify({ t: Date.now(), v }));
  } catch {
    /* storage full: skip caching */
  }
  return v;
}
