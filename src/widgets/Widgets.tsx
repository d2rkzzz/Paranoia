// The 9 widgets. Two are shown on the Home page; pick them in Settings > Notch & widgets
// (or hover a widget and click the swap button).
import { invoke } from "@tauri-apps/api/core";
import { memo, useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { fmtTime, useNow, usePanelOpen } from "../lib/hooks";
import { focusAction, focusRemaining, useCalendar, useFocus, useWater, weekItems } from "../lib/data";
import { moon, nextPrayer, resolvePlace, weather, weatherKind, weatherText, type Weather } from "../lib/world";
import { useKv, useSettings, type Place, type Todo, type WidgetId } from "../lib/store";

export const WIDGETS: { id: WidgetId; name: string; icon: string }[] = [
  { id: "weather", name: "Weather", icon: "sun" },
  { id: "prayer", name: "Next Prayer", icon: "mosque" },
  { id: "clock", name: "World Clock", icon: "globe" },
  { id: "moon", name: "Moon", icon: "moon" },
  { id: "focus", name: "Focus", icon: "timer" },
  { id: "battery", name: "Battery", icon: "battery" },
  { id: "countdown", name: "Countdown", icon: "flag" },
  { id: "week", name: "This Week", icon: "week" },
  { id: "water", name: "Water", icon: "drop" },
];

function Head({ icon, children }: { icon: string; children: React.ReactNode }) {
  return (
    <div className="w-head">
      <span key={icon} className="w-head-ico"><Icon name={icon} size={13} /></span>
      <span key={String(children)} className="ellipsis w-head-label">{children}</span>
    </div>
  );
}

/** Number that counts/glides to its new value instead of snapping. */
function AnimatedNumber({ value, format = (n: number) => String(Math.round(n)) }: { value: number; format?: (n: number) => string }) {
  const [shown, setShown] = useState(value);
  const from = useRef(value);
  useEffect(() => {
    const start = from.current;
    if (start === value) return;
    if (document.documentElement.dataset.reduceGpu === "1" || matchMedia("(prefers-reduced-motion: reduce)").matches) {
      from.current = value; setShown(value); return;
    }
    let raf = 0; const t0 = performance.now();
    const tick = (t: number) => {
      const p = Math.min(1, (t - t0) / 480);
      const e = 1 - Math.pow(1 - p, 3);
      const v = start + (value - start) * e;
      from.current = v; setShown(v);
      if (p < 1) raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [value]);
  return <>{format(shown)}</>;
}

function usePlace(): [Place | null, string | null] {
  const [s] = useSettings();
  const [p, setP] = useState<Place | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    resolvePlace(s.useMyLocation, s.place)
      .then((r) => alive && (setP(r), setErr(r ? null : "Set a city in Settings")))
      .catch((e) => alive && setErr(String(e)));
    return () => {
      alive = false;
    };
  }, [s.useMyLocation, s.place?.lat, s.place?.lon]); // eslint-disable-line react-hooks/exhaustive-deps
  return [p, err];
}

function WeatherW() {
  const [s] = useSettings();
  const [place, perr] = usePlace();
  const [w, setW] = useState<Weather | null>(null);
  const [err, setErr] = useState("");
  const [at, setAt] = useState(0);
  const panelOpen = usePanelOpen();
  useEffect(() => {
    if (!place || !panelOpen) return;
    let alive = true;
    const load = () => weather(place, s.tempUnit).then((r) => alive && (setW(r), setErr(""), setAt(Date.now()))).catch((e) => alive && setErr(String(e.message ?? e)));
    load();
    const t = setInterval(load, 10 * 60_000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, [place, s.tempUnit, panelOpen]);
  const kind = w ? weatherKind(w.code) : "sun";
  return (
    <>
      <Head icon="location">{place?.name.split(",")[0] ?? "Weather"}</Head>
      {!place ? (
        <div className="w-sub">{perr ?? "Loading…"}</div>
      ) : w ? (
        <div className="row" style={{ flex: 1 }}>
          <span key={kind + String(w.isDay)} className="w-ico"><Icon name={kind === "sun" && !w.isDay ? "moon" : kind} size={34} className="grad-icon" /></span>
          <div className="grow">
            <div className="w-big tnum"><AnimatedNumber value={w.temp} />{w.unit}</div>
            <div key={w.code} className="w-sub ellipsis w-val">{weatherText(w.code)} · H {Math.round(w.hi)}° L {Math.round(w.lo)}°{err ? " · couldn't refresh" : at && Date.now() - at > 30 * 60_000 ? ` · ${fmtTime(new Date(at), s.use24h)}` : ""}</div>
          </div>
        </div>
      ) : (
        <div className="w-sub">{err || "Loading…"}</div>
      )}
    </>
  );
}

function PrayerW() {
  const [s] = useSettings();
  const [place, perr] = usePlace();
  const now = useNow(15_000);
  const [np, setNp] = useState<{ name: string; at: Date; tz: string; off: number } | null>(null);
  const [err, setErr] = useState("");
  const minute = Math.floor(now.getTime() / 60_000);
  const panelOpen = usePanelOpen();
  useEffect(() => {
    if (!place || !panelOpen) return;
    let alive = true;
    const load = () => nextPrayer(place, s.prayerMethod, s.prayerSchool)
      .then((r) => alive && (setNp({ ...r.next, tz: r.day.tz, off: r.day.off }), setErr("")))
      .catch((e) => alive && setErr(String(e.message ?? e)));
    void load();
    // Retry a failed first load instead of showing the error until reopen.
    const t = setInterval(load, 5 * 60_000);
    return () => { alive = false; clearInterval(t); };
  }, [place, s.prayerMethod, s.prayerSchool, np && np.at.getTime() < now.getTime() ? minute : 0, panelOpen]); // eslint-disable-line react-hooks/exhaustive-deps
  const left = np ? Math.max(0, np.at.getTime() - now.getTime()) : 0;
  const h = Math.floor(left / 3600_000);
  const m = Math.floor((left % 3600_000) / 60_000);
  return (
    <>
      <Head icon="mosque">Next prayer</Head>
      {!place ? (
        <div className="w-sub">{perr ?? "Loading…"}</div>
      ) : np ? (
        <>
          <div key={np.name} className="w-big w-val">{np.name}</div>
          <div className="w-sub tnum">
            {fmtTime(np.at, s.use24h, np.tz, np.off)} · in <AnimatedNumber value={h * 60 + m} format={(n) => { const v = Math.round(n); return v >= 60 ? `${Math.floor(v / 60)}h ${v % 60}m` : `${v}m`; }} />
          </div>
        </>
      ) : (
        <div className="w-sub">{err || "Loading…"}</div>
      )}
    </>
  );
}

function tzCity(tz: string) {
  return tz.split("/").pop()!.replace(/_/g, " ");
}

function ClockW() {
  const [s] = useSettings();
  const now = useNow(10_000);
  const compact = s.clocks.length > 3;
  return (
    <>
      <Head icon="globe">World clock</Head>
      <div
        className="col"
        style={{ gap: compact ? 2 : 3, flex: 1, minHeight: 0, overflowY: "auto", fontSize: compact ? 12 : undefined, lineHeight: compact ? 1.3 : undefined }}
      >
        {s.clocks.length === 0 && <div className="w-sub">Add a city in Settings</div>}
        {s.clocks.map((tz) => {
          let t = "";
          let day = "";
          try {
            t = fmtTime(now, s.use24h, tz);
            day = now.toLocaleDateString("en-US", { weekday: "short", timeZone: tz });
          } catch {
            t = "?";
          }
          return (
            <div key={tz} className="row w-clock-row" style={{ justifyContent: "space-between" }}>
              <span className="ellipsis muted">{tzCity(tz)}</span>
              <span className="tnum">
                <span className="faint" style={{ fontSize: 11 }}>{day} </span>
                <span key={t} className="w-val">{t}</span>
              </span>
            </div>
          );
        })}
      </div>
    </>
  );
}

export function MoonGlyph({ size = 40, age }: { size?: number; age: number }) {
  // Draw the lit part: two half-ellipses whose widths follow the phase.
  const r = size / 2;
  const phase = age / 29.530588853;
  const k = Math.cos(phase * 2 * Math.PI); // 1 new, -1 full
  const rx = Math.abs(k) * r;
  const waxing = phase < 0.5;
  const sweepOuter = waxing ? 1 : 0;
  const sweepInner = k > 0 ? (waxing ? 0 : 1) : waxing ? 1 : 0;
  const d = `M ${r} 0 A ${r} ${r} 0 0 ${sweepOuter} ${r} ${size} A ${rx} ${r} 0 0 ${sweepInner} ${r} 0 Z`;
  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`}>
      <circle cx={r} cy={r} r={r} fill="#24222e" />
      <path d={d} fill="#f4ecd8" />
    </svg>
  );
}

function MoonW() {
  const now = useNow(60_000);
  const m = moon(now);
  return (
    <>
      <Head icon="moon">Moon</Head>
      <div className="row" style={{ flex: 1 }}>
        <span className="w-ico"><MoonGlyph age={m.age} size={40} /></span>
        <div className="grow">
          <div style={{ fontWeight: 600, fontSize: 15 }}>{m.name}</div>
          <div className="w-sub"><AnimatedNumber value={m.illum * 100} />% lit · full {m.nextFull.toLocaleDateString("en-US", { month: "short", day: "numeric" })}</div>
        </div>
      </div>
    </>
  );
}

export function fmtClock(ms: number) {
  const s = Math.ceil(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

function FocusW() {
  const [s] = useSettings();
  const [f] = useFocus();
  useNow(500);
  const left = focusRemaining(f);
  const running = f.endsAt !== null;
  return (
    <>
      <Head icon="timer">{f.mode === "break" ? "Break" : "Focus"}</Head>
      <div className="row" style={{ flex: 1 }}>
        <div className="w-big tnum grow">{f.mode === "idle" ? fmtClock(s.focusMinutes * 60_000) : fmtClock(left)}</div>
        {f.mode === "idle" ? (
          <button className="icon-btn" onClick={() => focusAction("start", s.focusMinutes, s.breakMinutes)} aria-label="Start" title="Start">
            <span key="play" className="ctl-pop"><Icon name="play" /></span>
          </button>
        ) : (
          <>
            <button className="icon-btn" onClick={() => focusAction(running ? "pause" : "resume", s.focusMinutes, s.breakMinutes)} aria-label={running ? "Pause" : "Resume"} title={running ? "Pause" : "Resume"}>
              <span key={running ? "pause" : "play"} className="ctl-pop"><Icon name={running ? "pause" : "play"} /></span>
            </button>
            <button className="icon-btn" onClick={() => focusAction("reset", s.focusMinutes, s.breakMinutes)} aria-label="Stop" title="Stop">
              <Icon name="x" />
            </button>
          </>
        )}
      </div>
      <div className="w-sub"><AnimatedNumber value={f.sessions} /> session{f.sessions === 1 ? "" : "s"} today</div>
    </>
  );
}

type Bat = { hasBattery: boolean; percent: number; charging: boolean; plugged: boolean; saver: boolean; secondsLeft: number };

function BatteryW() {
  const [b, setB] = useState<Bat | null>(null);
  const [stale, setStale] = useState(false);
  const panelOpen = usePanelOpen();
  useEffect(() => {
    if (!panelOpen) return;
    const load = () =>
      invoke<Bat>("battery")
        .then((r) => { setB(r); setStale(false); })
        .catch(() => setStale(true));
    load();
    const t = setInterval(load, 20_000);
    return () => clearInterval(t);
  }, [panelOpen]);
  if (!b)
    return (
      <>
        <Head icon="battery">Battery</Head>
        <div className="w-sub">{stale ? "Couldn't read the battery." : "Loading…"}</div>
      </>
    );
  const hrs = b.secondsLeft > 0 ? `${Math.floor(b.secondsLeft / 3600)}h ${Math.floor((b.secondsLeft % 3600) / 60)}m left` : b.plugged ? "Plugged in" : "";
  return (
    <>
      <Head icon="battery">Battery</Head>
      {b.hasBattery ? (
        <>
          <div className="row">
            <div className="w-big tnum"><AnimatedNumber value={b.percent} />%</div>
            {(b.charging || b.plugged) && <span className={`w-bolt${b.charging ? " charging" : ""}`}><Icon name="bolt" size={18} className="grad-icon" /></span>}
          </div>
          <div className="ov-bar" style={{ flex: "none" }}>
            <div className="w-bat-fill" style={{ transform: `scaleX(${b.percent / 100})`, background: b.percent <= 15 ? "var(--bad)" : undefined }} />
          </div>
          <div className="w-sub">{b.charging ? "Charging" : hrs}{b.saver ? " · Saver on" : ""}{stale ? " · couldn't refresh" : ""}</div>
        </>
      ) : (
        <div className="w-sub">No battery. This PC runs on AC power.</div>
      )}
    </>
  );
}

function CountdownW() {
  const [s] = useSettings();
  const now = useNow(60_000);
  const [y, m, d] = s.countdown.date.split("-").map(Number);
  const target = new Date(y, (m || 1) - 1, d || 1);
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const days = Math.round((target.getTime() - today.getTime()) / 86400000);
  return (
    <>
      <Head icon="flag">{s.countdown.label || "Countdown"}</Head>
      <div className="w-big tnum">{days === 0 ? "Today" : <><AnimatedNumber value={Math.abs(days)} /> day{Math.abs(days) === 1 ? "" : "s"}</>}</div>
      <div className="w-sub">{days < 0 ? "ago · " : days > 0 ? "to go · " : ""}{target.toLocaleDateString("en-US", { weekday: "short", month: "short", day: "numeric", year: "numeric" })}</div>
    </>
  );
}

function WeekW() {
  const [s] = useSettings();
  const [todos] = useKv<Todo[]>("todos", []);
  const { events } = useCalendar(s.icalUrls);
  const now = useNow(60_000);
  const items = weekItems(events, todos);
  const upcoming = items.filter((i) => !i.done && (i.allDay ? i.when.getTime() + 86400000 > now.getTime() : i.when > now));
  const next = upcoming[0];
  return (
    <>
      <Head icon="week">This week</Head>
      <div className="w-big tnum"><AnimatedNumber value={items.length} /> <span className="w-sub">item{items.length === 1 ? "" : "s"}</span></div>
      <div key={next?.id ?? "none"} className="w-sub ellipsis w-val">
        {next ? `Next: ${next.title} · ${next.when.toLocaleDateString("en-US", { weekday: "short" })}${next.allDay ? "" : " " + fmtTime(next.when, s.use24h)}` : "Nothing else this week"}
      </div>
    </>
  );
}

function WaterW() {
  const [s] = useSettings();
  const [count, add] = useWater();
  return (
    <>
      <Head icon="drop">Water</Head>
      <div className="row" style={{ flex: 1 }}>
        <div className="grow">
          <div className="w-big tnum">
            <AnimatedNumber value={count} />
            <span className="w-sub">/{s.waterGoal}</span>
          </div>
          <div className="w-sub"><AnimatedNumber value={count * s.waterGlassMl} /> ml</div>
        </div>
        <button className="icon-btn" onClick={() => add(-1)} aria-label="Remove a glass" title="Remove a glass">
          <Icon name="x" size={14} />
        </button>
        <button className="btn sm primary" onClick={() => add(1)}>
          <Icon name="plus" size={14} /> Glass
        </button>
      </div>
    </>
  );
}

const MAP: Record<WidgetId, () => React.ReactNode> = {
  weather: WeatherW,
  prayer: PrayerW,
  clock: ClockW,
  moon: MoonW,
  focus: FocusW,
  battery: BatteryW,
  countdown: CountdownW,
  week: WeekW,
  water: WaterW,
};

// Memoised: Home re-renders on the 500ms position tick; widgets must not.
export const Widget = memo(function Widget({ id, other, onSwap, onSelect }: { id: WidgetId; other?: WidgetId; onSwap?: () => void; onSelect?: (id: WidgetId) => void }) {
  const C = MAP[id] ?? WeatherW;
  const pages = WIDGETS.filter((w) => w.id !== other);
  const idx = Math.max(0, pages.findIndex((w) => w.id === id));
  const wheelAt = useRef(0);
  const [dotsOn, setDotsOn] = useState(false);
  const dotsTimer = useRef(0);
  const pokeDots = () => { setDotsOn(true); window.clearTimeout(dotsTimer.current); dotsTimer.current = window.setTimeout(() => setDotsOn(false), 1400); };
  const dragX = useRef<number | null>(null);
  const step = (dir: 1 | -1) => { pokeDots(); onSelect?.(pages[(idx + dir + pages.length) % pages.length].id); };
  return (
    <div
      className={`widget w-${id}`}
      onWheel={(e) => {
        if (!onSelect || Math.abs(e.deltaY) < 24 || Date.now() - wheelAt.current < 350) return;
        e.stopPropagation();
        wheelAt.current = Date.now();
        step(e.deltaY > 0 ? 1 : -1);
      }}
      onPointerDown={(e) => { dragX.current = e.clientX; }}
      onPointerUp={(e) => {
        if (dragX.current == null) return;
        const dx = e.clientX - dragX.current;
        dragX.current = null;
        if (Math.abs(dx) > 42) step(dx < 0 ? 1 : -1);
      }}
    >
      <div key={id} className="w-body">
        <C />
      </div>
      {onSelect && (
        <div className={`w-dots ${dotsOn ? "show" : ""}`} role="tablist" aria-label="Widget pages">
          {pages.map((w, i) => (
            <button
              key={w.id}
              role="tab"
              aria-selected={i === idx}
              aria-label={w.name}
              title={w.name}
              className={`w-dot ${i === idx ? "on" : ""}`}
              onClick={() => { pokeDots(); onSelect(w.id); }}
            />
          ))}
        </div>
      )}
      {onSwap && (
        <button className="icon-btn w-swap" onClick={onSwap} aria-label="Show the next widget" title="Show the next widget">
          <Icon name="swap" size={13} />
        </button>
      )}
    </div>
  );
});
