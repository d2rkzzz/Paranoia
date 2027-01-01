import { useEffect, useState } from "react";

/** One motion gate for JS-driven animation: OS reduced-motion AND the
 *  app's own motion setting (Battery = data-reduce-gpu, set by
 *  applyAppearance) must both allow it. CSS keeps its own guards
 *  (prefers-reduced-motion block + data-reduce-gpu rules); this is the
 *  JS twin so slides/springs snap instead of travelling. */
export function useMotionOK(): boolean {
  const read = () =>
    !window.matchMedia("(prefers-reduced-motion: reduce)").matches &&
    document.documentElement.dataset.reduceGpu !== "1";
  const [ok, setOk] = useState(read);
  useEffect(() => {
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
    const sync = () => setOk(read());
    sync();
    mq.addEventListener("change", sync);
    const mo = new MutationObserver(sync);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-reduce-gpu", "data-motion"] });
    return () => { mq.removeEventListener("change", sync); mo.disconnect(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return ok;
}

/** Closed-form critically-damped spring (bounce = 0, never overshoots),
 *  modelled on glass engine' dock spring: value + velocity are exact at
 *  any t, so retargeting mid-flight keeps the current velocity instead
 *  of restarting from zero like a CSS transition. omega 22/s settles a
 *  tab-width move in ~0.35s, matching the old 0.34s indicator glide. */
export const SPRING_OMEGA = 22;
export interface Spring { x: number; v: number; target: number; t0: number }

export function springAt(s: Spring, nowMs: number, omega = SPRING_OMEGA): { x: number; v: number; done: boolean } {
  const t = Math.max(0, (nowMs - s.t0) / 1000);
  const d = s.x - s.target;
  const e = Math.exp(-omega * t);
  const x = s.target + (d + (s.v + omega * d) * t) * e;
  const v = e * (s.v - omega * (s.v + omega * d) * t);
  const done = Math.abs(x - s.target) < 0.05 && Math.abs(v) < 5;
  return done ? { x: s.target, v: 0, done } : { x, v, done };
}

/** Retarget mid-flight: current position and velocity carry over. */
export function springRetarget(s: Spring, nowMs: number, target: number, omega = SPRING_OMEGA): Spring {
  const { x, v } = springAt(s, nowMs, omega);
  return { x, v, target, t0: nowMs };
}

/** Ms until settled (rAF can stop; 0 idle CPU after). */
export function springSettleMs(s: Spring, omega = SPRING_OMEGA): number {
  for (let ms = 0; ms <= 2000; ms += 4) if (springAt(s, s.t0 + ms, omega).done) return ms;
  return 2000;
}

/** Exit presence: keeps the last value mounted for one fast exit beat
 *  after it clears, so conditional UI animates out instead of popping.
 *  A new value during the exit cancels it in the same render (zero-delay
 *  escape): rapid toggles never get stuck or drop the latest state.
 *  Reduced motion / Reduce GPU: exit is instant. */
export function usePresence<T>(value: T | null | undefined, exitMs = 140): { value: T | null; closing: boolean } {
  const motionOK = useMotionOK();
  const [held, setHeld] = useState<T | null>(value ?? null);
  const [closing, setClosing] = useState(false);
  useEffect(() => {
    if (value != null) {
      setHeld(value);
      setClosing(false);
      return;
    }
    if (held == null) return;
    if (!motionOK || exitMs <= 0) {
      setHeld(null);
      setClosing(false);
      return;
    }
    setClosing(true);
    const t = window.setTimeout(() => { setHeld(null); setClosing(false); }, exitMs);
    return () => window.clearTimeout(t);
    // held is the exit payload, not a trigger.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value, motionOK, exitMs]);
  // Same-render escape: a fresh value wins over a running exit.
  if (value != null) return { value, closing: false };
  return { value: held, closing };
}
