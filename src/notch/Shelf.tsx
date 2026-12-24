// Shelf: a temporary place for files. Drop files on the notch, then open them,
// show them in Explorer, or copy them to paste somewhere else.
// Tiles like Explorer: real Windows icon, name without extension.
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { useKv } from "../lib/store";
import { ByteLru } from "../lib/lru";

export type ShelfItem = { path: string; name: string; added: number };
type Meta = { path: string; size: number | null; is_dir: boolean; exists: boolean; icon: string | null };

const PAGE = 8; // 4 x 2 tiles
// 8MB of icons/thumbnails survive panel remounts (no blank flash).
const metaCache = new ByteLru<Meta>(8 * 1024 * 1024);

/** "Deadlock.url" -> "Deadlock", "Steam.lnk" -> "Steam" (Explorer style). */
function displayName(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 && name.length - i <= 6 ? name.slice(0, i) : name;
}

export function Shelf({ dragOver }: { dragOver: boolean }) {
  const [items, setItems] = useKv<ShelfItem[]>("shelf", []);
  const [meta, setMeta] = useState<Record<string, Meta>>(() => {
    const seed: Record<string, Meta> = {};
    for (const it of items) { const m = metaCache.get(it.path); if (m) seed[it.path] = m; }
    return seed;
  });
  const [msg, setMsg] = useState("");
  const [page, setPage] = useState(0);
  const [pageDir, setPageDir] = useState(0);
  const [undo, setUndo] = useState<{ items: ShelfItem[]; index: number; label: string } | null>(null);
  const [restored, setRestored] = useState<string[]>([]);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);
  const [justAdded, setJustAdded] = useState<string[]>([]);
  const undoTimer = useRef(0);
  const restoredTimer = useRef(0);
  const msgTimer = useRef(0);
  const copyTimer = useRef(0);
  const addedTimer = useRef(0);
  const prevPaths = useRef<string[] | null>(null);
  const dragStart = useRef<{ path: string; x: number; y: number } | null>(null);
  const draggedAt = useRef(0);
  const [draggingPath, setDraggingPath] = useState<string | null>(null);
  const [undoClosing, setUndoClosing] = useState(false);
  useEffect(() => () => { window.clearTimeout(undoTimer.current); window.clearTimeout(restoredTimer.current); window.clearTimeout(msgTimer.current); window.clearTimeout(copyTimer.current); window.clearTimeout(addedTimer.current); }, []);
  // Pulse to confirm: tiles that just landed (Add files picker or drop)
  // flash once. First render seeds the baseline so opening the Shelf
  // does not flash everything; undo-restored tiles keep their own settle.
  useEffect(() => {
    const paths = items.map((i) => i.path);
    const prev = prevPaths.current;
    prevPaths.current = paths;
    if (!prev) return;
    const fresh = paths.filter((p) => !prev.includes(p) && !restored.includes(p));
    if (!fresh.length) return;
    setJustAdded(fresh);
    setPage(0); // newest first: land where the flash is
    window.clearTimeout(addedTimer.current);
    addedTimer.current = window.setTimeout(() => setJustAdded([]), 700);
    // restored is read for the undo case only; items drives this effect.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items]);
  const fetched = useRef<Set<string>>(new Set());

  // Real icon + existence, once per path (Rust shelf_meta).
  useEffect(() => {
    const cached: Record<string, Meta> = {};
    const want: string[] = [];
    for (const i of items) {
      const m = metaCache.get(i.path);
      if (m) cached[i.path] = m;
      else if (!fetched.current.has(i.path)) want.push(i.path);
    }
    if (Object.keys(cached).length) setMeta((m) => ({ ...cached, ...m }));
    if (!want.length) return;
    want.forEach((p) => fetched.current.add(p));
    invoke<Meta[]>("shelf_meta", { paths: want })
      .then((r) => {
        for (const x of r) metaCache.set(x.path, x, (x.icon?.length ?? 0) + x.path.length + 64);
        setMeta((m) => ({ ...m, ...Object.fromEntries(r.map((x) => [x.path, x])) }));
      })
      .catch(() => want.forEach((p) => fetched.current.delete(p)));
  }, [items]);

  const pages = Math.max(1, Math.ceil(items.length / PAGE));
  const cur = Math.min(page, pages - 1);
  useEffect(() => { if (page !== cur) setPage(cur); }, [cur, page]);
  const shown = items.slice(cur * PAGE, cur * PAGE + PAGE);

  const say = (m: string) => {
    setMsg(m);
    window.clearTimeout(msgTimer.current);
    msgTimer.current = window.setTimeout(() => setMsg(""), 2000);
  };
  // Remove/Clear land immediately; Undo reinserts at the old index,
  // animated, for 5 seconds. Paths re-added meanwhile are not duplicated.
  const armUndo = (u: { items: ShelfItem[]; index: number; label: string }) => {
    setUndo(u);
    setUndoClosing(false);
    window.clearTimeout(undoTimer.current);
    undoTimer.current = window.setTimeout(() => { setUndoClosing(true); undoTimer.current = window.setTimeout(() => { setUndo(null); setUndoClosing(false); }, 190); }, 5000);
  };
  const removeItem = (it: ShelfItem) => {
    armUndo({ items: [it], index: items.findIndex((x) => x.path === it.path), label: displayName(it.name) });
    setItems((l) => l.filter((x) => x.path !== it.path));
  };
  const clearAll = () => {
    armUndo({ items, index: 0, label: `${items.length} item${items.length === 1 ? "" : "s"}` });
    setItems([]);
  };
  const undoRemove = () => {
    if (!undo) return;
    const back = undo.items;
    setItems((l) => {
      const fresh = back.filter((x) => !l.some((y) => y.path === x.path));
      const at = Math.min(Math.max(0, undo.index), l.length);
      return [...l.slice(0, at), ...fresh, ...l.slice(at)];
    });
    setRestored(back.map((x) => x.path));
    setUndo(null);
    setUndoClosing(false);
    window.clearTimeout(undoTimer.current);
    window.clearTimeout(restoredTimer.current);
    restoredTimer.current = window.setTimeout(() => setRestored([]), 600);
  };
  const copy = async (paths: string[]) => {
    try {
      await invoke("copy_files", { paths });
      say(`${paths.length} file${paths.length === 1 ? "" : "s"} copied. Paste them in Explorer.`);
      setCopiedPath(paths[0]);
      window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopiedPath(null), 1200);
    } catch (e) {
      say(String(e));
    }
  };

  return (
    <div className="col" style={{ height: "100%", position: "relative" }}>
      {undo && (
        <div className={`undo-toast${undoClosing ? " is-closing" : ""}`} role="status">
          <span className="ellipsis">Removed {undo.label}</span>
          <button onClick={undoRemove}><Icon name="undo" size={13} /> Undo</button>
        </div>
      )}
      <div className={`drop shelf-drop ${dragOver ? "over" : ""}`}>
        <div className="row">
          <span className="shelf-drop-ico"><Icon name="shelf" size={18} /></span>
          <span key={String(dragOver)} className="w-val">{dragOver ? "Release to keep on the Shelf" : "Drag files onto the notch to keep them here"}</span>
        </div>
      </div>
      <div className="row">
        <span className="label"><span key={items.length} className="w-val">{items.length}</span> item{items.length === 1 ? "" : "s"}</span>
        {msg && <span key={msg} role="status" className="faint ellipsis w-val" style={{ fontSize: 12 }}>{msg}</span>}
        <div className="grow" />
        <button className="glass-btn" onClick={() => void invoke("shelf_add_files").catch((e) => say(String(e)))} aria-label="Add files to the Shelf" title="Add files to the Shelf">
          <Icon name="plus" size={14} /> Add files
        </button>
        {items.length > 0 && (
          <button className="glass-btn ghost" onClick={clearAll} aria-label="Clear the Shelf" title="Clear the Shelf">Clear</button>
        )}
      </div>
      {items.length === 0 ? (
        <div className="empty grow shelf-empty" style={{ display: "grid", placeItems: "center" }}>
          <span className="todo-empty-ico"><Icon name="shelf" size={30} /></span>
          <span>The Shelf is empty. Files stay where they are; the Shelf only keeps a link.</span>
        </div>
      ) : (
        <>
          <div key={cur} className={`shelf-grid ${pageDir < 0 ? "slide-r" : pageDir > 0 ? "slide-l" : ""}`}>
            {shown.map((it) => {
              const m = meta[it.path];
              const gone = m?.exists === false;
              const rawExt = it.name.includes(".") ? it.name.split(".").pop()!.slice(0, 4) : "";
              const ext = /^lnk$/i.test(rawExt) ? "" : rawExt;
              return (
                <div
                  key={it.path}
                  className={`shelf-tile${draggingPath === it.path ? " dragging" : ""}${gone ? " gone" : ""}${restored.includes(it.path) ? " restored" : ""}${justAdded.includes(it.path) ? " just-added" : ""}`}
                  title={gone ? `${it.path} (moved or deleted)` : it.path}
                  onClick={(e) => { if (Date.now() - draggedAt.current < 400) return; if (!gone && !(e.target as HTMLElement).closest("button")) void invoke("open_path", { path: it.path }).catch((err) => say(String(err))); }}
                  onPointerDown={(e) => { if (!gone && e.button === 0 && !(e.target as HTMLElement).closest("button")) dragStart.current = { path: it.path, x: e.clientX, y: e.clientY }; }}
                  onPointerMove={(e) => {
                    const d = dragStart.current;
                    if (!d || d.path !== it.path) return;
                    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < 7) return;
                    dragStart.current = null;
                    draggedAt.current = Date.now();
                    // Hand the mouse to the shell drag loop: WebView2
                    // pointer capture would keep :active stuck on the
                    // tile and starve the OLE loop of move/up.
                    try { e.currentTarget.releasePointerCapture(e.pointerId); } catch { /* not captured */ }
                    setDraggingPath(it.path);
                    // Copy-only shell drag; resolves after the drop.
                    void invoke("shelf_drag_out", { paths: [it.path] })
                      .catch((err) => say(String(err)))
                      .finally(() => { draggedAt.current = Date.now(); setDraggingPath(null); });
                  }}
                  onPointerUp={() => { dragStart.current = null; }}
                  onPointerCancel={() => { dragStart.current = null; }}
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
                    <button className="icon-btn" disabled={gone} onClick={() => void invoke("open_path", { path: it.path }).catch((e) => say(String(e)))} title="Open" aria-label={`Open ${displayName(it.name)}`}>
                      <Icon name="open" size={13} />
                    </button>
                    <button className="icon-btn" disabled={gone} onClick={() => void invoke("reveal_path", { path: it.path }).catch((e) => say(String(e)))} title="Show in Explorer" aria-label={`Show ${displayName(it.name)} in Explorer`}>
                      <Icon name="folder" size={13} />
                    </button>
                    <button className={`icon-btn${copiedPath === it.path ? " copied" : ""}`} disabled={gone} onClick={() => copy([it.path])} title={copiedPath === it.path ? "Copied" : "Copy file"} aria-label={`Copy ${displayName(it.name)}`}>
                      <span key={copiedPath === it.path ? "check" : "copy"} className={copiedPath === it.path ? "copy-pop" : undefined} style={{ display: "grid", placeItems: "center" }}>
                        <Icon name={copiedPath === it.path ? "check" : "copy"} size={13} />
                      </span>
                    </button>
                    <button className="icon-btn" onClick={() => removeItem(it)} title="Remove from Shelf" aria-label={`Remove ${displayName(it.name)} from Shelf`}>
                      <Icon name="x" size={13} />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
          {pages > 1 && (
            <div className="shelf-pager">
              <button className="icon-btn" disabled={cur === 0} onClick={() => { setPageDir(-1); setPage(cur - 1); }} aria-label="Previous page" title="Previous page">
                <Icon name="chevL" size={14} />
              </button>
              {Array.from({ length: pages }, (_, i) => (
                <button key={i} className={`todo-dot${i === cur ? " on" : ""}`} onClick={() => { setPageDir(i > cur ? 1 : -1); setPage(i); }} aria-label={`Page ${i + 1}`} title={`Page ${i + 1}`} />
              ))}
              <button className="icon-btn" disabled={cur >= pages - 1} onClick={() => { setPageDir(1); setPage(cur + 1); }} aria-label="Next page" title="Next page">
                <Icon name="chevR" size={14} />
              </button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
