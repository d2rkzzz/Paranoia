import { invoke } from "@tauri-apps/api/core";
import { CURRENT_VERSION } from "../lib/update";
import { useEffect, useState } from "react";
import { kvGet, kvSet } from "../lib/store";
import { BADGE_CLAIM_ENABLED, verifyBadgeToken, yearBadge, type Badge } from "../lib/badge";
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

/** Year badge medallion: the two eyes in a gold ring, year stamped under. */
function YearBadgeRow({ label }: { label: string }) {
  const year = label.match(/\d{4}/)?.[0] ?? "";
  return (
    <div className="item about-row about-year-row">
      <span className="about-year-medal" aria-hidden>
        <svg viewBox="0 0 256 256" focusable="false">
          <circle cx="128" cy="128" r="112" fill="#1e1e28" />
          <circle cx="128" cy="128" r="112" fill="none" stroke="#e8b45a" strokeWidth="10" />
          <circle cx="128" cy="128" r="94" fill="none" stroke="rgba(255,255,255,0.14)" strokeWidth="3" />
          <circle cx="96" cy="104" r="27" fill="#9b8cff" />
          <circle cx="160" cy="104" r="27" fill="#ffb06b" />
          <circle cx="96" cy="104" r="11" fill="#17171f" />
          <circle cx="160" cy="104" r="11" fill="#17171f" />
          <circle cx="88" cy="96" r="5" fill="#ffffff" opacity="0.85" />
          <circle cx="152" cy="96" r="5" fill="#ffffff" opacity="0.85" />
          <line x1="84" y1="152" x2="172" y2="152" stroke="rgba(255,255,255,0.18)" strokeWidth="3" strokeLinecap="round" />
          <text x="128" y="196" textAnchor="middle" fontSize="42" fontWeight="600" letterSpacing="3" fill="#f1f0f5">{year}</text>
        </svg>
      </span>
      <span className="grow about-year-text">
        <span>{label}</span>
        <span className="faint">Year badge</span>
      </span>
    </div>
  );
}

export function About() {
  const [whatsNew, setWhatsNew] = useState(false);
  const [year, setYear] = useState<string | null>(null);
  const [badge, setBadge] = useState<Badge | null>(null);
  const [token, setToken] = useState("");
  const [badgeMsg, setBadgeMsg] = useState("");
  useEffect(() => {
    void kvGet<number>("firstRunUtc", 0).then((v) => {
      if (v) setYear(yearBadge(v));
      else void kvSet("firstRunUtc", Date.now()).then(() => setYear(yearBadge(Date.now())));
    }).catch(() => {});
    void kvGet<string>("badgeToken", "").then(async (t) => {
      if (t) setBadge(await verifyBadgeToken(t));
    }).catch(() => {});
  }, []);
  const claimBadge = async () => {
    const b = await verifyBadgeToken(token);
    if (!b) { setBadgeMsg("That token did not verify. Check it and try again."); return; }
    await kvSet("badgeToken", token.trim()).catch(() => {});
    setBadge(b);
    setToken("");
    setBadgeMsg("");
  };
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
            The collapsed pill can now hold two things at once: a Focus
            timer or clock with a small bubble beside it for music or a
            meeting that is about to start. Meeting Radar warns you
            before a call and puts Join, Snooze and Dismiss in the pill.
            Clipboard history cleans tracking links and turns JSON,
            colours and timestamps into one-tap copies. The pill takes
            its accent colour from the album cover. There is also a
            portable zip: unzip it anywhere, run it, and everything
            stays in that folder. Developer mode in Settings adds Glass
            screenshot tools, including an export hotkey.
          </div>
        )}
        <Row label="Website" value="github.com/d2rkzzz/Paranoia" onClick={() => open("https://github.com/d2rkzzz/Paranoia")} />
        <Row label="Lyrics" value="LRCLIB" onClick={() => open("https://lrclib.net")} />
        <Row label="Weather" value="Open-Meteo" onClick={() => open("https://open-meteo.com")} />
        <Row label="Prayer times" value="Aladhan" onClick={() => open("https://aladhan.com")} />
        <Row label="Made by" value="d2rkzzz" />
      </div>

      <h2>Badges</h2>
      <div className="list">
        {year && <YearBadgeRow label={year} />}
        {badge ? (
          <Row label={`${badge.tier === "og" ? "OG" : "Supporter"} · Issued to ${badge.holder}`} value={badge.ver ? `since ${badge.ver}` : ""} badge={badge.tier === "og" ? "OG" : "Supporter"} />
        ) : BADGE_CLAIM_ENABLED ? (
          <div className="item about-badge-claim">
            <span className="grow">Have an OG or Supporter token?</span>
            <input className="field" aria-label="Badge token" placeholder="PRN1.…" value={token}
              onChange={(e) => setToken(e.target.value)} />
            <button className="btn sm" disabled={!token.trim()} onClick={() => void claimBadge()}>Claim</button>
          </div>
        ) : null}
      </div>
      {badgeMsg && <p className="hint" role="alert">{badgeMsg}</p>}
      <p className="about-privacy">
        Badges are a cosmetic thank-you, checked on this PC only. They are
        not DRM and not proof of identity, and the year badge only says
        when this install first ran.
      </p>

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
