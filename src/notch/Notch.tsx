import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { Icon } from "../ui/Icon";
import { fmtTime, mediaSelect, mediaSetFollow, useEvent, useMedia, useMinuteClock } from "../lib/hooks";
import { focusRemaining, useFocus } from "../lib/data";
import { kvGet, kvSet, useSettings, type IdleItemId, type Settings } from "../lib/store";
import { moon, nextPrayer, resolvePlace, weather, weatherKind, weatherText, type Weather } from "../lib/world";
import { fmtClock, MoonGlyph } from "../widgets/Widgets";
import { Home } from "./Home";
import { useLyrics } from "../lib/lyrics";
import { Calendar } from "./Calendar";
import { Tasks } from "./Tasks";
import { Tools } from "./Tools";
import { Shelf, type ShelfItem } from "./Shelf";
import { Clipboard } from "./Clipboard";
import { Services, OV_EVENT, flash, snoozeTodo, type Ov } from "./Services";

// Must match NOTCH_W in src-tauri/src/notch.rs.
const WIN_W = 760;
const OPEN_W = 680;
const OPEN_H = 440; // fits Home incl. session chips row; window NOTCH_H_OPEN must exceed 440*1.05+8

type Tab = "home" | "calendar" | "tasks" | "tools" | "shelf" | "clipboard";
const TABS: { id: Tab; name: string; icon: string }[] = [
  { id: "home", name: "Home", icon: "home" },
  { id: "calendar", name: "Calendar", icon: "today" },
  { id: "tasks", name: "To-do", icon: "tasks" },
  { id: "tools", name: "Tools", icon: "tools" },
  { id: "shelf", name: "Shelf", icon: "shelf" },
  { id: "clipboard", name: "Clipboard", icon: "clip" },
];

function OverlayView({ ov }: { ov: Ov }) {
  if (ov.kind === "volume" || ov.kind === "brightness") {
    const pct = Math.round(ov.value * 100);
    const icon = ov.kind === "brightness" ? "sun" : ov.on || pct === 0 ? "mute" : "volume";
    return (
      <div className="ov" key={ov.at}>
        <Icon name={icon} size={16} />
        <div className="ov-bar">
          <div style={{ width: `${ov.kind === "volume" && ov.on ? 0 : pct}%` }} />
        </div>
        <span className="ov-val tnum">{ov.kind === "volume" && ov.on ? "Muted" : pct}</span>
      </div>
    );
  }
  if (ov.kind === "mic") {
    return (
      <div className="ov" key={ov.at}>
        <Icon name="mic" size={16} className={ov.on ? "" : "grad-icon"} />
        <span className="ov-text">Microphone {ov.on ? "muted" : "on"}</span>
      </div>
    );
  }
  if (ov.kind === "caps") {
    return (
      <div className="ov" key={ov.at}>
        <Icon name="caps" size={16} className={ov.on ? "grad-icon" : ""} />
        <span className="ov-text">Caps Lock {ov.on ? "on" : "off"}</span>
      </div>
    );
  }
  if (ov.kind === "lang") {
    const [native, code] = ov.label.split("\u0001");
    return (
      <div className="ov" key={ov.at}>
        <Icon name="globe" size={16} />
        <span className="ov-text ellipsis">{native || code}</span>
        <span className="chip">{code}</span>
      </div>
    );
  }
  return (
    <div className="ov" key={ov.at}>
      <Icon name={ov.icon ?? "bell"} size={16} className="grad-icon" />
      <span className="ov-text ellipsis">{ov.label}</span>
      {ov.snoozeTodoId && (
        <button className="ov-snooze" onClick={() => void snoozeTodo(ov.snoozeTodoId!)}>
          Snooze 10m
        </button>
      )}
    </div>
  );
}

/** Average saturated color of the album art, used to tint the Glass style.
 *  Returns undefined (accent fallback in CSS) when there is no cover or the
 *  image cannot be sampled. */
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
        c.width = c.height = 16;
        const ctx = c.getContext("2d", { willReadFrequently: true });
        if (!ctx) return;
        ctx.drawImage(img, 0, 0, 16, 16);
        const d = ctx.getImageData(0, 0, 16, 16).data;
        let r = 0, g = 0, b = 0, wsum = 0;
        for (let i = 0; i < d.length; i += 4) {
          const [pr, pg, pb] = [d[i], d[i + 1], d[i + 2]];
          const mx = Math.max(pr, pg, pb), mn = Math.min(pr, pg, pb);
          // Weight vivid, mid-bright pixels so gray/black art does not
          // wash the tint out to mud.
          const w = 0.15 + ((mx - mn) / 255) * (mx / 255);
          r += pr * w; g += pg * w; b += pb * w; wsum += w;
        }
        if (alive && wsum > 0) setTint(`rgb(${Math.round(r / wsum)}, ${Math.round(g / wsum)}, ${Math.round(b / wsum)})`);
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

type IdleData = { weather: Weather | null; prayer: { name: string; at: Date } | null };

/** Weather/prayer for the idle rotation, fetched only while rotation is on
 *  and the item is selected (world.ts caches both). */
function useIdleData(s: Settings, active: boolean): IdleData {
  const [data, setData] = useState<IdleData>({ weather: null, prayer: null });
  const wantWeather = active && s.idleRotation.items.includes("weather");
  const wantPrayer = active && s.idleRotation.items.includes("prayer");
  const placeKey = `${s.useMyLocation}:${s.place?.lat ?? ""},${s.place?.lon ?? ""}`;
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
      if (alive) setData((d) => ({ weather: w ?? d.weather, prayer: pr ?? d.prayer }));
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

type StatsData = { cpu: number; gpu: number | null; ram: number; ramUsedGb: number; ramTotalGb: number; temp: number | null };
type GameEvent = { active: boolean; id: string; name: string };

function Stat({ label, pct, extra }: { label: string; pct: number | null; extra?: string }) {
  const v = pct == null ? null : Math.round(Math.min(100, Math.max(0, pct)));
  return (
    <span className="stat" title={extra}>
      <span className="stat-label">{label}</span>
      <span className="stat-bar" aria-hidden="true">
        <i style={{ transform: `scaleX(${(v ?? 0) / 100})` }} className={v != null && v >= 90 ? "hot" : v != null && v >= 70 ? "warm" : ""} />
      </span>
      <span className="stat-val tnum">{v == null ? "–" : `${v}%`}</span>
    </span>
  );
}

export function Notch() {
  const [s, patch] = useSettings();
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<Tab>("home");
  const [ov, setOv] = useState<Ov | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const { media, cover, position } = useMedia(open || (s.lyrics && s.lyricsInPill));
  const coverTint = useCoverTint(cover);
  const { current: lyricLine } = useLyrics(media, position, s.lyrics && s.lyricsInPill);
  const showLyricPill = s.lyrics && s.lyricsInPill && media.has && !!lyricLine;
  const [focus] = useFocus();
  const ovTimer = useRef<number>(0);

  // Game performance overlay: Rust detects a foreground game; the pill
  // asks once per game run, Enable swaps it for the stats strip, and
  // alt-tabbing away / quitting returns it to normal (the choice is kept
  // per pid, so coming back to the same run never re-asks).
  const [game, setGame] = useState<{ id: string; name: string } | null>(null);
  const [statsPhase, setStatsPhase] = useState<"idle" | "prompt" | "overlay">("idle");
  const [stats, setStats] = useState<StatsData | null>(null);
  const approvedId = useRef("");
  const dismissedId = useRef("");
  const snoozedId = useRef("");
  useEvent<GameEvent>("stats-game", (e) => {
    if (e.active) setGame({ id: e.id, name: e.name });
    else {
      setGame(null);
      setStatsPhase("idle");
      snoozedId.current = ""; // a missed prompt may ask again next run/focus
    }
  });
  useEffect(() => {
    void invoke<GameEvent | null>("stats_set_enabled", { enabled: s.statsOverlay })
      .then((e) => {
        // Enabled while a game is already in front: Rust detects at once
        // and hands the current state back, no waiting for a change event.
        if (s.statsOverlay && e?.active) setGame({ id: e.id, name: e.name });
      })
      .catch(() => {});
    if (!s.statsOverlay) {
      setGame(null);
      setStatsPhase("idle");
      approvedId.current = "";
      dismissedId.current = "";
      snoozedId.current = "";
    }
  }, [s.statsOverlay]);
  useEffect(() => {
    if (!s.statsOverlay || !game || open) return;
    if (game.id === approvedId.current) {
      setStatsPhase("overlay");
      return;
    }
    if (game.id === dismissedId.current || game.id === snoozedId.current) return;
    // Debounce: game splash screens and quick alt-tabs should not flash
    // the prompt; it appears once the game has held focus a moment.
    const t = window.setTimeout(() => setStatsPhase("prompt"), 2500);
    return () => window.clearTimeout(t);
  }, [s.statsOverlay, game, open]);
  const dismissStats = () => {
    if (game) {
      dismissedId.current = game.id;
      void invoke("stats_set_dismissed", { id: game.id }).catch(() => {});
    }
    setStatsPhase("idle");
  };
  const enableStats = () => {
    if (game) {
      approvedId.current = game.id;
      void invoke("stats_set_dismissed", { id: null }).catch(() => {});
    }
    setStatsPhase("overlay");
  };
  // Prompt must be clickable over the game; Rust suppresses hover-expand
  // and click-through while it is up. The 15s timer runs only while the
  // prompt is actually visible, and expiring is a snooze, not a No: it may
  // ask again on the next focus session. Only No thanks dismisses the run.
  useEffect(() => {
    const prompt = statsPhase === "prompt" && !open && !ov && !!game;
    void invoke("notch_set_stats_prompt", { value: prompt }).catch(() => {});
    if (!prompt) return;
    const t = window.setTimeout(() => {
      snoozedId.current = game.id;
      setStatsPhase("idle");
    }, 15_000);
    return () => window.clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [statsPhase, open, ov, game]);
  // Stats are read only while the strip is actually on screen.
  useEffect(() => {
    if (statsPhase !== "overlay" || open) return;
    let alive = true;
    let inFlight = false;
    const load = () => {
      if (inFlight) return; // a slow WMI query must not stack up
      inFlight = true;
      void invoke<StatsData>("stats_get")
        .then((v) => alive && setStats(v))
        .catch(() => {})
        .finally(() => {
          inFlight = false;
        });
    };
    load();
    const t = window.setInterval(load, s.reduceGpu ? 2000 : 1000);
    return () => {
      alive = false;
      window.clearInterval(t);
    };
  }, [statsPhase, open, s.reduceGpu]);

  const now = useMinuteClock(open || focus.mode !== "idle" || statsPhase === "overlay");
  const showOv = (o: Omit<Ov, "at">, ms = 1700) => {
    setOv({ ...o, at: Date.now() });
    window.clearTimeout(ovTimer.current);
    ovTimer.current = window.setTimeout(() => setOv(null), ms);
  };

  useEvent<Omit<Ov, "at">>("overlay", (o) => {
    const k = o.kind as keyof typeof s.overlays;
    if (k in s.overlays && !s.overlays[k]) return;
    showOv(o);
  });
  useEvent<boolean>("notch-expanded", (v) => setOpen(v));
  const [peek, setPeek] = useState(false);
  const [resizing, setResizing] = useState(false);
  useEvent<boolean>("notch-peek", (v) => setPeek(v));
  const visibleTabs = TABS.filter((t) => s.sections[t.id]);
  // Page switching: mouse wheel over the panel header / non-scrollable area,
  // and Left/Right arrows while the panel is open.
  const wheelAt = useRef(0);
  const cycleTab = (dir: 1 | -1) => {
    if (visibleTabs.length < 2) return;
    const i = visibleTabs.findIndex((t) => t.id === tab);
    setTab(visibleTabs[(i + dir + visibleTabs.length) % visibleTabs.length].id);
  };
  useEffect(() => {
    if (!open) return;
    const f = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (el.closest("input, textarea, select, [contenteditable]")) return;
      if (e.key === "ArrowRight") cycleTab(1);
      else if (e.key === "ArrowLeft") cycleTab(-1);
    };
    window.addEventListener("keydown", f);
    return () => window.removeEventListener("keydown", f);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, tab, sectionsKeyOf(s.sections)]);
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
    const want = TABS.find((x) => x.id === t);
    if (!want) return;
    // Generic "open panel" (tray / panel shortcut) lands on the first visible
    // section; a specific section shortcut opens that section even if hidden.
    setTab(want.id === "home" && !s.sections.home ? (visibleTabs[0]?.id ?? "home") : want.id);
  });
  useEvent<string>("ocr-result", (text) =>
    showOv({ kind: "ocr", value: 0, on: true, icon: "scan", label: text.trim() ? `Copied ${text.trim().length} characters of text` : "No text found in that area" }, 2600),
  );
  useEffect(() => {
    const f = (e: Event) => { const d = (e as CustomEvent<Omit<Ov, "at">>).detail; showOv(d, d.snoozeTodoId ? 9000 : 4000); };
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
    const un = getCurrentWebview().onDragDropEvent(async (e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") {
        // `over` repeats constantly; setDragging only invokes on the edge,
        // and doubles as a fallback if `enter` was somehow missed.
        setDragging(true);
        setDragOver(true);
        setTab("shelf");
      } else if (p.type === "leave") {
        setDragOver(false);
        setDragging(false);
      } else if (p.type === "drop") {
        setDragOver(false);
        setTab("shelf");
        try {
          const paths = (p.paths ?? []).map((x) => x.trim()).filter(Boolean);
          if (!paths.length) {
            flash("Nothing to add to the Shelf", "shelf");
            return;
          }
          const list = await kvGet<ShelfItem[]>("shelf", []);
          // Windows paths are case-insensitive; dedupe against the shelf
          // and within the dropped batch itself.
          const known = new Set(list.map((x) => x.path.toLowerCase()));
          const add: ShelfItem[] = [];
          for (const path of paths) {
            const key = path.toLowerCase();
            if (known.has(key)) continue;
            known.add(key);
            // Keep the .lnk path itself (it opens the app); only the
            // display name drops the extension, like Explorer does.
            const base = path.split(/[\\/]/).pop() ?? path;
            add.push({ path, name: base.replace(/\.lnk$/i, "") || base, added: Date.now() });
          }
          if (add.length) await kvSet("shelf", [...add, ...list]);
          // Panel stays open on the Shelf either way, so a duplicate drop
          // still shows the item already there instead of looking lost.
          flash(
            add.length
              ? `Added ${add.length} to the Shelf`
              : "Already on the Shelf",
            "shelf",
          );
        } finally {
          // Release the pin only after the save, so the panel cannot
          // collapse before the new items are on screen.
          setDragging(false);
        }
      }
    });
    return () => {
      setDragging(false);
      un.then((f) => f());
    };
  }, []);

  // Rust WindowEvent::DragDrop path: Rust already saved the items and
  // broadcasts kv-changed; JS onDragDropEvent above is the fallback.
  useEvent<{ over: boolean; added: number | null }>("shelf-drag", (p) => {
    setDragOver(p.over);
    if (p.over) setTab("shelf");
    if (p.added != null) {
      setTab("shelf");
      flash(p.added ? `Added ${p.added} to the Shelf` : "Already on the Shelf", "shelf");
    }
  });

  // Keep the panel open while typing; close it when the window loses focus.
  useEffect(() => {
    const isField = (t: EventTarget | null) => t instanceof HTMLElement && !!t.closest("input, textarea, select");
    const fin = (e: FocusEvent) => isField(e.target) && invoke("notch_set_pinned", { pinned: true });
    const fout = (e: FocusEvent) => isField(e.target) && invoke("notch_set_pinned", { pinned: false });
    document.addEventListener("focusin", fin);
    document.addEventListener("focusout", fout);
    const un = getCurrentWindow().onFocusChanged(({ payload }) => {
      if (!payload) invoke("notch_collapse");
    });
    return () => {
      document.removeEventListener("focusin", fin);
      document.removeEventListener("focusout", fout);
      un.then((f) => f());
    };
  }, []);

  // Idle rotation: cycles the collapsed pill through the chosen items.
  // Media, overlays and mini always win; a running focus session wins too
  // unless Focus is one of the rotating items.
  const rot = s.idleRotation;
  const idleData = useIdleData(s, rot.enabled);
  const focusOnEarly = focus.mode !== "idle";
  const worldTz = rot.worldTz && s.clocks.includes(rot.worldTz) ? rot.worldTz : s.clocks[0];
  const available: IdleItemId[] = rot.items.filter((id) => {
    if (id === "focus") return focusOnEarly;
    if (id === "weather") return !!idleData.weather;
    if (id === "prayer") return !!idleData.prayer && idleData.prayer.at.getTime() > now.getTime() - 60_000;
    if (id === "world") return !!worldTz;
    return true;
  });
  const rotating =
    rot.enabled && !open && !ov && !media.has && !(s.minimized) &&
    available.length > 0 && !(focusOnEarly && !rot.items.includes("focus"));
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
  // Sliding tab indicator: one highlight that glides to the active tab and
  // stretches to its width (the label expands, so widths differ per tab).
  // Measured from real geometry; ResizeObserver keeps it glued while the
  // label animates, and CSS transitions retarget mid-flight if Dark
  // switches again before it lands.
  const tabsRef = useRef<HTMLDivElement>(null);
  const tabIndRef = useRef<HTMLSpanElement>(null);
  const tabBtnRefs = useRef(new Map<Tab, HTMLButtonElement>());
  const placeTabInd = () => {
    const ind = tabIndRef.current;
    const btn = tabBtnRefs.current.get(shownTab);
    if (!ind) return;
    if (!btn) { ind.style.opacity = "0"; return; }
    ind.style.width = `${btn.offsetWidth}px`;
    ind.style.transform = `translateX(${btn.offsetLeft}px)`;
    ind.style.opacity = "1";
  };
  const visibleKey = visibleTabs.map((t) => t.id).join(",");
  useLayoutEffect(placeTabInd, [shownTab, visibleKey, open]);
  useEffect(() => {
    const el = tabsRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(placeTabInd);
    ro.observe(el);
    tabBtnRefs.current.forEach((b) => ro.observe(b));
    return () => ro.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shownTab, visibleKey]);
  const focusOn = focus.mode !== "idle";
  const mini = s.minimized && !open && !ov && statsPhase === "idle";
  let pw = 186,
    ph = 32;
  if (ov) (pw = ov.snoozeTodoId ? 400 : 330), (ph = 38);
  else if (statsPhase === "prompt") (pw = 448), (ph = 40);
  else if (statsPhase === "overlay") (pw = 488), (ph = 36);
  else if (mini) (pw = s.notchStyle === "classic" ? 44 : 36), (ph = s.notchStyle === "classic" ? 26 : 36);
  else if (showLyricPill) (pw = 470), (ph = 40);
  else if (media.has) (pw = s.coverStyle === "off" ? 136 : 172), (ph = 34);
  else if (rotating) (pw = 232), (ph = 34);
  else if (focusOn) (pw = 220), (ph = 34);
  const w = open ? OPEN_W : pw;
  const h = open ? OPEN_H : ph;
  const scale = Math.min(s.notchScale, 105) / 100; // 680*1.05=714 fits 760 window with margins

  useEffect(() => {
    invoke("notch_set_rects", {
      pill: { x: (WIN_W - pw * scale) / 2, y: top, w: pw * scale, h: ph * scale },
      panel: { x: (WIN_W - OPEN_W * scale) / 2, y: top, w: OPEN_W * scale, h: OPEN_H * scale },
    });
  }, [pw, ph, top, scale]);

  useEffect(() => {
    invoke("notch_set_hide_fullscreen", { value: s.hideFullscreen });
  }, [s.hideFullscreen]);
  // Multi-session: tell Rust the follow mode + remembered app pick.
  useEffect(() => { void mediaSetFollow(s.followPlayingApp); }, [s.followPlayingApp]);
  useEffect(() => { if (s.preferredMediaApp) void mediaSelect(s.preferredMediaApp); }, [s.preferredMediaApp]);
  useEffect(() => {
    invoke("notch_set_peek_key", { key: s.peekKey });
  }, [s.peekKey]);

  return (
    <div className="notch-root">
      <Services />
      <div
        data-state={open ? "open" : mini ? "mini" : "closed"}
        data-playing={media.playing ? "1" : "0"}
        className={`island s-${s.notchStyle} ${dragOver ? "drag-over" : ""} ${open ? "open" : ""} ${peek && !open ? "peek" : ""} ${mini ? "mini" : ""} ${resizing ? "resizing" : ""}`}
        onTransitionStart={(e) => (e.propertyName === "width" || e.propertyName === "height") && setResizing(true)}
        onTransitionEnd={(e) => (e.propertyName === "width" || e.propertyName === "height") && setResizing(false)}
        style={{ width: w, height: h, "--notch-scale": scale, "--spin-seconds": `${s.coverSpinSeconds}s`, "--pill-glow": s.pillTitleGlowIntensity / 100, ...(coverTint ? { "--cover-tint": coverTint } : {}) } as CSSProperties}
      >
        <div className="pill">
          {mini ? (
            media.has && cover ? (
              <img className={`mini-cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`} src={cover} alt="" />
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
          ) : ov ? (
            <OverlayView ov={ov} />
          ) : statsPhase === "prompt" ? (
            <div className="stats-prompt">
              <Icon name="bolt" size={15} className="grad-icon" />
              <span className="stats-prompt-text">Game detected. Show performance overlay?</span>
              <button className="stats-btn primary" onClick={enableStats}>Enable</button>
              <button className="stats-btn" onClick={dismissStats}>No thanks</button>
            </div>
          ) : statsPhase === "overlay" ? (
            <div className="stats-strip">
              <Stat label="CPU" pct={stats?.cpu ?? null} />
              <Stat label="GPU" pct={stats?.gpu ?? null} />
              {stats?.temp != null && (
                <span className="stat-temp tnum" title="System thermal zone">{Math.round(stats.temp)}°</span>
              )}
              <Stat
                label="RAM"
                pct={stats?.ram ?? null}
                extra={stats ? `${stats.ramUsedGb.toFixed(1)} of ${stats.ramTotalGb.toFixed(1)} GB` : undefined}
              />
              <span className="stats-clock tnum">{fmtTime(now, s.use24h)}</span>
            </div>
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
              <div className={`bars ${media.playing ? "" : "paused"}`}>
                <i style={{ height: 6 }} />
                <i style={{ height: 10 }} />
                <i style={{ height: 7 }} />
                <i style={{ height: 12 }} />
              </div>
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
              ) : idleItem === "focus" ? (
                <>
                  <Icon name="timer" size={15} className="grad-icon" />
                  <span className="pill-title tnum">{focus.mode === "break" ? "Break" : "Focus"} {fmtClock(focusRemaining(focus, now.getTime()))}</span>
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
            </>
          )}
        </div>

        <div
          className="panel"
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
          <div className="panel-head">
            <div className="tabs" ref={tabsRef}>
              <span className="tab-ind" ref={tabIndRef} aria-hidden="true" />
              {visibleTabs.map((t) => (
                <button
                  key={t.id}
                  ref={(b) => { if (b) tabBtnRefs.current.set(t.id, b); else tabBtnRefs.current.delete(t.id); }}
                  className={`tab ${shownTab === t.id ? "on" : ""}`}
                  onClick={() => setTab(t.id)}
                  title={t.name}
                  aria-pressed={shownTab === t.id}
                >
                  <Icon name={t.icon} size={15} />
                  <span className="t-label">{t.name}</span>
                </button>
              ))}
            </div>
            <div className="grow" />
            <button className="icon-btn" title="Ask Paranoia" onClick={() => invoke("ask_open", { mode: "ask" })}>
              <Icon name="spark" size={16} />
            </button>
            <button
              className={`icon-btn ${s.minimized ? "on" : ""}`}
              title={s.minimized ? "Un-minimize: back to the normal pill" : "Minimize to a tiny square/circle (hover it to reopen)"}
              onClick={() => patch({ minimized: !s.minimized })}
            >
              <Icon name={s.minimized ? "expand" : "minus"} size={16} />
            </button>
            <button className="icon-btn" title="Settings" onClick={() => invoke("show_settings", {})}>
              <Icon name="gear" size={16} />
            </button>
            <span className="panel-clock tnum">{fmtTime(now, s.use24h)}</span>
          </div>
          <div className="panel-body">
            {open && (
              <div key={shownTab} className="panel-page">
                {shownTab === "home" && <Home media={media} cover={cover} position={position} />}
                {shownTab === "calendar" && <Calendar />}
                {shownTab === "tasks" && <Tasks />}
                {shownTab === "tools" && <Tools />}
                {shownTab === "shelf" && <Shelf dragOver={dragOver} />}
                {shownTab === "clipboard" && <Clipboard />}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
