// Clipboard Transforms: offline one-click cleanups for copied text.
// Pure classifier, capped input, at most three chips per item.

export type Transform = { id: string; label: string; output: string; swatch?: string };

const TRACKING = /^(utm_|fbclid$|gclid$|dclid$|msclkid$|mc_cid$|mc_eid$|igshid$|si$|feature$|ref_src$|_hsenc$|_hsmi$)/;

export function cleanUrl(raw: string): string | null {
  try {
    const u = new URL(raw.trim());
    if (!/^https?:$/.test(u.protocol)) return null;
    let removed = false;
    for (const key of [...u.searchParams.keys()]) {
      if (TRACKING.test(key)) { u.searchParams.delete(key); removed = true; }
    }
    return removed ? u.toString() : null;
  } catch {
    return null;
  }
}

function colorTransforms(text: string): Transform[] {
  const m = text.trim().match(/^#([0-9a-f]{6})$/i);
  if (!m) return [];
  const n = parseInt(m[1], 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  const mx = Math.max(r, g, b) / 255, mn = Math.min(r, g, b) / 255;
  const l = (mx + mn) / 2;
  const d = mx - mn;
  const s = d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1));
  let h = 0;
  if (d !== 0) {
    const [rr, gg, bb] = [r / 255, g / 255, b / 255];
    if (mx === rr) h = ((gg - bb) / d) % 6;
    else if (mx === gg) h = (bb - rr) / d + 2;
    else h = (rr - gg) / d + 4;
    h = Math.round(h * 60);
    if (h < 0) h += 360;
  }
  const hex = `#${m[1].toUpperCase()}`;
  return [
    { id: "rgb", label: `RGB ${r}, ${g}, ${b}`, output: `rgb(${r}, ${g}, ${b})`, swatch: hex },
    { id: "hsl", label: `HSL ${h}, ${Math.round(s * 100)}%, ${Math.round(l * 100)}%`, output: `hsl(${h}, ${Math.round(s * 100)}%, ${Math.round(l * 100)}%)`, swatch: hex },
  ];
}

export function transformsFor(text: string): Transform[] {
  if (!text || text.length > 256_000) return [];
  const trimmed = text.trim();
  const out: Transform[] = [];

  const cleaned = cleanUrl(trimmed);
  if (cleaned) out.push({ id: "clean-url", label: "Clean URL", output: cleaned });

  if (/^[{[]/.test(trimmed)) {
    try {
      const parsed = JSON.parse(trimmed) as unknown;
      out.push({ id: "json-pretty", label: "JSON pretty", output: JSON.stringify(parsed, null, 2) });
      out.push({ id: "json-min", label: "JSON minify", output: JSON.stringify(parsed) });
    } catch {
      out.push({ id: "json-invalid", label: "Invalid JSON", output: text });
    }
  }

  out.push(...colorTransforms(trimmed));

  if (/^\d{10}(\d{3})?$/.test(trimmed)) {
    const ms = trimmed.length === 10 ? Number(trimmed) * 1000 : Number(trimmed);
    const year = new Date(ms).getUTCFullYear();
    if (year >= 2000 && year <= 2100) {
      out.push({ id: "timestamp", label: "As date", output: new Date(ms).toISOString() });
    }
  }

  if (out.length === 0 && trimmed.length > 0 && trimmed.length <= 2000) {
    const collapsed = trimmed.replace(/[ \t]+/g, " ").replace(/\n{3,}/g, "\n\n");
    if (collapsed !== text) out.push({ id: "tidy", label: "Tidy text", output: collapsed });
    if (/[a-z]/.test(trimmed) && trimmed === trimmed.toLowerCase())
      out.push({ id: "upper", label: "UPPERCASE", output: trimmed.toUpperCase() });
    else if (/[A-Z]/.test(trimmed) && trimmed === trimmed.toUpperCase())
      out.push({ id: "lower", label: "lowercase", output: trimmed.toLowerCase() });
  }

  return out.slice(0, 3);
}
