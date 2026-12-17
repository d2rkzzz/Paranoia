// Update check against GitHub Releases. Check-and-notify only: installing
// in place needs Tauri updater signing keys (private key must never be
// committed), so until that is set up the user downloads from the release
// page. Fails gracefully while no release exists (404 = no nag).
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
