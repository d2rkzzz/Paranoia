import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Icon } from "../ui/Icon";
import { fmtTime, startOfWeek, useMinuteClock, ymd } from "../lib/hooks";
import { useCalendar, weekItems } from "../lib/data";
import { uid, updateTodos, useKv, useSettings, type Note, type Todo } from "../lib/store";

const DOW = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const KIND_ICON: Record<string, string> = { reminder: "bell", focus: "timer", calendar: "today", info: "info", ocr: "scan" };

function ago(ts: number, now: number) {
  const s = Math.floor((now - ts) / 1000);
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

export function Calendar() {
  const [s] = useSettings();
  const [notes, setNotes] = useKv<Note[]>("notifications", []);
  const [winNoteStatus] = useKv<string>("winNoteStatus", "");
  const [todos] = useKv<Todo[]>("todos", []);
  const { events, errors, loading, refresh } = useCalendar(s.icalUrls);
  const now = useMinuteClock(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const [adding, setAdding] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const [date, setDate] = useState("");
  const [time, setTime] = useState("");
  const [remind, setRemind] = useState(false);
  const [newId, setNewId] = useState<string | null>(null);
  const [undo, setUndo] = useState<{ items: { todo: Todo; index: number }[]; label: string } | null>(null);
  const [undoClosing, setUndoClosing] = useState(false);
  const [clearArm, setClearArm] = useState<"day" | "all" | null>(null);
  const titleRef = useRef<HTMLInputElement>(null);
  const newTimer = useRef(0);
  const undoTimer = useRef(0);
  useEffect(() => { if (adding) titleRef.current?.focus(); }, [adding]);
  useEffect(() => () => { window.clearTimeout(newTimer.current); window.clearTimeout(undoTimer.current); }, []);
  const [month, setMonth] = useState(() => {
    const d = new Date();
    return new Date(d.getFullYear(), d.getMonth(), 1);
  });
  const [sel, setSel] = useState(() => ymd(new Date()));

  const todayKey = ymd(now);
  const first = new Date(month);
  const lead = (first.getDay() + 6) % 7;
  const cells: Date[] = [];
  for (let i = 0; i < 42; i++) cells.push(new Date(month.getFullYear(), month.getMonth(), 1 - lead + i));

  const todoDays = new Set(todos.filter((t) => t.date && !t.done).map((t) => t.date!));
  const eventDays = new Set<string>();
  for (const e of events) {
    // Every local day the event touches, midnight to midnight.
    const d = new Date(e.start.getFullYear(), e.start.getMonth(), e.start.getDate());
    eventDays.add(ymd(d));
    for (d.setDate(d.getDate() + 1); d < e.end; d.setDate(d.getDate() + 1)) eventDays.add(ymd(d));
  }

  // Selected-day agenda: calendar events + dated to-dos, all-day first, then by time.
  const selDate = new Date(sel + "T12:00");
  const dayStartDate = new Date(sel + "T00:00");
  const dayStart = dayStartDate.getTime();
  const dayEnd = new Date(dayStartDate.getFullYear(), dayStartDate.getMonth(), dayStartDate.getDate() + 1).getTime();
  const agenda = [
    ...events
      .filter((e) => (e.start.getTime() < dayEnd && e.end.getTime() > dayStart) || (e.end.getTime() === e.start.getTime() && ymd(e.start) === sel))
      .map((e) => ({
        id: e.id,
        title: e.title,
        kind: "event" as const,
        done: false,
        sort: e.allDay ? -1 : e.start.getHours() * 60 + e.start.getMinutes(),
        when: e.allDay
          ? "All day"
          : ymd(e.start) === sel && ymd(e.end) === sel
            ? fmtTime(e.start, s.use24h) + (e.end > e.start ? `–${fmtTime(e.end, s.use24h)}` : "")
            : `${e.start.toLocaleDateString("en-US", { month: "short", day: "numeric" })} ${fmtTime(e.start, s.use24h)} – ${e.end.toLocaleDateString("en-US", { month: "short", day: "numeric" })} ${fmtTime(e.end, s.use24h)}`,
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

  const closeForm = () => { setAdding(false); setEditId(null); setTitle(""); setDate(""); setTime(""); setRemind(false); };
  const openAdd = (day: string) => { setSel(day); setEditId(null); setTitle(""); setDate(day); setTime(""); setRemind(false); setAdding(true); };
  const openEdit = (t: Todo) => {
    setEditId(t.id); setTitle(t.text); setDate(t.date ?? sel); setTime(t.time ?? ""); setRemind(!!t.remind); setAdding(true);
  };
  const flash = (id: string) => {
    setNewId(id);
    window.clearTimeout(newTimer.current);
    newTimer.current = window.setTimeout(() => setNewId((x) => (x === id ? null : x)), 900);
  };
  const save = () => {
    const text = title.trim();
    const day = date || sel;
    if (!text || !/^\d{4}-\d{2}-\d{2}$/.test(day)) return;
    if (editId) {
      void updateTodos((l) => l.map((x) => (x.id === editId ? { ...x, text, date: day, time: time || undefined, remind, reminded: false } : x)));
      flash(editId);
    } else {
      const todo: Todo = { id: uid(), text, done: false, date: day, time: time || undefined, remind, reminded: false, created: Date.now() };
      void updateTodos((l) => [todo, ...l]);
      flash(todo.id);
    }
    const d = new Date(day + "T12:00");
    setMonth(new Date(d.getFullYear(), d.getMonth(), 1));
    setSel(day);
    closeForm();
  };
  const armUndo = (items: { todo: Todo; index: number }[], label: string) => {
    setUndo({ items, label });
    setUndoClosing(false);
    window.clearTimeout(undoTimer.current);
    undoTimer.current = window.setTimeout(() => { setUndoClosing(true); undoTimer.current = window.setTimeout(() => { setUndo(null); setUndoClosing(false); }, 190); }, 5000);
  };
  const removeItems = (ids: Set<string>, label: string) => {
    const items = todos.map((todo, index) => ({ todo, index })).filter((x) => ids.has(x.todo.id));
    if (!items.length) return;
    void updateTodos((l) => l.filter((x) => !ids.has(x.id)));
    if (editId && ids.has(editId)) closeForm();
    armUndo(items, label);
  };
  const undoRemove = () => {
    if (!undo) return;
    const items = [...undo.items].sort((a, b) => a.index - b.index);
    void updateTodos((l) => {
      const next = [...l];
      for (const { todo, index } of items) {
        if (!next.some((x) => x.id === todo.id)) next.splice(Math.min(index, next.length), 0, todo);
      }
      return next;
    });
    setUndo(null);
    setUndoClosing(false);
    window.clearTimeout(undoTimer.current);
    if (items[0]) flash(items[0].todo.id);
  };
  const dayTodos = todos.filter((t) => t.date === sel);
  const datedTodos = todos.filter((t) => t.date);
  const clear = (scope: "day" | "all") => {
    if (clearArm !== scope) { setClearArm(scope); return; }
    setClearArm(null);
    const list = scope === "day" ? dayTodos : datedTodos;
    removeItems(new Set(list.map((t) => t.id)), scope === "day" ? `Cleared ${list.length} from this day` : `Cleared ${list.length} calendar items`);
  };
  const rowActs = (t: Todo | undefined) => t ? (
    <div className="acts cal-acts">
      <button className="icon-btn" aria-label={`Edit ${t.text}`} title="Edit" onClick={() => openEdit(t)}><Icon name="pencil" size={13} /></button>
      <button className="icon-btn" aria-label={`Delete ${t.text}`} title="Delete" onClick={() => removeItems(new Set([t.id]), "Deleted")}><Icon name="trash" size={13} /></button>
    </div>
  ) : null;

  return (
    <div className="two" style={{ gridTemplateColumns: "250px 1fr" }}>
      <div>
        <div className="row">
          <button className="icon-btn" aria-label="Previous month" onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() - 1, 1))} title="Previous month">
            <Icon name="chevL" size={14} />
          </button>
          <div className="grow" style={{ textAlign: "center", fontWeight: 600 }}>
            {month.toLocaleDateString("en-US", { month: "long", year: "numeric" })}
          </div>
          <button className="icon-btn" aria-label="Next month" onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() + 1, 1))} title="Next month">
            <Icon name="chevR" size={14} />
          </button>
        </div>
        <div key={ymd(month)} className="cal-grid" role="grid" aria-label="Calendar month">
          {DOW.map((d) => <div key={d} className="cal-dow">{d}</div>)}
          {cells.map((d) => {
            const k = ymd(d);
            const cls = ["cal-day", d.getMonth() !== month.getMonth() ? "other" : "", k === todayKey ? "today" : "", k === sel ? "sel" : ""].join(" ");
            const label = d.toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric", year: "numeric" })
              + (k === todayKey ? ", today" : "") + (eventDays.has(k) ? ", has events" : "") + (todoDays.has(k) ? ", has to-dos" : "");
            return (
              <button key={k} className={cls} aria-label={label} aria-pressed={k === sel} aria-current={k === todayKey ? "date" : undefined} onClick={() => setSel(k)} onDoubleClick={() => openAdd(k)}>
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
      <div className="col scroll" style={{ gap: 10 }}>
        <div className="col" style={{ gap: 6 }}>
          <div className="row">
            <span className="label grow">
              {sel === todayKey ? "Today" : selDate.toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric" })}
            </span>
            {loading && <span className="faint" role="status" style={{ fontSize: 11 }}>Syncing…</span>}
            {s.icalUrls.length > 0 && <button className="btn sm ghost" onClick={refresh}>Refresh</button>}
            {dayTodos.length > 0 && (
              <button className="btn sm ghost" onClick={() => clear("day")} onBlur={() => setClearArm(null)} title="Delete this day's items">
                {clearArm === "day" ? "Sure?" : "Clear day"}
              </button>
            )}
            {datedTodos.length > dayTodos.length && (
              <button className="btn sm ghost" onClick={() => clear("all")} onBlur={() => setClearArm(null)} title="Delete every dated calendar item">
                {clearArm === "all" ? "Sure?" : "Clear all"}
              </button>
            )}
            <button className={`btn sm cal-add-btn ${adding ? "on" : ""}`} aria-pressed={adding} onClick={() => (adding ? closeForm() : openAdd(sel))}>
              <Icon name="plus" size={13} /> {editId ? "Edit" : "Add"}
            </button>
          </div>
          {adding && (
            <div className="cal-add-form">
              <input
                ref={titleRef}
                className="field grow"
                aria-label="Event or to-do title"
                placeholder={editId ? "Edit title…" : `Add to ${sel === todayKey ? "today" : selDate.toLocaleDateString("en-US", { month: "short", day: "numeric" })}…`}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") save();
                  if (e.key === "Escape") closeForm();
                }}
              />
              <input className="field" type="date" value={date || sel} onChange={(e) => setDate(e.target.value)} style={{ width: 128 }} title="Date" aria-label="Date" />
              <input className="field" type="time" value={time} onChange={(e) => setTime(e.target.value)} style={{ width: 92 }} title="Time (optional)" aria-label="Time (optional)" />
              <button className={`icon-btn ${remind ? "on" : ""}`} onClick={() => setRemind(!remind)} aria-pressed={remind} aria-label="Remind me" title={remind ? "Reminder on" : "Remind me"}>
                <Icon name="bell" size={15} />
              </button>
              {editId && (
                <button className="icon-btn" aria-label="Delete item" title="Delete" onClick={() => removeItems(new Set([editId]), "Deleted")}>
                  <Icon name="trash" size={14} />
                </button>
              )}
              <button className="btn sm primary" onClick={save} disabled={!title.trim()}>Save</button>
            </div>
          )}
          {!s.icalUrls.length && (
            <button type="button" className="item" style={{ cursor: "pointer", textAlign: "left", width: "100%" }} onClick={() => invoke("show_settings", { section: "calendar" }).catch(() => {})}>
              <Icon name="today" size={15} />
              <span className="grow faint" style={{ fontSize: 12 }}>Connect Google or iPhone calendar (read-only) in Settings</span>
              <Icon name="chevR" size={14} />
            </button>
          )}
          {errors.map((e, i) => <div key={`${i}-${e}`} role="alert" className="error">{e}</div>)}
          <div className="list">
            {agenda.length === 0 && <div className="empty">{loading && events.length === 0 ? "Loading calendar…" : errors.length && events.length === 0 ? "Calendar could not load. Try Refresh." : "Nothing on this day."}</div>}
            {agenda.map((it) => (
              <div key={`${it.kind}-${it.id}`} className={`item${newId === it.id ? " cal-new" : ""}`}>
                <span style={{ width: 3, alignSelf: "stretch", borderRadius: 3, background: it.kind === "event" ? "var(--accent2)" : "var(--accent)" }} />
                <div className="grow">
                  <div className={`ellipsis ${it.done ? "done-text" : ""}`}>{it.title}</div>
                  <div className="faint" style={{ fontSize: 11 }}>
                    {it.when}
                    {it.source ? ` · ${it.source}` : ""}
                  </div>
                </div>
                {it.kind === "todo" && rowActs(todos.find((t) => t.id === it.id))}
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
                <div key={it.id} className={`item${newId === it.id ? " cal-new" : ""}`}>
                  <span style={{ width: 3, alignSelf: "stretch", borderRadius: 3, background: it.kind === "event" ? "var(--accent2)" : "var(--accent)" }} />
                  <div className="grow">
                    <div className={`ellipsis ${it.done ? "done-text" : ""}`}>{it.title}</div>
                    <div className="faint" style={{ fontSize: 11 }}>
                      {it.allDay ? "All day" : fmtTime(it.when, s.use24h)}
                      {it.source ? ` · ${it.source}` : it.kind === "todo" ? " · To-do" : ""}
                    </div>
                  </div>
                  {it.kind === "todo" && rowActs(todos.find((t) => t.id === it.id))}
                </div>
              ))}
            </div>
          ))}
        </div>
        <div className="col" style={{ gap: 6 }}>
          <div className="row">
            <span className="label grow">Notifications</span>
            {notes.length > 0 && (
              <button className="btn sm ghost" onClick={() => { if (confirmClear) { setNotes([]); setConfirmClear(false); } else setConfirmClear(true); }} onBlur={() => setConfirmClear(false)}>
                {confirmClear ? "Sure?" : "Clear"}
              </button>
            )}
          </div>
          <div className="list cal-notes">
            {winNoteStatus === "denied" && <div className="empty" role="alert">Windows notification access is off. Turn it back on in Settings to mirror notifications here.</div>}
            {notes.length === 0 && winNoteStatus !== "denied" && <div className="empty">No notifications. Reminders, focus sessions and calendar alerts land here.</div>}
            {notes.map((n) => (
              <div key={n.id} className="item">
                <Icon name={KIND_ICON[n.kind] ?? "info"} size={15} className="grad-icon" />
                <div className="grow">
                  <div className="ellipsis" style={{ fontWeight: 500 }}>{n.title}</div>
                  {n.body && <div className="faint ellipsis" style={{ fontSize: 12 }}>{n.body}</div>}
                </div>
                <span className="faint" style={{ fontSize: 11 }}>{ago(n.ts, now.getTime())}</span>
                <div className="acts">
                  <button className="icon-btn" aria-label="Dismiss notification" onClick={() => { setNotes((l) => l.filter((x) => x.id !== n.id)); if (n.winId !== undefined) void invoke("win_notifications_remove", { id: n.winId }).catch(() => {}); }} title="Dismiss">
                    <Icon name="x" size={13} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>
      {undo && (
        <div className={`undo-toast${undoClosing ? " is-closing" : ""}`} role="status">
          <span className="ellipsis">{undo.label}</span>
          <button onClick={undoRemove}>Undo</button>
        </div>
      )}
    </div>
  );
}
