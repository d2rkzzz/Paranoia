import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { fmtTime, mediaControl, useMedia, useMinuteClock } from "../lib/hooks";
import { DOCK_CATS, useSettings, type DockCat } from "../lib/store";

type Recent = { hwnd: number; title: string; app: string };
const CAT_LABEL: Record<DockCat, string> = {
  ai: "AI status",
  pinned: "Pinned apps",
  recent: "Recent windows",
  media: "Media player",
  tray: "Tray and time",
};

export function Dock() {
  const [s, patch] = useSettings();
  const { media, cover } = useMedia(false);
  const now = useMinuteClock(false);
  const [recent, setRecent] = useState<Recent[]>([]);
  const [dragCat, setDragCat] = useState<DockCat | null>(null);
  const [dragPin, setDragPin] = useState<number | null>(null);
  const [bounce, setBounce] = useState("");
  const [note, setNote] = useState("");

  useEffect(() => {
    if (!s.dockEnabled) return;
    const load = () => void invoke<Recent[]>("dock_recent").then(setRecent).catch(() => {});
    load();
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  }, [s.dockEnabled]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && s.dockEdit) patch({ dockEdit: false });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [s.dockEdit]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!s.dockEnabled) return null;
  const edit = s.dockEdit;
  const say = (m: string) => { setNote(m); window.setTimeout(() => setNote(""), 2600); };
  const launch = (name: string, path: string) => {
    setBounce(name);
    window.setTimeout(() => setBounce(""), 700);
    void invoke("dock_launch", { path }).catch((e) => say(String(e)));
  };
  const dropCat = (target: DockCat) => {
    if (!dragCat || dragCat === target) return;
    const order = s.dockOrder.filter((c) => c !== dragCat);
    order.splice(order.indexOf(target), 0, dragCat);
    patch({ dockOrder: order });
    setDragCat(null);
  };
  const dropPin = (target: number) => {
    if (dragPin === null || dragPin === target) return;
    const pins = [...s.dockPins];
    const [moved] = pins.splice(dragPin, 1);
    pins.splice(target, 0, moved);
    patch({ dockPins: pins });
    setDragPin(null);
  };

  const cat = (id: DockCat) => {
    let body: React.ReactNode = null;
    if (id === "ai") {
      // Honest alpha: no configured source yet, never a fake green dot.
      body = (
        <div className="dock-ai" title="No AI status source configured yet">
          <span className="dock-ai-dot" />
          <span>AI<br /><small>unknown</small></span>
        </div>
      );
    } else if (id === "pinned") {
      body = (
        <>
          <button className="dock-tile dock-start" title="Start" aria-label="Start"
            onClick={() => !edit && void invoke("dock_start").catch((e) => say(String(e)))}>
            <span className="dock-win"><i /><i /><i /><i /></span>
          </button>
          {s.dockPins.map((pin, i) => (
            <span key={pin.path + i} className="dock-pinwrap"
              draggable={edit}
              onDragStart={() => setDragPin(i)}
              onDragOver={(e) => edit && e.preventDefault()}
              onDrop={() => dropPin(i)}>
              <button className={`dock-tile ${bounce === pin.name ? "dock-bounce" : ""}`}
                title={pin.name} aria-label={pin.name}
                onClick={() => !edit && launch(pin.name, pin.path)}>
                {pin.name.slice(0, 2)}
              </button>
              {edit && (
                <button className="dock-x" aria-label={`Unpin ${pin.name}`}
                  onClick={() => patch({ dockPins: s.dockPins.filter((_, j) => j !== i) })}>×</button>
              )}
              <i className="dock-dot" />
            </span>
          ))}
        </>
      );
    } else if (id === "recent") {
      body = recent.length ? recent.map((w) => (
        <button key={w.hwnd} className="dock-recent" title={`${w.app} — ${w.title}`}
          onClick={() => !edit && void invoke("dock_focus", { hwnd: w.hwnd }).catch((e) => say(String(e)))}>
          <b>{w.app}</b>
          <small>{w.title}</small>
        </button>
      )) : <span className="dock-empty">No windows</span>;
    } else if (id === "media") {
      body = (
        <div className="dock-media">
          {cover ? <img src={cover} alt="" /> : <span className="dock-cover">♪</span>}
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
          <button className="dock-tray" title="Show the real Windows taskbar and tray"
            onClick={() => !edit && void invoke("dock_tray_reveal").then(() => say("Taskbar back. Toggle Dock off/on to hide it again.")).catch((e) => say(String(e)))}>
            Tray »
          </button>
          <span className="dock-clock">
            <b>{fmtTime(now, s.use24h)}</b>
            <small>{now.toLocaleDateString(undefined, { day: "numeric", month: "short" })}</small>
          </span>
          <button className="dock-tile dock-trash" title="Recycle Bin" aria-label="Recycle Bin"
            onClick={() => !edit && void invoke("dock_trash").catch((e) => say(String(e)))}>🗑</button>
        </>
      );
    }
    return (
      <section key={id} className={`dock-cat ${dragCat === id ? "dragging" : ""}`}
        aria-label={CAT_LABEL[id]}
        draggable={edit}
        onDragStart={() => setDragCat(id)}
        onDragOver={(e) => edit && e.preventDefault()}
        onDrop={() => dropCat(id)}>
        {edit && <span className="dock-handle" title={`Drag ${CAT_LABEL[id]}`}>⠿</span>}
        {body}
      </section>
    );
  };

  return (
    <div className={`dock-root ${edit ? "editing" : ""}`}>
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
