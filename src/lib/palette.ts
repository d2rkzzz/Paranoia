// Album-art living palette: one vibrant accent per track, sampled once
// per cover change. Near-black/white/gray pixels are discarded so dull
// art falls back instead of washing the pill out to mud.

export const PALETTE_FALLBACK = "rgb(139, 92, 246)";

/** Pick an accent from RGBA pixel data (any size). Returns an rgb()
 *  string with lightness clamped so it stays readable on the dark pill. */
export function pickAccent(data: ArrayLike<number>): string {
  // Hue buckets of 30 degrees; each keeps a vividness-weighted average.
  const buckets = Array.from({ length: 12 }, () => ({ r: 0, g: 0, b: 0, w: 0 }));
  for (let i = 0; i + 2 < data.length; i += 4) {
    const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
    const mx = Math.max(r, g, b), mn = Math.min(r, g, b);
    const sat = mx === 0 ? 0 : (mx - mn) / mx;
    if (mx < 40 || mn > 225 || sat < 0.25) continue;
    let h: number;
    const d = mx - mn;
    if (mx === r) h = ((g - b) / d) % 6;
    else if (mx === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h = h * 60;
    if (h < 0) h += 360;
    const bucket = buckets[Math.floor(h / 30) % 12];
    const w = sat * (mx / 255);
    bucket.r += r * w; bucket.g += g * w; bucket.b += b * w; bucket.w += w;
  }
  const best = buckets.reduce((a, b) => (b.w > a.w ? b : a));
  if (best.w === 0) return PALETTE_FALLBACK;
  let [r, g, b] = [best.r / best.w, best.g / best.w, best.b / best.w];
  // Contrast clamp: lift very dark accents toward white, cap near-white.
  const lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
  if (lum < 0.32) {
    const k = (0.32 - lum) / (1 - lum);
    r += (255 - r) * k; g += (255 - g) * k; b += (255 - b) * k;
  } else if (lum > 0.82) {
    const k = 0.82 / lum;
    r *= k; g *= k; b *= k;
  }
  return `rgb(${Math.round(r)}, ${Math.round(g)}, ${Math.round(b)})`;
}
