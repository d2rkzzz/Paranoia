// Meeting Radar: join links pulled from calendar text, strict hosts only.
// A calendar file is untrusted input, so a link only counts when it is
// https on a known meeting host. Lookalike hosts never match.

const HOSTS = [
  "meet.google.com",
  "teams.microsoft.com",
  "teams.live.com",
  "discord.com",
  "zoom.us",
  "webex.com",
];

export function isMeetingUrl(raw: string): boolean {
  try {
    const u = new URL(raw);
    if (u.protocol !== "https:") return false;
    const h = u.hostname.toLowerCase();
    return HOSTS.some((base) => h === base || h.endsWith("." + base));
  } catch {
    return false;
  }
}

/** First strict meeting link in any of the given texts, or undefined. */
export function extractJoinUrl(texts: (string | undefined)[]): string | undefined {
  for (const text of texts) {
    if (!text) continue;
    for (const m of text.matchAll(/https:\/\/[^\s<>"')\]]+/g)) {
      const url = m[0].replace(/[.,;]+$/, "");
      if (isMeetingUrl(url)) return url;
    }
  }
  return undefined;
}

export type MeetingPhase = "far" | "soon" | "urgent" | "live" | "over";

/** Where a meeting sits relative to now. Soon = inside 10 minutes,
 *  urgent = inside 2, live = started within the last 5 minutes. */
export function meetingPhase(startMs: number, nowMs: number): MeetingPhase {
  const dt = startMs - nowMs;
  if (dt > 10 * 60_000) return "far";
  if (dt > 2 * 60_000) return "soon";
  if (dt > 0) return "urgent";
  if (dt >= -5 * 60_000) return "live";
  return "over";
}
