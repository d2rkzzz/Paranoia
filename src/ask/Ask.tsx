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
import { DropSelect } from "../ui/DropSelect";

export const LANGUAGES = [
  "English", "Indonesian", "Malay", "Arabic", "Chinese (Simplified)", "Chinese (Traditional)", "Japanese", "Korean",
  "Hindi", "Urdu", "Bengali", "Thai", "Vietnamese", "Filipino", "Turkish", "Persian", "Russian", "Ukrainian", "Polish",
  "German", "French", "Spanish", "Portuguese", "Italian", "Dutch", "Swedish", "Norwegian", "Danish", "Finnish",
  "Greek", "Hebrew", "Czech", "Romanian", "Hungarian", "Swahili", "Javanese", "Sundanese", "Tamil",
];
const MAX_TR = 800;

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
  const [mode, setMode] = useState<"ask" | "translate">(() => (location.hash.startsWith("#translate") ? "translate" : "ask"));
  // First (lazy) open: prefill rides in the hash (#ask?p=...), see lib.rs.
  const [initialPrefill] = useState(() => {
    const q = location.hash.split("?p=")[1];
    try { return q ? decodeURIComponent(q) : ""; } catch { return ""; }
  });
  const cardRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const srcRef = useRef<HTMLTextAreaElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const modeRef = useRef<HTMLDivElement>(null);
  const [ind, setInd] = useState({ x: 0, w: 0, on: false });
  const [closing, setClosing] = useState(false);
  const [glassFailed, setGlassFailed] = useState(false);
  const closeTimer = useRef<number>(0);

  // Close with a short settle-out instead of vanishing; reopening (ask-open)
  // cancels it mid-flight, so the transition retargets like the island's.
  const hide = () => {
    if (closing) return;
    setClosing(true);
    closeTimer.current = window.setTimeout(() => invoke("ask_hide"), 150);
  };

  // Ask state
  const [input, setInput] = useState(initialPrefill);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [qr, setQr] = useState<QuickResult>(null);
  const [qrFor, setQrFor] = useState("");
  const [copied, setCopied] = useState("");
  const abort = useRef<AbortController | null>(null);
  // Ask input undo history, same pattern as Translate below: the controlled
  // textarea breaks WebView2's native undo stack, so keep our own. Entries
  // carry the caret so undo/redo land where the edit happened.
  const askHist = useRef<{ stack: { v: string; caret: number }[]; pos: number; at: number; burst: boolean }>({ stack: [{ v: initialPrefill, caret: initialPrefill.length }], pos: 0, at: 0, burst: false });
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
  const trGen = useRef(0); // bumped on edit/target change: stale results drop

  const focusInput = () =>
    requestAnimationFrame(() => {
      const el = mode === "ask" ? inputRef.current : srcRef.current;
      el?.focus();
      el?.select();
    });

  useEvent<string | { mode: string; prefill?: string }>("ask-open", (m) => {
    window.clearTimeout(closeTimer.current);
    setClosing(false);
    const modeStr = typeof m === "string" ? m : m.mode;
    if (typeof m !== "string" && m.prefill !== undefined) { resetAskHist(m.prefill); setInput(m.prefill); }
    const next = modeStr === "translate" ? "translate" : "ask";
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

  // HyperGlass behind the card in glass mode, same engine as the island.
  // Battery motion or a failed attach keeps the frosted CSS wash.
  const glassOn = s.notchStyle === "glass" && s.motion !== "battery" && !glassFailed;
  useEffect(() => {
    if (s.notchStyle !== "glass") setGlassFailed(false);
  }, [s.notchStyle]);
  useEffect(() => {
    const el = cardRef.current;
    if (!el) return;
    if (!glassOn) {
      void invoke("ask_set_glass", { enabled: false, x: 0, y: 0, w: 0, h: 0 }).catch(() => {});
      return;
    }
    const send = () => {
      const r = el.getBoundingClientRect();
      void invoke("ask_set_glass", { enabled: true, x: r.x, y: r.y, w: r.width, h: r.height })
        .catch(() => setGlassFailed(true));
    };
    send();
    const ro = new ResizeObserver(send);
    ro.observe(el);
    return () => ro.disconnect();
  }, [glassOn, closing]);

  // Size the window to the card so nothing invisible blocks clicks.
  useLayoutEffect(() => {
    const el = cardRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      const rect = el.getBoundingClientRect();
      getCurrentWindow().setSize(new LogicalSize(760, Math.ceil(rect.height) + 52));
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
        .then((r) => { if (alive) { setQr(r); setQrFor(input.trim()); } })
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
    if (qr && qrFor === q) {
      // Strip the currency code first, or EUR leaves a dangling "E".
      copy(qr.value.replace(/\s*[A-Za-z]{3}$/, "").replace(/[^\d.,\-eE+]/g, "").replace(/,/g, ""), "quick");
      return;
    }
    const history: Turn[] = [...turns, { role: "user", text: q }];
    const myGen = gen.current;
    setTurns(history);
    resetAskHist("");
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
      resetAskHist(q);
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
    resetAskHist("");
    setInput("");
    setBusy(false);
    inputRef.current?.focus();
  };

  const resetAskHist = (v: string) => {
    askHist.current = { stack: [{ v, caret: v.length }], pos: 0, at: 0, burst: false };
  };
  const setAskInput = (v: string, caret: number) => {
    const h = askHist.current;
    const now = Date.now();
    // Coalesce a typing burst (single-char edits) into one undo step, like
    // Translate; paste and selection deletes always get their own step.
    const burst = Math.abs(v.length - input.length) === 1;
    if (burst && h.burst && now - h.at < 700 && h.pos === h.stack.length - 1 && h.pos > 0) h.stack[h.pos] = { v, caret };
    else {
      h.stack = h.stack.slice(0, h.pos + 1); // new edit clears redo
      h.stack.push({ v, caret });
      h.pos = h.stack.length - 1;
    }
    h.at = now;
    h.burst = burst;
    setInput(v);
  };
  const undoAsk = (redo: boolean) => {
    const h = askHist.current;
    const pos = redo ? Math.min(h.stack.length - 1, h.pos + 1) : Math.max(0, h.pos - 1);
    if (pos === h.pos) return;
    h.pos = pos;
    h.at = 0;
    const { v, caret } = h.stack[pos];
    setInput(v);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.style.height = "auto";
      el.style.height = el.scrollHeight + "px";
      el.setSelectionRange(caret, caret);
    });
  };

  const setSource = (v: string, force = false) => {
    trGen.current++;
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
    const gen = trGen.current;
    try {
      const r = await translate(s.geminiKey, s.geminiModel, t, s.translateTarget);
      if (trGen.current !== gen) return;
      setOut(r.translation);
      setDetected(r.detected);
    } catch (e) {
      if (trGen.current !== gen) return;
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

  // Footer hint chips do what they say. Mouse down keeps caret/focus in the
  // textarea, so clicking a chip never loses the typing spot.
  const insertNewline = () => {
    const el = mode === "ask" ? inputRef.current : srcRef.current;
    if (!el) return;
    const a = el.selectionStart ?? el.value.length, b = el.selectionEnd ?? a;
    const v = el.value.slice(0, a) + "\n" + el.value.slice(b);
    if (mode === "ask") setAskInput(v, a + 1); else setSource(v.slice(0, MAX_TR));
    requestAnimationFrame(() => {
      el.focus();
      el.setSelectionRange(a + 1, a + 1);
      if (mode === "ask") { el.style.height = "auto"; el.style.height = el.scrollHeight + "px"; }
    });
  };
  const chip = (keys: string, label: string, fn: () => void) => (
    <button type="button" className="hint-chip" aria-label={`${label} (${keys})`} onMouseDown={(e) => e.preventDefault()} onClick={fn}>
      <kbd>{keys}</kbd> {label}
    </button>
  );

  const noKey = ready && !s.geminiKey;
  const lastAnswer = [...turns].reverse().find((t) => t.role === "model")?.text ?? "";

  return (
    <div className="ask-root" onMouseDown={(e) => e.target === e.currentTarget && hide()} onKeyDown={onKey}>
     <div className="ask-wrap">
      <div className={`ask-card${closing ? " closing" : ""}${s.notchStyle === "glass" ? (glassOn ? " glass" : " glass glass-fallback") : ""}`} ref={cardRef}>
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
                setAskInput(e.target.value, e.target.selectionStart ?? e.target.value.length);
                e.target.style.height = "auto";
                e.target.style.height = e.target.scrollHeight + "px";
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  send();
                } else if (e.ctrlKey && e.key.toLowerCase() === "z") {
                  e.preventDefault();
                  undoAsk(e.shiftKey);
                } else if (e.ctrlKey && e.key.toLowerCase() === "y") {
                  e.preventDefault();
                  undoAsk(true);
                }
              }}
            />
          ) : (
            <div className="grow" style={{ fontSize: 15, color: "var(--dim)" }}>
              Translate to{" "}
              <DropSelect aria-label="Translate into" style={{ width: 150, display: "inline-block", verticalAlign: "middle" }} value={s.translateTarget} onChange={(v) => { trGen.current++; patch({ translateTarget: v }); }}>
                {LANGUAGES.map((l) => <option key={l}>{l}</option>)}
              </DropSelect>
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
            <span key={qr.value} className="quick-val tnum">{qr.value}</span>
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
              {chip("Enter", qr && qrFor === input.trim() ? "copy result" : "send", send)}
              {chip("Shift+Enter", "new line", insertNewline)}
              {chip("Tab", "translate", () => setMode("translate"))}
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
              {chip("Enter", "translate", runTranslate)}
              {chip("Ctrl+Z", "undo", () => undo(false))}{chip("Ctrl+Shift+Z", "redo", () => undo(true))}
              {chip("Tab", "ask", () => setMode("ask"))}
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
          {chip("Esc", "close", hide)}
        </div>
      </div>
     </div>
    </div>
  );
}
