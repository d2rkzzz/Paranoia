// Quick math ("12*(3+4)=") and currency ("100usd to idr =") for the Ask bar.
import { cached, getJson } from "./net";

type Tok = { k: "n"; v: number } | { k: "op"; v: string } | { k: "(" } | { k: ")" } | { k: "fn"; v: string };

const FUNCS: Record<string, (x: number) => number> = {
  sqrt: Math.sqrt,
  abs: Math.abs,
  sin: (x) => Math.sin((x * Math.PI) / 180),
  cos: (x) => Math.cos((x * Math.PI) / 180),
  tan: (x) => Math.tan((x * Math.PI) / 180),
  ln: Math.log,
  log: Math.log10,
  round: Math.round,
  floor: Math.floor,
  ceil: Math.ceil,
};

function tokenize(src: string): Tok[] | null {
  const s = src.replace(/×/g, "*").replace(/÷/g, "/").replace(/,/g, "").replace(/\s+/g, "").toLowerCase();
  const out: Tok[] = [];
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    const num = s.slice(i).match(/^(\d+\.?\d*|\.\d+)(e[+-]?\d+)?/);
    if (num) {
      out.push({ k: "n", v: parseFloat(num[0]) });
      i += num[0].length;
      if (s[i] === "k" && !/[a-z]/.test(s[i + 1] ?? "")) { (out[out.length - 1] as { v: number }).v *= 1e3; i++; }
      continue;
    }
    const word = s.slice(i).match(/^[a-z]+/);
    if (word) {
      const w = word[0];
      if (w === "pi") out.push({ k: "n", v: Math.PI });
      else if (w === "e") out.push({ k: "n", v: Math.E });
      else if (FUNCS[w]) out.push({ k: "fn", v: w });
      else if (w === "x") out.push({ k: "op", v: "*" });
      else return null;
      i += w.length;
      continue;
    }
    if ("+-*/^%".includes(c)) out.push({ k: "op", v: c });
    else if (c === "(") out.push({ k: "(" });
    else if (c === ")") out.push({ k: ")" });
    else return null;
    i++;
  }
  return out;
}

/** Recursive-descent evaluator. Never uses eval(). */
export function evaluate(src: string): number | null {
  const maybe = tokenize(src);
  if (!maybe || !maybe.length) return null;
  const toks: Tok[] = maybe;
  let p = 0;
  let lastPercent = false;
  const peek = () => toks[p];
  const isOp = (v: string) => peek()?.k === "op" && (peek() as { v: string }).v === v;

  function primary(): number {
    const t = peek();
    if (!t) throw 0;
    if (t.k === "op" && (t.v === "-" || t.v === "+")) {
      p++;
      const v = power();
      return t.v === "-" ? -v : v;
    }
    if (t.k === "n") {
      p++;
      return t.v;
    }
    if (t.k === "fn") {
      p++;
      const arg = primary();
      return FUNCS[t.v](arg);
    }
    if (t.k === "(") {
      p++;
      const v = expr();
      if (peek()?.k !== ")") throw 0; // unclosed paren is not a result
      p++;
      return v;
    }
    throw 0;
  }
  function postfix(): number {
    let v = primary();
    // "50%" alone means 0.5; "200 + 10%" is handled in expr().
    while (isOp("%") && (!toks[p + 1] || toks[p + 1].k === "op" || toks[p + 1].k === ")")) {
      p++;
      v = v / 100;
      lastPercent = true;
    }
    return v;
  }
  function power(): number {
    const b = postfix();
    if (isOp("^")) {
      p++;
      lastPercent = false;
      return Math.pow(b, power());
    }
    return b;
  }
  function term(): number {
    let v = power();
    for (;;) {
      if (isOp("*")) { p++; v *= power(); }
      else if (isOp("/")) { p++; v /= power(); }
      else if (isOp("%")) { p++; lastPercent = false; v %= power(); }
      else if (peek()?.k === "(" || peek()?.k === "fn") v *= power();
      else return v;
    }
  }
  function expr(): number {
    let v = term();
    for (;;) {
      if (isOp("+") || isOp("-")) {
        const sign = isOp("+") ? 1 : -1;
        p++;
        lastPercent = false;
        let r = term();
        // "200 + 10%" means 200 + 20, also through "(10%)" and "10%*2".
        if (lastPercent) r = v * r;
        lastPercent = false;
        v += sign * r;
      } else return v;
    }
  }
  try {
    const v = expr();
    if (p !== toks.length || !isFinite(v)) return null;
    return v;
  } catch {
    return null;
  }
}

export function fmtNum(v: number, maxFrac = 10) {
  if (Math.abs(v) >= 1e15 || (Math.abs(v) < 1e-6 && v !== 0)) return v.toExponential(6);
  return v.toLocaleString("en-US", { maximumFractionDigits: maxFrac });
}

// ---------------------------------------------------------------- currency

const ALIASES: Record<string, string> = {
  $: "USD", dollar: "USD", dollars: "USD", usd: "USD", "€": "EUR", euro: "EUR", euros: "EUR",
  "£": "GBP", pound: "GBP", pounds: "GBP", "¥": "JPY", yen: "JPY", rp: "IDR", rupiah: "IDR",
  rupee: "INR", rupees: "INR", ringgit: "MYR", rm: "MYR", baht: "THB", won: "KRW", yuan: "CNY", rmb: "CNY",
  riyal: "SAR", dirham: "AED", lira: "TRY", franc: "CHF", peso: "PHP",
};

const CUR_RE = /^\s*([\d.,]+\s*k?)\s*([a-z$€£¥]{1,8})\s*(?:to|in|=>|->|into)\s*([a-z$€£¥]{1,8})\s*=?\s*$/i;

function code(x: string) {
  const l = x.toLowerCase();
  return ALIASES[l] ?? x.toUpperCase();
}

type Rates = { base_code: string; rates: Record<string, number>; time_last_update_utc?: string };

export async function rates(): Promise<Rates> {
  return cached("fx-usd", 6 * 3600_000, () => getJson<Rates>("https://open.er-api.com/v6/latest/USD"));
}

export type QuickResult = { kind: "math" | "fx"; text: string; value: string; note?: string } | null;

/** Returns null if the input is not a calculation. */
export async function quick(input: string): Promise<QuickResult> {
  const s = input.trim();
  const fx = s.match(CUR_RE);
  const knownCur = (x: string) => x.toLowerCase() in ALIASES || /^[a-z]{3}$/i.test(x);
  if (fx && knownCur(fx[2]) && knownCur(fx[3])) {
    const amt = parseFloat(fx[1].replace(/,/g, "").replace(/k$/i, "")) * (/k\s*$/i.test(fx[1]) ? 1000 : 1);
    const from = code(fx[2]);
    const to = code(fx[3]);
    const r = await rates();
    const a = r.rates[from];
    const b = r.rates[to];
    if (!a || !b || !isFinite(amt)) return null;
    const v = (amt / a) * b;
    return {
      kind: "fx",
      text: `${fmtNum(amt)} ${from} =`,
      value: `${fmtNum(v, v < 1 ? 6 : 2)} ${to}`,
      note: `1 ${from} = ${fmtNum(b / a, 6)} ${to}${r.time_last_update_utc ? ` · rates ${new Date(r.time_last_update_utc).toLocaleDateString()}` : ""}`,
    };
  }
  if (!s.endsWith("=")) return null;
  const body = s.slice(0, -1);
  if (!/\d/.test(body)) return null;
  const v = evaluate(body);
  return v === null ? null : { kind: "math", text: body.trim() + " =", value: fmtNum(v) };
}
