import { getCurrentWindow } from "@tauri-apps/api/window";
import { StrictMode, type ComponentType } from "react";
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

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <View />
  </StrictMode>,
);
