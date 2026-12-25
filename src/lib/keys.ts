// Pure guard for panel keyboard shortcuts (1-9 tabs, Space play/pause).
// DOM classification happens in the caller; this decides only.
export type KeyTarget = "field" | "interactive" | "scroll" | "plain";
export type KeyAction = { type: "tab"; index: number } | { type: "space" } | null;

export function keyAction(e: {
  key: string;
  ctrl: boolean;
  alt: boolean;
  meta: boolean;
  composing: boolean;
  repeat: boolean;
  target: KeyTarget;
  tabCount: number;
}): KeyAction {
  if (e.ctrl || e.alt || e.meta || e.composing || e.repeat) return null;
  if (e.target === "field") return null;
  if (/^[1-9]$/.test(e.key)) {
    const index = Number(e.key) - 1;
    return index < e.tabCount ? { type: "tab", index } : null;
  }
  if (e.key === " ") {
    // Space belongs to focused controls and scroll areas first.
    return e.target === "plain" ? { type: "space" } : null;
  }
  return null;
}

// Ask/Translate mode switch. Plain Tab and Shift+Tab stay standard focus
// navigation, so only Ctrl+Tab switches (Shift reverses). IME composition
// owns Tab while composing, and Alt/Meta+Tab belong to the OS.
export function askModeDir(e: {
  key: string;
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  meta: boolean;
  composing: boolean;
  repeat: boolean;
}): 1 | -1 | null {
  if (e.key !== "Tab" || !e.ctrl || e.alt || e.meta || e.composing || e.repeat) return null;
  return e.shift ? -1 : 1;
}
