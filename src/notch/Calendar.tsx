import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Icon } from "../ui/Icon";
import { fmtTime, startOfWeek, ymd } from "../lib/hooks";
import { useCalendar, weekItems } from "../lib/data";
import { useKv, useSettings, type Note, type Todo } from "../lib/store";

const DOW = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const KIND_ICON: Record<string, string> = { reminder: "bell", focus: "timer", calendar: "today", info: "info", ocr: "scan" };

function ago(ts: number) {
  const s = Math.floor((Date.now() - ts) / 1000);
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

export function Calendar() {
  const [s] = useSettings();
  const [notes, setNotes] = useKv<Note[]>("notifications", []);
  const [todos] = useKv<Todo[]>("todos", []);
  const { events, errors, loading } = useCalendar(s.icalUrls);
  const [month, setMonth] = useState(() => {
    const d = new Date();
    return new Date(d.getFullYear(), d.getMonth(), 1);
  });
  const [sel, setSel] = useState(() => ymd(new Date()));
  const [dir, setDir] = useState(0);
  const goMonth = (delta: number) => {
    setDir(delta);
    setMonth(new Date(month.getFullYear(), month.getMonth() + delta, 1));
  };
  // Existing duplicates (same prayer mirrored x4) collapse to one row.
  const shownNotes = notes.filter((n, i) => notes.findIndex((x) => x.title === n.title && x.body === n.body && Math.abs(x.ts - n.ts) < 10 * 60_000) === i);

  const todayKey = ymd(new Date());
  const first = new Date(month);
  const lead = (first.getDay() + 6) % 7;
  const cells: Date[] = [];
  for (let i = 0; i < 42; i++) cells.push(new Date(month.getFullYear(), month.getMonth(), 1 - lead + i));

  const todoDays = new Set(todos.filter((t) => t.date && !t.done).map((t) => t.date!));
  const eventDays = new Set<string>();
  for (const e of events) {
    const d = new Date(e.start);
    while (d < e.end) {
      eventDays.add(ymd(d));
      d.setDate(d.getDate() + 1);
      if (e.end.getTime() - e.start.getTime() < 86400000) break;
    }
  }

  // Selected-day agenda: calendar events + dated to-dos, all-day first, then by time.
  const selDate = new Date(sel + "T12:00");
  const agenda = [
    ...events
      .filter((e) => ymd(e.start) === sel || (e.allDay && e.start <= selDate && e.end > selDate))
      .map((e) => ({
        id: e.id,
        title: e.title,
        kind: "event" as const,
        done: false,
        sort: e.allDay ? -1 : e.start.getHours() * 60 + e.start.getMinutes(),
        when: e.allDay
          ? "All day"
          : fmtTime(e.start, s.use24h) + (ymd(e.end) === sel && e.end > e.start ? `–${fmtTime(e.end, s.use24h)}` : ""),
        source: e.source,
      })),
    ...todos
      .filter((t) => t.date === sel)
      .map((t) => ({
        id: t.id,
        title: t.text,
        kind: "todo" as const,
        done: t.done,
        sort: t.time ? Number(t.time.slice(0, 2)) * 60 + Number(t.time.slice(3, 5)) : -1,
        when: t.time ? fmtTime(new Date(`${sel}T${t.time}`), s.use24h) : "All day",
        source: "To-do",
      })),
  ].sort((a, b) => a.sort - b.sort || a.title.localeCompare(b.title));

  const items = weekItems(events, todos, startOfWeek());
  const groups: { day: string; label: string; list: typeof items }[] = [];
  for (const it of items) {
    const d = ymd(it.when);
    let g = groups.find((x) => x.day === d);
    if (!g) {
      g = { day: d, label: d === todayKey ? "Today" : it.when.toLocaleDateString("en-US", { weekday: "long", month: "short", day: "numeric" }), list: [] };
      groups.push(g);
    }
    g.list.push(it);
  }

  return (
    <div className="two cal-two" style={{ gridTemplateColumns: "250px minmax(0, 1fr)" }}>
      <div className="cal-left">
        <div className="row">
          <button className="icon-btn cal-prev" onClick={() => goMonth(-1)} title="Previous month">
            <Icon name="chevL" size={14} />
          </button>
          <div key={month.getTime()} className="grow cal-title" style={{ textAlign: "center", fontWeight: 600 }}>
            {month.toLocaleDateString("en-US", { month: "long", year: "numeric" })}
          </div>
          <button className="icon-btn cal-next" onClick={() => goMonth(1)} title="Next month">
            <Icon name="chevR" size={14} />
          </button>
        </div>
        <div key={month.getTime()} className={`cal-grid ${dir < 0 ? "slide-r" : dir > 0 ? "slide-l" : ""}`}>
          {DOW.map((d) => <div key={d} className="cal-dow">{d}</div>)}
          {cells.map((d) => {
            const k = ymd(d);
            const cls = ["cal-day", d.getMonth() !== month.getMonth() ? "other" : "", k === todayKey ? "today" : "", k === sel ? "sel" : ""].join(" ");
            return (
              <button key={k} className={cls} onClick={() => setSel(k)}>
                {d.getDate()}
                <span className="dots">
                  {todoDays.has(k) && <i />}
                  {eventDays.has(k) && <i className="ev" />}
                </span>
              </button>
            );
          })}
        </div>
        <div className="row">
          <button
            className="btn sm ghost"
            onClick={() => {
              const d = new Date();
              setDir(0);
              setMonth(new Date(d.getFullYear(), d.getMonth(), 1));
              setSel(ymd(d));
            }}
          >
            Today
          </button>
          <div className="grow" />
          <span className="cal-legend"><i /> To-do</span>
          <span className="cal-legend"><i className="ev" /> Event</span>
        </div>
      </div>
      <div className="col scroll cal-side" style={{ gap: 14 }}>
        <div className="col" style={{ gap: 6 }}>
          <div className="row">
            <span className="label grow">
              {sel === todayKey ? "Today" : selDate.toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric" })}
            </span>
            {loading && <span className="faint" style={{ fontSize: 11 }}>Syncing…</span>}
          </div>
          {!s.icalUrls.length && (
            <div className="item" style={{ cursor: "pointer" }} onClick={() => invoke("show_settings", { section: "calendar" })}>
              <Icon name="today" size={15} />
              <span className="grow faint" style={{ fontSize: 12 }}>Connect Google Calendar (read-only) in Settings</span>
              <Icon name="chevR" size={14} />
            </div>
          )}
          {errors.map((e) => <div key={e} className="error">{e}</div>)}
          <div key={sel} className="list cal-agenda">
            {agenda.length === 0 && <div className="empty">Nothing on this day.</div>}
            {agenda.map((it) => (
              <div key={`${it.kind}-${it.id}`} className="item">
                <span style={{ width: 3, alignSelf: "stretch", borderRadius: 3, background: it.kind === "event" ? "var(--accent2)" : "var(--accent)" }} />
                <div className="grow">
                  <div className={`ellipsis ${it.done ? "done-text" : ""}`}>{it.title}</div>
                  <div className="faint" style={{ fontSize: 11 }}>
                    {it.when}
                    {it.source ? ` · ${it.source}` : ""}
                  </div>
                </div>
              </div>
            ))}
          </div>
        </div>
        <div className="col" style={{ gap: 6 }}>
          <span className="label">This week</span>
          {groups.length === 0 && <div className="empty">Nothing scheduled this week.</div>}
          {groups.map((g) => (
            <div key={g.day} className="col" style={{ gap: 4 }}>
              <div className="faint" style={{ fontSize: 11, fontWeight: 600 }}>{g.label}</div>
              {g.list.map((it) => (
                <div key={it.id} className="item">
                  <span style={{ width: 3, alignSelf: "stretch", borderRadius: 3, background: it.kind === "event" ? "var(--accent2)" : "var(--accent)" }} />
                  <div className="grow">
                    <div className={`ellipsis ${it.done ? "done-text" : ""}`}>{it.title}</div>
                    <div className="faint" style={{ fontSize: 11 }}>
                      {it.allDay ? "All day" : fmtTime(it.when, s.use24h)}
                      {it.source ? ` · ${it.source}` : it.kind === "todo" ? " · To-do" : ""}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          ))}
        </div>
        <div className="col" style={{ gap: 6 }}>
          <div className="row">
            <span className="label grow">Notifications</span>
            {shownNotes.length > 0 && (
              <button className="btn sm ghost" onClick={() => setNotes([])}>Clear</button>
            )}
          </div>
          <div className="list cal-notes">
            {shownNotes.length === 0 && <div className="empty">No notifications. Reminders, focus sessions and calendar alerts land here.</div>}
            {shownNotes.map((n) => (
              <div key={n.id} className="item">
                <Icon name={KIND_ICON[n.kind] ?? "info"} size={15} className="grad-icon" />
                <div className="grow">
                  <div className="ellipsis" style={{ fontWeight: 500 }}>{n.title}</div>
                  {n.body && <div className="faint ellipsis" style={{ fontSize: 12 }}>{n.body}</div>}
                </div>
                <span className="faint" style={{ fontSize: 11 }}>{ago(n.ts)}</span>
                <div className="acts">
                  <button className="icon-btn" onClick={() => setNotes((l) => l.filter((x) => x.id !== n.id))} title="Dismiss">
                    <Icon name="x" size={13} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
