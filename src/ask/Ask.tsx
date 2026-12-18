// Ask Paranoia and Translate. Uses the user's own free Gemini key.
import { invoke } from "@tauri-apps/api/core";
import { LogicalSize, getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../ui/Icon";
import { Markdown } from "../ui/Markdown";
import { ask, translate, type Turn } from "../lib/gemini";
import { useEvent } from "../lib/hooks";
import { quick, type QuickResult } from "../lib/math";
import { useSettings } from "../lib/store";

export const LANGUAGES = [
  "English", "Indonesian", "Malay", "Arabic", "Chinese (Simplified)", "Chinese (Traditional)", "Japanese", "Korean",
  "Hindi", "Urdu", "Bengali", "Thai", "Vietnamese", "Filipino", "Turkish", "Persian", "Russian", "Ukrainian", "Polish",
  "German", "French", "Spanish", "Portuguese", "Italian", "Dutch", "Swedish", "Norwegian", "Danish", "Finnish",
  "Greek", "Hebrew", "Czech", "Romanian", "Hungarian", "Swahili", "Javanese", "Sundanese", "Tamil",
];
const MAX_TR = 800;

/** Neon thinking sweep (Dark-approved retry): one orange segment travels
 *  the card's outer border left -> bottom -> right, never the top edge,
 *  3s loop (sweep 0-2250ms, centre-bottom at 1000ms, fade out by 2250ms,
 *  dim base only 2250-3000ms). Geometry is measured from the real card
 *  (no viewBox stretching): the path is the card's rounded rect minus
 *  its top straight, drawn in an SVG padded 16px outside the card so
 *  the glow is not clipped by the card's overflow:hidden or the window
 *  (ask-root padding is 22/26/30). Glow is masked to outside the border
 *  (+2px) so it spills outward, not over the controls. The segment
 *  gradient is faked with centred dash layers, longest/darkest first. */
function Neon({ w, h }: { w: number; h: number }) {
  const pad = 16;
  const r = 20; // .ask-card border-radius
  const d = `M ${pad + r} ${pad} A ${r} ${r} 0 0 0 ${pad} ${pad + r} L ${pad} ${pad + h - r} A ${r} ${r} 0 0 0 ${pad + r} ${pad + h} L ${pad + w - r} ${pad + h} A ${r} ${r} 0 0 0 ${pad + w} ${pad + h - r} L ${pad + w} ${pad + r} A ${r} ${r} 0 0 0 ${pad + w - r} ${pad}`;
  // Path length in px (straights + four quarter arcs); segment is 27% of
  // the card width, expressed in pathLength=100 units for the dash.
  const total = w + 2 * h - 6 * r + 2 * Math.PI * r;
  const seg = ((0.27 * w) / total) * 100;
  // Segment centre, in path units: fully in at the left, centre-bottom
  // is always 50 ((h + w/2) / (w + 2h)), fully in at the right.
  const c0 = seg / 2;
  const layers = [
    { f: 1, cls: "neon-glow", glow: true },
    { f: 1, cls: "neon-c1", glow: false },
    { f: 0.72, cls: "neon-c2", glow: false },
    { f: 0.44, cls: "neon-c3", glow: false },
  ];
  return (
    <svg className="neon" width={w + 2 * pad} height={h + 2 * pad} viewBox={`0 0 ${w + 2 * pad} ${h + 2 * pad}`} aria-hidden="true">
      <defs>
        <filter id="neon-blur" x="-20%" y="-20%" width="140%" height="140%">
          <feGaussianBlur stdDeviation="5" />
        </filter>
        <mask id="neon-out" maskUnits="userSpaceOnUse" x="0" y="0" width={w + 2 * pad} height={h + 2 * pad}>
          <rect x="0" y="0" width={w + 2 * pad} height={h + 2 * pad} fill="#fff" />
          <rect x={pad + 2} y={pad + 2} width={w - 4} height={h - 4} rx={r - 2} fill="#000" />
        </mask>
      </defs>
      <path className="neon-base" d={d} />
      <g className="neon-seg">
        {layers.map((l) => {
          const len = seg * l.f;
          return (
            <path
              key={l.cls}
              className={`${l.cls} neon-run`}
              d={d}
              pathLength={100}
              strokeDasharray={`${len} 200`}
              filter={l.glow ? "url(#neon-blur)" : undefined}
              mask={l.glow ? "url(#neon-out)" : undefined}
              style={{ "--o0": len / 2 - c0, "--o1": len / 2 - 50, "--o2": len / 2 - (100 - c0) } as React.CSSProperties}
            />
          );
        })}
      </g>
    </svg>
  );
}

export function KeySetup({ onSaved }: { onSaved?: () => void }) {
  const [, patch] = useSettings();
  const [key, setKey] = useState("");
  return (
    <div className="col" style={{ gap: 10 }}>
      <div style={{ fontWeight: 600 }}>Add your free Gemini API key</div>
      <ol className="steps">
        <li>
          Open{" "}
          <a href="#" onClick={(e) => (e.preventDefault(), invoke("open_url", { url: "https://aistudio.google.com/apikey" }))} style={{ color: "var(--accent)" }}>
            aistudio.google.com/apikey
          </a>{" "}
          and sign in with a Google account.
        </li>
        <li>Click <b>Create API key</b> and copy it.</li>
        <li>Paste it below. It is saved only on this PC.</li>
      </ol>
      <div className="row">
        <input className="field grow" type="password" aria-label="Gemini API key" placeholder="Paste your key (starts with AIza…)" value={key} onChange={(e) => setKey(e.target.value)} />
        <button
          className="btn primary"
          disabled={key.trim().length < 20}
          onClick={() => {
            patch({ geminiKey: key.trim() });
            setKey("");
            onSaved?.();
          }}
        >
          Save
        </button>
      </div>
    </div>
  );
}

export function Ask() {
  const [s, patch, ready] = useSettings();
  const [mode, setMode] = useState<"ask" | "translate">(() => (location.hash === "#translate" ? "translate" : "ask"));
  const cardRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const srcRef = useRef<HTMLTextAreaElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const modeRef = useRef<HTMLDivElement>(null);
  const [ind, setInd] = useState({ x: 0, w: 0, on: false });
  const [closing, setClosing] = useState(false);
  const closeTimer = useRef<number>(0);

  // Close with a short settle-out instead of vanishing; reopening (ask-open)
  // cancels it mid-flight, so the transition retargets like the island's.
  const hide = () => {
    if (closing) return;
    setClosing(true);
    closeTimer.current = window.setTimeout(() => invoke("ask_hide"), 150);
  };

  // Ask state
  const [input, setInput] = useState("");
  const [turns, setTurns] = useState<Turn[]>([]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [qr, setQr] = useState<QuickResult>(null);
  const [copied, setCopied] = useState("");
  const abort = useRef<AbortController | null>(null);
  // Bumped by New chat: a send that resolves after it must not resurrect
  // the cleared turns/input or clear the next send's busy state.
  const gen = useRef(0);

  // Translate state
  const [src, setSrc] = useState("");
  const [out, setOut] = useState("");
  const [detected, setDetected] = useState("");
  const [trBusy, setTrBusy] = useState(false);
  const [trErr, setTrErr] = useState("");
  const hist = useRef<{ stack: string[]; pos: number; at: number }>({ stack: [""], pos: 0, at: 0 });

  const focusInput = () =>
    requestAnimationFrame(() => {
      const el = mode === "ask" ? inputRef.current : srcRef.current;
      el?.focus();
      el?.select();
    });

  useEvent<string>("ask-open", (m) => {
    window.clearTimeout(closeTimer.current);
    setClosing(false);
    const next = m === "translate" ? "translate" : "ask";
    setMode(next);
    requestAnimationFrame(() => {
      const el = next === "ask" ? inputRef.current : srcRef.current;
      el?.focus();
      el?.select();
    });
  });
  useEffect(() => void focusInput(), [mode]); // eslint-disable-line react-hooks/exhaustive-deps

  // Sliding Ask/Translate indicator: measured geometry, glides + stretches.
  useLayoutEffect(() => {
    const box = modeRef.current;
    if (!box) return;
    const measure = () => {
      const btn = box.querySelector<HTMLButtonElement>("button.on");
      if (btn) setInd({ x: btn.offsetLeft, w: btn.offsetWidth, on: true });
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(box);
    return () => ro.disconnect();
  }, [mode]);

  // Hide when focus moves to another app.
  useEffect(() => {
    const un = getCurrentWindow().onFocusChanged(({ payload }) => {
      if (!payload) invoke("ask_hide");
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  // Size the window to the card so nothing invisible blocks clicks.
  // Card size also feeds the neon sweep's measured border path.
  const [cardSize, setCardSize] = useState({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const el = cardRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      const rect = el.getBoundingClientRect();
      getCurrentWindow().setSize(new LogicalSize(760, Math.ceil(rect.height) + 52));
      setCardSize((p) => (Math.abs(p.w - rect.width) < 1 && Math.abs(p.h - rect.height) < 1 ? p : { w: rect.width, h: rect.height }));
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    bodyRef.current?.scrollTo({ top: bodyRef.current.scrollHeight, behavior: "smooth" });
  }, [turns, busy]);

  // Live quick math / currency.
  useEffect(() => {
    let alive = true;
    const t = setTimeout(() => {
      quick(input)
        .then((r) => alive && setQr(r))
        .catch(() => alive && setQr(null));
    }, 120);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [input]);

  const copy = async (text: string, tag: string) => {
    try {
      await invoke("copy_text", { text });
      setCopied(tag);
    } catch {
      setCopied(`!${tag}`);
    }
    setTimeout(() => setCopied(""), 1600);
  };
  const copyLabel = (tag: string) => (copied === tag ? "Copied" : copied === `!${tag}` ? "Copy failed" : "Copy");

  const send = async () => {
    const q = input.trim();
    if (!q || busy) return;
    if (qr) {
      copy(qr.value.replace(/[^\d.,\-eE+]/g, "").replace(/,/g, ""), "quick");
      return;
    }
    const history: Turn[] = [...turns, { role: "user", text: q }];
    const myGen = gen.current;
    setTurns(history);
    setInput("");
    setErr("");
    setBusy(true);
    abort.current = new AbortController();
    try {
      const a = await ask(s.geminiKey, s.geminiModel, history, abort.current.signal);
      if (gen.current !== myGen) return;
      setTurns([...history, { role: "model", text: a }]);
    } catch (e) {
      if (gen.current !== myGen) return;
      const m = (e as Error).message;
      if (m !== "NO_KEY") setErr(m);
      setTurns(turns);
      setInput(q);
    } finally {
      if (gen.current === myGen) setBusy(false);
    }
  };

  const newChat = () => {
    gen.current++;
    abort.current?.abort();
    setTurns([]);
    setErr("");
    setInput("");
    setBusy(false);
    inputRef.current?.focus();
  };

  const setSource = (v: string, force = false) => {
    const h = hist.current;
    const now = Date.now();
    if (!force && now - h.at < 700 && h.pos === h.stack.length - 1 && h.pos > 0) h.stack[h.pos] = v;
    else {
      h.stack = h.stack.slice(0, h.pos + 1);
      h.stack.push(v);
      h.pos = h.stack.length - 1;
    }
    h.at = now;
    setSrc(v);
  };
  const undo = (redo: boolean) => {
    const h = hist.current;
    const pos = redo ? Math.min(h.stack.length - 1, h.pos + 1) : Math.max(0, h.pos - 1);
    h.pos = pos;
    h.at = 0;
    setSrc(h.stack[pos]);
  };

  const runTranslate = async () => {
    const t = src.trim();
    if (!t || trBusy) return;
    setTrBusy(true);
    setTrErr("");
    try {
      const r = await translate(s.geminiKey, s.geminiModel, t, s.translateTarget);
      setOut(r.translation);
      setDetected(r.detected);
    } catch (e) {
      const m = (e as Error).message;
      if (m !== "NO_KEY") setTrErr(m);
    } finally {
      setTrBusy(false);
    }
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      hide();
    } else if (e.key === "Tab") {
      // Tab switches Ask/Translate (Dark's restore; Tab also lands here).
      e.preventDefault();
      setMode(mode === "ask" ? "translate" : "ask");
    } else if (mode === "ask" && e.ctrlKey && e.key.toLowerCase() === "n") {
      e.preventDefault();
      newChat();
    }
  };

  const noKey = ready && !s.geminiKey;
  const lastAnswer = [...turns].reverse().find((t) => t.role === "model")?.text ?? "";

  return (
    <div className="ask-root" onMouseDown={(e) => e.target === e.currentTarget && hide()} onKeyDown={onKey}>
     <div className="ask-wrap">
      <div className={`ask-card${closing ? " closing" : ""}`} ref={cardRef}>
        <div className="ask-top">
          <span className={`ask-ico ${mode === "ask" ? "is-a" : "is-b"}`} aria-hidden>
            <span><Icon name="spark" size={20} className="grad-icon" /></span>
            <span><Icon name="translate" size={20} className="grad-icon" /></span>
          </span>
          {mode === "ask" ? (
            <textarea
              ref={inputRef}
              className="ask-input" aria-label="Ask Paranoia"
              rows={1}
              placeholder={turns.length ? "Ask a follow-up…" : "Ask Paranoia anything, or type 12*8= or 100usd to idr ="}
              value={input}
              onChange={(e) => {
                setInput(e.target.value);
                e.target.style.height = "auto";
                e.target.style.height = e.target.scrollHeight + "px";
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  send();
                }
              }}
            />
          ) : (
            <div className="grow" style={{ fontSize: 15, color: "var(--dim)" }}>
              Translate to{" "}
              <select aria-label="Translate into" className="field" style={{ width: "auto", display: "inline-block", height: 28 }} value={s.translateTarget} onChange={(e) => patch({ translateTarget: e.target.value })}>
                {LANGUAGES.map((l) => <option key={l}>{l}</option>)}
              </select>
            </div>
          )}
          <div className="mode" title="Switch with Tab" ref={modeRef} role="tablist" aria-label="Ask or Translate">
            <span className="mode-ind" style={{ transform: `translateX(${ind.x}px)`, width: ind.w, opacity: ind.on ? 1 : 0 }} />
            <button role="tab" aria-selected={mode === "ask"} className={mode === "ask" ? "on" : ""} onClick={() => setMode("ask")}>Ask</button>
            <button role="tab" aria-selected={mode === "translate"} className={mode === "translate" ? "on" : ""} onClick={() => setMode("translate")}>Translate</button>
          </div>
        </div>

        {noKey && !(mode === "ask" && qr) && (
          <div className="quick" style={{ display: "block" }}>
            <KeySetup onSaved={focusInput} />
          </div>
        )}

        {mode === "ask" && qr && (
          <div className="quick">
            <span className="muted">{qr.text}</span>
            <span key={qr.value} className="quick-val grad-text tnum">{qr.value}</span>
            <span className="grow" />
            {qr.note && <span className="faint" style={{ fontSize: 11 }}>{qr.note}</span>}
            <button className="btn sm" onClick={() => copy(qr.value, "quick")}><span key={copied} className="copy-pop">{copyLabel("quick")}</span></button>
          </div>
        )}

        {mode === "ask" && (turns.length > 0 || busy || err) && (
          <div className="ask-body" ref={bodyRef}>
            {turns.map((t, i) =>
              t.role === "user" ? (
                <div key={i} className="msg-user">{t.text}</div>
              ) : (
                <div key={i} className="msg-model">
                  <Markdown text={t.text} />
                </div>
              ),
            )}
            {busy && (
              <div className="thinking">
                <i />
                <i />
                <i />
              </div>
            )}
            {err && <div className="error">{err}</div>}
          </div>
        )}

        {mode === "translate" && !noKey && (
          <div className="tr">
            <div>
              <div className="row faint" style={{ fontSize: 11 }}>
                <span className="grow">{detected ? `Detected: ${detected}` : "Auto-detect"}</span>
                <span className="tnum" style={{ color: src.length >= MAX_TR ? "var(--warn)" : undefined }}>{src.length}/{MAX_TR}</span>
              </div>
              <textarea
                ref={srcRef}
                maxLength={MAX_TR}
                aria-label="Text to translate" placeholder="Type or paste text. Enter to translate, Shift+Enter for a new line."
                value={src}
                onChange={(e) => setSource(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    runTranslate();
                  } else if (e.ctrlKey && e.key.toLowerCase() === "z") {
                    e.preventDefault();
                    undo(e.shiftKey);
                  } else if (e.ctrlKey && e.key.toLowerCase() === "y") {
                    e.preventDefault();
                    undo(true);
                  }
                }}
              />
            </div>
            <div>
              <div className="row faint" style={{ fontSize: 11 }}>
                <span className="grow">{s.translateTarget}</span>
                {out && (
                  <button
                    className="btn sm ghost swap-btn"
                    aria-label="Swap languages" title="Swap languages"
                    onClick={() => {
                      if (detected && LANGUAGES.includes(detected)) patch({ translateTarget: detected });
                      setSource(out, true);
                      setOut("");
                      setDetected("");
                    }}
                  >
                    <Icon name="swap" size={12} />
                  </button>
                )}
              </div>
              <div className="tr-out">
                {trBusy ? (
                  <div className="thinking">
                    <i />
                    <i />
                    <i />
                  </div>
                ) : trErr ? (
                  <span className="error">{trErr}</span>
                ) : out ? (
                  <span key={out} className="tr-result">{out}</span>
                ) : (
                  <span className="faint">Translation appears here.</span>
                )}
              </div>
            </div>
          </div>
        )}

        <div className="ask-foot" key={mode}>
          {mode === "ask" ? (
            <>
              <span><kbd>Enter</kbd> {qr ? "copy result" : "send"}</span>
              <span><kbd>Shift+Enter</kbd> new line</span>
              <span><kbd>Tab</kbd> translate</span>
              <span className="grow" />
              {lastAnswer && (
                <button className="btn sm ghost" onClick={() => copy(lastAnswer, "answer")}>
                  <Icon name="copy" size={12} /> <span key={copied} className="copy-pop">{copyLabel("answer")}</span>
                </button>
              )}
              {turns.length > 0 && (
                <button className="btn sm ghost" onClick={newChat} title="Ctrl+N">
                  <Icon name="plus" size={12} /> New chat
                </button>
              )}
            </>
          ) : (
            <>
              <span><kbd>Enter</kbd> translate</span>
              <span><kbd>Ctrl+Z</kbd> / <kbd>Ctrl+Shift+Z</kbd> undo / redo</span>
              <span><kbd>Tab</kbd> ask</span>
              <span className="grow" />
              {out && (
                <button className="btn sm ghost" onClick={() => copy(out, "tr")}>
                  <Icon name="copy" size={12} /> <span key={copied} className="copy-pop">{copyLabel("tr")}</span>
                </button>
              )}
              <button
                className="btn sm ghost"
                onClick={() => {
                  setSource("", true);
                  setOut("");
                  setDetected("");
                  srcRef.current?.focus();
                }}
              >
                Clear
              </button>
            </>
          )}
          <span><kbd>Esc</kbd> close</span>
        </div>
      </div>
      {(busy || trBusy) && !closing && cardSize.h > 0 && <Neon w={cardSize.w} h={cardSize.h} />}
     </div>
    </div>
  );
}
