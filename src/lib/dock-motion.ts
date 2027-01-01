/** Pure Dock motion math (unit-tested invariants in logic tests).
 *  Magnification translated from rustyfiles (MIT, gelenmedya/rustyfiles
 *  crates/rf-win/src/dock/magnify.rs + layout.rs, read 2027-01-01):
 *  icon rest 44px, gap 10px, raised-cosine bell reaching 2.5 slots
 *  (135px) each side, full-strength peak 1.55x, 160ms presence fade.
 *  Reimplemented for Tauri/React (transform only); the GPUI code
 *  itself cannot drop in. Traveling tooltip / reorder gap /
 *  magnetic snap adapted from transitions.dev patterns. */

export const DOCK_ICON_REST = 44;
export const DOCK_ICON_GAP = 10;
export const DOCK_MAGNIFY_PEAK = 1.55;
export const DOCK_MAGNIFY_REACH = 2.5 * (DOCK_ICON_REST + DOCK_ICON_GAP); // 135

/** rustyfiles bell: 1 at the pointer, 0 at REACH and beyond,
 *  raised cosine between (zero slope at both ends, no kink). */
export function waveScale(distance: number): number {
  const d = Math.abs(distance);
  if (d >= DOCK_MAGNIFY_REACH) return 1;
  const bell = 0.5 * (1 + Math.cos((Math.PI * d) / DOCK_MAGNIFY_REACH));
  return 1 + (DOCK_MAGNIFY_PEAK - 1) * bell;
}

/** Magnetic pull toward the cursor: signed, bounded ±5px, strongest
 *  near the tile centre, zero outside the wave radius. */
export function magneticOffset(signedDistance: number): number {
  if (Math.abs(signedDistance) >= DOCK_MAGNIFY_REACH) return 0;
  const pull = Math.sign(signedDistance) * Math.min(5, Math.abs(signedDistance) * 0.09);
  return pull * (waveScale(signedDistance) - 1) / (DOCK_MAGNIFY_PEAK - 1);
}

/** Move one item; always a permutation of the input (invariant:
 *  reorder can never drop or duplicate a category/pin). */
export function reorder<T>(list: readonly T[], from: number, to: number): T[] {
  const out = [...list];
  if (from < 0 || from >= out.length || to < 0 || to >= out.length || from === to) return out;
  const [moved] = out.splice(from, 1);
  out.splice(to, 0, moved);
  return out;
}

/** Traveling tooltip x: centred on the trigger, clamped inside the
 *  dock root so it never clips at either edge. */
export function tooltipX(triggerCenter: number, tipWidth: number, rootWidth: number): number {
  const max = Math.max(0, rootWidth - tipWidth);
  return Math.min(max, Math.max(0, triggerCenter - tipWidth / 2));
}
