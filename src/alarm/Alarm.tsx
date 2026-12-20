// Full-screen alarm shown when a focus session ends. Stop dismisses it (the
// break is already running); "+5 min" goes back to focus for five minutes.
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { focusAction } from "../lib/data";
import { useEvent, useNow } from "../lib/hooks";
import { useSettings } from "../lib/store";
import { Icon } from "../ui/Icon";

type Info = { kind: string; title: string; body: string; at: number; pausedMusic: boolean; fullscreen?: boolean };

const SNOOZE_MIN = 5;
const SILENCE_AFTER = 5 * 60_000;
// The alarm takes focus while you may be typing elsewhere: ignore keys and clicks for a
// moment so a stray keystroke or click cannot dismiss it before you have seen it.
const GRACE_KEYS = 1500;
const GRACE_CLICK = 700;

export function Alarm() {
  const [s] = useSettings();
  const [info, setInfo] = useState<Info | null>(null);
  const [busy, setBusy] = useState(false);
  const [silent, setSilent] = useState(false);
  const [err, setErr] = useState("");
  const now = useNow(1000);
  const rootRef = useRef<HTMLDivElement>(null);
  const shownAt = useRef(0);

  const load = (i: Info | null) => {
    setInfo(i);
    shownAt.current = Date.now();
    setBusy(false);
    setSilent(false);
    setErr("");
    // Focus the screen, not the Stop button, so a typed space cannot press it.
    setTimeout(() => rootRef.current?.focus(), 60);
  };
  useEffect(() => {
    invoke<Info | null>("alarm_info").then(load).catch(() => setErr("Could not load the alarm. Press Stop to dismiss it."));
  }, []);
  useEvent<Info>("alarm-ring", load);

  // Stop the chime after a while so it never rings forever; the screen stays.
  useEffect(() => {
    if (!info || silent) return;
    const left = SILENCE_AFTER - (Date.now() - info.at);
    const id = setTimeout(() => {
      void invoke("alarm_silence").then(() => setSilent(true)).catch(() => {});
    }, Math.max(0, left));
    return () => clearTimeout(id);
  }, [info, silent]);

  const early = (ms: number) => Date.now() - shownAt.current < ms;
  // Busy always resets: a failed dismiss must leave Stop pressable again,
  // never a dead screen with disabled buttons.
  const stop = async () => {
    if (busy || early(GRACE_CLICK)) return;
    setBusy(true);
    setErr("");
    try {
      await invoke("alarm_stop");
      setInfo(null);
    } catch {
      setErr("Could not dismiss the alarm. Try Stop again.");
    } finally {
      setBusy(false);
    }
  };
  const snooze = async () => {
    if (busy || early(GRACE_CLICK)) return;
    setBusy(true);
    setErr("");
    try {
      await focusAction("extend", SNOOZE_MIN, 0);
      await invoke("alarm_stop");
      setInfo(null);
    } catch {
      setErr(`Could not add ${SNOOZE_MIN} minutes. Try again, or press Stop.`);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!info) return;
      if (early(GRACE_KEYS)) {
        e.preventDefault();
        return;
      }
      if (e.key === "Escape" || e.key === "Enter") {
        e.preventDefault();
        void stop();
      } else if (e.key.toLowerCase() === "s" || e.key === "+") {
        e.preventDefault();
        void snooze();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [info, busy]);

  const time = now.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", hour12: !s.use24h }).replace(/\s?[ap]m$/i, "");
  const ampm = s.use24h ? "" : now.getHours() < 12 ? "AM" : "PM";
  const date = now.toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long" });

  const compact = info ? info.fullscreen === false : !s.alarmFullscreen;
  return (
    <div ref={rootRef} tabIndex={-1} role="alertdialog" aria-label={info?.title ?? "Alarm"} className={`alarm ${info ? "ringing" : ""} ${compact ? "compact" : ""}`} style={{ outline: "none" }}>
      <div className="alarm-glow" />
      <div className="alarm-top">
        <span className="alarm-chip">
          <Icon name="timer" size={14} /> {info?.kind === "focus" ? "Focus timer" : "Alarm"}
        </span>
        <div className="alarm-date">{date}</div>
      </div>

      <div className="alarm-clock tnum">
        {time}
        {ampm && <small>{ampm}</small>}
      </div>

      <div className="alarm-msg">
        <div className="alarm-bell">
          <i />
          <i />
          <Icon name="timer" size={30} />
        </div>
        <h1>{info?.title ?? "Alarm"}</h1>
        {info?.body && <p>{info.body}</p>}
        {info?.pausedMusic && <p className="alarm-note">Your music is paused and starts again when you dismiss this.</p>}
        {err && <p className="alarm-note" role="alert" style={{ color: "var(--bad)" }}>{err}</p>}
      </div>

      <div className="alarm-actions">
        <button className="alarm-snooze" onClick={snooze} disabled={busy}>
          +{SNOOZE_MIN} min
        </button>
        <button className="alarm-stop" onClick={stop} disabled={busy}>
          Stop
        </button>
        <div className="alarm-hint">
          <kbd>Enter</kbd> or <kbd>Esc</kbd> to stop · <kbd>S</kbd> for +{SNOOZE_MIN} min{silent ? " · chime muted" : ""}
        </div>
      </div>
    </div>
  );
}
