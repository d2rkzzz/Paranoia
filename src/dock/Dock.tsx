import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { fmtTime, mediaControl, useMedia, useMinuteClock } from "../lib/hooks";
import { DOCK_CATS, useSettings, type DockCat } from "../lib/store";

type Recent = { hwnd: number; title: string; app: string; icon: string | null };
type DockState = { recent: Recent[]; running: string[]; smart_hide: boolean };
const CAT_LABEL: Record<DockCat, string> = {
  ai: "AI status",
  pinned: "Pinned apps",
  recent: "Recent windows",
  media: "Media player",
  tray: "Tray and time",
};

/** macOS/RustyFiles magnification: raised-cosine wave, peak 1.55x
 *  at the cursor, ±110px influence, transform only. */
export function waveScale(distance: number): number {
  const R = 110;
  if (distance >= R) return 1;
  return 1 + 0.45 * 0.5 * (1 + Math.cos((Math.PI * distance) / R));
}

export function Dock() {
  const [s, patch] = useSettings();
  const { media, cover } = useMedia(false);
  const now = useMinuteClock(false);
  const [recent, setRecent] = useState<Recent[]>([]);
  const [running, setRunning] = useState<string[]>([]);
  const [smartHide, setSmartHide] = useState(false);
  const [hover, setHover] = useState(false);
  const [icons, setIcons] = useState<(string | null)[]>([]);
  const [scales, setScales] = useState<number[]>([]);
  const [dragCat, setDragCat] = useState<DockCat | null>(null);
  const [dragPin, setDragPin] = useState<number | null>(null);
  const [bounce, setBounce] = useState("");
  const [note, setNote] = useState("");
  const pinRow = useRef<HTMLDivElement>(null);
  const raf = useRef(0);
  const noteTimer = useRef(0);
  const bounceTimer = useRef(0);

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
    // Rust smart-hide must never hide the bar mid-edit, and drag
    // state must not stick after edit ends.
    void invoke("dock_edit_state", { editing: s.dockEdit }).catch(() => {});
    if (!s.dockEdit) { setDragCat(null); setDragPin(null); }
  }, [s.dockEdit]);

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
    window.clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(""), 2600);
  };
  const launch = (name: string, path: string) => {
    setBounce(name);
    window.clearTimeout(bounceTimer.current);
    bounceTimer.current = window.setTimeout(() => setBounce(""), 700);
    void invoke("dock_launch", { path }).catch((e) => say(String(e)));
  };
  const dropCat = (target: DockCat) => {
    if (!dragCat || dragCat === target) { setDragCat(null); return; }
    const order = s.dockOrder.filter((c) => c !== dragCat);
    order.splice(order.indexOf(target), 0, dragCat);
    patch({ dockOrder: order });
    setDragCat(null);
  };
  const dropPin = (target: number) => {
    if (dragPin === null || dragPin === target) { setDragPin(null); return; }
    const pins = [...s.dockPins];
    const [moved] = pins.splice(dragPin, 1);
    pins.splice(target, 0, moved);
    patch({ dockPins: pins });
    setDragPin(null);
  };
  const wave = (e: React.MouseEvent) => {
    if (edit || !pinRow.current) return;
    const x = e.clientX;
    cancelAnimationFrame(raf.current);
    raf.current = requestAnimationFrame(() => {
      const tiles = pinRow.current?.querySelectorAll<HTMLElement>(".dock-tile");
      if (!tiles) return;
      setScales([...tiles].map((el) => {
        const r = el.getBoundingClientRect();
        return waveScale(Math.abs(x - (r.left + r.width / 2)));
      }));
    });
  };
  const pinRunning = (path: string) => {
    const stem = path.split(/[\\/]/).pop()?.replace(/\.(exe|lnk)$/i, "").toLowerCase() ?? "";
    return running.includes(stem);
  };

  const cat = (id: DockCat) => {
    let body: React.ReactNode = null;
    if (id === "ai") {
      // Honest: no configured source yet, never a fake green dot.
      body = (
        <div className="dock-ai" title="No AI status source configured yet">
          <span className="dock-ai-dot" />
          <span>AI<br /><small>unknown</small></span>
        </div>
      );
    } else if (id === "pinned") {
      body = (
        <div className="dock-pinrow" ref={pinRow}
          onMouseMove={wave}
          onMouseLeave={() => { cancelAnimationFrame(raf.current); setScales([]); }}>
          <button className="dock-tile dock-start" data-tip="Start" aria-label="Start"
            style={{ transform: `scale(${scales[0] ?? 1})` }}
            onClick={() => !edit && void invoke("dock_start").catch((e) => say(String(e)))}>
            <span className="dock-win"><i /><i /><i /><i /></span>
          </button>
          {s.dockPins.map((pin, i) => (
            <span key={pin.path + i} className="dock-pinwrap"
              draggable={edit}
              onDragStart={(e) => { e.stopPropagation(); setDragPin(i); }}
              onDragOver={(e) => { e.stopPropagation(); if (edit) e.preventDefault(); }}
              onDrop={(e) => { e.stopPropagation(); dropPin(i); }}
              onDragEnd={() => setDragPin(null)}>
              <button className={`dock-tile ${bounce === pin.name ? "dock-bounce" : ""}`}
                data-tip={pin.name} aria-label={pin.name}
                style={{ transform: `scale(${scales[i + 1] ?? 1})` }}
                onClick={() => !edit && launch(pin.name, pin.path)}>
                {icons[i] ? <img src={icons[i]!} alt="" draggable={false} /> : pin.name.slice(0, 2)}
              </button>
              {edit && (
                <button className="dock-x" aria-label={`Unpin ${pin.name}`}
                  onClick={() => patch({ dockPins: s.dockPins.filter((_, j) => j !== i) })}>×</button>
              )}
              <i className={`dock-dot ${pinRunning(pin.path) ? "on" : ""}`} />
            </span>
          ))}
        </div>
      );
    } else if (id === "recent") {
      body = recent.length ? recent.map((w) => (
        <button key={w.hwnd} className="dock-recent" data-tip={`${w.app} — ${w.title}`}
          onClick={() => !edit && void invoke("dock_focus", { hwnd: w.hwnd }).catch((e) => say(String(e)))}>
          {w.icon ? <img src={w.icon} alt="" draggable={false} /> : <span className="dock-recent-ico">{w.app.slice(0, 1)}</span>}
          <span className="dock-recent-txt"><b>{w.app}</b><small>{w.title}</small></span>
        </button>
      )) : <span className="dock-empty">No windows</span>;
    } else if (id === "media") {
      body = (
        <div className="dock-media">
          {cover ? <img src={cover} alt="" /> : <span className="dock-cover" aria-hidden="true">
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2"><path d="M9 18V5l12-2v13" /><circle cx="6" cy="18" r="3" /><circle cx="18" cy="16" r="3" /></svg>
          </span>}
          <span className="dock-track">
            <b>{media.has ? media.title : "Nothing playing"}</b>
            <small>{media.has ? media.artist : "Media"}</small>
          </span>
          <button aria-label="Previous" onClick={() => !edit && void mediaControl("prev")}>⏮</button>
          <button aria-label={media.playing ? "Pause" : "Play"} onClick={() => !edit && void mediaControl("toggle")}>
            {media.playing ? "⏸" : "▶"}
          </button>
          <button aria-label="Next" onClick={() => !edit && void mediaControl("next")}>⏭</button>
        </div>
      );
    } else {
      body = (
        <>
          <button className="dock-tray" data-tip="Show the real Windows taskbar and tray"
            onClick={() => !edit && void invoke("dock_tray_reveal").then(() => say("Taskbar back. Toggle Dock off/on to hide it again.")).catch((e) => say(String(e)))}>
            Tray »
          </button>
          <span className="dock-clock">
            <b>{fmtTime(now, s.use24h)}</b>
            <small>{now.toLocaleDateString(undefined, { day: "numeric", month: "short" })}</small>
          </span>
          <span className="dock-sep" aria-hidden="true" />
          <button className="dock-tile dock-trash" data-tip="Recycle Bin" aria-label="Recycle Bin"
            onClick={() => !edit && void invoke("dock_trash").catch((e) => say(String(e)))}>
            <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round"><path d="M4 7h16M9 7V4h6v3m-8 0 1 13h8l1-13M10 11v6M14 11v6" /></svg>
          </button>
        </>
      );
    }
    return (
      <section key={id} className={`dock-cat ${dragCat === id ? "dragging" : ""}`}
        aria-label={CAT_LABEL[id]}
        draggable={edit}
        onDragStart={() => setDragCat(id)}
        onDragOver={(e) => edit && e.preventDefault()}
        onDrop={() => dropCat(id)}
        onDragEnd={() => { setDragCat(null); setDragPin(null); }}>
        {edit && <span className="dock-handle" title={`Drag ${CAT_LABEL[id]}`}>⠿<small>{CAT_LABEL[id]}</small></span>}
        {body}
      </section>
    );
  };

  return (
    <div className={`dock-root ${edit ? "editing" : ""}`}
      onMouseEnter={() => setHover(true)} onMouseLeave={() => setHover(false)}>
      {note && <div className="dock-note" role="status">{note}</div>}
      <div className="dock-bar" role="toolbar" aria-label="Paranoia Dock">
        {(s.dockOrder.length ? s.dockOrder : DOCK_CATS).map(cat)}
        {edit && (
          <button className="dock-done" onClick={() => patch({ dockEdit: false })}>Done</button>
        )}
      </div>
    </div>
  );
}
