import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { fmtDur, fmtTime, mediaControl, useMedia, useMinuteClock } from "../lib/hooks";
import { useLyrics } from "../lib/lyrics";
import { resolvePlace, weather, weatherText } from "../lib/world";
import { DOCK_CATS, useSettings, type DockCat } from "../lib/store";
import { magneticOffset, reorder, tooltipX, waveScale } from "../lib/dock-motion";

type Recent = { hwnd: number; title: string; app: string; icon: string | null };
type DockState = { recent: Recent[]; running: string[]; smart_hide: boolean };
const CAT_LABEL: Record<DockCat, string> = {
  ai: "AI status",
  pinned: "Pinned apps",
  recent: "Recent windows",
  media: "Media player",
  tray: "Tray and time",
};

export function Dock() {
  const [s, patch] = useSettings();
  const [panel, setPanel] = useState<"ai" | "media" | null>(null);
  // Tick position only while media panel open; collapsed pill uses events.
  const { media, cover, position } = useMedia(s.dockEnabled && panel === "media");
  const now = useMinuteClock(false);
  const [recent, setRecent] = useState<Recent[]>([]);
  const [running, setRunning] = useState<string[]>([]);
  const [smartHide, setSmartHide] = useState(false);
  const [hover, setHover] = useState(false);
  const [icons, setIcons] = useState<(string | null)[]>([]);
  const [scales, setScales] = useState<number[]>([]);
  const [dragCat, setDragCat] = useState<DockCat | null>(null);
  const [dragPin, setDragPin] = useState<number | null>(null);
  const [gapCat, setGapCat] = useState<DockCat | null>(null);
  const [gapPin, setGapPin] = useState<number | null>(null);
  const [offsets, setOffsets] = useState<number[]>([]);
  const [tip, setTip] = useState<{ text: string; x: number; w: number; show: boolean; snap: boolean }>(
    { text: "", x: 0, w: 0, show: false, snap: true });
  const [noteOpen, setNoteOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const [bounce, setBounce] = useState("");
  const [note, setNote] = useState("");
  const [agents, setAgents] = useState<{ name: string; running: boolean; detail: string }[]>([]);
  const [preview, setPreview] = useState<{ hwnd: number; img: string | null; title: string } | null>(null);
  const [battery, setBattery] = useState<{ hasBattery: boolean; percent: number; charging: boolean } | null>(null);
  const [volume, setVolume] = useState<[number, boolean]>([0, false]);
  const [wx, setWx] = useState("");
  const [lyricsOn, setLyricsOn] = useState(false);
  const { ly, idx, current: lyricNow } = useLyrics(media, position, panel === "media" && lyricsOn);
  const pinRow = useRef<HTMLDivElement>(null);
  const raf = useRef(0);
  const noteTimer = useRef(0);
  const bounceTimer = useRef(0);
  const tipRaf = useRef(0);

  useEffect(() => {
    if (!s.dockEnabled) return;
    const load = () =>
      void invoke<DockState>("dock_state")
        .then((st) => { setRecent(st.recent); setRunning(st.running); setSmartHide(st.smart_hide); })
        .catch(() => {});
    load();
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  }, [s.dockEnabled]);

  useEffect(() => {
    if (!s.dockEnabled) return;
    void invoke<(string | null)[]>("dock_icons", { paths: s.dockPins.map((p) => p.path) })
      .then(setIcons).catch(() => setIcons([]));
  }, [s.dockEnabled, s.dockPins]);

  useEffect(() => {
    if (!s.dockEnabled) return;
    const load = () => {
      void invoke<typeof agents>("dock_agents").then(setAgents).catch(() => {});
      void invoke<typeof battery>("battery").then(setBattery).catch(() => {});
      void invoke<[number, boolean]>("volume_get").then(setVolume).catch(() => {});
    };
    load();
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, [s.dockEnabled]);

  // Center pins mirror the real Windows taskbar pins; the old
  // Explorer/Notepad/Calculator defaults get replaced once.
  useEffect(() => {
    if (!s.dockEnabled) return;
    if (s.dockPinsImported) return;
    void invoke<{ name: string; path: string }[]>("dock_taskbar_pins")
      .then((pins) => patch(pins.length ? { dockPins: pins, dockPinsImported: true } : { dockPinsImported: true }))
      .catch(() => {});
  }, [s.dockEnabled, s.dockPinsImported]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!s.dockEnabled) return;
    let alive = true;
    const load = () => void resolvePlace(s.useMyLocation, s.place)
      .then((place) => place ? weather(place, s.tempUnit) : null)
      .then((w) => { if (alive && w) setWx(`${Math.round(w.temp)}${w.unit} ${weatherText(w.code)}`); })
      .catch(() => {});
    load();
    const t = setInterval(load, 30 * 60_000);
    return () => { alive = false; clearInterval(t); };
  }, [s.dockEnabled, s.useMyLocation, s.place, s.tempUnit]);

  useEffect(() => {
    // Rust smart-hide must never hide the bar mid-edit, and drag
    // state must not stick after edit ends.
    void invoke("dock_edit_state", { editing: s.dockEdit }).catch(() => {});
    if (!s.dockEdit) { setDragCat(null); setDragPin(null); setGapCat(null); setGapPin(null); }
  }, [s.dockEdit]);

  // Report exact visible rects so Rust click-through covers only
  // pills/panel/preview; transparent 340px window + gaps pass clicks.
  useEffect(() => {
    if (!s.dockEnabled) return;
    const send = () => {
      const els = document.querySelectorAll(".dock-cat, .dock-panel, .dock-note.open, .dock-done");
      const rects = [...els].map((el) => {
        const r = el.getBoundingClientRect();
        // Magnified/bouncing pinned icons grow above their pill;
        // keep that top edge clickable instead of click-through.
        const lift = el.getAttribute("aria-label") === "Pinned apps" ? 30 : 0;
        return [r.left, r.top - lift, r.width, r.height + lift];
      });
      void invoke("dock_hit_rects", { rects }).catch(() => {});
    };
    const raf = requestAnimationFrame(send);
    const t = setInterval(send, 1000);
    window.addEventListener("resize", send);
    return () => { cancelAnimationFrame(raf); clearInterval(t); window.removeEventListener("resize", send); };
  }, [s.dockEnabled, panel, preview, s.dockEdit, recent, agents, wx, media.title, dragCat, dragPin, gapCat, gapPin, s.dockPins, s.dockOrder]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && s.dockEdit) patch({ dockEdit: false });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [s.dockEdit]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!s.dockEnabled) return null;
  const edit = s.dockEdit;
  // Smart-hide is Rust-side now (real window hide + click-through);
  // CSS-only hiding left an always-on-top window over games.
  void smartHide; void hover;
  const say = (m: string) => {
    setNote(m);
    setNoteOpen(true);
    window.clearTimeout(noteTimer.current);
    // Fast exit: close clock is quicker than the enter clock.
    noteTimer.current = window.setTimeout(() => setNoteOpen(false), 2400);
  };
  // One traveling tooltip for the whole bar: it tweens x/width
  // between triggers instead of popping a new bubble per tile, and
  // exits in 50ms (enter carries the delay, exit never does).
  const showTip = (e: React.MouseEvent<HTMLElement>, text: string) => {
    if (edit || !rootRef.current) return;
    const root = rootRef.current.getBoundingClientRect();
    const r = e.currentTarget.getBoundingClientRect();
    const w = Math.min(260, Math.ceil(text.length * 6.8) + 20);
    const x = tooltipX(r.left - root.left + r.width / 2, w, root.width);
    setTip((t) => ({ text, x, w, show: t.show, snap: !t.show }));
    cancelAnimationFrame(tipRaf.current);
    tipRaf.current = requestAnimationFrame(() => setTip((t) => ({ ...t, show: true, snap: false })));
  };
  const hideTip = () => { cancelAnimationFrame(tipRaf.current); setTip((t) => ({ ...t, show: false })); };
  const launch = (name: string, path: string) => {
    setBounce(name);
    window.clearTimeout(bounceTimer.current);
    bounceTimer.current = window.setTimeout(() => setBounce(""), 700);
    void invoke("dock_launch", { path }).catch((e) => say(String(e)));
  };
  const dropCat = (target: DockCat) => {
    setGapCat(null);
    if (!dragCat || dragCat === target) { setDragCat(null); return; }
    const order = s.dockOrder.length ? s.dockOrder : DOCK_CATS;
    patch({ dockOrder: reorder(order, order.indexOf(dragCat), order.indexOf(target)) });
    setDragCat(null);
  };
  const dropPin = (target: number) => {
    setGapPin(null);
    if (dragPin === null || dragPin === target) { setDragPin(null); return; }
    patch({ dockPins: reorder(s.dockPins, dragPin, target) });
    setDragPin(null);
  };
  const wave = (e: React.MouseEvent) => {
    if (edit || !pinRow.current) return;
    const x = e.clientX;
    cancelAnimationFrame(raf.current);
    raf.current = requestAnimationFrame(() => {
      const tiles = pinRow.current?.querySelectorAll<HTMLElement>(".dock-tile");
      if (!tiles) return;
      const list = [...tiles];
      setScales(list.map((el) => {
        const r = el.getBoundingClientRect();
        return waveScale(x - (r.left + r.width / 2));
      }));
      // Magnetic pull: tiles lean a few px toward the cursor.
      setOffsets(list.map((el) => {
        const r = el.getBoundingClientRect();
        return magneticOffset(x - (r.left + r.width / 2));
      }));
    });
  };
  const pinRunning = (path: string, name: string) => {
    const norm = (v: string) => v.toLowerCase().replace(/[^a-z0-9]/g, "");
    const stem = norm(path.split(/[\\/]/).pop()?.replace(/\.(exe|lnk)$/i, "") ?? "");
    const label = norm(name);
    const aliases: Record<string, string> = {
      visualstudiocode: "code", fileexplorer: "explorer", microsoftedge: "msedge",
      googlechrome: "chrome", windowsterminal: "windowsterminal", settings: "systemsettings",
    };
    const wanted = [stem, label, aliases[label] ?? ""];
    return running.some((r) => wanted.includes(norm(r)));
  };

  const cat = (id: DockCat) => {
    let body: React.ReactNode = null;
    if (id === "ai") {
      const runningAgents = agents.filter((a) => a.running);
      body = (
        <button className="dock-ai dock-clickable" aria-label="AI agents"
          onMouseEnter={(e) => showTip(e, runningAgents.length ? runningAgents.map((a) => a.name).join(", ") : "No AI agent detected")}
          onMouseLeave={hideTip}
          onClick={() => !edit && setPanel(panel === "ai" ? null : "ai")}>
          <span className={`dock-ai-dot ${runningAgents.length ? "on" : ""}`} />
          <span>AI<br /><small>{runningAgents.length ? `${runningAgents.length} running` : "none"}</small></span>
        </button>
      );
    } else if (id === "pinned") {
      body = (
        <div className="dock-pinrow" ref={pinRow}
          onMouseMove={wave}
          onMouseLeave={() => { cancelAnimationFrame(raf.current); setScales([]); setOffsets([]); hideTip(); }}>
          <span className="dock-pinwrap"><button className="dock-tile dock-start" aria-label="Start"
            onMouseEnter={(e) => showTip(e, "Start")} onMouseLeave={hideTip}
            style={{ transform: `translateX(${offsets[0] ?? 0}px) scale(${scales[0] ?? 1})` }}
            onClick={() => !edit && void invoke("dock_start").catch((e) => say(String(e)))}>
            <span className="dock-win"><i /><i /><i /><i /></span>
          </button><i className="dock-dot" /></span>
          {s.dockPins.map((pin, i) => (
            <span key={pin.path + i} className={`dock-pinwrap ${gapPin === i && dragPin !== null && dragPin !== i ? "drop-gap" : ""}`}
              draggable={edit}
              onDragStart={(e) => { e.stopPropagation(); e.dataTransfer.setData("text/plain", pin.path); e.dataTransfer.effectAllowed = "move"; setDragPin(i); }}
              onDragOver={(e) => { e.stopPropagation(); if (edit) { e.preventDefault(); setGapPin(i); } }}
              onDragLeave={() => setGapPin((g) => (g === i ? null : g))}
              onDrop={(e) => { e.preventDefault(); e.stopPropagation(); dropPin(i); }}
              onDragEnd={() => { setDragPin(null); setGapPin(null); }}>
              <button className={`dock-tile ${bounce === pin.name ? "dock-bounce" : ""}`}
                aria-label={pin.name}
                onMouseEnter={(e) => showTip(e, pin.name)} onMouseLeave={hideTip}
                style={{ transform: `translateX(${offsets[i + 1] ?? 0}px) scale(${scales[i + 1] ?? 1})` }}
                onClick={() => !edit && launch(pin.name, pin.path)}>
                {icons[i] ? <img src={icons[i]!} alt="" draggable={false} /> : pin.name.slice(0, 2)}
              </button>
              {edit && (
                <button className="dock-x" aria-label={`Unpin ${pin.name}`}
                  onClick={() => patch({ dockPins: s.dockPins.filter((_, j) => j !== i) })}>×</button>
              )}
              <i className={`dock-dot ${pinRunning(pin.path, pin.name) ? "on" : ""}`} />
            </span>
          ))}
        </div>
      );
    } else if (id === "recent") {
      body = recent.length ? recent.map((w) => (
        <button key={w.hwnd} className="dock-tile dock-recent-tile" aria-label={`${w.app} — ${w.title}`}
          onMouseEnter={(e) => {
            showTip(e, `${w.app} — ${w.title}`);
            setPreview({ hwnd: w.hwnd, img: null, title: w.title });
            void invoke<string | null>("dock_preview", { hwnd: w.hwnd })
              .then((img) => setPreview((cur) => cur?.hwnd === w.hwnd ? { ...cur, img } : cur))
              .catch(() => {});
          }}
          onMouseLeave={() => { hideTip(); setPreview(null); }}
          onClick={() => !edit && void invoke("dock_focus", { hwnd: w.hwnd }).catch((e) => say(String(e)))}>
          {w.icon ? <img src={w.icon} alt="" draggable={false} /> : <span className="dock-recent-ico">{w.app.slice(0, 1)}</span>}
        </button>
      )) : <span className="dock-empty">No windows</span>;
    } else if (id === "media") {
      body = (
        <div className="dock-media dock-clickable" role="button" tabIndex={0} aria-label="Open media player" onClick={() => !edit && setPanel(panel === "media" ? null : "media")}>
          {cover ? <img src={cover} alt="" /> : <span className="dock-cover" aria-hidden="true">
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2"><path d="M9 18V5l12-2v13" /><circle cx="6" cy="18" r="3" /><circle cx="18" cy="16" r="3" /></svg>
          </span>}
          <span className="dock-track">
            <b>{media.has ? media.title : "Nothing playing"}</b>
            <small>{media.has ? media.artist : "Media"}</small>
          </span>
          <button aria-label="Previous" onClick={(e) => { e.stopPropagation(); if (!edit) void mediaControl("prev"); }}>⏮</button>
          <button aria-label={media.playing ? "Pause" : "Play"} onClick={(e) => { e.stopPropagation(); if (!edit) void mediaControl("toggle"); }}>
            {media.playing ? "⏸" : "▶"}
          </button>
          <button aria-label="Next" onClick={(e) => { e.stopPropagation(); if (!edit) void mediaControl("next"); }}>⏭</button>
        </div>
      );
    } else {
      const open = (kind: string) => !edit && void invoke("dock_open_settings", { kind }).catch((e) => say(String(e)));
      body = (
        <>
          <button className="dock-tray" aria-label="Show hidden tray icons"
            onMouseEnter={(e) => showTip(e, "Show the real Windows taskbar and tray")} onMouseLeave={hideTip}
            onClick={() => !edit && void invoke("dock_tray_reveal").then(() => say("Taskbar back. Toggle Dock off/on to hide it again.")).catch((e) => say(String(e)))}>
            ^
          </button>
          <button className="dock-sys" aria-label="Wi-Fi settings" onClick={() => open("wifi")}
            onMouseEnter={(e) => showTip(e, "Wi-Fi")} onMouseLeave={hideTip}>📶</button>
          <button className="dock-sys" aria-label="Volume settings" onClick={() => open("volume")}
            onMouseEnter={(e) => showTip(e, volume[1] ? "Muted" : `Volume ${Math.round(volume[0] * 100)}%`)} onMouseLeave={hideTip}>
            {volume[1] ? "🔇" : "🔊"}<small>{Math.round(volume[0] * 100)}%</small>
          </button>
          {battery?.hasBattery && (
            <button className="dock-sys" aria-label="Battery settings" onClick={() => open("battery")}
              onMouseEnter={(e) => showTip(e, `Battery ${battery.percent}%${battery.charging ? " charging" : ""}`)} onMouseLeave={hideTip}>
              🔋<small>{battery.percent}%</small>
            </button>
          )}
          {wx && (
            <button className="dock-sys dock-wx" aria-label="Weather" onClick={() => open("weather")}
              onMouseEnter={(e) => showTip(e, wx)} onMouseLeave={hideTip}>{wx.split(" ")[0]}</button>
          )}
          <button className="dock-clock dock-clickable" aria-label="Calendar and time settings" onClick={() => open("calendar")}>
            <b>{fmtTime(now, s.use24h)}</b>
            <small>{now.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" })}</small>
          </button>
          <span className="dock-sep" aria-hidden="true" />
          <button className="dock-tile dock-trash" aria-label="Recycle Bin"
            onMouseEnter={(e) => showTip(e, "Recycle Bin")} onMouseLeave={hideTip}
            onClick={() => !edit && void invoke("dock_trash").catch((e) => say(String(e)))}>
            <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round"><path d="M4 7h16M9 7V4h6v3m-8 0 1 13h8l1-13M10 11v6M14 11v6" /></svg>
          </button>
        </>
      );
    }
    return (
      <section key={id} className={`dock-cat ${dragCat === id ? "dragging" : ""} ${gapCat === id && dragCat !== null && dragCat !== id ? "drop-gap" : ""}`}
        aria-label={CAT_LABEL[id]}
        draggable={edit}
        onDragStart={(e) => { e.dataTransfer.setData("text/plain", id); e.dataTransfer.effectAllowed = "move"; setDragCat(id); }}
        onDragOver={(e) => { if (edit) { e.preventDefault(); setGapCat(id); } }}
        onDragLeave={() => setGapCat((g) => (g === id ? null : g))}
        onDrop={(e) => { e.preventDefault(); dropCat(id); }}
        onDragEnd={() => { setDragCat(null); setDragPin(null); setGapCat(null); setGapPin(null); }}>
        {edit && <span className="dock-handle" title={`Drag ${CAT_LABEL[id]}`}>⠿<small>{CAT_LABEL[id]}</small></span>}
        {body}
      </section>
    );
  };

  return (
    <div ref={rootRef} className={`dock-root ${edit ? "editing" : ""}`}
      onMouseEnter={() => setHover(true)} onMouseLeave={() => { setHover(false); hideTip(); }}>
      <div className={`dock-tip ${tip.snap ? "snap" : ""}`} role="tooltip" aria-hidden={!tip.show}
        data-show={tip.show}
        style={{ width: tip.w, transform: `translateX(${tip.x}px)` }}>
        <span>{tip.text}</span>
      </div>
      {note && <div className={`dock-note ${noteOpen ? "open" : ""}`} role="status">{note}</div>}
      {preview?.img && (
        <div className="dock-preview" role="img" aria-label={preview.title}>
          <img src={preview.img} alt="" />
          <small>{preview.title}</small>
        </div>
      )}
      {panel === "ai" && (
        <div className="dock-panel" role="dialog" aria-label="AI agents">
          <b>AI agents</b>
          {agents.map((a) => (
            <div key={a.name} className="dock-agent">
              <span className={`dock-ai-dot ${a.running ? "on" : ""}`} />
              <span>{a.name}</span><small>{a.detail}</small>
            </div>
          ))}
          <small className="dock-panel-note">Weekly / 5h limits: no local source exposes them, so Paranoia shows unknown instead of inventing numbers.</small>
        </div>
      )}
      {panel === "media" && (
        <div className="dock-panel dock-media-panel" role="dialog" aria-label="Media player">
          <div className="dock-media-head">
            {cover ? <img src={cover} alt="" /> : <span className="dock-cover" aria-hidden="true">♪</span>}
            <span className="dock-track dock-track-big">
              <b>{media.has ? media.title : "Nothing playing"}</b>
              <small>{media.has ? `${media.artist}${media.album ? ` · ${media.album}` : ""}` : media.app || "Media"}</small>
            </span>
          </div>
          <div className="dock-seek">
            <small>{fmtDur(position)}</small>
            <input type="range" min={0} max={Math.max(1, media.duration)} value={Math.min(position, media.duration || 0)}
              aria-label="Seek" disabled={!media.canSeek || !media.duration}
              onChange={(e) => void mediaControl("seek", Number(e.target.value))} />
            <small>{fmtDur(media.duration)}</small>
          </div>
          <div className="dock-media-controls">
            <button aria-label="Previous" onClick={() => void mediaControl("prev")}>⏮</button>
            <button aria-label={media.playing ? "Pause" : "Play"} onClick={() => void mediaControl("toggle")}>{media.playing ? "⏸" : "▶"}</button>
            <button aria-label="Next" onClick={() => void mediaControl("next")}>⏭</button>
            <span className="dock-vol">
              <span aria-hidden="true">{volume[1] ? "🔇" : "🔊"}</span>
              <input type="range" min={0} max={100} value={Math.round(volume[0] * 100)} aria-label="Volume"
                onChange={(e) => { const v = Number(e.target.value) / 100; setVolume([v, false]); void invoke("volume_set", { value: v }).catch(() => {}); }} />
            </span>
            <button className={lyricsOn ? "on" : ""} aria-pressed={lyricsOn} onClick={() => setLyricsOn(!lyricsOn)}>Lyrics</button>
          </div>
          {lyricsOn ? (
            <div className="dock-lyrics">
              <b>{lyricNow || (ly === undefined ? "Loading lyrics…" : "No lyrics found")}</b>
              {ly?.synced[idx + 1] && <small>{ly.synced[idx + 1].text}</small>}
            </div>
          ) : (
            <div className={`dock-wave ${media.playing ? "playing" : ""}`} aria-hidden="true">
              {Array.from({ length: 36 }, (_, i) => <i key={i} style={{ animationDelay: `${(i % 9) * 90}ms`, height: `${6 + ((i * 37) % 20)}px` }} />)}
            </div>
          )}
        </div>
      )}
      <div className="dock-bar" role="toolbar" aria-label="Paranoia Dock">
        {(s.dockOrder.length ? s.dockOrder : DOCK_CATS).map(cat)}
        {edit && (
          <button className="dock-done" onClick={() => patch({ dockEdit: false })}>Done</button>
        )}
      </div>
    </div>
  );
}
