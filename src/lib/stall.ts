/**
 * Dev-only frame-stall tracer for the notch window (inspired by
 * glass engine' ui_stall). Imported only behind import.meta.env.DEV in
 * main.tsx, so release builds strip it entirely — zero runtime cost.
 */
export function startStallTracer() {
  try {
    const po = new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (e.duration > 50) console.warn(`[stall] longtask ${Math.round(e.duration)}ms`);
      }
    });
    po.observe({ entryTypes: ["longtask"] });
  } catch {
    /* longtask unsupported in this WebView2 — rAF gap below still works */
  }
  let last = performance.now();
  const tick = (now: number) => {
    const gap = now - last;
    if (gap > 100) console.warn(`[stall] frame gap ${Math.round(gap)}ms`);
    last = now;
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}
