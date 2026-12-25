// Update check against GitHub Releases (notify on the pill with
// Download & restart / Later), plus in-app install via the Tauri updater
// plugin (signed latest.json + .sig on each release).
// The private signing key must never be committed. Fails gracefully while
// no release exists (404 = no nag).
import { fetch as netFetch, getJson, getText } from "./net";

// Injected from package.json by vite.config.ts; the typeof guard keeps the
// node logic tests (esbuild, no define) importable.
export const CURRENT_VERSION = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.0.0";
export const RELEASES_URL = "https://github.com/d2rkzzz/Paranoia/releases";

export type UpdateResult =
  | { state: "update"; version: string; url: string; portableZip?: string; sums?: string }
  | { state: "current" | "none" | "error" };

const parseVer = (v: string) => {
  const [core, pre = ""] = v.replace(/^v/, "").split("+")[0].split(/-(.*)/s).filter((x) => x !== undefined) as [string, string?];
  return { core: core.split(".").map((n) => parseInt(n, 10) || 0), pre: pre ? pre.split(".") : [] };
};
export function isNewer(remote: string, local: string): boolean {
  const a = parseVer(remote), b = parseVer(local);
  for (let i = 0; i < 3; i++) {
    if ((a.core[i] ?? 0) !== (b.core[i] ?? 0)) return (a.core[i] ?? 0) > (b.core[i] ?? 0);
  }
  // Same core: a release beats its prereleases (0.3.4 > 0.3.4-beta).
  if (!a.pre.length && b.pre.length) return true;
  if (a.pre.length && !b.pre.length) return false;
  for (let i = 0; i < Math.max(a.pre.length, b.pre.length); i++) {
    const x = a.pre[i], y = b.pre[i];
    if (x === undefined) return false;
    if (y === undefined) return true;
    const nx = /^\d+$/.test(x) ? +x : null, ny = /^\d+$/.test(y) ? +y : null;
    if (nx !== null && ny !== null) { if (nx !== ny) return nx > ny; }
    else if (nx !== null) return false;
    else if (ny !== null) return true;
    else if (x !== y) return x > y;
  }
  return false;
}

export async function checkForUpdate(): Promise<UpdateResult> {
  try {
    const r = await getJson<{ tag_name?: string; html_url?: string; assets?: { name: string; browser_download_url: string }[] }>(
      "https://api.github.com/repos/d2rkzzz/Paranoia/releases/latest",
      { headers: { Accept: "application/vnd.github+json" } },
    );
    if (!r.tag_name) return { state: "none" };
    if (!isNewer(r.tag_name, CURRENT_VERSION)) return { state: "current" };
    const assets = r.assets ?? [];
    return {
      state: "update",
      version: r.tag_name.replace(/^v/, ""),
      url: r.html_url ?? RELEASES_URL,
      portableZip: assets.find((a) => a.name.endsWith("-portable.zip"))?.browser_download_url,
      sums: assets.find((a) => a.name === "SHA256SUMS.txt")?.browser_download_url,
    };
  } catch (e) {
    // 404 = no release published yet; stay quiet.
    return { state: String(e).includes("404") ? "none" : "error" };
  }
}

let portableCache: Promise<boolean> | null = null;
/** Portable zip build? Cached: the answer cannot change while running.
 *  Update surfaces check this first and offer the zip download instead
 *  of an in-app install that can only fail. */
export function isPortableBuild(): Promise<boolean> {
  portableCache ??= import("@tauri-apps/api/core")
    .then(({ invoke }) => invoke<boolean>("portable_mode"))
    .catch(() => false);
  return portableCache;
}

/** Download + install the pending update, then restart. Throws if the
 *  updater is not configured yet or no update is actually pending. */
export async function installUpdate(onProgress: (pct: number | null) => void): Promise<void> {
  // Portable builds update by replacing the folder. Running the
  // installer from inside the zip would install a second copy.
  if (await isPortableBuild()) {
    throw new Error("portable build: download the new zip and replace this folder");
  }
  const { check } = await import("@tauri-apps/plugin-updater");
  const update = await check();
  if (!update) throw new Error("no pending update");
  let total = 0;
  let done = 0;
  await update.downloadAndInstall((e) => {
    if (e.event === "Started") {
      total = e.data.contentLength ?? 0;
      onProgress(total ? 0 : null);
    } else if (e.event === "Progress") {
      done += e.data.chunkLength;
      onProgress(total ? Math.min(100, Math.round((done / total) * 100)) : null);
    } else if (e.event === "Finished") {
      onProgress(100);
    }
  });
  const { relaunch } = await import("@tauri-apps/plugin-process");
  await relaunch();
}

/** Parse one file's hash out of a SHA256SUMS.txt body. */
export function hashFromSums(sums: string, fileName: string): string | null {
  for (const line of sums.split(/\r?\n/)) {
    const m = line.trim().match(/^([0-9a-fA-F]{64})\s+\*?(.+)$/);
    if (m && m[2].trim() === fileName) return m[1].toLowerCase();
  }
  return null;
}

/** Portable update: download the release zip, verify SHA-256 against
 *  SHA256SUMS.txt before touching anything, then hand the bytes to
 *  Rust, which swaps Paranoia.exe in place (data folder untouched)
 *  and restarts. Never runs the installer. Throws with a plain
 *  message on any failure; the old exe stays put. */
export async function installPortableUpdate(
  zipUrl: string,
  sumsUrl: string,
  onProgress: (pct: number | null) => void,
): Promise<void> {
  const fileName = decodeURIComponent(zipUrl.split("/").pop() ?? "");
  if (!fileName.endsWith("-portable.zip")) throw new Error("bad portable zip link");
  const sums = await getText(sumsUrl, 64 * 1024);
  const expected = hashFromSums(sums, fileName);
  if (!expected) throw new Error("release has no checksum for the portable zip");
  onProgress(null);
  const r = await netFetch(zipUrl, { timeoutMs: 180_000 });
  if (!r.ok) throw new Error(`download failed (${r.status})`);
  const total = Number(r.headers.get("content-length")) || 0;
  const chunks: Uint8Array[] = [];
  let done = 0;
  if (r.body?.getReader) {
    const reader = r.body.getReader();
    for (;;) {
      const { done: fin, value } = await reader.read();
      if (fin) break;
      chunks.push(value);
      done += value.byteLength;
      if (done > 32 * 1024 * 1024) throw new Error("portable zip is too large");
      onProgress(total ? Math.min(100, Math.round((done / total) * 100)) : null);
    }
  } else {
    chunks.push(new Uint8Array(await r.arrayBuffer()));
  }
  const buf = new Uint8Array(chunks.reduce((n, c) => n + c.byteLength, 0));
  let off = 0;
  for (const c of chunks) { buf.set(c, off); off += c.byteLength; }
  const digest = await crypto.subtle.digest("SHA-256", buf as BufferSource);
  const hex = [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
  if (hex !== expected) throw new Error("portable zip checksum mismatch; nothing was changed");
  let b64 = "";
  for (let i = 0; i < buf.length; i += 0x8000)
    b64 += String.fromCharCode(...buf.subarray(i, i + 0x8000));
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("portable_update_apply", { zipBase64: btoa(b64) });
}

/** One entry for every update surface: portable builds swap the exe
 *  from the verified zip, installed builds use the signed updater. */
export async function installAnyUpdate(onProgress: (pct: number | null) => void): Promise<void> {
  if (await isPortableBuild()) {
    const r = await checkForUpdate();
    if (r.state !== "update" || !r.portableZip || !r.sums)
      throw new Error("portable zip not found on the latest release");
    await installPortableUpdate(r.portableZip, r.sums, onProgress);
    return;
  }
  await installUpdate(onProgress);
}
