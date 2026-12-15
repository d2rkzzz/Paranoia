import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import iconUrl from "../../assets/icon.svg";
import { Icon } from "../ui/Icon";

const open = (url: string) => void invoke("open_url", { url });

function Row({ label, value, onClick, badge }: { label: string; value: string; onClick?: () => void; badge?: string }) {
  const inner = (
    <>
      <span className="grow">{label}</span>
      {badge && <span className="chip about-badge">{badge}</span>}
      <span className="faint">{value}</span>
      {onClick && <span className="faint">›</span>}
    </>
  );
  return onClick ? (
    <button className="item about-row" onClick={onClick}>{inner}</button>
  ) : (
    <div className="item about-row">{inner}</div>
  );
}

export function About() {
  const [whatsNew, setWhatsNew] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deleted, setDeleted] = useState(false);
  const deleteAll = async () => {
    await invoke("kv_clear");
    await invoke("clip_clear_all");
    try { localStorage.clear(); } catch { /* cache only */ }
    setConfirmDelete(false);
    setDeleted(true);
  };
  return (
    <div className="about-page">
      <div className="about-hero">
        <div className="about-icon-wrap"><img src={iconUrl} alt="" /></div>
        <h1>Paranoia</h1>
        <div className="faint">Version 0.1.0</div>
        <p className="about-tag">A living notch for Windows</p>
        <div className="about-chips">
          {["Music", "Lyrics", "Ask", "Focus", "Shelf", "Clipboard", "OCR", "Prayer"].map((c) => (
            <span key={c} className="chip">{c}</span>
          ))}
        </div>
        <p className="about-free">Free forever — no account, no sign-in, no tracking.</p>
        <button className="btn about-coffee" onClick={() => open("https://ko-fi.com/d2rkzzz")}>
          <Icon name="coffee" size={15} />
          Buy me a coffee
        </button>
      </div>

      <h2>Info</h2>
      <div className="list">
        <Row label="What's new in 0.1.0" value="" badge="New" onClick={() => setWhatsNew((v) => !v)} />
        {whatsNew && (
          <div className="item about-news">
            Liquid Glass B, clock pill, Media Player styles, Appearance themes and fonts,
            customizable shortcuts, Sections, minimized mini notch, multi-session music
            controls and idle/GPU optimizations.
          </div>
        )}
        <Row label="Website" value="github.com/d2rkzzz/Paranoia" onClick={() => open("https://github.com/d2rkzzz/Paranoia")} />
        <Row label="Lyrics" value="LRCLIB" onClick={() => open("https://lrclib.net")} />
        <Row label="Weather" value="Open-Meteo" onClick={() => open("https://open-meteo.com")} />
        <Row label="Prayer times" value="Aladhan" onClick={() => open("https://aladhan.com")} />
        <Row label="Privacy policy" value="PRIVACY.md" onClick={() => open("https://github.com/d2rkzzz/Paranoia/blob/main/PRIVACY.md")} />
        <Row label="Made by" value="d2rkzzz" />
      </div>

      <h2>Privacy</h2>
      <ul className="steps">
        <li>Your data (settings, to-dos, clipboard history, Gemini key) is stored only on this PC.</li>
        <li>
          Network requests go only to the free services you use: LRCLIB, Open-Meteo, Aladhan,
          open.er-api.com (currency), Google Gemini with your key, and your own calendar iCal link.
        </li>
        <li>For Windows 10 (1809 or later) and Windows 11, 64-bit. MIT licensed.</li>
      </ul>
      <div className="row" style={{ marginTop: 18 }}>
        <button className="btn" onClick={() => invoke("quit")}>Exit Paranoia</button>
        {!confirmDelete && !deleted && (
          <button className="btn" onClick={() => setConfirmDelete(true)}>Delete all my data</button>
        )}
        {confirmDelete && (
          <>
            <button className="btn" onClick={() => void deleteAll()}>Yes, delete everything</button>
            <button className="btn" onClick={() => setConfirmDelete(false)}>Cancel</button>
          </>
        )}
      </div>
      {confirmDelete && (
        <p className="faint" style={{ marginTop: 8 }}>
          This deletes your settings, to-dos, clipboard history, shelf, calendar links and
          Gemini key from this PC. It cannot be undone.
        </p>
      )}
      {deleted && (
        <p className="faint" style={{ marginTop: 8 }}>
          Done. Restart Paranoia to start fresh.
        </p>
      )}
    </div>
  );
}

/** Small native-style dialog from tray > About Paranoia (separate from Settings > About). */
export function AboutDialog() {
  return (
    <div className="about-native">
      <div className="about-native-head">
        <span className="about-native-info" aria-hidden>i</span>
        <strong>Paranoia 0.1.0</strong>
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
