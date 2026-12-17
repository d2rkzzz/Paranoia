// Full-screen snapshot; drag a box to read the text inside it with Windows OCR.
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { useEvent } from "../lib/hooks";
import { useSettings } from "../lib/store";

type Pt = { x: number; y: number };

export function OcrSelect() {
  const [s] = useSettings();
  const [img, setImg] = useState<string | null>(null);
  const [a, setA] = useState<Pt | null>(null);
  const [b, setB] = useState<Pt | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const imgRef = useRef<HTMLImageElement>(null);

  const load = async () => {
    setA(null);
    setB(null);
    setBusy(false);
    setErr("");
    try {
      const data = await invoke<string | null>("ocr_image");
      if (!data) throw new Error("no snapshot");
      setImg(data);
    } catch {
      // No snapshot: show the error with a way out instead of a black
      // screen (or a hidden window that looks like nothing happened).
      setImg(null);
      setErr("OCR could not capture the screen.");
      const w = getCurrentWindow();
      await w.show().catch(() => {});
      await w.setFocus().catch(() => {});
    }
  };
  useEffect(() => {
    load();
  }, []);
  useEvent("ocr-ready", load);

  const cancel = () => {
    setImg(null);
    setErr("");
    void invoke("ocr_cancel").catch(() => void getCurrentWindow().hide().catch(() => {}));
  };

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && cancel();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, []);

  const rect = a && b ? { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) } : null;

  const finish = async () => {
    if (!rect || rect.w < 6 || rect.h < 6) {
      setA(null);
      setB(null);
      return;
    }
    setBusy(true);
    const dpr = window.devicePixelRatio || 1;
    try {
      await invoke<string>("ocr_recognize", { x: rect.x * dpr, y: rect.y * dpr, w: rect.w * dpr, h: rect.h * dpr, lang: s.ocrLang });
      setImg(null);
    } catch (e) {
      setErr(String(e));
      setBusy(false);
      setA(null);
      setB(null);
    }
  };

  return (
    <div
      className="ocr-root"
      onMouseDown={(e) => {
        if (busy || e.button !== 0) return;
        setA({ x: e.clientX, y: e.clientY });
        setB({ x: e.clientX, y: e.clientY });
      }}
      onMouseMove={(e) => a && !busy && (e.buttons & 1) && setB({ x: e.clientX, y: e.clientY })}
      onMouseUp={() => a && !busy && finish()}
    >
      {img && (
        <img
          ref={imgRef}
          src={img}
          alt=""
          onError={() => {
            setImg(null);
            setErr("OCR could not show the snapshot.");
            void getCurrentWindow().show().catch(() => {});
          }}
          onLoad={async () => {
            const w = getCurrentWindow();
            await w.show();
            await w.setFocus();
          }}
        />
      )}
      {rect ? <div className="ocr-sel" style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h }} /> : <div className="ocr-dim" />}
      <div className="ocr-hint">
        <Icon name="scan" size={15} />
        {busy ? "Reading text…" : err ? <span className="error" role="alert">{err} Drag to try again, or Esc to cancel.</span> : "Drag around the text to copy it · Esc to cancel"}
        {err && !busy && (
          <button className="btn sm" onClick={cancel}>
            Cancel
          </button>
        )}
      </div>
    </div>
  );
}
