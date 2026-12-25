import { invoke } from "@tauri-apps/api/core";
import { CURRENT_VERSION } from "../lib/update";
import { useState } from "react";
import iconUrl from "../../assets/icon.svg";
import { Icon } from "../ui/Icon";

const open = (url: string) => void invoke("open_url", { url }).catch(() => {});

function Row({ label, value, onClick, badge, expanded }: { label: string; value: string; onClick?: () => void; badge?: string; expanded?: boolean }) {
  const inner = (
    <>
      <span className="grow">{label}</span>
      {badge && <span className="chip about-badge">{badge}</span>}
      <span className="faint">{value}</span>
      {onClick && <span className="faint">›</span>}
    </>
  );
  return onClick ? (
    <button className="item about-row" onClick={onClick} aria-expanded={expanded}>{inner}</button>
  ) : (
    <div className="item about-row">{inner}</div>
  );
}

export function About() {
  const [whatsNew, setWhatsNew] = useState(false);
  return (
    <div className="about-page">
      <div className="about-hero">
        <div className="about-icon-wrap"><img src={iconUrl} alt="" /></div>
        <div className="about-hero-main">
          <div className="about-title-row">
            <h1>Paranoia</h1>
            <span className="faint">Version {CURRENT_VERSION}</span>
          </div>
          <p className="about-tag">A living notch for Windows</p>
          <div className="about-chips">
            {["Music", "Lyrics", "Ask", "Focus", "Shelf", "Clipboard", "OCR", "Prayer"].map((c) => (
              <span key={c} className="chip">{c}</span>
            ))}
          </div>
        </div>
        <div className="about-hero-foot">
          <p className="about-free">Free forever — no account, no sign-in, no tracking.</p>
          <div className="about-foot-btns">
            <button className="btn about-coffee" onClick={() => open("https://ko-fi.com/d2rkzzz")}>
              <Icon name="coffee" size={15} />
              Buy me a coffee
            </button>
            <button className="btn" onClick={() => invoke("quit")}>Exit Paranoia</button>
          </div>
        </div>
      </div>

      <h2>Info</h2>
      <div className="list">
        <Row label={`What's new in ${CURRENT_VERSION}`} value="" badge="New" expanded={whatsNew} onClick={() => setWhatsNew((v) => !v)} />
        {whatsNew && (
          <div className="item about-news">
            Num Lock and Scroll Lock overlays joined Caps Lock, and the
            Settings toggle is now called Lock keys. In the open panel, 1
            to 9 switch tabs and Space plays or pauses, while typing in a
            field still works as normal. Fullscreen in the same window
            hides and shows Paranoia right away. Paranoia now waits for
            Windows events instead of checking 50 times a second. With
            Energy Saver on, the display off, or the session locked,
            animations pause and hover checks slow down. Media at 1.5x or
            2x speed keeps the progress bar and lyrics in sync, a playing
            app with no track title shows as Playing in that app, and
            live streams lock the seek bar.
          </div>
        )}
        <Row label="Website" value="github.com/d2rkzzz/Paranoia" onClick={() => open("https://github.com/d2rkzzz/Paranoia")} />
        <Row label="Lyrics" value="LRCLIB" onClick={() => open("https://lrclib.net")} />
        <Row label="Weather" value="Open-Meteo" onClick={() => open("https://open-meteo.com")} />
        <Row label="Prayer times" value="Aladhan" onClick={() => open("https://aladhan.com")} />
        <Row label="Made by" value="d2rkzzz" />
      </div>

      <h2>Privacy</h2>
      <p className="about-privacy">
        Your settings, to-dos, clipboard history and Gemini key stay on this PC.
        Paranoia only talks to the services you use: LRCLIB, Open-Meteo, Aladhan,
        open.er-api.com, Gemini with your key, your calendar link, and GitHub for
        update checks. Weather and prayer send coordinates rounded to about 1 km.
        Windows 10 (1809+) and 11, 64-bit. MIT licensed.
      </p>
    </div>
  );
}

/** Small native-style dialog from tray > About Paranoia (separate from Settings > About). */
export function AboutDialog() {
  return (
    <div className="about-native">
      <div className="about-native-head">
        <span className="about-native-info" aria-hidden>i</span>
        <strong>Paranoia {CURRENT_VERSION}</strong>
      </div>
      <p>A living notch for Windows. Music, lyrics, focus timer, water reminder, to-do and file shelf.</p>
      <p>Made by d2rkzzz.</p>
      <p>Lyrics provided by LRCLIB (lrclib.net), a community-contributed database.</p>
      <p>Weather data from Open-Meteo. Prayer times from Aladhan.</p>
      <div className="about-native-foot">
        <button className="about-native-ok" onClick={() => void import("@tauri-apps/api/window").then((m) => m.getCurrentWindow().close())}>
          OK
        </button>
      </div>
    </div>
  );
}
