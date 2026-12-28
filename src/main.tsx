import { getCurrentWindow } from "@tauri-apps/api/window";
import { Component, StrictMode, lazy, Suspense, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";

const label = getCurrentWindow().label;
// Hidden windows (Ask/Settings/Alarm/OCR) must cost nothing: freeze every
// CSS animation while the document is not visible. The notch is exempt:
// it is a transparent always-on-top window that WebView2 can report as
// "hidden" while the pill is plainly on screen, which froze the spinning
// cover mid-rotation. Its own data-state gating freezes invisible parts,
// and a fully hidden notch window is throttled by WebView2 itself.
const syncVisibility = () =>
  document.documentElement.classList.toggle(
    "doc-hidden",
    label !== "notch" && label !== "dock" && document.visibilityState !== "visible",
  );
document.addEventListener("visibilitychange", syncVisibility);
syncVisibility();
document.documentElement.dataset.win = label;
// Dev-only stall tracer, notch window only; stripped from release builds.
if (import.meta.env.DEV && label === "notch") {
  void import("./lib/stall").then((m) => m.startStallTracer());
}

// No browser context menu or reload shortcuts in a desktop app.
window.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest("input, textarea, [contenteditable]")) e.preventDefault();
});
window.addEventListener("keydown", (e) => {
  if (e.key === "F5" || (e.ctrlKey && e.key.toLowerCase() === "r")) e.preventDefault();
});

// Lazy per window: hidden windows must not load every view's code.
const views = {
  notch: lazy(() => import("./notch/Notch").then((m) => ({ default: m.Notch }))),
  ask: lazy(() => import("./ask/Ask").then((m) => ({ default: m.Ask }))),
  settings: lazy(() => import("./settings/Settings").then((m) => ({ default: m.Settings }))),
  ocr: lazy(() => import("./ocr/OcrSelect").then((m) => ({ default: m.OcrSelect }))),
  alarm: lazy(() => import("./alarm/Alarm").then((m) => ({ default: m.Alarm }))),
  about: lazy(() => import("./about/About").then((m) => ({ default: m.AboutDialog }))),
  dock: lazy(() => import("./dock/Dock").then((m) => ({ default: m.Dock }))),
};
const View = views[label as keyof typeof views] ?? views.settings;

/** A crashed view must say so (with a way back), never a blank window. */
class Boundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  componentDidCatch(e: unknown) {
    console.error("Paranoia view crashed", e);
  }
  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div className="crash" role="alert">
        <div>Paranoia hit a problem in this window.</div>
        <button className="btn sm primary" onClick={() => location.reload()}>
          Reload
        </button>
      </div>
    );
  }
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Boundary>
      <Suspense fallback={null}>
        <View />
      </Suspense>
    </Boundary>
  </StrictMode>,
);
