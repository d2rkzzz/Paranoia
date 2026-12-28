/** Pure Dock motion math (unit-tested invariants in logic tests).
 *  Ideas adapted from transitions.dev patterns (traveling tooltip,
 *  reorder gap, magnetic snap, fast exit); code is Paranoia's own. */

/** macOS/RustyFiles magnification: raised-cosine wave, peak 1.45x
 *  at the cursor, ±110px influence, transform only. */
export function waveScale(distance: number): number {
  const R = 110;
  const d = Math.abs(distance);
  if (d >= R) return 1;
  return 1 + 0.45 * 0.5 * (1 + Math.cos((Math.PI * d) / R));
}

/** Magnetic pull toward the cursor: signed, bounded ±5px, strongest
 *  near the tile centre, zero outside the wave radius. */
export function magneticOffset(signedDistance: number): number {
  const R = 110;
  if (Math.abs(signedDistance) >= R) return 0;
  const pull = Math.sign(signedDistance) * Math.min(5, Math.abs(signedDistance) * 0.09);
  return pull * (waveScale(signedDistance) - 1) / 0.45;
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
