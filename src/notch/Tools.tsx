import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { Icon } from "../ui/Icon";
import { useEvent, useHotkeys, useNow } from "../lib/hooks";
import { focusAction, focusRemaining, useFocus, useWater } from "../lib/data";
import { useSettings } from "../lib/store";
import { fmtClock } from "../widgets/Widgets";

export function Tools() {
  const [s, patch] = useSettings();
  const [f] = useFocus();
  const [water, addWater] = useWater();
  const [ocr, setOcr] = useState<string>(() => localStorage.getItem("last-ocr") ?? "");
  const [copied, setCopied] = useState(false);
  const [copyErr, setCopyErr] = useState(false);
  const [ocrErr, setOcrErr] = useState(false);
  const { keys } = useHotkeys();
  useNow(500, f.endsAt !== null); // tick only while the timer runs
  useEvent<{ text: string; copied: boolean }>("ocr-result", ({ text }) => {
    setOcrErr(false);
    if (!text.trim()) return; // an empty capture must not erase the last result
    setOcr(text);
    localStorage.setItem("last-ocr", text);
  });

  const total = f.mode !== "idle" && f.total ? f.total : (f.mode === "break" ? s.breakMinutes : s.focusMinutes) * 60_000;
  const left = f.mode === "idle" ? total : focusRemaining(f);
  const frac = f.mode === "idle" ? 0 : 1 - left / total;
  const running = f.endsAt !== null;
  const R = 56;
  const C = 2 * Math.PI * R;
  const act = (a: Parameters<typeof focusAction>[0]) => focusAction(a, s.focusMinutes, s.breakMinutes);

  return (
    <div className="tools-grid" style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 12, height: "100%" }}>
      <div className="card col tool-card" style={{ alignItems: "center" }}>
        <div key={f.mode} className="label w-val" style={{ alignSelf: "flex-start" }}>{f.mode === "break" ? "Break" : "Focus"}</div>
        <div className="focus-ring">
          <svg width="124" height="124">
            <circle cx="62" cy="62" r={R} stroke="rgba(255,255,255,.1)" strokeWidth="6" fill="none" />
            <defs>
              <linearGradient id="fg" x1="0" x2="1">
                <stop offset="0" stopColor="#ffb06b" />
                <stop offset=".5" stopColor="#ff6fae" />
                <stop offset="1" stopColor="#8a7dff" />
              </linearGradient>
            </defs>
            <circle cx="62" cy="62" r={R} stroke="url(#fg)" strokeWidth="6" fill="none" strokeLinecap="round" strokeDasharray={C} strokeDashoffset={C * (1 - frac)} style={{ transition: "stroke-dashoffset .5s" }} />
          </svg>
          <div style={{ textAlign: "center" }}>
            <div className="focus-time tnum">{fmtClock(left)}</div>
            <div className="faint" style={{ fontSize: 11 }}><span key={f.sessions} className="w-val">{f.sessions}</span> today</div>
          </div>
        </div>
        <div className="row">
          {f.mode === "idle" ? (
            <button className="btn primary sm" onClick={() => act("start")}><Icon name="play" size={12} /> Start {s.focusMinutes}m</button>
          ) : (
            <>
              <button className="btn sm" onClick={() => act(running ? "pause" : "resume")}><span key={running ? "p" : "r"} className="w-val">{running ? "Pause" : "Resume"}</span></button>
              <button className="btn sm" onClick={() => act("skip")}>Skip</button>
              <button className="btn sm ghost" onClick={() => act("reset")}>Stop</button>
            </>
          )}
        </div>
      </div>

      <div className="card col tool-card">
        <div className="label">Water</div>
        <div style={{ textAlign: "center" }} aria-live="polite">
          <span key={water} style={{ fontSize: 30, fontWeight: 600 }} className={`tnum w-val ${water >= s.waterGoal ? "water-done" : ""}`}>{water}</span>
          <span className="muted"> / {s.waterGoal} glasses</span>
        </div>
        <div className="glasses" aria-hidden="true">
          {Array.from({ length: Math.max(s.waterGoal, water) }, (_, i) => (
            <div key={i} className={`glass ${i < water ? "full" : ""}`} style={{ transitionDelay: `${Math.min(i, 11) * 25}ms` }} />
          ))}
        </div>
        <div className="water-bar" role="progressbar" aria-label="Water goal" aria-valuemin={0} aria-valuemax={s.waterGoal} aria-valuenow={Math.min(water, s.waterGoal)}>
          <span style={{ transform: `scaleX(${Math.min(1, s.waterGoal > 0 ? water / s.waterGoal : 0)})` }} />
        </div>
        <div className="faint" style={{ textAlign: "center", fontSize: 12 }} aria-live="polite">
          {water >= s.waterGoal ? "Goal reached · " : ""}
          <span key={water} className="w-val">{water * s.waterGlassMl}</span> ml of {s.waterGoal * s.waterGlassMl} ml
        </div>
        <div className="row water-remind-row" style={{ justifyContent: "center" }}>
          <button className={`btn sm ${s.waterReminder ? "primary" : ""}`} aria-pressed={s.waterReminder} onClick={() => patch({ waterReminder: !s.waterReminder })}>
            <Icon name="bell" size={12} /> {s.waterReminder ? "Reminder on" : "Remind me"}
          </button>
          <select className="field water-remind-select" aria-label="Water reminder interval" value={s.waterReminderMinutes} disabled={!s.waterReminder} onChange={(e) => patch({ waterReminderMinutes: Number(e.target.value) })}>
            {[30, 45, 60, 90, 120].map((m) => <option key={m} value={m}>{m}m</option>)}
          </select>
        </div>
        <div className="row" style={{ justifyContent: "center", marginTop: "auto" }}>
          <button className="btn sm" onClick={() => addWater(-1)} disabled={water <= 0} aria-label="Remove a glass" title="Remove a glass">−</button>
          <button className="btn sm primary" onClick={() => addWater(1)}><Icon name="drop" size={12} /> Add glass</button>
        </div>
      </div>

      <div className="card col tool-card">
        <div className="label">Smart OCR</div>
        <div className="faint" style={{ fontSize: 12, lineHeight: 1.5 }}>
          Drag a box around any text on screen. It is read offline by Windows and copied. <kbd>{keys.ocr || "Tray > Smart OCR"}</kbd>
        </div>
        <button className="btn primary sm" onClick={() => { setOcrErr(false); void invoke("ocr_start").catch(() => setOcrErr(true)); }}>
          <Icon name="scan" size={13} /> Capture text
        </button>
        {ocrErr && <div className="faint" role="alert" style={{ fontSize: 12, color: "var(--bad)" }}>OCR could not start. Try again.</div>}
        {ocr && (
          <>
            <div key={ocr} className="clip-text ocr-result" style={{ WebkitLineClamp: 4, padding: 8, borderRadius: 8, userSelect: "text" }}>{ocr}</div>
            <div className="row ocr-actions">
              <button className="btn sm" onClick={async () => { try { await invoke("copy_text", { text: ocr, record: false }); setCopied(true); setCopyErr(false); } catch { setCopyErr(true); } setTimeout(() => setCopied(false), 1200); }}><Icon name={copied ? "check" : "copy"} size={12} /> <span key={String(copied) + String(copyErr)} className="w-val">{copied ? "Copied" : copyErr ? "Copy failed" : "Copy again"}</span></button>
              <button className="btn sm ghost ocr-clear" aria-label="Clear OCR result" onClick={() => { setOcr(""); setCopied(false); setCopyErr(false); localStorage.removeItem("last-ocr"); }}><Icon name="trash" size={12} /> Clear</button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
