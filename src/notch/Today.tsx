import { invoke } from "@tauri-apps/api/core";
import { Icon } from "../ui/Icon";
import { fmtTime, startOfWeek, ymd } from "../lib/hooks";
import { useCalendar, weekItems } from "../lib/data";
import { useKv, useSettings, type Note, type Todo } from "../lib/store";

const KIND_ICON: Record<string, string> = { reminder: "bell", focus: "timer", calendar: "today", info: "info", ocr: "scan" };

function ago(ts: number) {
  const s = Math.floor((Date.now() - ts) / 1000);
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

export function Today() {
  const [s] = useSettings();
  const [notes, setNotes] = useKv<Note[]>("notifications", []);
  const [todos] = useKv<Todo[]>("todos", []);
  const { events, errors, loading } = useCalendar(s.icalUrls);
  const items = weekItems(events, todos, startOfWeek());
  const today = ymd(new Date());

  const groups: { day: string; label: string; list: typeof items }[] = [];
  for (const it of items) {
    const d = ymd(it.when);
    let g = groups.find((x) => x.day === d);
    if (!g) {
      g = { day: d, label: d === today ? "Today" : it.when.toLocaleDateString("en-US", { weekday: "long", month: "short", day: "numeric" }), list: [] };
      groups.push(g);
    }
    g.list.push(it);
  }

  return (
    <div className="two">
      <div>
        <div className="row">
          <span className="label grow">Notifications</span>
          {notes.length > 0 && (
            <button className="btn sm ghost" onClick={() => setNotes([])}>Clear</button>
          )}
        </div>
        <div className="list scroll">
          {notes.length === 0 && <div className="empty">No notifications. Reminders, focus sessions and calendar alerts land here.</div>}
          {notes.map((n) => (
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
      <div>
        <div className="row">
          <span className="label grow">This week</span>
          {loading && <span className="faint" style={{ fontSize: 11 }}>Syncing…</span>}
        </div>
        <div className="col scroll" style={{ gap: 10 }}>
          {!s.icalUrls.length && (
            <div className="item" style={{ cursor: "pointer" }} onClick={() => invoke("show_settings", { section: "calendar" })}>
              <Icon name="today" size={15} />
              <span className="grow faint" style={{ fontSize: 12 }}>Connect Google Calendar (read-only) in Settings</span>
              <Icon name="chevR" size={14} />
            </div>
          )}
          {errors.map((e) => <div key={e} className="error">{e}</div>)}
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
      </div>
    </div>
  );
}
