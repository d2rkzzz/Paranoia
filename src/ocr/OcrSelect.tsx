// Full-screen snapshot; drag a box. OCR mode reads the text inside it.
// Snip mode opens a small editor on the crop: pen, box, arrow, text,
// and a pixelate tool whose blocks are baked into the exported pixels.
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { useEvent } from "../lib/hooks";
import { useSettings } from "../lib/store";

type Pt = { x: number; y: number };
type Rect = { x: number; y: number; w: number; h: number };
type Tool = "pen" | "box" | "arrow" | "text" | "blur" | "fill";
type Shape =
  | { kind: "pen"; color: string; pts: Pt[] }
  | { kind: "box" | "arrow" | "blur" | "fill"; color: string; a: Pt; b: Pt }
  | { kind: "text"; color: string; at: Pt; text: string };

const COLORS = ["#8a7dff", "#f5b921", "#ffffff", "#111111", "#ff4d4d"];
const TOOLS: [Tool, string][] = [["pen", "Pen"], ["box", "Box"], ["arrow", "Arrow"], ["text", "Text"], ["blur", "Blur"], ["fill", "Fill"]];

export function OcrSelect() {
  const [s] = useSettings();
  const [img, setImg] = useState<string | null>(null);
  const [mode, setMode] = useState<"ocr" | "snip">("ocr");
  const [a, setA] = useState<Pt | null>(null);
  const [b, setB] = useState<Pt | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [crop, setCrop] = useState<Rect | null>(null);
  const [tool, setTool] = useState<Tool>("blur");
  const [color, setColor] = useState(COLORS[0]);
  const [shapes, setShapes] = useState<Shape[]>([]);
  const [draft, setDraft] = useState<Shape | null>(null);
  const [textAt, setTextAt] = useState<Pt | null>(null);
  const [textVal, setTextVal] = useState("");
  const imgRef = useRef<HTMLImageElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const baseRef = useRef<HTMLCanvasElement | null>(null);

  const load = async () => {
    setA(null); setB(null); setBusy(false); setErr("");
    setCrop(null); setShapes([]); setDraft(null); setTextAt(null);
    try {
      const data = await invoke<{ mode: "ocr" | "snip"; image: string } | null>("ocr_image");
      if (!data) throw new Error("no snapshot");
      setMode(data.mode);
      setImg(data.image);
    } catch {
      setImg(null);
      setErr("Could not capture the screen.");
      const w = getCurrentWindow();
      await w.show().catch(() => {});
      await w.setFocus().catch(() => {});
    }
  };
  useEffect(() => { load(); }, []);
  useEvent("ocr-ready", load);

  const cancel = useCallback(() => {
    setImg(null); setErr(""); setCrop(null);
    void invoke("ocr_cancel").catch(() => void getCurrentWindow().hide().catch(() => {}));
  }, []);

  const rect: Rect | null = crop ?? (a && b ? { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) } : null);
  const dpr = window.devicePixelRatio || 1;

  // Paint base crop + shapes. Blur reads the base crop and writes big
  // blocks back, so the exported PNG holds no readable original.
  const paint = useCallback(() => {
    const cv = canvasRef.current, base = baseRef.current;
    if (!cv || !base) return;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, cv.width, cv.height);
    ctx.drawImage(base, 0, 0);
    const lw = Math.max(2, 3 * dpr);
    const draw = (sh: Shape) => {
      ctx.strokeStyle = sh.color; ctx.fillStyle = sh.color;
      ctx.lineWidth = lw; ctx.lineCap = "round"; ctx.lineJoin = "round";
      if (sh.kind === "pen") {
        ctx.beginPath();
        sh.pts.forEach((p, i) => i ? ctx.lineTo(p.x * dpr, p.y * dpr) : ctx.moveTo(p.x * dpr, p.y * dpr));
        ctx.stroke();
      } else if (sh.kind === "box") {
        ctx.strokeRect(Math.min(sh.a.x, sh.b.x) * dpr, Math.min(sh.a.y, sh.b.y) * dpr, Math.abs(sh.a.x - sh.b.x) * dpr, Math.abs(sh.a.y - sh.b.y) * dpr);
      } else if (sh.kind === "arrow") {
        const [x1, y1, x2, y2] = [sh.a.x * dpr, sh.a.y * dpr, sh.b.x * dpr, sh.b.y * dpr];
        const ang = Math.atan2(y2 - y1, x2 - x1), head = 14 * dpr;
        ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2);
        ctx.moveTo(x2, y2); ctx.lineTo(x2 - head * Math.cos(ang - 0.45), y2 - head * Math.sin(ang - 0.45));
        ctx.moveTo(x2, y2); ctx.lineTo(x2 - head * Math.cos(ang + 0.45), y2 - head * Math.sin(ang + 0.45));
        ctx.stroke();
      } else if (sh.kind === "blur") {
        const x = Math.min(sh.a.x, sh.b.x) * dpr, y = Math.min(sh.a.y, sh.b.y) * dpr;
        const w = Math.abs(sh.a.x - sh.b.x) * dpr, h = Math.abs(sh.a.y - sh.b.y) * dpr;
        if (w < 4 || h < 4) return;
        const block = Math.max(8, Math.round(Math.min(w, h) / 6));
        const tw = Math.max(1, Math.round(w / block)), th = Math.max(1, Math.round(h / block));
        const tmp = document.createElement("canvas"); tmp.width = tw; tmp.height = th;
        const tctx = tmp.getContext("2d");
        if (!tctx) return;
        tctx.drawImage(base, x, y, w, h, 0, 0, tw, th);
        ctx.imageSmoothingEnabled = false;
        ctx.drawImage(tmp, 0, 0, tw, th, x, y, w, h);
        ctx.imageSmoothingEnabled = true;
      } else if (sh.kind === "fill") {
        // Solid fill for secrets: pixelated blur blocks on small
        // text can be depixelated, a flat colour cannot.
        ctx.fillRect(Math.min(sh.a.x, sh.b.x) * dpr, Math.min(sh.a.y, sh.b.y) * dpr, Math.abs(sh.a.x - sh.b.x) * dpr, Math.abs(sh.a.y - sh.b.y) * dpr);
      } else if (sh.kind === "text") {
        ctx.font = `600 ${Math.round(18 * dpr)}px system-ui, sans-serif`;
        ctx.textBaseline = "top";
        ctx.fillText(sh.text, sh.at.x * dpr, sh.at.y * dpr);
      }
    };
    shapes.forEach(draw);
    if (draft) draw(draft);
  }, [shapes, draft, dpr]);

  useEffect(() => { if (crop) paint(); }, [crop, paint]);

  const finish = useCallback(async (action: "copy" | "save" | "ocr") => {
    const cv = canvasRef.current;
    if (!cv || busy) return;
    setBusy(true);
    try {
      const png = cv.toDataURL("image/png").split(",")[1] ?? "";
      await invoke<string>("snip_finish", { png, action, lang: s.ocrLang });
      setImg(null); setCrop(null);
    } catch (e) {
      setErr(String(e));
      setBusy(false);
    }
  }, [busy, s.ocrLang]);

  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (textAt) return;
      if (e.key === "Escape") cancel();
      else if (crop && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") setShapes((v) => v.slice(0, -1));
      else if (crop && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") void finish("copy");
      else if (crop && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") { e.preventDefault(); void finish("save"); }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [cancel, crop, finish, textAt]);

  const selectDone = async () => {
    if (!rect || rect.w < 6 || rect.h < 6) { setA(null); setB(null); return; }
    if (mode === "ocr") {
      setBusy(true);
      try {
        await invoke<string>("ocr_recognize", { x: rect.x * dpr, y: rect.y * dpr, w: rect.w * dpr, h: rect.h * dpr, lang: s.ocrLang });
        setImg(null);
      } catch (e) {
        setErr(String(e)); setBusy(false); setA(null); setB(null);
      }
      return;
    }
    const el = imgRef.current;
    if (!el) return;
    const base = document.createElement("canvas");
    base.width = Math.round(rect.w * dpr); base.height = Math.round(rect.h * dpr);
    const ctx = base.getContext("2d");
    if (!ctx) return;
    ctx.drawImage(el, rect.x * dpr, rect.y * dpr, rect.w * dpr, rect.h * dpr, 0, 0, base.width, base.height);
    baseRef.current = base;
    setCrop(rect); setA(null); setB(null); setShapes([]);
  };

  const local = (e: React.PointerEvent): Pt => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const barTop = crop ? (crop.y + crop.h + 56 < window.innerHeight ? crop.y + crop.h + 10 : Math.max(10, crop.y - 56)) : 0;
  const barLeft = crop ? Math.min(Math.max(10, crop.x), Math.max(10, window.innerWidth - 640)) : 0;

  return (
    <div
      className="ocr-root"
      onMouseDown={(e) => {
        if (busy || crop || e.button !== 0) return;
        setA({ x: e.clientX, y: e.clientY });
        setB({ x: e.clientX, y: e.clientY });
      }}
      onMouseMove={(e) => a && !busy && !crop && (e.buttons & 1) && setB({ x: e.clientX, y: e.clientY })}
      onMouseUp={() => a && !busy && !crop && selectDone()}
    >
      {img && (
        <img
          ref={imgRef}
          src={img}
          alt=""
          onError={() => { setImg(null); setErr("Could not show the snapshot."); void getCurrentWindow().show().catch(() => {}); }}
          onLoad={async () => { const w = getCurrentWindow(); await w.show(); await w.setFocus(); }}
        />
      )}
      {rect ? <div className="ocr-sel" style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h }} /> : <div className="ocr-dim" />}
      {crop && (
        <canvas
          ref={canvasRef}
          className="snip-canvas"
          width={Math.round(crop.w * dpr)}
          height={Math.round(crop.h * dpr)}
          style={{ left: crop.x, top: crop.y, width: crop.w, height: crop.h }}
          onPointerDown={(e) => {
            if (busy || e.button !== 0) return;
            (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
            const p = local(e);
            if (tool === "text") { setTextAt(p); setTextVal(""); }
            else if (tool === "pen") setDraft({ kind: "pen", color, pts: [p] });
            else setDraft({ kind: tool, color, a: p, b: p });
          }}
          onPointerMove={(e) => {
            if (!draft) return;
            const p = local(e);
            setDraft(draft.kind === "pen" ? { ...draft, pts: [...draft.pts, p] } : draft.kind === "text" ? draft : { ...draft, b: p } as Shape);
          }}
          onPointerUp={() => {
            if (!draft) return;
            const tiny = draft.kind !== "pen" && draft.kind !== "text" && Math.abs(draft.a.x - draft.b.x) < 4 && Math.abs(draft.a.y - draft.b.y) < 4;
            if (!tiny) setShapes((v) => [...v, draft]);
            setDraft(null);
          }}
        />
      )}
      {crop && textAt && (
        <input
          className="snip-text-input"
          autoFocus
          value={textVal}
          placeholder="Type, Enter to place"
          style={{ left: crop.x + textAt.x, top: crop.y + textAt.y, color }}
          onChange={(e) => setTextVal(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && textVal.trim()) { setShapes((v) => [...v, { kind: "text", color, at: textAt, text: textVal.trim() }]); setTextAt(null); }
            else if (e.key === "Escape") setTextAt(null);
            e.stopPropagation();
          }}
          onMouseDown={(e) => e.stopPropagation()}
        />
      )}
      {crop ? (
        <div className="snip-bar" style={{ left: barLeft, top: barTop }} onMouseDown={(e) => e.stopPropagation()}>
          {TOOLS.map(([t, label]) => (
            <button key={t} className={`btn sm ${tool === t ? "primary" : ""}`} aria-pressed={tool === t} title={t === "fill" ? "Solid fill: hide secrets so they cannot be recovered" : t === "blur" ? "Pixelate: for faces and big text, not secrets" : undefined} onClick={() => setTool(t)}>{label}</button>
          ))}
          <span className="snip-sep" />
          {COLORS.map((c) => (
            <button key={c} className={`snip-color ${color === c ? "on" : ""}`} style={{ background: c }} aria-label={`Colour ${c}`} onClick={() => setColor(c)} />
          ))}
          <span className="snip-sep" />
          <button className="btn sm" disabled={!shapes.length || busy} onClick={() => setShapes((v) => v.slice(0, -1))}>Undo</button>
          <button className="btn sm primary" disabled={busy} onClick={() => void finish("copy")}>{busy ? "Working…" : "Copy"}</button>
          <button className="btn sm" disabled={busy} onClick={() => void finish("save")}>Save</button>
          <button className="btn sm" disabled={busy} onClick={() => void finish("ocr")}>OCR</button>
          <button className="btn sm ghost" disabled={busy} onClick={cancel}>Cancel</button>
          {err && <span className="error" role="alert">{err}</span>}
        </div>
      ) : (
        <div className="ocr-hint">
          <Icon name="scan" size={15} />
          {busy ? "Reading text…" : err ? <span className="error" role="alert">{err} Drag to try again, or Esc to cancel.</span>
            : mode === "snip" ? "Drag around the part to snip · Esc to cancel" : "Drag around the text to copy it · Esc to cancel"}
          {err && !busy && <button className="btn sm" onClick={cancel}>Cancel</button>}
        </div>
      )}
    </div>
  );
}
