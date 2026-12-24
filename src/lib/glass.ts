// Glass look values shared by Settings (sliders/presets) and the notch
// (sent to Rust with the style). 0..100 each; opacity is the user's
// multiplier on top of the peek fade, never a second fade of its own.
export type GlassLook = { frost: number; tint: number; opacity: number };

export const GLASS_DEFAULT: GlassLook = { frost: 10, tint: 50, opacity: 100 };

export const GLASS_PRESETS: { id: string; name: string; look: GlassLook }[] = [
  { id: "subtle", name: "Subtle", look: { frost: 4, tint: 25, opacity: 85 } },
  { id: "balanced", name: "Balanced", look: { ...GLASS_DEFAULT } },
  { id: "heavy", name: "Heavy", look: { frost: 40, tint: 80, opacity: 100 } },
];

const clamp = (v: unknown, fallback: number) =>
  typeof v === "number" && Number.isFinite(v) ? Math.min(100, Math.max(0, Math.round(v))) : fallback;

/** Corrupt/hand-edited values fall back per field, never poison the look. */
export function sanitizeGlass(raw: Partial<Record<keyof GlassLook, unknown>> | null | undefined): GlassLook {
  return {
    frost: clamp(raw?.frost, GLASS_DEFAULT.frost),
    tint: clamp(raw?.tint, GLASS_DEFAULT.tint),
    opacity: clamp(raw?.opacity, GLASS_DEFAULT.opacity),
  };
}

export const sameGlass = (a: GlassLook, b: GlassLook) =>
  a.frost === b.frost && a.tint === b.tint && a.opacity === b.opacity;

/** Drag throttle decision: send now, or wait for the trailing send.
 *  Unchanged values never send (zero idle/unchanged IPC). */
export function glassSendDue(last: GlassLook | null, next: GlassLook, lastAt: number, now: number, waitMs = 64): boolean {
  if (last && sameGlass(last, next)) return false;
  return last === null || now - lastAt >= waitMs;
}
