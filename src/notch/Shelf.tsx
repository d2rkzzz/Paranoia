// Shelf: a temporary place for files. Drop files on the notch, then open them,
// show them in Explorer, or copy them to paste somewhere else.
// Tiles like Explorer: real Windows icon, name without extension.
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { useKv } from "../lib/store";

export type ShelfItem = { path: string; name: string; added: number };
type Meta = { path: string; size: number | null; is_dir: boolean; exists: boolean; icon: string | null };

const PAGE = 8; // 4 x 2 tiles

/** "Deadlock.url" -> "Deadlock", "Steam.lnk" -> "Steam" (Explorer style). */
function displayName(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 && name.length - i <= 6 ? name.slice(0, i) : name;
}

export function Shelf({ dragOver }: { dragOver: boolean }) {
  const [items, setItems] = useKv<ShelfItem[]>("shelf", []);
  const [meta, setMeta] = useState<Record<string, Meta>>({});
  const [msg, setMsg] = useState("");
  const [page, setPage] = useState(0);
  const fetched = useRef<Set<string>>(new Set());

  // Real icon + existence, once per path (Rust shelf_meta).
  useEffect(() => {
    const want = items.map((i) => i.path).filter((p) => !fetched.current.has(p));
    if (!want.length) return;
    want.forEach((p) => fetched.current.add(p));
    invoke<Meta[]>("shelf_meta", { paths: want })
      .then((r) => setMeta((m) => ({ ...m, ...Object.fromEntries(r.map((x) => [x.path, x])) })))
      .catch(() => want.forEach((p) => fetched.current.delete(p)));
  }, [items]);

  const pages = Math.max(1, Math.ceil(items.length / PAGE));
  const cur = Math.min(page, pages - 1);
  useEffect(() => { if (page !== cur) setPage(cur); }, [cur, page]);
  const shown = items.slice(cur * PAGE, cur * PAGE + PAGE);

  const say = (m: string) => {
    setMsg(m);
    setTimeout(() => setMsg(""), 2000);
  };
  const copy = async (paths: string[]) => {
    try {
      await invoke("copy_files", { paths });
      say(`${paths.length} file${paths.length === 1 ? "" : "s"} copied. Paste them in Explorer.`);
    } catch (e) {
      say(String(e));
    }
  };

  return (
    <div className="col" style={{ height: "100%" }}>
      <div className={`drop ${dragOver ? "over" : ""}`}>
        <div className="row">
          <Icon name="shelf" size={18} />
          <span>{dragOver ? "Release to keep on the Shelf" : "Drag files onto the notch to keep them here"}</span>
        </div>
      </div>
      <div className="row">
        <span className="label">{items.length} item{items.length === 1 ? "" : "s"}</span>
        {msg && <span className="faint ellipsis" style={{ fontSize: 12 }}>{msg}</span>}
        <div className="grow" />
        <button className="glass-btn" onClick={() => invoke("shelf_add_files")} title="Add files to the Shelf">
          <Icon name="plus" size={14} /> Add files
        </button>
        {items.length > 0 && (
          <button className="glass-btn ghost" onClick={() => setItems([])} title="Clear the Shelf">Clear</button>
        )}
      </div>
      {items.length === 0 ? (
        <div className="empty grow" style={{ display: "grid", placeItems: "center" }}>
          The Shelf is empty. Files stay where they are; the Shelf only keeps a link.
        </div>
      ) : (
        <>
          <div className="shelf-grid">
            {shown.map((it) => {
              const m = meta[it.path];
              const gone = m?.exists === false;
              const ext = it.name.includes(".") ? it.name.split(".").pop()!.slice(0, 4) : "";
              return (
                <div
                  key={it.path}
                  className={`shelf-tile${gone ? " gone" : ""}`}
                  title={gone ? `${it.path} (moved or deleted)` : it.path}
                  onDoubleClick={() => !gone && invoke("open_path", { path: it.path })}
                >
                  <div className="shelf-ico">
                    {m?.icon ? (
                      <img src={m.icon} alt="" draggable={false} />
                    ) : m?.is_dir ? (
                      <Icon name="folder" size={34} />
                    ) : (
                      <span className="shelf-ext">{ext || "file"}</span>
                    )}
                  </div>
                  <div className="shelf-name ellipsis">{displayName(it.name)}</div>
                  {gone && <div className="shelf-gone">Moved or deleted</div>}
                  <div className="shelf-acts">
                    <button className="icon-btn" disabled={gone} onClick={() => invoke("open_path", { path: it.path })} title="Open">
                      <Icon name="open" size={13} />
                    </button>
                    <button className="icon-btn" disabled={gone} onClick={() => invoke("reveal_path", { path: it.path })} title="Show in Explorer">
                      <Icon name="folder" size={13} />
                    </button>
                    <button className="icon-btn" disabled={gone} onClick={() => copy([it.path])} title="Copy file">
                      <Icon name="copy" size={13} />
                    </button>
                    <button className="icon-btn" onClick={() => setItems((l) => l.filter((x) => x.path !== it.path))} title="Remove from Shelf">
                      <Icon name="x" size={13} />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
          {pages > 1 && (
            <div className="shelf-pager">
              <button className="icon-btn" disabled={cur === 0} onClick={() => setPage(cur - 1)} title="Previous page">
                <Icon name="chevL" size={14} />
              </button>
              {Array.from({ length: pages }, (_, i) => (
                <button key={i} className={`todo-dot${i === cur ? " on" : ""}`} onClick={() => setPage(i)} title={`Page ${i + 1}`} />
              ))}
              <button className="icon-btn" disabled={cur >= pages - 1} onClick={() => setPage(cur + 1)} title="Next page">
                <Icon name="chevR" size={14} />
              </button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
