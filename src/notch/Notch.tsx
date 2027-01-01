import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { lazy, memo, Suspense, useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { Icon } from "../ui/Icon";
import { fmtTime, mediaControl, mediaSelect, mediaSetFollow, mediaSetSpotifyOnly, useEvent, useMedia, useMinuteClock, PanelOpen, type Media } from "../lib/hooks";
import { focusRemaining, useCalendar, useFocus } from "../lib/data";
import { kvSet, useKv, useSettings, type IdleItemId, type Note, type Settings } from "../lib/store";
import { moon, nextPrayer, resolvePlace, weather, weatherKind, weatherText, type Weather } from "../lib/world";
import { fmtClock, MoonGlyph } from "../widgets/Widgets";
import { Home } from "./Home";
import { keyAction, type KeyTarget } from "../lib/keys";
import { useLyrics } from "../lib/lyrics";
import { Services, OV_EVENT, flash, snoozeTodo, type Ov } from "./Services";
import { installAnyUpdate, isPortableBuild } from "../lib/update";
import { useMotionOK, usePresence, springAt, springRetarget, type Spring } from "../lib/motion";
import { useAwake } from "../lib/awake";
import { pillDisplay, formatFocusRemaining, focusProgress, liveActivities } from "../lib/focus-pill";
import { pickAccent } from "../lib/palette";
import { meetingElapsed } from "../lib/meeting";
import { enqueueFileCard, fileCardCopyLabel, fileCardExtLabel, fileCardMeta, fileCardTitle, FILE_CARD_MS, type FileCard } from "../lib/filecard";

// Lazy tabs: only Home loads with the pill; the rest split out and
// preload on idle so first click still feels instant.
const Calendar = lazy(() => import("./Calendar").then((m) => ({ default: m.Calendar })));
const Tasks = lazy(() => import("./Tasks").then((m) => ({ default: m.Tasks })));
const Tools = lazy(() => import("./Tools").then((m) => ({ default: m.Tools })));
const Shelf = lazy(() => import("./Shelf").then((m) => ({ default: m.Shelf })));
const Clipboard = lazy(() => import("./Clipboard").then((m) => ({ default: m.Clipboard })));
const preloadTabs = () => { void import("./Calendar"); void import("./Tasks"); void import("./Tools"); void import("./Shelf"); void import("./Clipboard"); };

// Open-window width; must match dims() in src-tauri/src/notch.rs.
const winW = (scale: number) => (scale <= 1.05 ? 760 : 680 * scale + 46);
const OPEN_W = 680;
const MINIMAL_HOME_W = 552; // single source: CSS inner is width:100% of content box
const OPEN_H = 402;
const MIN_W = 600;
const MIN_H = 356;

type Tab = "home" | "calendar" | "tasks" | "tools" | "shelf";
type ShelfPage = "shelf" | "clipboard";
const TABS: { id: Tab; name: string; icon: string; accent: string }[] = [
  { id: "home", name: "Home", icon: "home", accent: "#F45D66" },
  { id: "calendar", name: "Calendar", icon: "today", accent: "#3B9EFF" },
  { id: "tasks", name: "To-do", icon: "tasks", accent: "#4CD964" },
  { id: "tools", name: "Tools", icon: "tools", accent: "#8E7CFF" },
  { id: "shelf", name: "Shelf", icon: "shelf", accent: "#E8B04A" },
];

// Odometer clock: only the digit that changed rolls in, the rest stay put.
function OdoTime({ text }: { text: string }) {
  return (
    <span className="odo" aria-label={text}>
      {[...text].map((ch, i) => (
        <span key={`${i}-${ch}`} className={/\d/.test(ch) ? "odo-digit" : undefined} aria-hidden="true">{ch === " " ? "\u00A0" : ch}</span>
      ))}
    </span>
  );
}

function BtRing({ battery, name }: { battery: number; name: string }) {
  return (
    <span className={`ov-bt-ring pill-bt-ring${battery <= 20 ? " low" : ""}`} style={{ "--bt-off": 100 - battery } as CSSProperties} role="img" aria-label={`${name} battery ${battery}%`} title={`${name} · ${battery}%`}>
      <svg viewBox="0 0 36 36" width="24" height="24" aria-hidden="true">
        <circle className="ov-bt-ring-track" cx="18" cy="18" r="15.5" pathLength="100" />
        <circle className="ov-bt-ring-fill" cx="18" cy="18" r="15.5" pathLength="100" />
      </svg>
      <span className="ov-bt-ring-num tnum">{battery}</span>
    </span>
  );
}

function OverlayView({ ov, onDismiss, onHold, closing }: { ov: Ov; onDismiss: () => void; onHold: () => void; closing?: boolean }) {
  const [upd, setUpd] = useState<string | null>(null);
  const [updFailed, setUpdFailed] = useState(false);
  const [portable, setPortable] = useState(false);
  useEffect(() => { void isPortableBuild().then(setPortable); }, []);
  const motionOK = useMotionOK();
  // Identity is what the HUD is, not its value: same-kind ticks keep the
  // layer mounted so the bar glides in place and the entrance never
  // restarts per tick. A kind change crossfades the old layer out under
  // the new one inside the same shell, instead of remounting the whole
  // pill content with a fresh entrance pop.
  const id = `${ov.kind}:${ov.updateVersion ?? ov.snoozeTodoId ?? ""}`;
  const [layerId, setLayerId] = useState(id);
  const [prev, setPrev] = useState<Ov | null>(null);
  const lastOv = useRef(ov);
  if (layerId !== id) {
    setPrev(motionOK ? lastOv.current : null);
    setLayerId(id);
  }
  useEffect(() => { lastOv.current = ov; });
  useEffect(() => {
    if (!prev) return;
    const t = window.setTimeout(() => setPrev(null), 190);
    return () => window.clearTimeout(t);
  }, [prev]);
  // A different update must not inherit the last one's download state
  // now that the shell survives kind changes.
  useEffect(() => { setUpd(null); setUpdFailed(false); }, [ov.updateVersion]);

  const content = (o: Ov) => {
    if (o.kind === "volume" || o.kind === "brightness") {
      const pct = Math.round(o.value * 100);
      const muted = o.kind === "volume" && o.on;
      const icon = o.kind === "brightness" ? "sun" : muted || pct === 0 ? "mute" : "volume";
      return (
        <>
          <span className="ov-ico" key={icon}><Icon name={icon} size={16} /></span>
          <div className="ov-bar">
            <div style={{ transform: `scaleX(${(muted ? 0 : pct) / 100})` }} />
          </div>
          {/* Keyed by muted only: the number itself updates in place per
              tick, the swap fade runs just for Muted <-> number. */}
          <span className="ov-val ov-swap tnum" key={muted ? "muted" : "num"}>{muted ? "Muted" : pct}</span>
        </>
      );
    }
    if (o.kind === "bluetooth") {
      const [name, kind] = o.label.split("\u0001");
      const icon = ["headset", "gamepad", "mouse", "keyboard"].includes(kind) ? kind : "bluetooth";
      const battery = o.value >= 0 ? Math.min(100, Math.round(o.value)) : null;
      return (
        <>
          <span className="ov-bt-icon ov-ico" key={icon}>
            <Icon name={icon} size={18} />
          </span>
          <span className="ov-bt-text">
            <span className="ov-bt-title ov-swap ellipsis" key={name}>{name} Connected</span>
            <span className="ov-bt-sub">Bluetooth</span>
          </span>
          {battery !== null ? (
            <span
              className={`ov-bt-ring${battery <= 20 ? " low" : ""}`}
              style={{ "--bt-off": 100 - battery } as CSSProperties}
              role="img"
              aria-label={`Battery ${battery}%`}
            >
              <svg viewBox="0 0 36 36" width="36" height="36" aria-hidden="true">
                <circle className="ov-bt-ring-track" cx="18" cy="18" r="15.5" pathLength="100" />
                <circle className="ov-bt-ring-fill" cx="18" cy="18" r="15.5" pathLength="100" />
              </svg>
              <span className="ov-bt-ring-num tnum">
                {battery}
                <small>%</small>
              </span>
            </span>
          ) : (
            <Icon name="bluetooth" size={15} className="grad-icon" />
          )}
        </>
      );
    }
    if (o.kind === "mic") {
      return (
        <>
          <span className="ov-ico" key={o.on ? "muted" : "on"}><Icon name="mic" size={16} className={o.on ? "" : "grad-icon"} /></span>
          <span className="ov-text ov-swap" key={o.label || (o.on ? "muted" : "on")}>{o.label || `Microphone ${o.on ? "muted" : "on"}`}</span>
        </>
      );
    }
    if (o.kind === "caps" || o.kind === "num" || o.kind === "scroll") {
      const lock = { caps: ["caps", "Caps Lock"], num: ["keyboard", "Num Lock"], scroll: ["mouse", "Scroll Lock"] }[o.kind];
      return (
        <>
          <span className="ov-ico" key={`${lock[0]}-${o.on}`}><Icon name={lock[0]} size={16} className={o.on ? "grad-icon" : ""} /></span>
          <span className="ov-text ov-swap" key={o.on ? "on" : "off"}>{lock[1]} {o.on ? "on" : "off"}</span>
        </>
      );
    }
    if (o.kind === "lang") {
      const [native, code] = o.label.split("\u0001");
      return (
        <>
          <span className="ov-ico" key="globe"><Icon name="globe" size={16} /></span>
          <span className="ov-text ov-swap ellipsis" key={code}>{native || code}</span>
          <span className="chip" key={`chip-${code}`}>{code}</span>
        </>
      );
    }
    if (o.updateVersion) {
      return (
        <>
          <span className="ov-ico" key="spark"><Icon name="spark" size={16} className="grad-icon" /></span>
          <span className="ov-text ov-swap ellipsis" key={updFailed ? "failed" : o.label}>{updFailed ? "Update failed" : o.label}</span>
          <button
            className="ov-update"
            disabled={upd !== null && !updFailed}
            onClick={() => {
              onHold(); // keep progress/failure on screen past the 30s auto-dismiss
              setUpdFailed(false);
              setUpd("Downloading…");
              installAnyUpdate((pct) => setUpd(pct === null ? "Downloading…" : `Downloading ${pct}%`))
                .catch(() => { setUpdFailed(true); setUpd("Retry"); });
            }}
          >
            {upd ?? (portable ? "Update portable" : "Download & restart")}
          </button>
          <button className="ov-snooze" onClick={() => { void kvSet("updateLaterVersion", o.updateVersion); onDismiss(); }}>Later</button>
        </>
      );
    }
    if (o.meetingUrl) {
      return (
        <>
          <span className="ov-ico" key="today"><Icon name="today" size={16} className="grad-icon" /></span>
          <span className="ov-text ov-swap ellipsis" key={o.label}>{o.label}</span>
          <button className="ov-update" onClick={() => { void invoke("open_url", { url: o.meetingUrl }).catch(() => {}); onDismiss(); }}>Join</button>
          <button className="ov-snooze" onClick={() => { void kvSet(`meetingSnooze:${o.meetingId}`, Date.now() + 5 * 60_000); onDismiss(); }}>Snooze 5m</button>
          <button className="ov-snooze" onClick={() => { void kvSet(`meetingDismiss:${o.meetingId}`, true); onDismiss(); }}>Dismiss</button>
        </>
      );
    }
    return (
      <>
        <span className="ov-ico" key={o.icon ?? "bell"}><Icon name={o.icon ?? "bell"} size={16} className="grad-icon" /></span>
        <span className="ov-text ov-swap ellipsis" key={o.label}>{o.label}</span>
        {o.snoozeTodoId && (
          <button className="ov-snooze" onClick={() => { void snoozeTodo(o.snoozeTodoId!); onDismiss(); }}>
            Snooze 10m
          </button>
        )}
      </>
    );
  };

  return (
    <div className={`ov${closing ? " is-closing" : ""}`}>
      {prev && (
        <div className={`ov-layer ov-layer-out${prev.kind === "bluetooth" ? " ov-bt" : ""}`} aria-hidden="true" inert>
          {content(prev)}
        </div>
      )}
      <div className={`ov-layer${prev ? " ov-layer-in" : ""}${ov.kind === "bluetooth" ? " ov-bt" : ""}`} key={id}>
        {content(ov)}
      </div>
    </div>
  );
}

/** Screenshot/download live card in the wide pill. Hover or keyboard
 *  focus pauses the auto-dismiss (parent timer); Open is disabled for
 *  programs/scripts/shortcuts, Reveal always works. */
function FileCardView({ card, onDismiss, onPause, closing }: { card: FileCard; onDismiss: () => void; onPause: (paused: boolean) => void; closing?: boolean }) {
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");
  const act = async (cmd: string, args: Record<string, unknown>, dismissAfter: boolean) => {
    try {
      await invoke(cmd, args);
      setError("");
      if (dismissAfter) onDismiss();
      else {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1600);
      }
    } catch (e) {
      setError(typeof e === "string" ? e : "That did not work. Use Reveal instead.");
    }
  };
  return (
    <div
      className={`ov fc${closing ? " is-closing" : ""}`}
      key={`${card.path}-${card.at}`}
      role="status"
      aria-label={`${fileCardTitle(card)}: ${card.name}`}
      onMouseEnter={() => onPause(true)}
      onMouseLeave={() => onPause(false)}
      onFocus={() => onPause(true)}
      onBlur={() => onPause(false)}
    >
      {card.thumb ? (
        <img className="fc-thumb" src={card.thumb} alt="" />
      ) : (
        <span className="fc-badge" aria-hidden="true">{fileCardExtLabel(card)}</span>
      )}
      <span className="fc-text">
        <span className="fc-title">{fileCardTitle(card)}</span>
        <span className="fc-name ellipsis" title={card.name}>{card.name}</span>
        <span key={error || "ok"} className={`fc-meta ellipsis${error ? " fc-error m-shake" : ""}`} role={error ? "alert" : undefined}>{error || fileCardMeta(card)}</span>
        <span className="fc-actions">
        <button
          className="ov-update fc-open"
          disabled={card.openBlocked}
          title={card.openBlocked ? "Programs, scripts and shortcuts do not open from a file card" : `Open ${card.name}`}
          onClick={() => void act("file_card_open", { path: card.path }, true)}
        >
          Open
        </button>
        <button
          className="ov-snooze"
          title={card.ext === "png" ? "Copy the image" : "Copy the file"}
          onClick={() => void act("file_card_copy", { path: card.path, asImage: card.ext === "png" }, false)}
        >
          <span key={String(copied)} className="w-val">{copied ? "Copied" : fileCardCopyLabel(card)}</span>
        </button>
        <button className="ov-snooze" title="Show in Explorer" onClick={() => void act("file_card_reveal", { path: card.path }, true)}>
          Reveal
        </button>
          <button className="ov-snooze" onClick={onDismiss}>Dismiss</button>
        </span>
      </span>
    </div>
  );
}

/** Vibrant accent sampled from the album art once per cover change,
 *  used for the Glass tint and the living palette. Undefined (accent
 *  fallback in CSS) when there is no cover or it cannot be sampled. */
function useCoverTint(cover: string | null): string | undefined {
  const [tint, setTint] = useState<string | undefined>(undefined);
  useEffect(() => {
    if (!cover) {
      setTint(undefined);
      return;
    }
    let alive = true;
    const img = new Image();
    img.onload = () => {
      try {
        const c = document.createElement("canvas");
        c.width = c.height = 24;
        const ctx = c.getContext("2d", { willReadFrequently: true });
        if (!ctx) return;
        ctx.drawImage(img, 0, 0, 24, 24);
        if (alive) setTint(pickAccent(ctx.getImageData(0, 0, 24, 24).data));
      } catch {
        if (alive) setTint(undefined);
      }
    };
    img.onerror = () => alive && setTint(undefined);
    img.src = cover;
    return () => {
      alive = false;
    };
  }, [cover]);
  return tint;
}


/** The app icon's purple + gold dots as eyes: black backdrop fades in,
 *  eyes face front, look left, look right, back to front as the black
 *  fades out. Eyes always round and full, no close phase. Transform/opacity only; base
 *  state is static open eyes, so Reduce GPU / reduced motion just show
 *  the logo. */
function IdleLogo({ seconds }: { seconds: number }) {
  const dur = { animationDuration: `${seconds}s` } as CSSProperties;
  return (
    <svg className="idle-logo" viewBox="0 0 232 34" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
      <defs>
        <radialGradient id="idle-eye-p" cx="38%" cy="32%" r="80%">
          <stop offset="0%" stopColor="#e9d5ff" />
          <stop offset="45%" stopColor="#a855f7" />
          <stop offset="100%" stopColor="#6d28d9" />
        </radialGradient>
        <radialGradient id="idle-glow-p" cx="50%" cy="50%" r="50%">
          <stop offset="0%" stopColor="#a855f7" stopOpacity="0.55" />
          <stop offset="55%" stopColor="#a855f7" stopOpacity="0.22" />
          <stop offset="100%" stopColor="#a855f7" stopOpacity="0" />
        </radialGradient>
        <radialGradient id="idle-glow-g" cx="50%" cy="50%" r="50%">
          <stop offset="0%" stopColor="#f59e0b" stopOpacity="0.55" />
          <stop offset="55%" stopColor="#f59e0b" stopOpacity="0.22" />
          <stop offset="100%" stopColor="#f59e0b" stopOpacity="0" />
        </radialGradient>
        <radialGradient id="idle-eye-g" cx="38%" cy="32%" r="80%">
          <stop offset="0%" stopColor="#fef3c7" />
          <stop offset="45%" stopColor="#f59e0b" />
          <stop offset="100%" stopColor="#b45309" />
        </radialGradient>
      </defs>
      {/* Full-pill black backdrop fades in at the start, out at the end.
          Base opacity is 0, so Reduce GPU / reduced motion show the plain
          static eyes on the normal pill. */}
      <rect className="idle-bg" style={dur} x="-40" y="-10" width="312" height="54" fill="#000" />
      <g className="idle-eyes" style={dur}>
        <g className="idle-eye idle-eye-l" style={dur}>
          <circle cx="96" cy="17" r="24" fill="url(#idle-glow-p)" />
          <circle cx="96" cy="17" r="13" fill="url(#idle-eye-p)" />
          <g className="idle-pupil" style={dur}>
            <circle cx="96" cy="17" r="5.4" fill="#160a24" />
            <circle cx="93.8" cy="14.6" r="1.9" fill="#fff" opacity="0.9" />
          </g>
        </g>
        <g className="idle-eye idle-eye-r" style={dur}>
          <circle cx="136" cy="17" r="24" fill="url(#idle-glow-g)" />
          <circle cx="136" cy="17" r="13" fill="url(#idle-eye-g)" />
          <g className="idle-pupil" style={dur}>
            <circle cx="136" cy="17" r="5.4" fill="#241203" />
            <circle cx="133.8" cy="14.6" r="1.9" fill="#fff" opacity="0.9" />
          </g>
        </g>
      </g>
    </svg>
  );
}

type IdleData = { weather: Weather | null; weatherAt: number; prayer: { name: string; at: Date } | null };

/** Weather/prayer for the idle rotation, fetched only while rotation is on
 *  and the item is selected (world.ts caches both). */
function useIdleData(s: Settings, active: boolean): IdleData {
  const [data, setData] = useState<IdleData>({ weather: null, weatherAt: 0, prayer: null });
  const wantWeather = active && (s.idleRotation.items.includes("weather") || s.minimal);
  const wantPrayer = active && s.idleRotation.items.includes("prayer");
  const placeKey = `${s.useMyLocation}:${s.place?.lat ?? ""},${s.place?.lon ?? ""}`;
  const idleKey = `${placeKey}:${s.tempUnit}:${s.prayerMethod}:${s.prayerSchool}`;
  const idleKeyRef = useRef(idleKey);
  useEffect(() => {
    // A new place/method/unit must not keep showing the old place's
    // weather or prayer while (or if) the refresh fails.
    if (idleKeyRef.current !== idleKey) {
      idleKeyRef.current = idleKey;
      setData({ weather: null, weatherAt: 0, prayer: null });
    }
  }, [idleKey]);
  useEffect(() => {
    if (!wantWeather && !wantPrayer) return;
    let alive = true;
    const load = async () => {
      const place = await resolvePlace(s.useMyLocation, s.place).catch(() => null);
      if (!place || !alive) return;
      const [w, pr] = await Promise.all([
        wantWeather ? weather(place, s.tempUnit).catch(() => null) : Promise.resolve(null),
        wantPrayer ? nextPrayer(place, s.prayerMethod, s.prayerSchool).then((r) => r.next).catch(() => null) : Promise.resolve(null),
      ]);
      // A failed refresh keeps the last reading only while it is fresh;
      // past 45 minutes it drops out of the rotation instead of lying.
      if (alive) setData((d) => ({
        weather: w ?? (Date.now() - d.weatherAt < 45 * 60_000 ? d.weather : null),
        weatherAt: w ? Date.now() : d.weatherAt,
        prayer: pr ?? (d.prayer && d.prayer.at.getTime() > Date.now() ? d.prayer : null),
      }));
    };
    void load();
    const t = setInterval(load, 10 * 60_000);
    return () => {
      alive = false;
      clearInterval(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wantWeather, wantPrayer, placeKey, s.tempUnit, s.prayerMethod, s.prayerSchool]);
  return data;
}

const sectionsKeyOf = (x: unknown) => JSON.stringify(x);


/** Shelf section with Clipboard merged in: bottom-right toggle swaps the
 *  two pages in a reserved row, so it never covers tiles or the list. */
function ShelfSection({ page, setPage, dragOver }: { page: ShelfPage; setPage: (p: ShelfPage) => void; dragOver: boolean }) {
  const shown: ShelfPage = dragOver ? "shelf" : page;
  return (
    <div className="shelf-clip">
      <div key={shown} className={`shelf-clip-page ${shown === "clipboard" ? "slide-l" : "slide-r"}`}>
        {shown === "shelf" ? <Shelf dragOver={dragOver} /> : <Clipboard />}
      </div>
      <div className="shelf-clip-toggle" role="tablist" aria-label="Shelf or Clipboard">
        <button role="tab" aria-selected={shown === "shelf"} className={shown === "shelf" ? "on" : ""} onClick={() => setPage("shelf")}>
          <Icon name="shelf" size={13} /><span className="sc-label">Shelf</span>
        </button>
        <button role="tab" aria-selected={shown === "clipboard"} className={shown === "clipboard" ? "on" : ""} onClick={() => setPage("clipboard")}>
          <Icon name="clip" size={13} /><span className="sc-label">Clipboard</span>
        </button>
      </div>
    </div>
  );
}

/** Panel page, memoised: the lyric-pill position tick re-renders Notch
 *  twice a second while music plays, and the invisible panel page must
 *  not re-render with it. Callers freeze `position` while closed, so the
 *  props only change when something the page shows actually changes. */
const PanelPage = memo(function PanelPage({ tab, dir, open, media, cover, position, dragOver, shelfPage, setShelfPage }: {
  tab: Tab; dir: "forward" | "back" | "none"; open: boolean; media: Media; cover: string | null; position: number; dragOver: boolean;
  shelfPage: ShelfPage; setShelfPage: (p: ShelfPage) => void;
}) {
  const page = (t: Tab) => (<>
    {t === "home" && <Home media={media} cover={cover} position={position} />}
    {t === "calendar" && <Calendar />}
    {t === "tasks" && <Tasks />}
    {t === "tools" && <Tools />}
    {t === "shelf" && <ShelfSection page={shelfPage} setPage={setShelfPage} dragOver={dragOver} />}
  </>);
  return (
    <PanelOpen.Provider value={open}>
      <div className="panel-pages">
        <div key={tab} className="panel-page" data-dir={dir}><Suspense fallback={null}>{page(tab)}</Suspense></div>
      </div>
    </PanelOpen.Provider>
  );
});

export function Notch() {
  const [s, patch, ready] = useSettings();
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<Tab>("home");
  const [shelfPage, setShelfPage] = useState<ShelfPage>("shelf");
  const [notes] = useKv<Note[]>("notifications", []);
  const [ov, setOv] = useState<Ov | null>(null);
  const [bt, setBt] = useState<{ battery: number; name: string } | null>(null);
  // Screenshot/download cards: cards[0] shows, the rest wait
  // (screenshots ahead of downloads). Off in Settings clears them.
  const [fileCards, setFileCards] = useState<FileCard[]>([]);
  const [fcPaused, setFcPaused] = useState(false);
  const fcPausedRef = useRef(false);
  fcPausedRef.current = fcPaused;
  const fileCard = fileCards[0] ?? null;
  useEvent<FileCard>("file-card", (card) => {
    if (!s.fileCards) return;
    setFileCards((prev) => {
      if (!prev.length) return [card];
      // A screenshot jumps a download card that is not being hovered;
      // the download goes back to the front of the waiting queue.
      if (card.kind === "screenshot" && prev[0].kind === "download" && !fcPausedRef.current) {
        return [card, prev[0], ...prev.slice(1)].slice(0, 4);
      }
      return [prev[0], ...enqueueFileCard(prev.slice(1), card)];
    });
  });
  useEffect(() => { if (!s.fileCards) setFileCards([]); }, [s.fileCards]);
  // Cards queued behind the open panel expire instead of flashing
  // stale minutes later when it closes.
  useEffect(() => {
    if (!open) setFileCards((prev) => prev.filter((c) => Date.now() - c.at < 60_000));
  }, [open]);
  // Lock / display-off (power gate) clears any card at once.
  useEvent<boolean>("power-gate", (gated) => { if (gated) setFileCards([]); });
  const [dragOver, setDragOver] = useState(false);
  const { media, cover, position } = useMedia(open || (s.lyrics && s.lyricsInPill));
  const coverTint = useCoverTint(cover);
  const { current: lyricLine } = useLyrics(media, position, s.lyrics && s.lyricsInPill);
  const showLyricPill = s.lyrics && s.lyricsInPill && media.has && !!lyricLine;
  const [focus] = useFocus();
  const awake = useAwake();
  const now = useMinuteClock(open || focus.mode !== "idle");
  const ovTimer = useRef<number>(0);
  // Spotlight pointer tracking, coalesced to one write per frame:
  // pointermove can fire far faster than the display refresh, and each
  // write forced a gradient repaint. Latest position wins.
  const spotRaf = useRef(0);
  const spotPending = useRef<{ island: HTMLElement; target: HTMLElement; x: number; y: number } | null>(null);
  // Rect cache: getBoundingClientRect after last frame's style writes
  // forced a layout per pointer frame. Island/card rects only move on
  // morph/scroll, so 120ms-old rects are exact enough for a glow.
  const spotRects = useRef<{ at: number; island: DOMRect | null; card: HTMLElement | null; cardRect: DOMRect | null }>({ at: 0, island: null, card: null, cardRect: null });
  const spotLast = useRef<{ x: number; y: number } | null>(null);
  const onSpotMove = (e: React.PointerEvent<HTMLDivElement>) => {
    spotPending.current = { island: e.currentTarget, target: e.target as HTMLElement, x: e.clientX, y: e.clientY };
    if (spotRaf.current) return;
    spotRaf.current = requestAnimationFrame(() => {
      spotRaf.current = 0;
      const p = spotPending.current;
      if (!p) return;
      // Sub-2px moves repaint two large gradients for no visible change.
      const last = spotLast.current;
      if (last && Math.abs(p.x - last.x) < 2 && Math.abs(p.y - last.y) < 2) return;
      spotLast.current = { x: p.x, y: p.y };
      const card = p.target.closest?.(".card, .widget, .todo-card, .shelf-tile") as HTMLElement | null;
      const cache = spotRects.current;
      const fresh = performance.now() - cache.at < 120 && cache.island && cache.card === card;
      if (!fresh) {
        cache.at = performance.now();
        cache.island = p.island.getBoundingClientRect();
        cache.card = card;
        cache.cardRect = card ? card.getBoundingClientRect() : null;
      }
      // Rect is scaled by --notch-scale, vars are local px, divide it out.
      const set = (el: HTMLElement, r: DOMRect) => {
        const k = el.offsetWidth ? r.width / el.offsetWidth : 1;
        el.style.setProperty("--spot-x", `${(p.x - r.left) / k}px`);
        el.style.setProperty("--spot-y", `${(p.y - r.top) / k}px`);
      };
      if (cache.island) set(p.island, cache.island);
      if (card && cache.cardRect) set(card, cache.cardRect);
    });
  };

  // Dynamic cover background: any media source with a cover (Brave,
  // Spotify, paused too), whole island. Guaranteed clip: the cover is
  // pre-blurred on a tiny canvas and painted as the island's own
  // background, so it can never overflow the border radius (the old
  // blurred <img> layer squared/cut the corners in WebView2).
  const dynOn = s.dynamicBg && !s.reduceGpu && s.notchStyle !== "glass" && media.has && !!cover;
  const [dynImg, setDynImg] = useState("");
  useEffect(() => {
    if (!dynOn || !cover) { setDynImg(""); return; }
    let alive = true;
    const img = new Image();
    img.onload = () => {
      if (!alive) return;
      try {
        const c = document.createElement("canvas");
        c.width = 96; c.height = 96;
        const g = c.getContext("2d");
        if (!g) { setDynImg(""); return; }
        g.filter = "blur(6px) saturate(1.3)";
        g.drawImage(img, -8, -8, 112, 112);
        setDynImg(c.toDataURL("image/jpeg", 0.8));
      } catch {
        if (alive) setDynImg("");
      }
    };
    img.onerror = () => { if (alive) setDynImg(""); };
    img.src = cover;
    return () => { alive = false; };
  }, [dynOn, cover]);

  // Actionable overlays (update download, snooze) must not be wiped by a
  // volume/caps flash, and queue behind each other instead of replacing.
  const ovRef = useRef<Ov | null>(null);
  const ovQueue = useRef<{ o: Omit<Ov, "at">; ms: number }[]>([]);
  const ovHeld = useRef(false);
  const actionable = (o: { snoozeTodoId?: string; updateVersion?: string; meetingUrl?: string }) => !!(o.snoozeTodoId || o.updateVersion || o.meetingUrl);
  const showOvNow = (o: Omit<Ov, "at">, ms: number) => {
    const cur = ovRef.current;
    const next = { ...o, at: cur && cur.kind === o.kind && !actionable(o) ? cur.at : Date.now() };
    ovRef.current = next;
    ovHeld.current = false;
    setOv(next);
    window.clearTimeout(ovTimer.current);
    ovTimer.current = window.setTimeout(advanceOv, ms);
  };
  const advanceOv = () => {
    const q = ovQueue.current.shift();
    if (q) showOvNow(q.o, q.ms);
    else { ovRef.current = null; setOv(null); }
  };
  const showOv = (o: Omit<Ov, "at">, ms = 1700) => {
    const cur = ovRef.current;
    if (cur && actionable(cur)) {
      // Volume/caps flashes stay suppressed over an actionable pill,
      // but note flashes (calendar, prayer, reminders) queue behind it
      // instead of being lost. Duplicates collapse; queue is capped.
      if (!actionable(o) && o.kind !== "note") return;
      if (o.updateVersion && cur.updateVersion === o.updateVersion) return; // duplicate
      if (ovQueue.current.some((q) => q.o.kind === o.kind && q.o.label === o.label && q.o.snoozeTodoId === o.snoozeTodoId)) return;
      ovQueue.current.push({ o, ms });
      if (ovQueue.current.length > 5) ovQueue.current.splice(0, ovQueue.current.length - 5);
      return;
    }
    // An actionable card (Join / update / snooze) must not wait
    // behind a plain note flash: show it now, queue the note after.
    if (cur && cur.kind === "note" && !actionable(cur) && actionable(o)) {
      const { at: _at, ...rest } = cur;
      if (!ovQueue.current.some((q) => q.o.kind === rest.kind && q.o.label === rest.label)) {
        ovQueue.current.unshift({ o: rest, ms: 4000 });
      }
      showOvNow(o, ms);
      return;
    }
    // A note already on screen keeps its full time; the next note
    // queues behind it instead of replacing it mid-read.
    if (cur && cur.kind === "note" && o.kind === "note" && cur.label !== o.label) {
      if (!ovQueue.current.some((q) => q.o.kind === o.kind && q.o.label === o.label)) {
        ovQueue.current.push({ o, ms });
        if (ovQueue.current.length > 5) ovQueue.current.splice(0, ovQueue.current.length - 5);
      }
      return;
    }
    showOvNow(o, ms);
  };
  const dismissOv = () => { window.clearTimeout(ovTimer.current); advanceOv(); };
  // A file card beats volume/caps flashes but waits behind actionable
  // overlays (update/snooze) and the open panel; its timer only runs
  // while it is actually on screen and not hovered/focused.
  const fileCardShowing = !!fileCard && !open && !(ov && actionable(ov));
  const ovPresence = usePresence(ov);
  const shownOv = ovPresence.value;
  const fcPresence = usePresence(fileCardShowing ? fileCard : null);
  const shownFc = fcPresence.value;
  const dismissFileCard = () => { setFcPaused(false); setFileCards((prev) => prev.slice(1)); };
  useEffect(() => {
    if (!fileCardShowing || fcPaused) return;
    const t = window.setTimeout(dismissFileCard, FILE_CARD_MS);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fileCardShowing, fcPaused, fileCard?.path, fileCard?.at]);
  // Snooze/update/file-card buttons live in the pill: hold it
  // clickable (no hover-expand, no click-through) while they show.
  useEffect(() => { void invoke("notch_set_hold", { hold: !!(ov?.snoozeTodoId || ov?.updateVersion || ov?.meetingUrl) || fileCardShowing }).catch(() => {}); }, [ov?.snoozeTodoId, ov?.updateVersion, ov?.meetingUrl, fileCardShowing]);
  const holdOv = () => { ovHeld.current = true; window.clearTimeout(ovTimer.current); };

  useEvent<Omit<Ov, "at">>("overlay", (o) => {
    const k = o.kind as keyof typeof s.overlays;
    if (k in s.overlays && !s.overlays[k]) return;
    showOv(o, o.kind === "bluetooth" ? 4200 : 1700);
  });
  useEvent<{ battery: number; name: string } | null>("bluetooth-state", (v) => {
    const next = s.overlays.bluetooth ? v : null;
    setBt((prev) => (prev?.battery === next?.battery && prev?.name === next?.name ? prev : next));
  });
  useEvent<boolean>("notch-expanded", (v) => setOpen(v));
  useEvent("ocr-collapse", () => { setOpen(false); void invoke("notch_collapse").catch(() => {}); });
  const [peek, setPeek] = useState(false);
  useEvent<boolean>("notch-peek", (v) => setPeek(v));
  // HyperGlass engine failed (no D3D11 / capture refused): frosted CSS wash instead.
  const [glassFailed, setGlassFailed] = useState(false);
  useEvent("notch-glass-failed", () => setGlassFailed(true));
  // User order first, hidden sections dropped: tab bar, indicator,
  // wheel/arrow cycling and fallbacks all read this one list.
  const visibleTabs = s.sectionOrder.flatMap((id) => {
    const t = TABS.find((x) => x.id === id);
    return t && s.sections[id] ? [t] : [];
  });
  // Page switching: mouse wheel over the panel header / non-scrollable area,
  // and Left/Right arrows while the panel is open.
  const wheelAt = useRef(0);
  const cycleTab = (dir: 1 | -1) => {
    if (visibleTabs.length < 2) return;
    const i = visibleTabs.findIndex((t) => t.id === tab);
    // Current section may be hidden (opened explicitly): backward lands
    // on the last visible tab, not the second-last.
    const next = i < 0 ? (dir > 0 ? 0 : visibleTabs.length - 1) : (i + dir + visibleTabs.length) % visibleTabs.length;
    setTab(visibleTabs[next].id);
  };
  useEffect(() => {
    if (!open) return;
    const f = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (el.closest("input, textarea, select, [contenteditable], [role='slider']")) return;
      if (e.key === "Escape") { setOpen(false); void invoke("notch_collapse").catch(() => {}); return; }
      if (e.key === "ArrowRight") { cycleTab(1); return; }
      if (e.key === "ArrowLeft") { cycleTab(-1); return; }
      // 1-9 / Space, open panel only (this effect), never global.
      const target: KeyTarget = el.closest("button, a, summary, [role='button'], [role='checkbox'], [role='switch'], [role='tab']")
        ? "interactive"
        : el.closest("[data-scrollable]") ? "scroll" : "plain";
      const act = keyAction({
        key: e.key, ctrl: e.ctrlKey, alt: e.altKey, meta: e.metaKey,
        composing: e.isComposing, repeat: e.repeat, target,
        tabCount: visibleTabs.length,
      });
      if (!act) return;
      e.preventDefault();
      if (act.type === "tab") setTab(visibleTabs[act.index].id);
      else void mediaControl("toggle").catch(() => {});
    };
    window.addEventListener("keydown", f);
    return () => window.removeEventListener("keydown", f);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, tab, sectionsKeyOf(s.sections), sectionsKeyOf(s.sectionOrder)]);
  // Only react when the section toggles themselves change: hiding the current
  // tab moves to the first visible one, but an explicit open (Clipboard
  // shortcut, drag-to-Shelf) may still show a hidden section on purpose.
  const sectionsKey = JSON.stringify(s.sections);
  const prevSections = useRef(sectionsKey);
  useEffect(() => {
    if (prevSections.current === sectionsKey) return;
    prevSections.current = sectionsKey;
    if (visibleTabs.length && !visibleTabs.some((t) => t.id === tab)) setTab(visibleTabs[0].id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sectionsKey]);
  // Tray "Minimize notch": flip the setting; report back for the check mark.
  useEvent<unknown>("toggle-minimized", () => patch({ minimized: !s.minimized }));
  useEffect(() => { void emit("minimized-changed", s.minimized); }, [s.minimized]);
  useEvent<string>("notch-open", (t) => {
    if (t === "clipboard") { setShelfPage("clipboard"); setTab("shelf"); return; }
    if (t === "shelf") setShelfPage("shelf");
    const want = TABS.find((x) => x.id === t);
    if (!want) return;
    // Generic "open panel" (tray / panel shortcut) lands on the first visible
    // section; a specific section shortcut opens that section even if hidden.
    setTab(want.id === "home" ? (visibleTabs[0]?.id ?? "home") : want.id);
  });
  useEvent<{ text: string; copied: boolean }>("ocr-result", ({ text, copied }) =>
    showOv({ kind: "ocr", value: 0, on: true, icon: "scan", label: !text.trim() ? "No text found in that area" : copied ? `Copied ${text.trim().length} characters of text` : "Text found, but copying failed. It is in Tools." }, 2600),
  );
  useEffect(() => {
    const f = (e: Event) => { const d = (e as CustomEvent<Omit<Ov, "at">>).detail; showOv(d, d.updateVersion || d.meetingUrl ? 30_000 : d.snoozeTodoId ? 9000 : 4000); };
    window.addEventListener(OV_EVENT, f);
    return () => window.removeEventListener(OV_EVENT, f);
  }, []);

  // Files dropped on the notch go to the Shelf. The Rust side must pin the
  // panel open for the whole drag (notch_set_dragging): if the hover poller
  // collapses/resizes/toggles click-through mid-drag, Windows cancels the
  // OLE drop and it never arrives, even though enter/over already fired.
  const draggingRef = useRef(false);
  useEffect(() => {
    const setDragging = (v: boolean) => {
      if (draggingRef.current === v) return;
      draggingRef.current = v;
      void invoke("notch_set_dragging", { dragging: v });
    };
    const un = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") {
        // `over` repeats constantly; setDragging only invokes on the edge,
        // and doubles as a fallback if `enter` was somehow missed.
        setDragging(true);
        setDragOver(true);
        setShelfPage("shelf");
        setTab("shelf");
      } else if (p.type === "leave") {
        setDragOver(false);
        setDragging(false);
      } else if (p.type === "drop") {
        // Hover/pin/tab only: Rust owns the shelf write and the one
        // flash (shelf-drag below). Tauri delivers this same drop to
        // both handlers, so saving or flashing here too raced the
        // Rust write and flashed a second, wrong label.
        setDragOver(false);
        setShelfPage("shelf");
        setTab("shelf");
        setDragging(false);
      }
    });
    return () => {
      setDragging(false);
      un.then((f) => f());
    };
  }, []);

  // Rust WindowEvent::DragDrop path: sole shelf writer. It saves,
  // broadcasts kv-changed, and this event carries the one flash.
  useEvent<{ over: boolean; added: number | null; empty: boolean; reason?: string | null }>("shelf-drag", (p) => {
    setDragOver(p.over);
    if (p.over) { setShelfPage("shelf"); setTab("shelf"); }
    if (p.added != null) {
      setShelfPage("shelf");
      setTab("shelf");
      flash(p.empty ? "Nothing to add to the Shelf" : p.added ? `Added ${p.added} to the Shelf`
        : p.reason === "network" ? "Network paths cannot go on the Shelf"
        : p.reason === "full" ? "Shelf is full (200 items)"
        : p.reason === "save" ? "Shelf could not save"
        : "Already on the Shelf", "shelf");
    }
  });

  // Keep the panel open while typing; close it when the window loses focus.
  useEffect(() => {
    const isField = (t: EventTarget | null) => t instanceof HTMLElement && !!t.closest("input, textarea, select, [contenteditable]");
    const fin = (e: FocusEvent) => isField(e.target) && invoke("notch_set_pinned", { pinned: true });
    const fout = (e: FocusEvent) => {
      // Moving between fields keeps the pin; only leaving fields unpins.
      if (isField(e.target) && !isField(e.relatedTarget)) invoke("notch_set_pinned", { pinned: false });
    };
    // Under NOACTIVATE a field click may not focus the window, so
    // activate on pointerdown (before focus) and focus the field once
    // Rust lifts NOACTIVATE + takes foreground.
    const pdown = (e: PointerEvent) => {
      const el = e.target instanceof HTMLElement ? e.target.closest("input, textarea, select, [contenteditable]") : null;
      if (el instanceof HTMLElement && document.activeElement !== el) {
        void invoke("notch_set_pinned", { pinned: true })
          .then(() => el.focus())
          .catch(() => {});
      }
    };
    document.addEventListener("pointerdown", pdown, true);
    document.addEventListener("focusin", fin);
    document.addEventListener("focusout", fout);
    const un = getCurrentWindow().onFocusChanged(({ payload }) => {
      if (!payload) invoke("notch_collapse");
    });
    return () => {
      document.removeEventListener("pointerdown", pdown, true);
      document.removeEventListener("focusin", fin);
      document.removeEventListener("focusout", fout);
      void invoke("notch_set_pinned", { pinned: false }).catch(() => {});
      un.then((f) => f());
    };
  }, []);

  // Idle rotation: cycles the collapsed pill through the chosen items.
  // Media, overlays, mini and a running focus session always win.
  const rot = s.idleRotation;
  const idleData = useIdleData(s, rot.enabled || s.minimal);
  const focusOnEarly = focus.mode !== "idle";
  const worldTz = rot.worldTz && s.clocks.includes(rot.worldTz) ? rot.worldTz : s.clocks[0];
  const available: IdleItemId[] = rot.items.filter((id) => {
    if (id === "weather") return !!idleData.weather;
    if (id === "prayer") return !!idleData.prayer && idleData.prayer.at.getTime() > now.getTime() - 60_000;
    if (id === "world") return !!worldTz;
    return true;
  });
  const rotating =
    rot.enabled && !open && !ov && !fileCard && !media.has && !(s.minimized) &&
    available.length > 0 && !focusOnEarly;
  const [idleIdx, setIdleIdx] = useState(0);
  const [idleCycle, setIdleCycle] = useState(0);
  const idleItem: IdleItemId | null = rotating ? available[idleIdx % available.length] : null;
  useEffect(() => {
    if (!rotating || !idleItem) return;
    const t = window.setTimeout(() => {
      setIdleIdx((i) => i + 1);
      setIdleCycle((c) => c + 1);
    }, Math.max(2, rot.durations[idleItem]) * 1000);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rotating, idleItem, idleCycle, JSON.stringify(rot.durations), available.join(",")]);

  const top = s.notchStyle === "classic" ? 0 : 8;
  // A file drag always lands on the Shelf section, even from Home or the
  // collapsed pill: no pre-selecting Shelf before dragging.
  const shownTab: Tab = dragOver ? "shelf" : tab;
  const badgePresence = usePresence(shownTab !== "calendar" && notes.length > 0 ? notes.length : null);
  const motionOK = useMotionOK();
  // Cover FLIP: on open, an overlay copy of the cover starts exactly
  // where the pill cover sat and glides to the panel cover's spot while
  // the island morphs. Pill/panel themselves are untouched; the panel
  // cover is hidden only until the overlay lands on it.
  const islandRef = useRef<HTMLDivElement>(null);
  const wasOpenRef = useRef(false);
  const [coverFlip, setCoverFlip] = useState<{ x: number; y: number; scale: number; left: number; top: number; size: number } | null>(null);
  useLayoutEffect(() => {
    const was = wasOpenRef.current;
    wasOpenRef.current = open;
    if (!open) { setCoverFlip(null); return; }
    if (was || !motionOK || shownTab !== "home" || !media.has || !cover || s.coverStyle === "off") return;
    const island = islandRef.current;
    const pillCover = island?.querySelector<HTMLElement>(".pill .pill-cover, .pill .mini-cover");
    const panelCover = island?.querySelector<HTMLElement>(".panel .music-top .cover");
    if (!island || !pillCover || !panelCover) return;
    const rel = (el: HTMLElement) => {
      let x = 0, y = 0, n: HTMLElement | null = el;
      while (n && n !== island) { x += n.offsetLeft; y += n.offsetTop; n = n.offsetParent as HTMLElement | null; }
      return { cx: x + el.offsetWidth / 2 - island.offsetWidth / 2, cy: y + el.offsetHeight / 2, top: y };
    };
    const from = rel(pillCover), to = rel(panelCover);
    setCoverFlip({
      x: from.cx - to.cx, y: from.cy - to.cy,
      scale: pillCover.offsetWidth / panelCover.offsetWidth,
      left: to.cx - panelCover.offsetWidth / 2, top: to.top, size: panelCover.offsetWidth,
    });
    const t = window.setTimeout(() => setCoverFlip(null), 470);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  // Directional page slide: compare tab order (visible order, full order
  // for a hidden section opened explicitly). Same tab = no slide.
  const prevTabRef = useRef<Tab>(shownTab);
  const dirRef = useRef<"forward" | "back" | "none">("none");
  if (prevTabRef.current !== shownTab) {
    const order = visibleTabs.length ? visibleTabs.map((t) => t.id) : TABS.map((t) => t.id);
    const a = order.indexOf(prevTabRef.current), b = order.indexOf(shownTab);
    dirRef.current = a < 0 || b < 0 || a === b ? "none" : b > a ? "forward" : "back";
    prevTabRef.current = shownTab;
  }
  const pageDir = motionOK ? dirRef.current : "none";
  // Sliding tab indicator: one highlight that glides to the active tab and
  // stretches to its width (the label expands, so widths differ per tab).
  // Measured from real geometry; ResizeObserver keeps it glued while the
  // label animates, and CSS transitions retarget mid-flight if Dark
  // switches again before it lands.
  const tabsRef = useRef<HTMLDivElement>(null);
  const tabIndRef = useRef<HTMLSpanElement>(null);
  const tabBtnRefs = useRef(new Map<Tab, HTMLButtonElement>());
  // Velocity spring (x + width): retargeting mid-flight keeps velocity,
  // rAF stops at settle. Snap on first paint, while closed, or when the
  // motion gate is off. Label expansion retargets via ResizeObserver.
  const indSpring = useRef<{ x: Spring; w: Spring; raf: number } | null>(null);
  const placeTabInd = () => {
    const ind = tabIndRef.current;
    const btn = tabBtnRefs.current.get(shownTab);
    if (!ind) return;
    if (!btn) { ind.style.opacity = "0"; return; }
    ind.style.opacity = "1";
    const tx = btn.offsetLeft, tw = btn.offsetWidth, now = performance.now();
    const paint = (x: number, w: number) => { ind.style.transform = `translate3d(${x}px,0,0) scaleX(${w / 92})`; };
    if (!motionOK || !open || !indSpring.current) {
      if (indSpring.current) cancelAnimationFrame(indSpring.current.raf);
      indSpring.current = { x: { x: tx, v: 0, target: tx, t0: now }, w: { x: tw, v: 0, target: tw, t0: now }, raf: 0 };
      paint(tx, tw);
      return;
    }
    const st = indSpring.current;
    st.x = springRetarget(st.x, now, tx);
    st.w = springRetarget(st.w, now, tw);
    if (st.raf) return;
    const step = (t: number) => {
      const a = springAt(st.x, t), b = springAt(st.w, t);
      paint(a.x, b.x);
      st.raf = a.done && b.done ? 0 : requestAnimationFrame(step);
    };
    st.raf = requestAnimationFrame(step);
  };
  useEffect(() => () => { if (indSpring.current) cancelAnimationFrame(indSpring.current.raf); }, []);
  const visibleKey = visibleTabs.map((t) => t.id).join(",");
  useLayoutEffect(placeTabInd, [shownTab, visibleKey, open, motionOK]);
  useEffect(() => {
    const el = tabsRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(placeTabInd);
    ro.observe(el);
    tabBtnRefs.current.forEach((b) => ro.observe(b));
    return () => ro.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shownTab, visibleKey, open, motionOK]);
  const focusOn = focus.mode !== "idle";
  const focusPaused = focusOn && focus.left !== null;
  const pill = pillDisplay({ overlay: !!(shownOv || shownFc), focusMode: focus.mode, mediaHas: media.has });
  const { events: calEvents } = useCalendar(s.icalUrls);
  // Live meeting: started, not ended (all-day never counts). The
  // elapsed chip ticks once a second only while one is live.
  const [liveTick, setLiveTick] = useState(() => Date.now());
  const effectiveNow = Math.max(now.getTime(), liveTick);
  const liveMeeting = calEvents.find((e) => e.joinUrl && !e.allDay && e.start.getTime() <= effectiveNow && e.end.getTime() > effectiveNow);
  const meetingCandidate = calEvents.some((e) => e.joinUrl && !e.allDay && e.end.getTime() > effectiveNow);
  useEffect(() => {
    if (!meetingCandidate) return;
    const id = setInterval(() => setLiveTick(Date.now()), liveMeeting ? 1000 : 15_000);
    return () => clearInterval(id);
  }, [meetingCandidate, !!liveMeeting]); // eslint-disable-line react-hooks/exhaustive-deps
  const nextMeeting = liveMeeting ?? calEvents.find((e) => e.joinUrl && !e.allDay && e.start.getTime() - now.getTime() <= 10 * 60_000 && e.start.getTime() - now.getTime() > -5 * 60_000);
  const meetingInMin = nextMeeting ? (nextMeeting.start.getTime() - now.getTime()) / 60_000 : null;
  const meetingLive = !!liveMeeting && nextMeeting === liveMeeting;
  const meetingW = meetingLive ? (effectiveNow - (liveMeeting?.start.getTime() ?? effectiveNow) >= 3600_000 ? 112 : 96) : 42;
  const live = liveActivities({ overlay: !!(shownOv || shownFc), focusMode: focus.mode, mediaHas: media.has, meetingInMin });
  const splitMedia = live.primary === "focus" && live.secondary === "media" && !open;
  // Urgent meeting takes the primary slot in liveActivities; the
  // bubble must still render beside Focus/media/clock then, not vanish.
  const splitMeeting = (live.secondary === "meeting" || live.primary === "meeting") && !open && !!nextMeeting;
  const mini = s.minimized && !open && !shownOv && !shownFc && !focusOn;
  let pw = 186,
    ph = 32;
  if (shownFc) (pw = s.minimal ? 500 : 560), (ph = s.minimal ? 96 : 112);
  else if (mini) (pw = s.notchStyle === "classic" ? 44 : 36), (ph = s.notchStyle === "classic" ? 26 : 36);
  else if (shownOv?.kind === "bluetooth") (pw = 340), (ph = 56);
  else if (shownOv) (pw = shownOv.updateVersion || shownOv.meetingUrl ? 500 : shownOv.snoozeTodoId ? 400 : 330), (ph = shownOv.updateVersion || shownOv.meetingUrl ? 44 : 38);
  else if (focusOn) (pw = (s.minimal ? 168 : 220) + (splitMedia ? 42 : splitMeeting ? meetingW : 0)), (ph = 34);
  else if (s.minimal && !focusOn && showLyricPill) {
    // Minimal lyric pill: album cover left, current line centre,
    // beatwaves right, no clock. 470x40 like the normal lyric pill.
    pw = 470 + (splitMeeting ? meetingW : 0);
    ph = 40;
  }
  else if (s.minimal && !focusOn) {
    // Clock centred, beatwaves right, a little wider so nothing crowds.
    pw = (s.use24h ? 54 : 86) + 78 + (splitMeeting ? meetingW : 0);
    ph = 32;
  }
  else if (showLyricPill) (pw = 470 + (splitMeeting ? meetingW : 0)), (ph = 40);
  else if (media.has) (pw = (s.coverStyle === "off" ? 136 : 172) + (splitMeeting ? meetingW : 0)), (ph = 34);
  else if (rotating) (pw = 232 + (splitMeeting ? meetingW : 0)), (ph = 34);
  else if (splitMeeting) (pw = meetingLive ? 282 : 228), (ph = 34);
  // Minimal Home island hugs closer: 552 wide (was 600) so the centred
  // 460/540 inner layout loses the empty sides; element sizes unchanged.
  const openW = s.minimal ? (shownTab === "home" ? MINIMAL_HOME_W : MIN_W) : OPEN_W;
  const baseOpenH = s.minimal ? (shownTab === "home" ? (s.lyrics && media.has ? 224 : 211) : shownTab === "tools" ? 372 : MIN_H) : (shownTab === "home" ? 402 : OPEN_H);
  const openH = baseOpenH;
  const w = open ? openW : pw;
  const h = open ? openH : ph;
  const scale = Math.min(s.notchScale, 150) / 100;
  const openScale = Math.min(1.5, scale * (s.openScale / 100));
  const winScale = Math.max(scale, openScale);
  useEffect(() => {
    invoke("notch_set_rects", { scale: winScale,
      pill: { x: (winW(winScale) - pw * scale) / 2, y: top, w: pw * scale, h: ph * scale },
      panel: { x: (winW(winScale) - openW * openScale) / 2, y: top, w: openW * openScale, h: openH * openScale },
    });
  }, [pw, ph, top, scale, openScale, winScale, openW, openH]);

  // HyperGlass: rustyfiles' rf-glass engine draws the live screen behind
  // the island, bent and frosted. Rust tracks the pill/panel rects above
  // and eases the glass shape with the island morph. Battery motion or a
  // failed engine keeps the frosted CSS wash (glass-fallback class).
  // Screenshot mode does the same on purpose: detaching the engine lifts
  // its capture exclusion, so the frosted pill shows in screenshots,
  // recordings and screen sharing. Toggle off reattaches live glass.
  const glassOn = s.notchStyle === "glass" && s.motion !== "battery" && !glassFailed && !(s.developerMode && s.glassScreenshot);
  // Latest stored look, read by the effect below without re-sending it on
  // every release: Settings already previews drags/presets straight to
  // Rust, so this only carries the look on enable/radius/ready changes.
  const glassLookRef = useRef({ frost: s.glassFrost, tint: s.glassTint, opacity: s.glassOpacity });
  glassLookRef.current = { frost: s.glassFrost, tint: s.glassTint, opacity: s.glassOpacity };
  useEffect(() => {
    if (s.notchStyle !== "glass" || (s.developerMode && s.glassScreenshot)) setGlassFailed(false);
  }, [s.notchStyle, s.glassScreenshot, s.developerMode]);
  useEffect(() => {
    const radius = open ? 26 * openScale : mini ? 18 * scale : 20 * scale;
    void invoke("notch_set_glass", { enabled: glassOn, radius, ...glassLookRef.current, instant: !motionOK }).catch(() => setGlassFailed(true));
  }, [glassOn, open, mini, scale, openScale, ready, motionOK]);

  useEffect(() => {
    const t = window.setTimeout(preloadTabs, 2500);
    return () => window.clearTimeout(t);
  }, []);
  useEffect(() => {
    invoke("notch_set_hide_fullscreen", { value: s.hideFullscreen });
  }, [s.hideFullscreen]);
  // Multi-session: tell Rust the follow mode + remembered app pick.
  useEffect(() => { void mediaSetFollow(s.followPlayingApp); }, [s.followPlayingApp]);
  // Minimalist hears Spotify only; other sources do not exist there.
  useEffect(() => { void mediaSetSpotifyOnly(s.minimal); }, [s.minimal]);
  useEffect(() => { if (s.preferredMediaApp) void mediaSelect(s.preferredMediaApp); }, [s.preferredMediaApp]);
  useEffect(() => {
    invoke("notch_set_peek_key", { key: s.peekKey });
  }, [s.peekKey]);
  // Monitor pick: move now, then re-assert every 60s (B-F1 layout
  // events handle display changes at once; this is only the fallback). Rust no-ops when the
  // notch is already in place, and falls back to the primary monitor while
  // the picked one is unplugged (and moves back when it returns).
  useEffect(() => {
    const send = () => void invoke("notch_set_monitor", { id: s.monitor }).catch(() => {});
    send();
    const t = setInterval(send, 60_000);
    return () => clearInterval(t);
  }, [s.monitor]);

  return (
    <div className="notch-root">
      <Services panelOpen={open} />
      <div
        data-state={open ? "open" : mini ? "mini" : "closed"}
        data-playing={media.playing ? "1" : "0"}
        data-palette={s.albumPalette && media.has && coverTint ? "1" : "0"}
        ref={islandRef}
        className={`island ${coverFlip ? "cover-flipping " : ""}${s.minimal ? "minimal" : ""} ${s.minimal && shownTab === "home" ? "minimal-home" : ""} ${s.minimal && shownTab === "tools" ? "minimal-tools" : ""} ${!s.minimal && shownTab === "home" ? "home-open" : ""} ${s.minimal && shownTab === "home" && s.lyrics && media.has ? "minimal-home-lyrics" : ""} s-${s.notchStyle} ${s.notchStyle === "glass" && !glassOn ? "glass-fallback" : ""} ${dynOn ? "dyn-on" : ""} ${dragOver ? "drag-over" : ""} ${open ? "open" : ""} ${peek && !open ? "peek" : ""} ${mini ? "mini" : ""}`}
        style={{ width: w, height: h, "--pill-w": `${pw}px`, "--pill-h": `${ph}px`, "--notch-scale": open ? openScale : scale, "--spin-seconds": `${s.coverSpinSeconds}s`, "--pill-glow": s.pillTitleGlowIntensity / 100, ...(coverTint ? { "--cover-tint": coverTint, ...(s.albumPalette && media.has ? { "--track-accent": coverTint } : {}) } : {}), ...(dynOn && dynImg ? { backgroundImage: `linear-gradient(180deg, rgba(10,10,16,0.42), rgba(10,10,16,0.60)), url(${dynImg})`, backgroundSize: "cover", backgroundPosition: "center" } : {}) } as CSSProperties}
        onPointerMove={(e) => { if (s.spotlight && s.motion === "fluid") onSpotMove(e); }}
        onMouseDown={(e) => { if (!open && e.button === 0 && !fileCardShowing && !(ov?.snoozeTodoId || ov?.updateVersion || ov?.meetingUrl) && !(e.target as HTMLElement).closest("button")) { setOpen(true); void invoke("notch_expand").catch(() => {}); } }}
      >
        {s.spotlight && s.motion === "fluid" && <span className="spot-wash" aria-hidden="true" />}
        {s.spotlight && s.motion === "fluid" && <span className="spot-ring" aria-hidden="true" />}
        <div className="pill" aria-hidden={open} inert={open}>
          <div className="pill-row">
          {shownFc ? (
            <FileCardView card={shownFc} onDismiss={dismissFileCard} onPause={setFcPaused} closing={fcPresence.closing} />
          ) : pill.display === "focus" || (focusOn && shownOv) ? (
            /* Focus stays mounted underneath an overlay HUD (faded out,
               never unmounted): when the HUD exits, Focus crossfades
               back in place instead of remounting with a fresh entrance
               after an empty beat. Same fragment shape with and without
               the overlay, so the span itself never remounts. */
            <>
              <span key={`focus-${focus.mode}-${focusPaused ? "paused" : "running"}`} className={`pill-focus ${focus.mode === "break" ? "break" : ""} ${focusPaused ? "paused" : ""} ${shownOv && !ovPresence.closing ? "under" : ""}`} aria-hidden={!!shownOv && !ovPresence.closing}>
                <Icon name={focusPaused ? "pause" : focus.mode === "break" ? "coffee" : "timer"} size={15} className="grad-icon" />
                <span className="pill-focus-time tnum">{formatFocusRemaining(focusRemaining(focus, now.getTime()))}</span>
                {!s.minimal && <span className="pill-focus-label">{focusPaused ? "Paused" : focus.mode === "break" ? "Break" : "Focus"}</span>}
                <span className="pill-focus-track" aria-hidden="true">
                  <i style={{ transform: `scaleX(${focusProgress(focusRemaining(focus, now.getTime()), focus.total)})` }} />
                </span>
              </span>
              {splitMedia && !shownOv && (
                <button
                  className="live-bubble"
                  aria-label={`Open Home, playing ${media.title || "media"}`}
                  title={media.title || "Now playing"}
                  onClick={(e) => { e.stopPropagation(); setTab("home"); setOpen(true); void invoke("notch_expand").catch(() => {}); }}
                >
                  {cover && s.coverStyle !== "off" ? (
                    <img className={`live-bubble-cover ${media.playing ? "playing" : "paused-cover"}`} src={cover} alt="" />
                  ) : (
                    <span className={`bars live-bubble-bars ${media.playing ? "" : "paused"}`} aria-hidden="true">
                      <i style={{ height: 6 }} /><i style={{ height: 10 }} /><i style={{ height: 7 }} /><i style={{ height: 12 }} />
                    </span>
                  )}
                </button>
              )}
              {splitMeeting && !shownOv && nextMeeting && (
                <button className={`live-bubble meeting${meetingLive ? " live" : ""}`} aria-label={meetingLive ? `Open Calendar, ${nextMeeting.title} ${meetingElapsed(nextMeeting.start.getTime(), liveTick)}` : `Open Calendar, ${nextMeeting.title} soon`} title={nextMeeting.title}
                  onClick={(e) => { e.stopPropagation(); setTab("calendar"); setOpen(true); void invoke("notch_expand").catch(() => {}); }}>
                  <Icon name="today" size={15} className="grad-icon" />
                  {meetingLive && <span className="live-bubble-time tnum">{meetingElapsed(nextMeeting.start.getTime(), liveTick)}</span>}
                </button>
              )}
              {shownOv && (
                <OverlayView ov={shownOv} onDismiss={dismissOv} onHold={holdOv} closing={ovPresence.closing} />
              )}
            </>
          ) : mini ? (
            media.has && cover && s.coverStyle !== "off" ? (
              <img className={`mini-cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`} src={cover} alt="" />
            ) : bt ? (
              <BtRing battery={bt.battery} name={bt.name} />
            ) : media.playing ? (
              <div className="bars mini-bars">
                <i style={{ height: 5 }} />
                <i style={{ height: 9 }} />
                <i style={{ height: 6 }} />
                <i style={{ height: 11 }} />
              </div>
            ) : (
              <span className={`mini-dot ${media.has ? "pulse" : ""}`} />
            )
          ) : shownOv ? (
            <OverlayView ov={shownOv} onDismiss={dismissOv} onHold={holdOv} closing={ovPresence.closing} />
          ) : s.minimal && !focusOn ? (
            <>
            <span className={`pill-minimal tnum ${showLyricPill ? "lyric" : "clock"}`}>
              {showLyricPill ? (
                cover ? <img className={`pill-cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`} src={cover} alt="" /> : <span className="pill-cover" />
              ) : (
                <span className={`pill-clock ${s.pillTitleGlow ? "pill-glow" : ""}`}>{fmtTime(now, s.use24h)}</span>
              )}
              {showLyricPill && (
                <span key={lyricLine} className="pill-lyric ellipsis ly-in">{lyricLine}</span>
              )}
              {bt ? <BtRing battery={bt.battery} name={bt.name} /> : (
                <span className={`bars pill-bars ${media.playing ? "" : "paused"}`} aria-hidden="true">
                  <i style={{ height: 6 }} /><i style={{ height: 10 }} /><i style={{ height: 7 }} /><i style={{ height: 12 }} />
                </span>
              )}
            </span>
            {splitMeeting && nextMeeting && (
              <button className={`live-bubble meeting${meetingLive ? " live" : ""}`} aria-label={meetingLive ? `Open Calendar, ${nextMeeting.title} ${meetingElapsed(nextMeeting.start.getTime(), liveTick)}` : `Open Calendar, ${nextMeeting.title} soon`} title={nextMeeting.title}
                onClick={(e) => { e.stopPropagation(); setTab("calendar"); setOpen(true); void invoke("notch_expand").catch(() => {}); }}>
                <Icon name="today" size={15} className="grad-icon" />
                {meetingLive && <span className="live-bubble-time tnum">{meetingElapsed(nextMeeting.start.getTime(), liveTick)}</span>}
              </button>
            )}
            </>
          ) : media.has ? (
            <>
              {s.coverStyle !== "off" && (cover ? <img className={`pill-cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`} src={cover} alt="" /> : <div className="pill-cover" />)}
              {showLyricPill ? (
                <span key={lyricLine} className="pill-lyric ellipsis ly-in">{lyricLine}</span>
              ) : (
                <span className={`pill-title pill-clock pill-centered tnum ${s.pillTitleGlow ? "pill-glow" : ""}`} title={media.title}>
                  {fmtTime(now, s.use24h)}
                </span>
              )}
              {bt ? <BtRing battery={bt.battery} name={bt.name} /> : (
              <div className={`bars ${media.playing ? "" : "paused"}`}>
                <i style={{ height: 6 }} />
                <i style={{ height: 10 }} />
                <i style={{ height: 7 }} />
                <i style={{ height: 12 }} />
              </div>
              )}
              {splitMeeting && nextMeeting && (
                <button className={`live-bubble meeting${meetingLive ? " live" : ""}`} aria-label={meetingLive ? `Open Calendar, ${nextMeeting.title} ${meetingElapsed(nextMeeting.start.getTime(), liveTick)}` : `Open Calendar, ${nextMeeting.title} soon`} title={nextMeeting.title}
                  onClick={(e) => { e.stopPropagation(); setTab("calendar"); setOpen(true); void invoke("notch_expand").catch(() => {}); }}>
                  <Icon name="today" size={15} className="grad-icon" />
                  {meetingLive && <span className="live-bubble-time tnum">{meetingElapsed(nextMeeting.start.getTime(), liveTick)}</span>}
                </button>
              )}
            </>
          ) : rotating && idleItem ? (
            <div key={`${idleItem}-${idleCycle}`} className={`idle-item idle-in-${rot.transition}`}>
              {idleItem === "logo" ? (
                <IdleLogo seconds={rot.durations.logo} />
              ) : idleItem === "time" ? (
                <>
                  <span className="pill-dot" />
                  <span className={`pill-title pill-clock pill-centered tnum ${s.pillTitleGlow ? "pill-glow" : ""}`}>{fmtTime(now, s.use24h)}</span>
                  <span className="pill-dot" />
                </>
              ) : idleItem === "prayer" && idleData.prayer ? (
                <>
                  <Icon name="mosque" size={15} className="grad-icon" />
                  <span className="pill-title tnum">
                    {idleData.prayer.name} in {(() => { const left = Math.max(0, idleData.prayer.at.getTime() - now.getTime()); const h = Math.floor(left / 3600_000); const m = Math.floor((left % 3600_000) / 60_000); return h > 0 ? `${h}h ${m}m` : `${m}m`; })()}
                  </span>
                  <span className="pill-dot" />
                </>
              ) : idleItem === "weather" && idleData.weather ? (
                <>
                  <Icon name={weatherKind(idleData.weather.code) === "sun" && !idleData.weather.isDay ? "moon" : weatherKind(idleData.weather.code)} size={15} className="grad-icon" />
                  <span className="pill-title tnum">{Math.round(idleData.weather.temp)}{idleData.weather.unit} {weatherText(idleData.weather.code)}</span>
                  <span className="pill-dot" />
                </>
              ) : idleItem === "moon" ? (
                <>
                  <MoonGlyph age={moon(now).age} size={18} />
                  <span className="pill-title tnum">{moon(now).name} · {Math.round(moon(now).illum * 100)}%</span>
                  <span className="pill-dot" />
                </>
              ) : idleItem === "world" && worldTz ? (
                <>
                  <Icon name="globe" size={15} className="grad-icon" />
                  <span className="pill-title tnum">{worldTz.split("/").pop()!.replace(/_/g, " ")} {fmtTime(now, s.use24h, worldTz)}</span>
                  <span className="pill-dot" />
                </>
              ) : (
                <span className="pill-title tnum">{fmtTime(now, s.use24h)}</span>
              )}
              {splitMeeting && nextMeeting && (
                <button className={`live-bubble meeting${meetingLive ? " live" : ""}`} aria-label={meetingLive ? `Open Calendar, ${nextMeeting.title} ${meetingElapsed(nextMeeting.start.getTime(), liveTick)}` : `Open Calendar, ${nextMeeting.title} soon`} title={nextMeeting.title}
                  onClick={(e) => { e.stopPropagation(); setTab("calendar"); setOpen(true); void invoke("notch_expand").catch(() => {}); }}>
                  <Icon name="today" size={15} className="grad-icon" />
                  {meetingLive && <span className="live-bubble-time tnum">{meetingElapsed(nextMeeting.start.getTime(), liveTick)}</span>}
                </button>
              )}
            </div>
          ) : focusOn ? (
            <>
              <Icon name="timer" size={15} className="grad-icon" />
              <span className="pill-title tnum">{focus.mode === "break" ? "Break" : "Focus"} {fmtClock(focusRemaining(focus, now.getTime()))}</span>
              <span className="pill-dot" />
            </>
          ) : (
            <>
              <span className="pill-dot" style={{ opacity: 0 }} />
              <span className="pill-title pill-centered tnum" style={{ color: "var(--faint)" }}>{fmtTime(now, s.use24h)}</span>
              <span className="pill-dot" />
              {splitMeeting && nextMeeting && (
                <button className={`live-bubble meeting${meetingLive ? " live" : ""}`} aria-label={meetingLive ? `Open Calendar, ${nextMeeting.title} ${meetingElapsed(nextMeeting.start.getTime(), liveTick)}` : `Open Calendar, ${nextMeeting.title} soon`} title={nextMeeting.title}
                  onClick={(e) => { e.stopPropagation(); setTab("calendar"); setOpen(true); void invoke("notch_expand").catch(() => {}); }}>
                  <Icon name="today" size={15} className="grad-icon" />
                  {meetingLive && <span className="live-bubble-time tnum">{meetingElapsed(nextMeeting.start.getTime(), liveTick)}</span>}
                </button>
              )}
            </>
          )}
          </div>
          {awake.active && !open && (
            <span className="awake-pill-dot" role="img" aria-label="Keep awake is on" title="Keep awake is on" />
          )}
        </div>

        {coverFlip && cover && (
          <span className="cover-flip" aria-hidden="true" style={{ left: `calc(50% + ${coverFlip.left}px)`, top: coverFlip.top, width: coverFlip.size, height: coverFlip.size, "--flip-x": `${coverFlip.x}px`, "--flip-y": `${coverFlip.y}px`, "--flip-s": coverFlip.scale } as CSSProperties}>
            <img className={`cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`} src={cover} alt="" style={{ width: "100%", height: "100%" }} />
          </span>
        )}
        <div
          className="panel"
          aria-hidden={!open}
          inert={!open}
          onWheel={(e) => {
            if (!open || Math.abs(e.deltaY) < 24) return;
            // Let scrollable content scroll; switch pages elsewhere.
            let el = e.target as HTMLElement | null;
            while (el && !el.classList.contains("panel")) {
              if (el.scrollHeight > el.clientHeight + 4) {
                const can = e.deltaY > 0 ? el.scrollTop + el.clientHeight < el.scrollHeight - 4 : el.scrollTop > 4;
                if (can) return;
              }
              el = el.parentElement;
            }
            const nowMs = Date.now();
            if (nowMs - wheelAt.current < 350) return;
            wheelAt.current = nowMs;
            cycleTab(e.deltaY > 0 ? 1 : -1);
          }}
        >
         <div className="panel-inner">
          <div className="panel-head">
            <div
              className="tabs"
              ref={tabsRef}
              role="tablist"
              aria-label="Sections"
              onKeyDown={(e) => {
                if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
                e.preventDefault();
                e.stopPropagation();
                const dir = e.key === "ArrowRight" ? 1 : -1;
                const i = visibleTabs.findIndex((x) => x.id === shownTab);
                const next = visibleTabs[i < 0 ? (dir > 0 ? 0 : visibleTabs.length - 1) : (i + dir + visibleTabs.length) % visibleTabs.length];
                if (next) {
                  setTab(next.id);
                  tabBtnRefs.current.get(next.id)?.focus();
                }
              }}
            >
              <span className="tab-ind" ref={tabIndRef} aria-hidden="true" />
              {visibleTabs.map((t) => (
                <button
                  key={t.id}
                  ref={(b) => { if (b) tabBtnRefs.current.set(t.id, b); else tabBtnRefs.current.delete(t.id); }}
                  className={`tab ${shownTab === t.id ? "on" : ""}`}
                  onClick={() => setTab(t.id)}
                  title={t.name}
                  role="tab"
                  aria-selected={shownTab === t.id}
                  aria-label={t.name}
                  tabIndex={shownTab === t.id ? 0 : -1}
                >
                  <Icon name={t.icon} size={15} />
                  <span className="t-label">{t.name}</span>
                  {t.id === "calendar" && badgePresence.value != null && (
                    <span key={badgePresence.value} className={`tab-badge${badgePresence.closing ? " is-closing" : ""}`} aria-label={`${badgePresence.value} notifications`}>
                      {badgePresence.value > 9 ? "9+" : badgePresence.value}
                    </span>
                  )}
                </button>
              ))}
            </div>
            <div className="grow" />
            {!s.minimal && (
              <button className="icon-btn" aria-label="Ask Paranoia" title="Ask Paranoia" onClick={() => invoke("ask_open", { mode: "ask" })}>
                <Icon name="spark" size={16} />
              </button>
            )}
            <button
              className={`icon-btn ${s.minimized ? "on" : ""}`}
              aria-label={s.minimized ? "Un-minimize: back to the normal pill" : "Minimize to a tiny square/circle (hover it to reopen)"} title={s.minimized ? "Un-minimize: back to the normal pill" : "Minimize to a tiny square/circle (hover it to reopen)"}
              onClick={() => patch({ minimized: !s.minimized })}
            >
              <span key={String(s.minimized)} className="m-icon-swap"><Icon name={s.minimized ? "expand" : "minus"} size={16} /></span>
            </button>
            {!s.minimal && (
              <button className="icon-btn" aria-label="Settings" title="Settings" onClick={() => invoke("show_settings", {})}>
                <Icon name="gear" size={16} />
              </button>
            )}
            <span className="panel-clock tnum"><OdoTime text={fmtTime(now, s.use24h)} /></span>
            {s.minimal && idleData.weather && (
              <>
                <span className="panel-sep" aria-hidden="true" />
                <span key={Math.round(idleData.weather.temp)} className="panel-temp tnum w-val">{Math.round(idleData.weather.temp)}{idleData.weather.unit}</span>
              </>
            )}
          </div>
          <div className="panel-body" role="tabpanel" aria-label={TABS.find((x) => x.id === shownTab)?.name}>
            <PanelPage tab={shownTab} dir={pageDir} open={open} media={media} cover={cover} position={open ? position : 0} dragOver={dragOver} shelfPage={shelfPage} setShelfPage={setShelfPage} />
          </div>
         </div>
        </div>
      </div>
    </div>
  );
}
