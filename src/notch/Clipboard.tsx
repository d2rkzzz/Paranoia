import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { fmtTime, useEvent } from "../lib/hooks";
import { useSettings } from "../lib/store";
import { transformsFor } from "../lib/transforms";
import { expandSnippet } from "../lib/snippets";

type Item = { id: number; kind: "text" | "image" | "files"; text: string; image: string; width: number; height: number; ts: number; pinned: boolean; files?: string[] };

const thumbCache = new Map<number, string>();
function ClipThumb({ id }: { id: number }) {
  const [src, setSrc] = useState(thumbCache.get(id) ?? "");
  useEffect(() => {
    if (src) return;
    let live = true;
    invoke<string>("clip_image_data", { id })
      .then((d) => { thumbCache.set(id, d); if (live) setSrc(d); })
      .catch(() => {});
    return () => { live = false; };
  }, [id, src]);
  return src
    ? <img className="thumb" src={src} alt="" loading="lazy" decoding="async" />
    : <span className="thumb" style={{ display: "grid", placeItems: "center" }}><Icon name="copy" size={18} /></span>;
}

function when(ts: number, use24h: boolean) {
  const d = new Date(ts);
  const today = new Date();
  return d.toDateString() === today.toDateString()
    ? fmtTime(d, use24h)
    : d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

export function Clipboard() {
  const [s] = useSettings();
  const [q, setQ] = useState("");
  const [dq, setDq] = useState("");
  useEffect(() => { const t = setTimeout(() => setDq(q), 150); return () => clearTimeout(t); }, [q]);
  const [filter, setFilter] = useState<"all" | "text" | "image" | "files" | "link" | "pinned">("all");
  const [confirmClear, setConfirmClear] = useState(false);
  const [items, setItems] = useState<Item[]>([]);
  // Transforms parse JSON etc: compute once per item, not twice per
  // render per row.
  const transforms = useMemo(
    () => new Map(items.filter((it) => it.kind === "text").map((it) => [it.id, transformsFor(it.text)])),
    [items],
  );
  const [total, setTotal] = useState(0);
  const [limit, setLimit] = useState(60);
  const [copied, setCopied] = useState<number | null>(null);
  const [pinPulse, setPinPulse] = useState<number | null>(null);
  const pinTimer = useRef(0);
  const copyTimer = useRef(0);
  const clearTimer = useRef(0);
  useEffect(() => () => { window.clearTimeout(pinTimer.current); window.clearTimeout(copyTimer.current); window.clearTimeout(clearTimer.current); }, []);
  const [err, setErr] = useState("");
  // Search race: a slow earlier query must not overwrite a newer one's
  // results, and a failed load must say so instead of looking empty.
  const seq = useRef(0);
  const load = useCallback(() => {
    const my = ++seq.current;
    invoke<[Item[], number]>("clip_list", { query: dq, limit, filter })
      .then(([l, t]) => {
        if (seq.current !== my) return;
        setItems(l);
        setTotal(t);
        setErr("");
      })
      .catch(() => {
        if (seq.current === my) setErr("Could not load clipboard history.");
      });
  }, [dq, limit, filter]);
  useEffect(load, [load]);
  // A5: burst copies coalesce into one trailing reload after 50ms.
  const loadTimer = useRef(0);
  useEffect(() => () => window.clearTimeout(loadTimer.current), []);
  useEvent("clipboard-changed", () => {
    window.clearTimeout(loadTimer.current);
    loadTimer.current = window.setTimeout(load, 50);
  });

  const copy = async (id: number) => {
    try {
      await invoke("clip_copy", { id });
      setCopied(id);
      setErr("");
    } catch {
      setErr("Copy failed. The item may have been deleted.");
    }
    window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopied(null), 1200);
  };
  const [transformed, setTransformed] = useState<string | null>(null);
  const applyTransform = async (key: string, output: string) => {
    try {
      await invoke("copy_text", { text: output, record: false });
      setTransformed(key);
      setErr("");
    } catch {
      setErr("Copy failed. Try again.");
    }
    window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setTransformed(null), 1200);
  };
  // Main click pastes into the app recorded at hotkey-open; the copy
  // icon in the row actions stays plain copy-only.
  const paste = async (id: number) => {
    try {
      const r = await invoke<string>("clip_paste", { id });
      setCopied(id);
      setErr(r.startsWith("copied:") ? r.slice(7) : "");
    } catch {
      setErr("Copy failed. The item may have been deleted.");
    }
    window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopied(null), 1200);
  };
  const [snipDone, setSnipDone] = useState<string | null>(null);
  const pasteSnippet = async (id: string, text: string) => {
    try {
      // {clipboard} stays literal here: Rust resolves it (the notch
      // is WS_EX_NOACTIVATE, so navigator.clipboard cannot read).
      const r = await invoke<string>("paste_text", { text: expandSnippet(text, new Date(), "{clipboard}", s.use24h) });
      setSnipDone(id);
      setErr(r.startsWith("copied:") ? r.slice(7) : "");
    } catch {
      setErr("Snippet paste failed. Try again.");
    }
    window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setSnipDone(null), 1200);
  };
  const act = (cmd: string, args?: Record<string, unknown>) =>
    void invoke(cmd, args).catch(() => setErr("That did not work. Try again."));
  // Pulse to confirm: the pin icon pops once the pin state lands.
  const togglePin = (it: Item) =>
    void invoke("clip_pin", { id: it.id, pinned: !it.pinned })
      .then(() => {
        setPinPulse(it.id);
        window.clearTimeout(pinTimer.current);
        pinTimer.current = window.setTimeout(() => setPinPulse(null), 450);
      })
      .catch(() => setErr("That did not work. Try again."));

  return (
    <div className="col" style={{ height: "100%" }}>
      <div className="row">
        <span className="clip-search grow"><Icon name="search" size={13} /><input className="field" aria-label="Search clipboard history" placeholder={`Search ${total} item${total === 1 ? "" : "s"}…`} value={q} onChange={(e) => setQ(e.target.value)} />{q && <button className="side-search-clear" onClick={() => setQ("")} aria-label="Clear search"><Icon name="x" size={11} /></button>}</span>
        <button className="btn sm ghost" onClick={() => { if (confirmClear) { setConfirmClear(false); window.clearTimeout(clearTimer.current); act("clip_clear"); } else { setConfirmClear(true); window.clearTimeout(clearTimer.current); clearTimer.current = window.setTimeout(() => setConfirmClear(false), 3000); } }} aria-label={confirmClear ? "Confirm clear everything except pinned items" : "Clear everything except pinned items"} title="Clear everything except pinned items">
          {confirmClear ? "Sure?" : "Clear"}
        </button>
      </div>
      <div className="clip-filters" role="tablist" aria-label="Filter clipboard">
        {([["all", "All"], ["text", "Text"], ["image", "Images"], ["files", "Files"], ["link", "Links"], ["pinned", "Pinned"]] as const).map(([id, label]) => (
          <button key={id} role="tab" aria-selected={filter === id} className={`clip-chip${filter === id ? " on" : ""}`} onClick={() => { setFilter(id); setLimit(60); }}>{label}</button>
        ))}
      </div>
      {s.snippets.some((sn) => sn.text.trim()) && (
        <div className="clip-snippets" aria-label="Quick snippets">
          {s.snippets.filter((sn) => sn.text.trim()).map((sn) => (
            <button key={sn.id} className="clip-transform" title={`Paste snippet: ${sn.label}`}
              onClick={() => void pasteSnippet(sn.id, sn.text)}>
              <Icon name="clip" size={11} />
              {snipDone === sn.id ? "Pasted" : sn.label || "Snippet"}
            </button>
          ))}
        </div>
      )}
      <div
        className="list scroll clip-list"
        style={{ flex: 1 }}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (el.scrollTop + el.clientHeight > el.scrollHeight - 80 && items.length >= limit) setLimit((l) => l + 60);
        }}
      >
        {err && <div className="empty" role="alert" style={{ color: "var(--bad)" }}>{err}</div>}
        {items.length === 0 && !err && <div key={q ? "nomatch" : "empty"} className="empty clip-empty"><span className="todo-empty-ico"><Icon name="clip" size={26} /></span>{q || filter !== "all" ? "No matches." : "Copy something. Text, images and files you copy are kept here, only on this PC."}</div>}
        {items.map((it) => (
          <div key={it.id} className={`item clip-item${copied === it.id ? " copied" : ""}${it.pinned ? " pinned" : ""}`}>
            <button
              className="clip-main"
              onClick={() => paste(it.id)}
              title="Click to paste"
              aria-label={it.kind === "image" ? `Paste image ${it.width} by ${it.height}` : it.kind === "files" ? `Paste files: ${it.text.slice(0, 80)}` : `Paste: ${it.text.slice(0, 80)}`}
            >
              {it.kind === "image" ? (
                <>
                  <ClipThumb id={it.id} />
                  <span className="grow faint" style={{ fontSize: 12, textAlign: "left" }}>Image · {it.width}×{it.height}</span>
                </>
              ) : it.kind === "files" ? (
                <>
                  <span className="thumb" style={{ display: "grid", placeItems: "center" }}><Icon name="folder" size={18} /></span>
                  <span className="grow clip-text" style={{ textAlign: "left" }}>{it.text}<span className="faint"> · {(it.files?.length ?? 1)} file{(it.files?.length ?? 1) === 1 ? "" : "s"}</span></span>
                </>
              ) : (
                <span className="grow clip-text" style={{ textAlign: "left" }}>{it.text}</span>
              )}
              {copied === it.id ? <span className="chip copy-pop" style={{ color: "var(--ok)" }}><Icon name="check" size={11} /> Copied</span> : <span className="faint" style={{ fontSize: 11 }}>{when(it.ts, s.use24h)}</span>}
              {it.pinned && <span className="clip-pin"><Icon name="pin" size={12} className="grad-icon" /></span>}
            </button>
            <div className="acts">
              <button className="icon-btn" onClick={() => copy(it.id)} title="Copy only" aria-label="Copy only">
                <Icon name="copy" size={13} />
              </button>
              <button className={`icon-btn ${it.pinned ? "on" : ""}${pinPulse === it.id ? " pin-pulse" : ""}`} onClick={() => togglePin(it)} title={it.pinned ? "Unpin" : "Pin"} aria-label={it.pinned ? "Unpin" : "Pin"} aria-pressed={it.pinned}>
                <Icon name="pin" size={13} />
              </button>
              <button className="icon-btn" onClick={() => act("clip_delete", { id: it.id })} title="Delete" aria-label="Delete">
                <Icon name="trash" size={13} />
              </button>
            </div>
            {it.kind === "text" && (transforms.get(it.id)?.length ?? 0) > 0 && (
              <div className="clip-transforms">
                {(transforms.get(it.id) ?? []).map((tr) => (
                  <button key={tr.id} className="clip-transform" disabled={tr.id === "json-invalid"}
                    title={tr.id === "json-invalid" ? "This looks like JSON but does not parse" : `Copy transformed: ${tr.label}`}
                    onClick={() => void applyTransform(`${it.id}:${tr.id}`, tr.output)}>
                    {tr.swatch && <span className="clip-swatch" style={{ background: tr.swatch }} aria-hidden="true" />}
                    {transformed === `${it.id}:${tr.id}` ? "Copied" : tr.label}
                  </button>
                ))}
              </div>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}
