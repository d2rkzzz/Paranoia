import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Icon } from "../ui/Icon";
import { useEvent } from "../lib/hooks";

type Item = { id: number; kind: "text" | "image"; text: string; image: string; width: number; height: number; ts: number; pinned: boolean };

function when(ts: number) {
  const d = new Date(ts);
  const today = new Date();
  return d.toDateString() === today.toDateString()
    ? d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
    : d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

export function Clipboard() {
  const [q, setQ] = useState("");
  const [items, setItems] = useState<Item[]>([]);
  const [total, setTotal] = useState(0);
  const [limit, setLimit] = useState(60);
  const [copied, setCopied] = useState<number | null>(null);

  const load = useCallback(() => {
    invoke<[Item[], number]>("clip_list", { query: q, limit }).then(([l, t]) => {
      setItems(l);
      setTotal(t);
    });
  }, [q, limit]);
  useEffect(load, [load]);
  useEvent("clipboard-changed", load);

  const copy = async (id: number) => {
    await invoke("clip_copy", { id });
    setCopied(id);
    setTimeout(() => setCopied(null), 1200);
  };

  return (
    <div className="col" style={{ height: "100%" }}>
      <div className="row">
        <span className="clip-search grow"><Icon name="search" size={13} /><input className="field" placeholder={`Search ${total} item${total === 1 ? "" : "s"}…`} value={q} onChange={(e) => setQ(e.target.value)} />{q && <button className="side-search-clear" onClick={() => setQ("")} aria-label="Clear search"><Icon name="x" size={11} /></button>}</span>
        <button className="btn sm ghost" onClick={() => invoke("clip_clear").catch((e) => console.error("clipboard clear failed", e))} title="Clear everything except pinned items">
          Clear
        </button>
      </div>
      <div
        className="list scroll clip-list"
        style={{ flex: 1 }}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (el.scrollTop + el.clientHeight > el.scrollHeight - 80 && items.length >= limit) setLimit((l) => l + 60);
        }}
      >
        {items.length === 0 && <div key={q ? "nomatch" : "empty"} className="empty clip-empty"><span className="todo-empty-ico"><Icon name="clip" size={26} /></span>{q ? "No matches." : "Copy something. Text and images you copy are kept here, only on this PC."}</div>}
        {items.map((it) => (
          <div key={it.id} className={`item clip-item${copied === it.id ? " copied" : ""}${it.pinned ? " pinned" : ""}`} style={{ cursor: "pointer" }} onClick={() => copy(it.id)} title="Click to copy">
            {it.kind === "image" ? (
              <>
                <img className="thumb" src={convertFileSrc(it.image)} alt="" />
                <span className="grow faint" style={{ fontSize: 12 }}>Image · {it.width}×{it.height}</span>
              </>
            ) : (
              <span className="grow clip-text">{it.text}</span>
            )}
            {copied === it.id ? <span className="chip copy-pop" style={{ color: "var(--ok)" }}><Icon name="check" size={11} /> Copied</span> : <span className="faint" style={{ fontSize: 11 }}>{when(it.ts)}</span>}
            {it.pinned && <span className="clip-pin"><Icon name="pin" size={12} className="grad-icon" /></span>}
            <div className="acts" onClick={(e) => e.stopPropagation()}>
              <button className={`icon-btn ${it.pinned ? "on" : ""}`} onClick={() => invoke("clip_pin", { id: it.id, pinned: !it.pinned }).catch((e) => console.error("clipboard pin failed", e))} title={it.pinned ? "Unpin" : "Pin"}>
                <Icon name="pin" size={13} />
              </button>
              <button className="icon-btn" onClick={() => invoke("clip_delete", { id: it.id }).catch((e) => console.error("clipboard delete failed", e))} title="Delete">
                <Icon name="trash" size={13} />
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
