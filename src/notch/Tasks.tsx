import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { fmtHM, fmtTime, useMinuteClock, ymd } from "../lib/hooks";
import { uid, updateTodos, useKv, useSettings, type Todo } from "../lib/store";

const PAGE = 5;
const DOW = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MON = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** Current tasks only: undated, today, upcoming, and overdue-but-not-done.
 *  Past done tasks stay in Calendar's agenda, not in this list. */
const visible = (t: Todo, todayKey: string) => !t.date || t.date >= todayKey || !t.done;

const byWhen = (todayKey: string) => (a: Todo, b: Todo) => {
  const da = a.date ?? todayKey;
  const db = b.date ?? todayKey;
  if (da !== db) return da.localeCompare(db);
  const ta = a.time ?? "99:99";
  const tb = b.time ?? "99:99";
  if (ta !== tb) return ta.localeCompare(tb);
  return b.created - a.created;
};

export function Tasks() {
  const [todos] = useKv<Todo[]>("todos", []);
  const [s] = useSettings();
  const now = useMinuteClock(false);
  const [text, setText] = useState("");
  const [time, setTime] = useState("");
  const [remind, setRemind] = useState(false);
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState(false);
  const [page, setPage] = useState(0);
  const [undo, setUndo] = useState<{ todo: Todo; index: number } | null>(null);
  const [filter, setFilter] = useState<"all" | "active" | "done">("all");
  const [newId, setNewId] = useState<string | null>(null);
  const [editId, setEditId] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [pageDir, setPageDir] = useState(0);
  const [restoredId, setRestoredId] = useState<string | null>(null);
  const undoTimer = useRef(0);
  const restoredTimer = useRef(0);
  const newTimer = useRef(0);
  const cancelEdit = useRef(false);
  const [undoClosing, setUndoClosing] = useState(false);
  useEffect(() => () => { window.clearTimeout(undoTimer.current); window.clearTimeout(restoredTimer.current); window.clearTimeout(newTimer.current); }, []);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (adding) inputRef.current?.focus();
  }, [adding]);

  const todayKey = ymd(now);
  const todays = todos.filter((t) => t.date === todayKey);
  const doneToday = todays.filter((t) => t.done).length;
  const all = todos.filter((t) => visible(t, todayKey)).sort(byWhen(todayKey));
  const list = all.filter((t) => filter === "all" || (filter === "done") === t.done);
  const pages = Math.max(1, Math.ceil(list.length / PAGE));
  const cur = Math.min(page, pages - 1);
  useEffect(() => { if (page !== cur) setPage(cur); }, [cur, page]);
  const shown = list.slice(cur * PAGE, cur * PAGE + PAGE);

  // Filter reflow (FLIP): when a row leaves (complete in Active, delete,
  // filter switch) the rows below glide to their new slot instead of
  // jumping. offsetTop is layout position, untouched by the animation.
  const rowEls = useRef(new Map<string, HTMLDivElement>());
  const rowTops = useRef(new Map<string, number>());
  const shownKey = shown.map((t) => t.id).join(",");
  useLayoutEffect(() => {
    const next = new Map<string, number>();
    rowEls.current.forEach((el, id) => {
      const top = el.offsetTop;
      next.set(id, top);
      const prev = rowTops.current.get(id);
      const reduced = document.documentElement.dataset.reduceGpu === "1" || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      if (!reduced && prev !== undefined && prev !== top) {
        el.animate(
          [{ transform: `translateY(${prev - top}px)` }, { transform: "translateY(0)" }],
          { duration: 320, easing: "cubic-bezier(0.22, 1, 0.36, 1)" },
        );
      }
    });
    rowTops.current = next;
  }, [shownKey]);

  const add = () => {
    const t = text.trim();
    if (!t) return;
    const todo: Todo = { id: uid(), text: t, done: false, date: todayKey, time: time || undefined, remind, reminded: false, created: Date.now() };
    void updateTodos((l) => [todo, ...l]);
    setNewId(todo.id);
    window.clearTimeout(newTimer.current);
    newTimer.current = window.setTimeout(() => setNewId((x) => (x === todo.id ? null : x)), 700);
    // A new (active) task must be visible: leave the Done filter, and
    // page by the full visible list, not the filtered one.
    if (filter === "done") setFilter("all");
    const idx = [...all, todo].sort(byWhen(todayKey)).findIndex((x) => x.id === todo.id);
    setPage(Math.floor(idx / PAGE));
    setText("");
    setTime("");
    setRemind(false);
    inputRef.current?.focus();
  };
  const toggle = (id: string) => void updateTodos((l) => l.map((x) => (x.id === id ? { ...x, done: !x.done } : x)));
  // Delete lands immediately (persisted); Undo puts the task back at its
  // exact old index, animated, for 5 seconds.
  const remove = (id: string) => {
    const index = todos.findIndex((x) => x.id === id);
    if (index < 0) return;
    void updateTodos((l) => l.filter((x) => x.id !== id));
    setUndo({ todo: todos[index], index });
    setUndoClosing(false);
    window.clearTimeout(undoTimer.current);
    undoTimer.current = window.setTimeout(() => { setUndoClosing(true); undoTimer.current = window.setTimeout(() => { setUndo(null); setUndoClosing(false); }, 190); }, 5000);
  };
  const undoRemove = () => {
    if (!undo) return;
    const { todo, index } = undo;
    void updateTodos((l) => {
      if (l.some((x) => x.id === todo.id)) return l;
      const at = Math.min(Math.max(0, index), l.length);
      return [...l.slice(0, at), todo, ...l.slice(at)];
    });
    setUndo(null);
    setUndoClosing(false);
    setRestoredId(todo.id);
    window.clearTimeout(undoTimer.current);
    window.clearTimeout(restoredTimer.current);
    restoredTimer.current = window.setTimeout(() => setRestoredId(null), 600);
  };
  const saveEdit = () => {
    if (cancelEdit.current) { cancelEdit.current = false; setEditId(null); return; }
    const v = draft.trim();
    if (editId && v) void updateTodos((l) => l.map((x) => (x.id === editId ? { ...x, text: v } : x)));
    setEditId(null);
  };
  const toggleRemind = (id: string) => void updateTodos((l) => l.map((x) => (x.id === id ? { ...x, remind: !x.remind, reminded: false } : x)));

  const row = (t: Todo) => (
    <div
      key={t.id}
      ref={(el) => { if (el) rowEls.current.set(t.id, el); else rowEls.current.delete(t.id); }}
      className={`item todo-row${t.done ? " is-done" : ""}${restoredId === t.id ? " restored" : ""}${newId === t.id ? " todo-new" : ""}`}
    >
      <button className={`check ${t.done ? "on" : ""}`} onClick={() => toggle(t.id)} aria-pressed={t.done} aria-label={t.done ? "Mark as not done" : "Mark as done"} title={t.done ? "Mark as not done" : "Mark as done"}>
        <span className="todo-tick"><Icon name="check" size={12} /></span>
      </button>
      {editId === t.id ? (
        <input
          className="field grow todo-edit-input"
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={saveEdit}
          onKeyDown={(e) => {
            if (e.key === "Enter") saveEdit();
            if (e.key === "Escape") { cancelEdit.current = true; setEditId(null); }
          }}
        />
      ) : (
        <span className="grow ellipsis" onDoubleClick={() => { setEditId(t.id); setDraft(t.text); }}>
          <span className="todo-text">{t.text}</span>
        </span>
      )}
      {t.date && t.date !== todayKey && (
        <span className={`todo-date ${t.date < todayKey ? "overdue" : ""}`}>
          {Number(t.date.slice(8, 10))} {MON[Number(t.date.slice(5, 7)) - 1]}
        </span>
      )}
      {t.time && <span className="faint tnum" style={{ fontSize: 11 }}>{fmtHM(t.time, s.use24h)}</span>}
      {t.remind && !t.done && <Icon name="bell" size={13} className="grad-icon" />}
      <div className="acts">
        {t.date && (
          <button className={`icon-btn ${t.remind ? "on" : ""}`} onClick={() => toggleRemind(t.id)} aria-pressed={!!t.remind} aria-label={t.remind ? "Remove reminder" : `Remind me${t.time ? "" : " (09:00)"}`} title={t.remind ? "Remove reminder" : `Remind me${t.time ? "" : " (09:00)"}`}>
            <Icon name="bell" size={13} />
          </button>
        )}
        <button className="icon-btn" onClick={() => { setEditId(t.id); setDraft(t.text); }} aria-label="Edit" title="Edit">
          <Icon name="pencil" size={13} />
        </button>
        <button className="icon-btn" onClick={() => remove(t.id)} aria-label="Delete" title="Delete">
          <Icon name="trash" size={13} />
        </button>
      </div>
    </div>
  );

  return (
    <div className="todo-wrap" style={{ position: "relative" }}>
      {undo && (
        <div className={`undo-toast${undoClosing ? " is-closing" : ""}`} role="status">
          <span className="ellipsis">Deleted “{undo.todo.text}”</span>
          <button onClick={undoRemove}><Icon name="undo" size={13} /> Undo</button>
        </div>
      )}
      <div className="row todo-head">
        <span className="todo-title">TodoList</span>
        <span className="todo-clock-icon"><Icon name="clock" size={16} /></span>
        <span className="faint tnum">
          {DOW[now.getDay()]} {now.getDate()} {MON[now.getMonth()]} {now.getFullYear()}{" "}
          {fmtTime(now, s.use24h)}
        </span>
      </div>
      <div className="two todo-cols" style={{ gridTemplateColumns: "190px 1fr" }}>
        <div className="todo-side">
          <div className="todo-count tnum">
            <span key={doneToday} className="todo-count-done w-val">{doneToday}</span>
            <span className="faint">/{todays.length}</span>
          </div>
          <div className="todo-count-label">Task Done Today</div>
          <div className="todo-filter" role="group" aria-label="Filter tasks">
            {(["all", "active", "done"] as const).map((f) => (
              <button key={f} className={filter === f ? "on" : ""} aria-pressed={filter === f} onClick={() => { setFilter(f); setPage(0); }}>
                {f === "all" ? "All" : f === "active" ? "Active" : "Done"}
              </button>
            ))}
          </div>
          <div className="grow" />
          <button className={`btn todo-btn ${adding ? "on" : ""}`} aria-pressed={adding} onClick={() => setAdding(!adding)}>
            <Icon name="plus" size={14} /> Add Task
          </button>
          <button className={`btn todo-btn ${editing ? "on" : ""}`} aria-pressed={editing} onClick={() => setEditing(!editing)}>
            <Icon name="tasks" size={14} /> Edit Task
          </button>
        </div>
        <div>
          {adding && (
            <div className="row todo-add-form">
              <input
                ref={inputRef}
                className="field grow"
                aria-label="New task" placeholder="Add a to-do and press Enter"
                value={text}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") add();
                  if (e.key === "Escape") setAdding(false);
                }}
              />
              <input className="field" type="time" value={time} onChange={(e) => setTime(e.target.value)} style={{ width: 92 }} title="Time (optional)" aria-label="Time (optional)" />
              <button className={`icon-btn ${remind ? "on" : ""}`} onClick={() => setRemind(!remind)} aria-pressed={remind} aria-label="Remind me" title="Remind me">
                <Icon name="bell" size={15} />
              </button>
              <button className="icon-btn" onClick={add} aria-label="Add task" title="Add task">
                <Icon name="plus" size={15} />
              </button>
            </div>
          )}
          <div className={`todo-card ${editing ? "todo-editing" : ""}`}>
            {shown.length === 0 ? (
              <div key={filter} className="todo-empty">
                <span className="todo-empty-ico"><Icon name="tasks" size={28} /></span>
                <span>{filter === "done" ? "Nothing done yet." : filter === "active" ? "All clear." : "No tasks."}</span>
              </div>
            ) : (
              <div className={`list todo-list ${pageDir < 0 ? "slide-r" : pageDir > 0 ? "slide-l" : ""}`}>
                {shown.map(row)}
              </div>
            )}
            <div className="todo-dots">
              {Array.from({ length: pages }, (_, i) => (
                <button
                  key={i}
                  className={`todo-dot ${i === cur ? "on" : ""}`}
                  onClick={() => { setPageDir(i > cur ? 1 : i < cur ? -1 : 0); setPage(i); }}
                  title={`Page ${i + 1} of ${pages}`}
                  aria-label={`Page ${i + 1} of ${pages}`}
                />
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
