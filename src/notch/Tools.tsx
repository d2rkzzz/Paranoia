import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { springAt, springRetarget, useMotionOK, type Spring } from "../lib/motion";
import { Icon } from "../ui/Icon";
import { useEvent, useHotkeys, useNow } from "../lib/hooks";
import { focusAction, focusRemaining, useFocus, useWater } from "../lib/data";
import { useSettings } from "../lib/store";
import { fmtClock } from "../widgets/Widgets";
import { DropSelect } from "../ui/DropSelect";
import { AWAKE_DURATIONS, awakeLabel, awakeLeftText, keepAwakeOff, keepAwakeOn, useAwake } from "../lib/awake";
import { radioCanToggle, radioStatusText, useRadios, type RadioKind, type RadioTile } from "../lib/radio";

// Last OCR result: memory only for this app session, never written to disk,
// so it is gone on restart. Module scope (not component state) keeps it
// visible after switching tabs, since Tools unmounts off-tab. The removeItem
// purges the copy older builds stored in localStorage; this module is
// preloaded shortly after the notch mounts, so the purge runs every session
// until no stored copy remains.
let lastOcr = "";
try { localStorage.removeItem("last-ocr"); } catch { /* ignore */ }

/** One radio tile: whole tile is the switch. Busy shows a spinner in
 *  the switch slot (no layout shift) and the tile stays on the last
 *  state Windows confirmed until the settled event lands. */
function RadioTileView({ kind, label, icon, tile, pending, onToggle }: {
  kind: RadioKind;
  label: string;
  icon: string;
  tile: RadioTile;
  pending: boolean | null;
  onToggle: (kind: RadioKind) => void;
}) {
  const busy = pending !== null || tile.busy;
  const can = radioCanToggle(tile) && pending === null;
  const status = radioStatusText(tile, pending);
  return (
    <button
      type="button"
      className={`card radio-tile ${tile.state}${tile.error && !busy ? " err" : ""}`}
      role="switch"
      aria-checked={tile.state === "on"}
      aria-busy={busy}
      aria-label={`${label}: ${status}${can ? `. Turn ${tile.state === "on" ? "off" : "on"}` : ""}`}
      title={can ? `Turn ${label} ${tile.state === "on" ? "off" : "on"}` : `${label}: ${status}`}
      disabled={!can}
      onClick={() => onToggle(kind)}
    >
      <span className="radio-ico" aria-hidden="true"><Icon name={icon} size={17} /></span>
      <span className="radio-text">
        <span className="radio-title">{label}</span>
        <span className="radio-status" aria-live="polite"><span key={status} className="w-val">{status}</span></span>
      </span>
      <span className="radio-slot" aria-hidden="true">
        <span className={`switch radio-switch${(pending ?? tile.state === "on") ? " on" : ""}${busy ? " busy" : ""}`} />
      </span>
    </button>
  );
}

export function Tools() {
  const [s, patch] = useSettings();
  const [f] = useFocus();
  const [water, addWater] = useWater();
  const [ocr, setOcr] = useState<string>(() => lastOcr);
  const [copied, setCopied] = useState(false);
  const [copyErr, setCopyErr] = useState(false);
  const [ocrErr, setOcrErr] = useState(false);
  const { keys } = useHotkeys();
  const awake = useAwake();
  const radios = useRadios();
  const [awakeErr, setAwakeErr] = useState(false);
  const [onBattery, setOnBattery] = useState(false);
  useNow(30_000, awake.active && awake.endsAtMs !== null); // refresh "Xm left"
  useEffect(() => {
    let live = true;
    invoke<{ hasBattery: boolean; plugged: boolean }>("battery")
      .then((b) => { if (live) setOnBattery(b.hasBattery && !b.plugged); })
      .catch(() => {});
    return () => { live = false; };
  }, [awake.active]);
  // Optimistic duration: the indicator moves on the click, not after the
  // Rust round-trip. Latest click wins; a mismatch timeout drops the
  // guess so the pill can never stick on a duration Windows refused.
  const [pendingMin, setPendingMin] = useState<number | null>(null);
  const pendingTimer = useRef(0);
  const shownMin = pendingMin ?? awake.minutes;
  useEffect(() => {
    if (pendingMin !== null && awake.minutes === pendingMin) setPendingMin(null);
  }, [awake.minutes, pendingMin]);
  useEffect(() => () => window.clearTimeout(pendingTimer.current), []);
  const setAwake = (minutes: number | null) => {
    setAwakeErr(false);
    if (minutes !== null) {
      setPendingMin(minutes);
      window.clearTimeout(pendingTimer.current);
      pendingTimer.current = window.setTimeout(() => setPendingMin(null), 1500);
    }
    void (minutes === null ? keepAwakeOff() : keepAwakeOn(minutes)).catch(() => {
      setPendingMin((cur) => (cur === minutes ? null : cur));
      setAwakeErr(true);
    });
  };
  // Sliding indicator: velocity spring on x + width, painted as
  // translateX + true width, so the radius and border stay crisp on
  // unequal segments (scaleX stretched both). Target measured from
  // the real button (offsetLeft /
  // offsetWidth, like the tab indicator), never hardcoded offsets, so
  // grid, padding, font or Minimalist size changes stay glued.
  // Retargeting mid-flight keeps velocity, so rapid clicks glide to
  // the latest instead of restarting a fixed tween. Omega 26 settles
  // a full-width jump in ~0.3s with no overshoot past its segment.
  const motionOK = useMotionOK();
  const awakeBoxRef = useRef<HTMLDivElement>(null);
  const awakeBtnRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const awakeIndRef = useRef<HTMLSpanElement>(null);
  const awakeSpring = useRef<{ x: Spring; w: Spring; raf: number } | null>(null);
  const awakeSeg = Math.max(0, (AWAKE_DURATIONS as readonly number[]).indexOf(shownMin));
  const placeAwakeInd = () => {
    const ind = awakeIndRef.current;
    const btn = awakeBtnRefs.current[awakeSeg];
    if (!ind) return;
    if (!btn) { ind.style.opacity = "0"; return; }
    ind.style.opacity = "1";
    // Transform is relative to the indicator's own laid-out spot, so
    // subtract its offsetLeft. Width is painted true (not scaleX), so
    // the 8px radius and hairline never stretch on wide segments.
    const tx = btn.offsetLeft - ind.offsetLeft;
    const tw = btn.offsetWidth;
    const now = performance.now();
    const paint = (x: number, w: number) => {
      ind.style.transform = `translate3d(${x}px, 0, 0)`;
      ind.style.width = `${w}px`;
    };
    if (!motionOK || !awakeSpring.current) {
      if (awakeSpring.current) cancelAnimationFrame(awakeSpring.current.raf);
      awakeSpring.current = {
        x: { x: tx, v: 0, target: tx, t0: now },
        w: { x: tw, v: 0, target: tw, t0: now },
        raf: 0,
      };
      paint(tx, tw);
      return;
    }
    const st = awakeSpring.current;
    st.x = springRetarget(st.x, now, tx, 26);
    st.w = springRetarget(st.w, now, tw, 26);
    if (st.raf) return;
    const step = (t: number) => {
      const a = springAt(st.x, t, 26);
      const b = springAt(st.w, t, 26);
      paint(a.x, b.x);
      st.raf = a.done && b.done ? 0 : requestAnimationFrame(step);
    };
    st.raf = requestAnimationFrame(step);
  };
  // Layout effect paints before first frame, so no flash at segment 0
  // when the saved duration is another segment; first paint snaps
  // (no spring yet), later segment changes glide. Reduced motion /
  // reduce-GPU (motionOK off) always snaps.
  useLayoutEffect(placeAwakeInd, [awakeSeg, motionOK]);
  useEffect(() => {
    const box = awakeBoxRef.current;
    if (!box || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(placeAwakeInd);
    ro.observe(box);
    awakeBtnRefs.current.forEach((b) => { if (b) ro.observe(b); });
    return () => ro.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [awakeSeg, motionOK]);
  useEffect(() => () => {
    if (awakeSpring.current) cancelAnimationFrame(awakeSpring.current.raf);
  }, []);
  useNow(500, f.endsAt !== null); // tick only while the timer runs
  useEvent<{ text: string; copied: boolean }>("ocr-result", ({ text }) => {
    setOcrErr(false);
    if (!text.trim()) return; // an empty capture must not erase the last result
    lastOcr = text;
    setOcr(text);
  });

  const total = f.mode !== "idle" && f.total ? f.total : (f.mode === "break" ? s.breakMinutes : s.focusMinutes) * 60_000;
  const left = f.mode === "idle" ? total : focusRemaining(f);
  const frac = f.mode === "idle" ? 0 : 1 - left / total;
  const running = f.endsAt !== null;
  const R = 50;
  const C = 2 * Math.PI * R;
  const act = (a: Parameters<typeof focusAction>[0]) => focusAction(a, s.focusMinutes, s.breakMinutes);

  return (
    <div className="tools-wrap">
    <div className="tools-grid" style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 10 }}>
      <div className="card col tool-card tool-focus">
        <div key={f.mode} className="label w-val focus-header">{f.mode === "break" ? "Break" : "Focus"}</div>
        <div className="focus-ring-slot"><div className="focus-ring">
          <svg width="108" height="108" viewBox="0 0 108 108">
            <circle cx="54" cy="54" r={R} stroke="rgba(255,255,255,.1)" strokeWidth="6" fill="none" />
            <defs>
              <linearGradient id="fg" x1="0" x2="1">
                <stop offset="0" stopColor="#ffb06b" />
                <stop offset=".5" stopColor="#ff6fae" />
                <stop offset="1" stopColor="#8a7dff" />
              </linearGradient>
            </defs>
            <circle cx="54" cy="54" r={R} stroke="url(#fg)" strokeWidth="6" fill="none" strokeLinecap="round" strokeDasharray={C} strokeDashoffset={C * (1 - frac)} style={{ transition: "stroke-dashoffset .5s" }} />
          </svg>
          <div className="focus-stack">
            <div className="focus-time tnum">{fmtClock(left)}</div>
            <div className="faint focus-sub"><span key={f.sessions} className="w-val">{f.sessions}</span> today</div>
          </div>
        </div></div>
        <div className="row focus-footer">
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

      <div className="card col tool-card tool-water">
        <div className="label">Water</div>
        <div style={{ textAlign: "center" }} aria-live="polite">
          <span key={water} style={{ fontSize: 26, fontWeight: 600 }} className={`tnum w-val ${water >= s.waterGoal ? "water-done" : ""}`}>{water}</span>
          <span className="muted"> / {s.waterGoal} glasses</span>
        </div>
        <div className="glasses" aria-hidden="true">
          {Array.from({ length: Math.max(s.waterGoal, water) }, (_, i) => (
            <div key={i} className={`glass ${i < water ? "full" : ""}`} style={{ transitionDelay: `${Math.min(i, 11) * 25}ms` }} />
          ))}
        </div>
        <div className="faint" style={{ textAlign: "center", fontSize: 12 }} aria-live="polite">
          {water >= s.waterGoal ? "Goal reached · " : ""}
          <span key={water} className="w-val">{water * s.waterGlassMl}</span> ml of {s.waterGoal * s.waterGlassMl} ml
        </div>
        <div className="row water-remind-row" style={{ justifyContent: "center" }}>
          <button className={`btn sm ${s.waterReminder ? "primary" : ""}`} aria-pressed={s.waterReminder} onClick={() => patch({ waterReminder: !s.waterReminder })}>
            <Icon name="bell" size={12} /> {s.waterReminder ? "Reminder on" : "Remind me"}
          </button>
          <DropSelect aria-label="Water reminder interval" value={s.waterReminderMinutes} disabled={!s.waterReminder} onChange={(v) => patch({ waterReminderMinutes: Number(v) })}>
            {[30, 45, 60, 90, 120].map((m) => <option key={m} value={m}>{m}m</option>)}
          </DropSelect>
        </div>
        <div className="row" style={{ justifyContent: "center", marginTop: "auto" }}>
          <button className="btn sm" onClick={() => addWater(-1)} disabled={water <= 0} aria-label="Remove a glass" title="Remove a glass">−</button>
          <button className="btn sm primary" onClick={() => addWater(1)}><Icon name="drop" size={12} /> Add glass</button>
        </div>
      </div>

      <div className="card col tool-card tool-ocr">
        <div className="label">Smart OCR</div>
        <div className="faint" style={{ fontSize: 12, lineHeight: 1.5 }}>
          Drag a box around text. Read offline, copied. <kbd>{keys.ocr || "Tray > Smart OCR"}</kbd>
        </div>
        <button className="btn sm tool-secondary" onClick={() => { setOcrErr(false); void invoke("ocr_start").catch(() => setOcrErr(true)); }}>
          <Icon name="scan" size={13} /> Capture text
        </button>
        {ocrErr && <div className="faint" role="alert" style={{ fontSize: 12, color: "var(--bad)" }}>OCR could not start. Try again.</div>}
        {ocr && (
          <>
            <div key={ocr} className="clip-text ocr-result" style={{ WebkitLineClamp: 3, padding: 8, borderRadius: 8, userSelect: "text" }}>{ocr}</div>
            <div className="row ocr-actions">
              <button className="btn sm" onClick={async () => { try { await invoke("copy_text", { text: ocr, record: false }); setCopied(true); setCopyErr(false); } catch { setCopyErr(true); } setTimeout(() => setCopied(false), 1200); }}><Icon name={copied ? "check" : "copy"} size={12} /> <span key={String(copied) + String(copyErr)} className="w-val">{copied ? "Copied" : copyErr ? "Copy failed" : "Copy again"}</span></button>
              <button className="btn sm ghost ocr-clear" aria-label="Clear OCR result" onClick={() => { setOcr(""); setCopied(false); setCopyErr(false); lastOcr = ""; }}><Icon name="trash" size={12} /> Clear</button>
            </div>
          </>
        )}
      </div>
    </div>
      <div className="radio-strip">
        <RadioTileView kind="wifi" label="Wi-Fi" icon="wifi" tile={radios.status.wifi} pending={radios.pending.wifi} onToggle={radios.toggle} />
        <RadioTileView kind="bluetooth" label="Bluetooth" icon="bluetooth" tile={radios.status.bluetooth} pending={radios.pending.bluetooth} onToggle={radios.toggle} />
      </div>
      <div className={`card tool-card tool-awake ${awake.active ? "on" : ""}`} title="Holds off idle sleep and screen-off. Locking or sleeping manually still works.">
        <span className="awake-ico" aria-hidden="true"><Icon name="coffee" size={17} /></span>
        <div className="awake-text">
          <div className="awake-title">
            Keep awake
            {awake.active && <span className="awake-dot" aria-hidden="true" />}
          </div>
          <div key={`${awake.active}-${awakeErr}-${onBattery}`} className={`awake-status ${onBattery ? "warn" : ""}`} aria-live="polite">
            {awakeErr
              ? "Could not change keep awake. Try again."
              : onBattery
                ? `On battery · this drains it faster${awake.active ? ` · ${awakeLeftText(awake, Date.now()).replace(/^On · /, "")}` : ""}`
                : awake.active
                  ? `${awakeLeftText(awake, Date.now())} · screen stays on`
                  : "Stops sleep and screen-off for a while"}
          </div>
        </div>
        <div ref={awakeBoxRef} className="awake-durs" role="group" aria-label="Keep awake duration">
          {/* Hidden until the layout effect measures the active button;
              the spring then owns transform/opacity imperatively. */}
          <span ref={awakeIndRef} className="awake-dur-ind" aria-hidden="true" style={{ opacity: 0 }} />
          {AWAKE_DURATIONS.map((m, i) => (
            <button
              key={m}
              ref={(el) => { awakeBtnRefs.current[i] = el; }}
              className={shownMin === m ? "on" : ""}
              aria-pressed={shownMin === m}
              title={awake.active ? `Restart for ${awakeLabel(m).toLowerCase()}` : `Keep awake ${awakeLabel(m).toLowerCase()}`}
              onClick={() => setAwake(m)}
            >
              {awakeLabel(m)}
            </button>
          ))}
        </div>
        <button
          className={`btn sm ${awake.active ? "" : "primary"}`}
          aria-pressed={awake.active}
          onClick={() => setAwake(awake.active ? null : shownMin)}
        >
          <span key={String(awake.active)} className="w-val">{awake.active ? "Turn off" : "Keep awake"}</span>
        </button>
      </div>
    </div>
  );
}
