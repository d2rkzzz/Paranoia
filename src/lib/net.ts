// All network calls go through the Tauri HTTP plugin (requests are made by the Rust side,
// limited to the free services listed in src-tauri/capabilities/default.json).
import { fetch } from "@tauri-apps/plugin-http";

export async function getJson<T>(url: string, init?: RequestInit): Promise<T> {
  const r = await fetch(url, { ...init, connectTimeout: 15000 } as RequestInit);
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return (await r.json()) as T;
}

export async function getText(url: string): Promise<string> {
  const r = await fetch(url, { connectTimeout: 15000 } as RequestInit);
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return await r.text();
}

export { fetch };

/** Small time-based cache in localStorage (shared by all windows of the app). */
export async function cached<T>(key: string, maxAgeMs: number, load: () => Promise<T>): Promise<T> {
  try {
    const raw = localStorage.getItem("c:" + key);
    if (raw) {
      const { t, v } = JSON.parse(raw) as { t: number; v: T };
      if (Date.now() - t < maxAgeMs) return v;
    }
  } catch {
    /* ignore broken cache */
  }
  const v = await load();
  try {
    localStorage.setItem("c:" + key, JSON.stringify({ t: Date.now(), v }));
  } catch {
    /* storage full: skip caching */
  }
  return v;
}

export function peekCache<T>(key: string): T | null {
  try {
    const raw = localStorage.getItem("c:" + key);
    return raw ? (JSON.parse(raw).v as T) : null;
  } catch {
    return null;
  }
}
