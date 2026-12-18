// Update check against GitHub Releases (notify), plus in-app install via
// the Tauri updater plugin. Install only works once the signing public key
// is in tauri.conf.json and releases ship latest.json + .sig; until then
// installUpdate throws and Settings falls back to the manual download.
// The private signing key must never be committed. Fails gracefully while
// no release exists (404 = no nag).
import { getJson } from "./net";

export const CURRENT_VERSION = "0.3.0";
export const RELEASES_URL = "https://github.com/d2rkzzz/Paranoia/releases";

export type UpdateResult =
  | { state: "update"; version: string; url: string }
  | { state: "current" | "none" | "error" };

const parts = (v: string) => v.replace(/^v/, "").split(".").map((n) => parseInt(n, 10) || 0);
export function isNewer(remote: string, local: string): boolean {
  const a = parts(remote), b = parts(local);
  for (let i = 0; i < 3; i++) {
    if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0);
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

/** Download + install the pending update, then restart. Throws if the
 *  updater is not configured yet or no update is actually pending. */
export async function installUpdate(onProgress: (pct: number | null) => void): Promise<void> {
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
