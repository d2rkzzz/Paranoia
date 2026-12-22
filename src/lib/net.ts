// All network calls go through the Tauri HTTP plugin (requests are made by the Rust side,
// limited to the free services listed in src-tauri/capabilities/default.json).
import { fetch as pluginFetch } from "@tauri-apps/plugin-http";

export type NetInit = RequestInit & { timeoutMs?: number };

const TOTAL_TIMEOUT = 20_000; // whole request, not just connect
const MAX_BODY = 10 * 1024 * 1024; // iCal feeds and JSON APIs are far smaller

/** fetch with a total timeout (connectTimeout alone lets a slow-drip body hang
 *  forever). A caller signal still aborts as before. */
export async function fetch(url: string, init: NetInit = {}): Promise<Response> {
  const { timeoutMs = TOTAL_TIMEOUT, signal, ...rest } = init;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(new Error("request timed out")), timeoutMs);
  const onAbort = () => ctl.abort(signal?.reason);
  if (signal?.aborted) onAbort();
  else signal?.addEventListener("abort", onAbort, { once: true });
  // Timer and caller-abort stay attached after headers arrive: both must
  // also bound reading the body, which happens after this returns. They
  // detach when the timeout/abort fires, so nothing leaks past it.
  ctl.signal.addEventListener("abort", () => {
    clearTimeout(timer);
    signal?.removeEventListener("abort", onAbort);
  }, { once: true });
  try {
    return await pluginFetch(url, { ...rest, signal: ctl.signal, connectTimeout: 15000 } as RequestInit);
  } catch (e) {
    clearTimeout(timer);
    signal?.removeEventListener("abort", onAbort);
    throw e;
  }
}

/** Read a body with a hard size cap, streaming when the platform allows it. */
export async function readCapped(r: Response, maxBytes: number): Promise<string> {
  const declared = Number(r.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) throw new Error("response too large");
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
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return JSON.parse(await readCapped(r, MAX_BODY)) as T;
}

export async function getText(url: string, maxBytes = MAX_BODY): Promise<string> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return readCapped(r, maxBytes);
}

/** Small time-based cache in localStorage (shared by all windows of the app). */
export async function cached<T>(key: string, maxAgeMs: number, load: () => Promise<T>): Promise<T> {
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
