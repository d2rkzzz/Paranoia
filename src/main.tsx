import { getCurrentWindow } from "@tauri-apps/api/window";
import { Component, StrictMode, type ComponentType, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { Notch } from "./notch/Notch";
import { Ask } from "./ask/Ask";
import { Settings } from "./settings/Settings";
import { OcrSelect } from "./ocr/OcrSelect";
import { Alarm } from "./alarm/Alarm";
import { AboutDialog } from "./about/About";
import { Karaoke } from "./notch/Karaoke";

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
    label !== "notch" && label !== "karaoke" && document.visibilityState !== "visible",
  );
document.addEventListener("visibilitychange", syncVisibility);
syncVisibility();
document.documentElement.dataset.win = label;

// No browser context menu or reload shortcuts in a desktop app.
window.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest("input, textarea, [contenteditable]")) e.preventDefault();
});
window.addEventListener("keydown", (e) => {
  if (e.key === "F5" || (e.ctrlKey && e.key.toLowerCase() === "r")) e.preventDefault();
});

const views: Record<string, ComponentType> = {
  notch: Notch,
  ask: Ask,
  settings: Settings,
  ocr: OcrSelect,
  alarm: Alarm,
  about: AboutDialog,
  karaoke: Karaoke,
};
const View = views[label] ?? Settings;

// A render error in one window (e.g. Settings with odd saved data) must
// show a message, not take the whole app down with it.
class Boundary extends Component<{ children: ReactNode }, { err: boolean }> {
  state = { err: false };
  static getDerivedStateFromError() { return { err: true }; }
  render() {
    if (this.state.err)
      return <div style={{ padding: 24, color: "#f1f0f5", fontFamily: "Segoe UI, sans-serif" }}>
        Something in this window broke. Close it and reopen; your settings are safe.
      </div>;
    return this.props.children;
  }
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Boundary>
      <View />
    </Boundary>
  </StrictMode>,
);
