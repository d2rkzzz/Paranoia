import { Children, isValidElement, useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";

type Opt = { value: string; label: string; disabled?: boolean };

/** Settings dropdown that morphs out of its own button (transitions.dev
 *  menu-dropdown: origin-aware scale + fade, close faster than open).
 *  Native <select> popups cannot be animated, so the options are read
 *  from the same <option> children a select would take. */
export function DropSelect({
  value,
  onChange,
  onFocus,
  disabled,
  style,
  children,
  "aria-label": ariaLabel,
}: {
  value: string | number;
  onChange: (v: string) => void;
  onFocus?: () => void;
  disabled?: boolean;
  style?: React.CSSProperties;
  children: React.ReactNode;
  "aria-label"?: string;
}) {
  const opts: Opt[] = [];
  Children.forEach(children, (c) => {
    if (!isValidElement(c)) return;
    const p = c.props as { value?: string | number; children?: React.ReactNode; disabled?: boolean };
    const label = String(p.children ?? p.value ?? "");
    opts.push({ value: String(p.value ?? label), label, disabled: p.disabled });
  });
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [hi, setHi] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const timer = useRef(0);
  const cur = opts.find((o) => o.value === String(value)) ?? opts[0];

  const close = () => {
    if (!open) return;
    setOpen(false);
    setClosing(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setClosing(false), 160);
  };
  const toggle = () => {
    if (disabled) return;
    if (open) return close();
    onFocus?.();
    setHi(Math.max(0, opts.findIndex((o) => o.value === String(value))));
    setClosing(false);
    setOpen(true);
  };
  const pick = (o: Opt) => {
    if (o.disabled) return;
    onChange(o.value);
    close();
  };

  useEffect(() => () => window.clearTimeout(timer.current), []);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) close();
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  useEffect(() => {
    listRef.current?.children[hi]?.scrollIntoView({ block: "nearest" });
  }, [hi, open]);

  const onKey = (e: React.KeyboardEvent) => {
    if (!open) {
      if (["ArrowDown", "ArrowUp", "Enter", " "].includes(e.key)) { e.preventDefault(); toggle(); }
      return;
    }
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); }
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const d = e.key === "ArrowDown" ? 1 : -1;
      let n = hi;
      do { n = (n + d + opts.length) % opts.length; } while (opts[n]?.disabled && n !== hi);
      setHi(n);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (opts[hi]) pick(opts[hi]);
    } else if (e.key === "Tab") close();
  };

  return (
    <div className="drop-wrap" ref={rootRef} style={style}>
      <button
        type="button"
        className={`field drop-btn${open ? " open" : ""}`}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={ariaLabel}
        disabled={disabled}
        onClick={toggle}
        onKeyDown={onKey}
      >
        <span className="ellipsis">{cur?.label ?? ""}</span>
        <span className="drop-chev"><Icon name="chevR" size={13} /></span>
      </button>
      {(open || closing) && (
        <div
          ref={listRef}
          role="listbox"
          aria-label={ariaLabel}
          className={`drop-menu${open ? " is-open" : " is-closing"}`}
        >
          {opts.map((o, i) => (
            <button
              key={`${o.value}-${i}`}
              type="button"
              role="option"
              aria-selected={o.value === String(value)}
              disabled={o.disabled}
              className={`drop-item${o.value === String(value) ? " on" : ""}${i === hi ? " hi" : ""}`}
              onMouseEnter={() => setHi(i)}
              onClick={() => pick(o)}
            >
              <span className="ellipsis">{o.label}</span>
              {o.value === String(value) && <Icon name="check" size={12} />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
