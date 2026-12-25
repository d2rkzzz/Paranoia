// Collapsed-pill priority: transient peeks, then an active Focus Timer,
// then media, then the idle clock. Pure so the order is unit-tested.
export type PillDisplay = "overlay" | "focus" | "media" | "clock";

export function pillDisplay(o: {
  overlay: boolean;
  focusMode: "idle" | "focus" | "break";
  mediaHas: boolean;
}): { display: PillDisplay; wavebeats: boolean } {
  if (o.overlay) return { display: "overlay", wavebeats: false };
  if (o.focusMode !== "idle") return { display: "focus", wavebeats: false };
  if (o.mediaHas) return { display: "media", wavebeats: true };
  return { display: "clock", wavebeats: false };
}

/** Remaining time for the pill: MM:SS, H:MM:SS from one hour up.
 *  Negative/NaN clamp to 00:00; partial seconds round up so a fresh
 *  25:00 session does not flash 24:59. */
export function formatFocusRemaining(ms: number): string {
  const s = Number.isFinite(ms) ? Math.max(0, Math.ceil(ms / 1000)) : 0;
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const mm = String(m).padStart(2, "0");
  const ss = String(sec).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** Elapsed fraction 0..1 for the 1 Hz scaleX progress fill. */
export function focusProgress(remainingMs: number, totalMs: number | undefined): number {
  if (!totalMs || !Number.isFinite(totalMs) || totalMs <= 0 || !Number.isFinite(remainingMs)) return 0;
  return Math.min(1, Math.max(0, 1 - remainingMs / totalMs));
}

export type LiveKind = "overlay" | "meeting" | "focus" | "media" | "clock";

/** Live Activities priority: one primary slot plus at most one secondary
 *  bubble. Transient peeks win outright; a meeting inside two minutes
 *  takes the primary slot; Focus keeps the primary over media, which
 *  drops to the bubble instead of vanishing. Pure and unit-tested. */
export function liveActivities(o: {
  overlay: boolean;
  focusMode: "idle" | "focus" | "break";
  mediaHas: boolean;
  meetingInMin: number | null;
}): { primary: LiveKind; secondary: LiveKind | null } {
  const focus = o.focusMode !== "idle";
  const meetingSoon = o.meetingInMin !== null && o.meetingInMin <= 10;
  if (o.overlay) return { primary: "overlay", secondary: null };
  if (o.meetingInMin !== null && o.meetingInMin <= 2)
    return { primary: "meeting", secondary: focus ? "focus" : o.mediaHas ? "media" : null };
  if (focus) return { primary: "focus", secondary: meetingSoon ? "meeting" : o.mediaHas ? "media" : null };
  if (o.mediaHas) return { primary: "media", secondary: meetingSoon ? "meeting" : null };
  if (meetingSoon) return { primary: "meeting", secondary: null };
  return { primary: "clock", secondary: null };
}
