import { useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { useMinuteClock, ymd } from "../lib/hooks";
import { uid, useKv, type Todo } from "../lib/store";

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
  const [todos, setTodos] = useKv<Todo[]>("todos", []);
  const now = useMinuteClock(false);
  const [text, setText] = useState("");
  const [time, setTime] = useState("");
  const [remind, setRemind] = useState(false);
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState(false);
  const [page, setPage] = useState(0);
  const [undo, setUndo] = useState<{ todo: Todo; index: number } | null>(null);
  const [restoredId, setRestoredId] = useState<string | null>(null);
  const undoTimer = useRef(0);
  useEffect(() => () => window.clearTimeout(undoTimer.current), []);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (adding) inputRef.current?.focus();
  }, [adding]);

  const todayKey = ymd(now);
  const todays = todos.filter((t) => t.date === todayKey);
  const doneToday = todays.filter((t) => t.done).length;
  const list = todos.filter((t) => visible(t, todayKey)).sort(byWhen(todayKey));
  const pages = Math.max(1, Math.ceil(list.length / PAGE));
  const cur = Math.min(page, pages - 1);
  const shown = list.slice(cur * PAGE, cur * PAGE + PAGE);

  const add = () => {
    const t = text.trim();
    if (!t) return;
    const todo: Todo = { id: uid(), text: t, done: false, date: todayKey, time: time || undefined, remind, reminded: false, created: Date.now() };
    setTodos((l) => [todo, ...l]);
    // Land on the page the new task sorted onto.
    const idx = [...list, todo].sort(byWhen(todayKey)).findIndex((x) => x.id === todo.id);
    setPage(Math.floor(idx / PAGE));
    setText("");
    setTime("");
    setRemind(false);
    inputRef.current?.focus();
  };
  const toggle = (id: string) => setTodos((l) => l.map((x) => (x.id === id ? { ...x, done: !x.done } : x)));
  // Delete lands immediately (persisted); Undo puts the task back at its
  // exact old index, animated, for 5 seconds.
  const remove = (id: string) => {
    const index = todos.findIndex((x) => x.id === id);
    if (index < 0) return;
    setTodos((l) => l.filter((x) => x.id !== id));
    setUndo({ todo: todos[index], index });
    window.clearTimeout(undoTimer.current);
    undoTimer.current = window.setTimeout(() => setUndo(null), 5000);
  };
  const undoRemove = () => {
    if (!undo) return;
    const { todo, index } = undo;
    setTodos((l) => (l.some((x) => x.id === todo.id) ? l : [...l.slice(0, index), todo, ...l.slice(index)]));
    setUndo(null);
    setRestoredId(todo.id);
    window.clearTimeout(undoTimer.current);
    undoTimer.current = window.setTimeout(() => setRestoredId(null), 600);
  };
  const toggleRemind = (id: string) => setTodos((l) => l.map((x) => (x.id === id ? { ...x, remind: !x.remind, reminded: false } : x)));

  const Row = ({ t }: { t: Todo }) => (
    <div className={`item${restoredId === t.id ? " restored" : ""}`}>
      <button className={`check ${t.done ? "on" : ""}`} onClick={() => toggle(t.id)} title={t.done ? "Mark as not done" : "Mark as done"}>
        {t.done && <Icon name="check" size={12} />}
      </button>
      <span className={`grow ellipsis ${t.done ? "done-text" : ""}`}>{t.text}</span>
      {t.date && t.date !== todayKey && (
        <span className={`todo-date ${t.date < todayKey ? "overdue" : ""}`}>
          {Number(t.date.slice(8, 10))} {MON[Number(t.date.slice(5, 7)) - 1]}
        </span>
      )}
      {t.time && <span className="faint tnum" style={{ fontSize: 11 }}>{t.time}</span>}
      {t.remind && !t.done && <Icon name="bell" size={13} className="grad-icon" />}
      <div className="acts">
        {t.date && (
          <button className={`icon-btn ${t.remind ? "on" : ""}`} onClick={() => toggleRemind(t.id)} title={t.remind ? "Remove reminder" : `Remind me${t.time ? "" : " (09:00)"}`}>
            <Icon name="bell" size={13} />
          </button>
        )}
        <button className="icon-btn" onClick={() => remove(t.id)} title="Delete">
          <Icon name="trash" size={13} />
        </button>
      </div>
    </div>
  );

  return (
    <div className="todo-wrap" style={{ position: "relative" }}>
      {undo && (
        <div className="undo-toast" role="status">
          <span className="ellipsis">Deleted “{undo.todo.text}”</span>
          <button onClick={undoRemove}><Icon name="undo" size={13} /> Undo</button>
        </div>
      )}
      <div className="row todo-head">
        <span className="todo-title">TodoList</span>
        <span className="todo-clock-icon"><Icon name="clock" size={16} /></span>
        <span className="faint tnum">
          {DOW[now.getDay()]} {now.getDate()} {MON[now.getMonth()]} {now.getFullYear()}{" "}
          {now.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })}
        </span>
      </div>
      <div className="two todo-cols" style={{ gridTemplateColumns: "190px 1fr" }}>
        <div className="todo-side">
          <div className="todo-count tnum">
            <span className="todo-count-done">{doneToday}</span>
            <span className="faint">/{todays.length}</span>
          </div>
          <div className="todo-count-label">Task Done Today</div>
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
            <div className="row">
              <input
                ref={inputRef}
                className="field grow"
                placeholder="Add a to-do and press Enter"
                value={text}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") add();
                  if (e.key === "Escape") setAdding(false);
                }}
              />
              <input className="field" type="time" value={time} onChange={(e) => setTime(e.target.value)} style={{ width: 92 }} title="Time (optional)" />
              <button className={`icon-btn ${remind ? "on" : ""}`} onClick={() => setRemind(!remind)} title="Remind me">
                <Icon name="bell" size={15} />
              </button>
              <button className="icon-btn" onClick={add} title="Add task">
                <Icon name="plus" size={15} />
              </button>
            </div>
          )}
          <div className={`todo-card ${editing ? "todo-editing" : ""}`}>
            {shown.length === 0 ? (
              <div className="todo-empty">
                <Icon name="tasks" size={28} />
                <span>No tasks.</span>
              </div>
            ) : (
              <div className="list">
                {shown.map((t) => <Row key={t.id} t={t} />)}
              </div>
            )}
            <div className="todo-dots">
              {Array.from({ length: pages }, (_, i) => (
                <button
                  key={i}
                  className={`todo-dot ${i === cur ? "on" : ""}`}
                  onClick={() => setPage(i)}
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
