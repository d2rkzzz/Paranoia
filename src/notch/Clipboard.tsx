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
        <input className="field grow" placeholder={`Search ${total} item${total === 1 ? "" : "s"}…`} value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn sm ghost" onClick={() => invoke("clip_clear")} title="Clear everything except pinned items">
          Clear
        </button>
      </div>
      <div
        className="list scroll"
        style={{ flex: 1 }}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (el.scrollTop + el.clientHeight > el.scrollHeight - 80 && items.length >= limit) setLimit((l) => l + 60);
        }}
      >
        {items.length === 0 && <div className="empty">{q ? "No matches." : "Copy something. Text and images you copy are kept here, only on this PC."}</div>}
        {items.map((it) => (
          <div key={it.id} className="item" style={{ cursor: "pointer" }} onClick={() => copy(it.id)} title="Click to copy">
            {it.kind === "image" ? (
              <>
                <img className="thumb" src={convertFileSrc(it.image)} alt="" />
                <span className="grow faint" style={{ fontSize: 12 }}>Image · {it.width}×{it.height}</span>
              </>
            ) : (
              <span className="grow clip-text">{it.text}</span>
            )}
            {copied === it.id ? <span className="chip" style={{ color: "var(--ok)" }}>Copied</span> : <span className="faint" style={{ fontSize: 11 }}>{when(it.ts)}</span>}
            {it.pinned && <Icon name="pin" size={12} className="grad-icon" />}
            <div className="acts" onClick={(e) => e.stopPropagation()}>
              <button className={`icon-btn ${it.pinned ? "on" : ""}`} onClick={() => invoke("clip_pin", { id: it.id, pinned: !it.pinned })} title={it.pinned ? "Unpin" : "Pin"}>
                <Icon name="pin" size={13} />
              </button>
              <button className="icon-btn" onClick={() => invoke("clip_delete", { id: it.id })} title="Delete">
                <Icon name="trash" size={13} />
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
