// Update check against GitHub Releases (notify on the pill with
// Download & restart / Later), plus in-app install via the Tauri updater
// plugin (signed latest.json + .sig on each release).
// The private signing key must never be committed. Fails gracefully while
// no release exists (404 = no nag).
import { getJson } from "./net";

// Injected from package.json by vite.config.ts; the typeof guard keeps the
// node logic tests (esbuild, no define) importable.
export const CURRENT_VERSION = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.0.0";
export const RELEASES_URL = "https://github.com/d2rkzzz/Paranoia/releases";

export type UpdateResult =
  | { state: "update"; version: string; url: string }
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
    const r = await getJson<{ tag_name?: string; html_url?: string }>(
      "https://api.github.com/repos/d2rkzzz/Paranoia/releases/latest",
      { headers: { Accept: "application/vnd.github+json" } },
    );
    if (!r.tag_name) return { state: "none" };
    return isNewer(r.tag_name, CURRENT_VERSION)
      ? { state: "update", version: r.tag_name.replace(/^v/, ""), url: r.html_url ?? RELEASES_URL }
      : { state: "current" };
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
