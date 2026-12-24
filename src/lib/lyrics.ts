// Synced lyrics from LRCLIB (free, no key).
import { getJson } from "./net";
import { CURRENT_VERSION } from "./update";

export type LyricLine = { t: number; text: string };
export type Lyrics = { synced: LyricLine[]; plain: string; instrumental: boolean } | null;

type LrcRecord = {
  trackName?: string;
  artistName?: string;
  duration?: number;
  instrumental?: boolean;
  plainLyrics?: string | null;
  syncedLyrics?: string | null;
};

const mem = new Map<string, { at: number; v: Lyrics }>();
const inflight = new Map<string, Promise<Lyrics>>();
/** A miss (offline / not found) is retried after this, not cached forever. */
export const LYRICS_MISS_TTL = 10 * 60_000;
export const lyricsKey = (artist: string, title: string, album: string, duration: number) =>
  `${artist.toLowerCase()}|${title.toLowerCase()}|${album.trim().toLowerCase()}|${Math.round(duration)}`;
export const lyricsFresh = (hit: { at: number; v: Lyrics } | undefined, now = Date.now()) =>
  !!hit && (hit.v !== null || now - hit.at < LYRICS_MISS_TTL);
const UA = { "Lrclib-Client": `Paranoia ${CURRENT_VERSION}` };

export function parseLrc(lrc: string): LyricLine[] {
  const out: LyricLine[] = [];
  for (const raw of lrc.split(/\r?\n/)) {
    const tags = [...raw.matchAll(/\[(\d{1,3}):(\d{1,2}(?:[.:]\d{1,3})?)\]/g)];
    if (!tags.length) continue;
    const text = raw.replace(/\[[^\]]*\]/g, "").trim();
    for (const m of tags) {
      const sec = parseInt(m[1], 10) * 60 + parseFloat(m[2].replace(":", "."));
      out.push({ t: sec, text });
    }
  }
  return out.sort((a, b) => a.t - b.t);
}

function toLyrics(r: LrcRecord): Lyrics {
  return {
    synced: r.syncedLyrics ? parseLrc(r.syncedLyrics) : [],
    plain: r.plainLyrics ?? "",
    instrumental: !!r.instrumental,
  };
}

/** Clean up titles from YouTube and friends: "Artist - Song (Official Video)" -> "Song". */
export function cleanTitle(title: string, artist: string) {
  let t = title
    .replace(/\s*[([](official|lyrics?|lyric video|audio|video|music video|mv|hd|4k|visualizer|remaster(ed)?[^)\]]*)[^)\]]*[)\]]/gi, "")
    .replace(/\s*\|.*$/, "")
    .trim();
  let a = artist.replace(/\s*-\s*Topic$/i, "").replace(/VEVO$/i, "").trim();
  const dash = t.match(/^(.+?)\s+[-–—]\s+(.+)$/);
  if (dash && (!a || dash[1].toLowerCase().includes(a.toLowerCase()) || a.toLowerCase().includes(dash[1].toLowerCase()) || /^(youtube|chrome|edge)$/i.test(a))) {
    a = dash[1].trim();
    t = dash[2].trim();
  }
  t = t.replace(/\s*\(?(feat\.?|ft\.?)\s[^)]*\)?$/i, "").trim();
  return { title: t, artist: a };
}

export function fetchLyrics(title: string, artist: string, album: string, duration: number): Promise<Lyrics> {
  const c = cleanTitle(title, artist);
  const key = lyricsKey(c.artist, c.title, album, duration);
  const hit = mem.get(key);
  if (lyricsFresh(hit)) return Promise.resolve(hit!.v);
  const pending = inflight.get(key);
  if (pending) return pending;
  const load = (async (): Promise<Lyrics> => {
    let result: Lyrics = null;
    try {
      const p = new URLSearchParams({ track_name: c.title, artist_name: c.artist });
      if (album) p.set("album_name", album);
      if (duration > 0) p.set("duration", String(Math.round(duration)));
      const r = await getJson<LrcRecord>(`https://lrclib.net/api/get?${p}`, { headers: UA });
      result = toLyrics(r);
    } catch {
      /* not an exact match: fall back to search */
    }
    // An instrumental exact match is an answer, not a miss: do not let the
    // search fallback replace it with another track's lyrics.
    if (!result?.instrumental && (!result || (!result.synced.length && !result.plain))) {
      try {
        const p = new URLSearchParams({ track_name: c.title });
        if (c.artist) p.set("artist_name", c.artist);
        const list = await getJson<LrcRecord[]>(`https://lrclib.net/api/search?${p}`, { headers: UA });
        const scored = list
          .filter((x) => x.syncedLyrics || x.plainLyrics)
          .map((x) => ({ x, d: duration > 0 && x.duration ? Math.abs(x.duration - duration) : 0 }))
          .filter((s) => duration <= 0 || s.d < 8)
          .sort((a, b) => Number(!!b.x.syncedLyrics) - Number(!!a.x.syncedLyrics) || a.d - b.d);
        if (scored[0]) result = toLyrics(scored[0].x);
        else if (result && !result.instrumental) result = null; // empty record = a miss, TTL applies
      } catch {
        if (result && !result.instrumental) result = null;
      }
    }
    if (mem.size >= 100) mem.delete(mem.keys().next().value!);
    mem.set(key, { at: Date.now(), v: result });
    return result;
  })();
  inflight.set(key, load);
  void load.finally(() => {
    if (inflight.get(key) === load) inflight.delete(key);
  });
  return load;
}

export function lineAt(lines: LyricLine[], pos: number) {
  let lo = 0,
    hi = lines.length - 1,
    idx = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (lines[mid].t <= pos + 0.25) {
      idx = mid;
      lo = mid + 1;
    } else hi = mid - 1;
  }
  return idx;
}

// Shared lyrics state for the panel and the collapsed pill, so a line keeps
// showing in the pill after the pointer leaves the notch.
import { useEffect, useMemo, useState } from "react";
import type { Media } from "./hooks";

export function useLyrics(media: Media, position: number, enabled: boolean) {
  const [ly, setLy] = useState<Lyrics | undefined>(undefined);
  useEffect(() => {
    if (!enabled || !media.has || media.titleFallback) { setLy(undefined); return; }
    let alive = true;
    setLy(undefined);
    const started = Date.now();
    const t = setTimeout(() => {
      fetchLyrics(media.title, media.artist, media.album, media.duration)
        .then(async (r) => {
          // Skeleton stays up at least 800ms: a cached/fast reply used to
          // flash past it, so it read as "no skeleton at all".
          const wait = 800 - (Date.now() - started);
          if (wait > 0) await new Promise((res) => setTimeout(res, wait));
          if (alive) setLy(r);
        })
        .catch(() => alive && setLy(null));
    }, 300);
    return () => {
      alive = false;
      clearTimeout(t);
    };
  }, [enabled, media.has, media.title, media.artist, media.album, Math.round(media.duration / 5)]); // eslint-disable-line react-hooks/exhaustive-deps
  const idx = useMemo(() => (ly?.synced.length ? lineAt(ly.synced, position) : -1), [ly, position]);
  const current = idx >= 0 ? ly?.synced[idx]?.text || "♪" : "";
  return { ly, idx, current };
}
