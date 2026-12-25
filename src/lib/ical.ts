// Read-only calendar through a secret/public iCal address.
// Minimal iCalendar parser: VEVENT with DTSTART/DTEND/DURATION/SUMMARY/
// LOCATION, TZID, all-day events, RRULE (DAILY/WEEKLY/MONTHLY/YEARLY with
// INTERVAL, COUNT, UNTIL, BYDAY, BYMONTH, BYMONTHDAY, BYSETPOS, WKST),
// EXDATE and RECURRENCE-ID overrides.
import { getText } from "./net";
import { extractJoinUrl } from "./meeting";

export type CalEvent = { id: string; title: string; start: Date; end: Date; allDay: boolean; location?: string; joinUrl?: string; source: string };

type Prop = { name: string; params: Record<string, string>; value: string };
/** Wall-clock fields as written in the file, before any zone conversion. */
type Wall = { y: number; mo: number; d: number; h: number; mi: number; s: number };
type Parsed = { date: Date; allDay: boolean; wall: Wall; tz: string | null };

function unfold(text: string) {
  return text.replace(/\r?\n[ \t]/g, "");
}

/** Split on a separator that is not inside double quotes. */
function splitQuoted(v: string, sep: string) {
  const out: string[] = [];
  let cur = "";
  let quoted = false;
  for (const ch of v) {
    if (ch === '"') quoted = !quoted;
    if (ch === sep && !quoted) {
      out.push(cur);
      cur = "";
    } else cur += ch;
  }
  out.push(cur);
  return out;
}

function parseProp(line: string): Prop | null {
  const idx = line.search(/:(?=(?:[^"]*"[^"]*")*[^"]*$)/);
  if (idx < 0) return null;
  const [name, ...ps] = splitQuoted(line.slice(0, idx), ";");
  const params: Record<string, string> = {};
  for (const p of ps) {
    const eq = p.indexOf("=");
    if (eq > 0) params[p.slice(0, eq).toUpperCase()] = p.slice(eq + 1).replace(/^"|"$/g, "");
  }
  return { name: name.toUpperCase(), params, value: line.slice(idx + 1) };
}

function unescape(v: string) {
  return v.replace(/\\([\\,;nN])/g, (_, c: string) => (c === "n" || c === "N" ? "\n" : c));
}

// Outlook/Exchange writes Windows zone names instead of IANA ids.
const WINDOWS_TZ: Record<string, string> = {
  "UTC": "UTC", "GMT Standard Time": "Europe/London", "Greenwich Standard Time": "Atlantic/Reykjavik",
  "W. Europe Standard Time": "Europe/Berlin", "Central Europe Standard Time": "Europe/Budapest",
  "Central European Standard Time": "Europe/Warsaw", "Romance Standard Time": "Europe/Paris",
  "E. Europe Standard Time": "Europe/Chisinau", "FLE Standard Time": "Europe/Kiev",
  "GTB Standard Time": "Europe/Bucharest", "Turkey Standard Time": "Europe/Istanbul",
  "Israel Standard Time": "Asia/Jerusalem", "Arabic Standard Time": "Asia/Baghdad",
  "Arab Standard Time": "Asia/Riyadh", "Arabian Standard Time": "Asia/Dubai",
  "Iran Standard Time": "Asia/Tehran", "Afghanistan Standard Time": "Asia/Kabul",
  "Pakistan Standard Time": "Asia/Karachi", "India Standard Time": "Asia/Kolkata",
  "Bangladesh Standard Time": "Asia/Dhaka", "SE Asia Standard Time": "Asia/Bangkok",
  "China Standard Time": "Asia/Shanghai", "Singapore Standard Time": "Asia/Singapore",
  "Taipei Standard Time": "Asia/Taipei", "Tokyo Standard Time": "Asia/Tokyo",
  "Korea Standard Time": "Asia/Seoul", "AUS Eastern Standard Time": "Australia/Sydney",
  "AUS Central Standard Time": "Australia/Adelaide", "W. Australia Standard Time": "Australia/Perth",
  "New Zealand Standard Time": "Pacific/Auckland", "Hawaiian Standard Time": "Pacific/Honolulu",
  "Alaskan Standard Time": "America/Anchorage", "Pacific Standard Time": "America/Los_Angeles",
  "Mountain Standard Time": "America/Denver", "US Mountain Standard Time": "America/Phoenix",
  "Central Standard Time": "America/Chicago", "Canada Central Standard Time": "America/Regina",
  "Eastern Standard Time": "America/New_York", "US Eastern Standard Time": "America/Indianapolis",
  "Atlantic Standard Time": "America/Halifax", "SA Pacific Standard Time": "America/Bogota",
  "SA Eastern Standard Time": "America/Cayenne", "E. South America Standard Time": "America/Sao_Paulo",
  "Argentina Standard Time": "America/Buenos_Aires", "Morocco Standard Time": "Africa/Casablanca",
  "South Africa Standard Time": "Africa/Johannesburg", "Egypt Standard Time": "Africa/Cairo",
  "Russian Standard Time": "Europe/Moscow", "Kaliningrad Standard Time": "Europe/Kaliningrad",
};

const formatters = new Map<string, Intl.DateTimeFormat>();
function formatter(tz: string) {
  let f = formatters.get(tz);
  if (!f) {
    f = new Intl.DateTimeFormat("en-US", {
      timeZone: tz, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit",
    });
    formatters.set(tz, f);
  }
  return f;
}

/** Offset (minutes) of an IANA zone at a given UTC instant. */
export function zoneOffset(tz: string, utcMs: number) {
  try {
    const parts = Object.fromEntries(formatter(WINDOWS_TZ[tz] ?? tz).formatToParts(new Date(utcMs)).map((p) => [p.type, p.value]));
    const asUtc = Date.UTC(+parts.year, +parts.month - 1, +parts.day, +parts.hour, +parts.minute, +parts.second);
    return (asUtc - utcMs) / 60000;
  } catch {
    return -new Date(utcMs).getTimezoneOffset();
  }
}

/** Epoch ms for a wall time. tz null = floating local time, "UTC" = Zulu. */
function wallMs(w: Wall, tz: string | null, allDay: boolean): number {
  if (allDay) return new Date(w.y, w.mo - 1, w.d).getTime();
  if (tz === "UTC") return Date.UTC(w.y, w.mo - 1, w.d, w.h, w.mi, w.s);
  if (!tz) return new Date(w.y, w.mo - 1, w.d, w.h, w.mi, w.s).getTime();
  const guess = Date.UTC(w.y, w.mo - 1, w.d, w.h, w.mi, w.s);
  let off = zoneOffset(tz, guess);
  off = zoneOffset(tz, guess - off * 60000);
  return guess - off * 60000;
}

function parseDate(p: Prop): Parsed | null {
  const m = p.value.trim().match(/^(\d{4})(\d{2})(\d{2})(?:T(\d{2})(\d{2})(\d{2})(Z)?)?$/);
  if (!m) return null;
  const [, y, mo, d, h, mi, s, z] = m;
  const wall: Wall = { y: +y, mo: +mo, d: +d, h: +(h ?? 0), mi: +(mi ?? 0), s: +(s ?? 0) };
  const allDay = !h || p.params.VALUE === "DATE";
  const tz = allDay ? null : z ? "UTC" : p.params.TZID ? WINDOWS_TZ[p.params.TZID] ?? p.params.TZID : null;
  return { date: new Date(wallMs(wall, tz, allDay)), allDay, wall, tz };
}

/** RFC 5545 DURATION (P1W, P2DT3H30M, PT45M...) in ms, or null. */
function parseDuration(v: string): number | null {
  const m = v.trim().match(/^([+-])?P(?:(\d+)W|(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?)$/);
  if (!m || m.slice(2).every((x) => x === undefined)) return null;
  const ms = ((+(m[2] ?? 0) * 7 + +(m[3] ?? 0)) * 86400 + +(m[4] ?? 0) * 3600 + +(m[5] ?? 0) * 60 + +(m[6] ?? 0)) * 1000;
  return m[1] === "-" ? -ms : ms;
}

const DAYS = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
const DAY_MS = 86400000;
/** Day number (UTC-carried) for wall-date arithmetic without zone noise. */
const dayNum = (y: number, mo: number, d: number) => Date.UTC(y, mo - 1, d) / DAY_MS;
const fromDayNum = (n: number) => {
  const t = new Date(n * DAY_MS);
  return { y: t.getUTCFullYear(), mo: t.getUTCMonth() + 1, d: t.getUTCDate(), wd: t.getUTCDay() };
};
const daysInMonth = (y: number, mo: number) => new Date(Date.UTC(y, mo, 0)).getUTCDate();

/**
 * Expand an RRULE in the event's own wall clock, so a 09:00 New York series
 * stays 09:00 New York across DST. Returns occurrence start epoch ms.
 */
function expand(start: Parsed, rrule: string, rangeStart: number, rangeEnd: number, exdates: Set<number>, futureCutoff: number): number[] {
  const r: Record<string, string> = {};
  for (const part of rrule.split(";")) {
    const eq = part.indexOf("=");
    if (eq > 0) r[part.slice(0, eq).toUpperCase()] = part.slice(eq + 1);
  }
  const freq = r.FREQ;
  if (!["DAILY", "WEEKLY", "MONTHLY", "YEARLY"].includes(freq)) return [];
  const intervalRaw = parseInt(r.INTERVAL ?? "1", 10);
  const interval = Number.isFinite(intervalRaw) && intervalRaw >= 1 ? intervalRaw : 1;
  const countRaw = r.COUNT ? parseInt(r.COUNT, 10) : Infinity;
  const count = Number.isFinite(countRaw) && countRaw >= 0 ? countRaw : Infinity;
  let until = Infinity;
  if (r.UNTIL) {
    const u = parseDate({ name: "", params: {}, value: r.UNTIL });
    if (!u) return [];
    // Date-only UNTIL covers that whole day in the event's zone.
    until = u.allDay && !start.allDay
      ? wallMs({ ...u.wall, h: 23, mi: 59, s: 59 }, start.tz, false) + 999
      : u.tz || start.allDay ? u.date.getTime() : wallMs(u.wall, start.tz, false);
  }
  const byday = (r.BYDAY ?? "").split(",").filter(Boolean).map((t) => {
    const m = t.trim().match(/^([+-]?\d+)?([A-Z]{2})$/);
    return m && DAYS.includes(m[2]) ? { ord: m[1] ? parseInt(m[1], 10) : 0, wd: DAYS.indexOf(m[2]) } : null;
  }).filter((x): x is { ord: number; wd: number } => !!x);
  const bymonth = (r.BYMONTH ?? "").split(",").map(Number).filter((n) => n >= 1 && n <= 12);
  const bymonthday = (r.BYMONTHDAY ?? "").split(",").map(Number).filter((n) => n !== 0 && Math.abs(n) <= 31);
  const bysetpos = (r.BYSETPOS ?? "").split(",").map(Number).filter((n) => n !== 0);
  const wkst = Math.max(0, DAYS.indexOf(r.WKST ?? "MO"));

  const sw = start.wall;
  const startDay = dayNum(sw.y, sw.mo, sw.d);
  const startMs = start.date.getTime();
  const out: number[] = [];
  let n = 0;
  let done = false;
  const emit = (day: number) => {
    const { y, mo, d } = fromDayNum(day);
    const ms = wallMs({ y, mo, d, h: sw.h, mi: sw.mi, s: sw.s }, start.tz, start.allDay);
    if (ms < startMs) return;
    if (ms > until || n >= count) { done = true; return; }
    n++;
    if (ms >= futureCutoff) { done = true; return; }
    if (!exdates.has(ms) && ms >= rangeStart && ms <= rangeEnd) out.push(ms);
  };
  const monthDays = (y: number, mo: number): number[] => {
    const dim = daysInMonth(y, mo);
    const days = new Set<number>();
    if (!byday.length && !bymonthday.length) {
      if (sw.d <= dim) days.add(dayNum(y, mo, sw.d));
    }
    for (const md of bymonthday) {
      const d = md > 0 ? md : dim + md + 1;
      if (d >= 1 && d <= dim) days.add(dayNum(y, mo, d));
    }
    for (const b of byday) {
      if (!b.ord) {
        for (let d = 1; d <= dim; d++) if (fromDayNum(dayNum(y, mo, d)).wd === b.wd) days.add(dayNum(y, mo, d));
      } else {
        const matches: number[] = [];
        for (let d = 1; d <= dim; d++) if (fromDayNum(dayNum(y, mo, d)).wd === b.wd) matches.push(dayNum(y, mo, d));
        const pick = b.ord > 0 ? matches[b.ord - 1] : matches[matches.length + b.ord];
        if (pick !== undefined) days.add(pick);
      }
    }
    return [...days].sort((a, b) => a - b);
  };
  const applySetPos = (days: number[]) =>
    bysetpos.length ? bysetpos.map((p) => (p > 0 ? days[p - 1] : days[days.length + p])).filter((d): d is number => d !== undefined).sort((a, b) => a - b) : days;
  const monthOk = (day: number) => {
    const { y, mo, d, wd } = fromDayNum(day);
    if (bymonth.length && !bymonth.includes(mo)) return false;
    if (bymonthday.length && !bymonthday.some((md) => (md > 0 ? md : daysInMonth(y, mo) + md + 1) === d)) return false;
    if (byday.length && freq !== "MONTHLY" && freq !== "YEARLY" && !byday.some((b) => b.wd === wd)) return false;
    return true;
  };

  // Fast-forward whole periods when COUNT does not force counting from DTSTART.
  let k = 0;
  if (!Number.isFinite(count)) {
    const rangeDay = Math.floor(rangeStart / DAY_MS) - 2;
    if (freq === "DAILY") k = Math.max(0, Math.floor((rangeDay - startDay) / interval) - 1);
    else if (freq === "WEEKLY") k = Math.max(0, Math.floor((rangeDay - startDay) / (7 * interval)) - 1);
    else if (freq === "MONTHLY") {
      const t = fromDayNum(rangeDay);
      k = Math.max(0, Math.floor(((t.y - sw.y) * 12 + t.mo - sw.mo) / interval) - 1);
    } else k = Math.max(0, Math.floor((fromDayNum(rangeDay).y - sw.y) / interval) - 1);
  }

  // 20000 periods covers a daily series counted from 1970; the old
  // 250000 cap let a hostile/broken RRULE freeze the UI for seconds.
  for (let guard = 0; guard < 20000 && !done; guard++, k++) {
    let days: number[] = [];
    let periodStart = Infinity;
    if (freq === "DAILY") {
      const day = startDay + k * interval;
      periodStart = day;
      if (monthOk(day)) days = [day];
    } else if (freq === "WEEKLY") {
      const first = startDay - ((fromDayNum(startDay).wd - wkst + 7) % 7) + k * 7 * interval;
      periodStart = first;
      const wds = byday.length ? [...new Set(byday.map((b) => b.wd))] : [fromDayNum(startDay).wd];
      days = wds.map((wd) => first + ((wd - wkst + 7) % 7)).filter(monthOk).sort((a, b) => a - b);
    } else if (freq === "MONTHLY") {
      const total = sw.y * 12 + (sw.mo - 1) + k * interval;
      const y = Math.floor(total / 12);
      const mo = (total % 12) + 1;
      periodStart = dayNum(y, mo, 1);
      if (!bymonth.length || bymonth.includes(mo)) days = monthDays(y, mo);
    } else {
      const y = sw.y + k * interval;
      periodStart = dayNum(y, 1, 1);
      if (!bymonth.length && byday.some((b) => b.ord) && !bymonthday.length) {
        // Ordinal BYDAY with no BYMONTH means nth weekday of the year.
        for (const b of byday) {
          if (!b.ord) continue;
          const matches: number[] = [];
          for (let day = dayNum(y, 1, 1); day <= dayNum(y, 12, 31); day++) if (fromDayNum(day).wd === b.wd) matches.push(day);
          const pick = b.ord > 0 ? matches[b.ord - 1] : matches[matches.length + b.ord];
          if (pick !== undefined) days.push(pick);
        }
        days.sort((a, b) => a - b);
      } else {
        const months = bymonth.length ? bymonth : bymonthday.length || byday.length ? [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12] : [sw.mo];
        for (const mo of months) days.push(...monthDays(y, mo));
        days = [...new Set(days)].sort((a, b) => a - b);
      }
    }
    // Period entirely past the visible range / UNTIL: nothing later can match.
    const periodMs = wallMs({ ...fromDayNum(periodStart), h: 0, mi: 0, s: 0 }, start.tz, start.allDay);
    if (periodMs > rangeEnd + 2 * DAY_MS || periodMs > until + 2 * DAY_MS) break;
    for (const day of applySetPos(days)) {
      emit(day);
      if (done) break;
    }
  }
  return out;
}

export function parseIcs(text: string, source: string, rangeStart: Date, rangeEnd: Date): CalEvent[] {
  const lines = unfold(text).split(/\r?\n/);
  const events: CalEvent[] = [];
  const overrides = new Map<string, Set<number>>();
  const future = new Map<string, number>();
  let cur: Prop[] | null = null;
  let skipDepth = 0;
  const raw: Prop[][] = [];
  for (const line of lines) {
    if (line === "BEGIN:VEVENT" && !cur) { cur = []; skipDepth = 0; }
    else if (line === "END:VEVENT" && cur && skipDepth === 0) { raw.push(cur); cur = null; }
    else if (cur) {
      if (/^BEGIN:/.test(line)) { skipDepth++; continue; }
      if (/^END:/.test(line)) { if (skipDepth > 0) skipDepth--; continue; }
      if (skipDepth > 0) continue;
      const p = parseProp(line);
      if (p) cur.push(p);
    }
  }
  // Modified single occurrences (RECURRENCE-ID) replace the generated ones.
  for (const props of raw) {
    const rid = props.find((p) => p.name === "RECURRENCE-ID");
    const uidp = props.find((p) => p.name === "UID");
    if (rid && uidp) {
      const d = parseDate(rid);
      if (d) {
        if ((rid.params.RANGE ?? "").toUpperCase() === "THISANDFUTURE") {
          future.set(uidp.value, Math.min(future.get(uidp.value) ?? Infinity, d.date.getTime()));
        } else {
          if (!overrides.has(uidp.value)) overrides.set(uidp.value, new Set());
          overrides.get(uidp.value)!.add(d.date.getTime());
        }
      }
    }
  }
  for (const props of raw) {
    const get = (n: string) => props.find((p) => p.name === n);
    const ds = get("DTSTART");
    if (!ds) continue;
    if ((get("STATUS")?.value ?? "").toUpperCase() === "CANCELLED") continue;
    const s = parseDate(ds);
    if (!s) continue;
    const de = get("DTEND");
    const e = de ? parseDate(de) : null;
    const durProp = get("DURATION") ? parseDuration(get("DURATION")!.value) : null;
    let dur = e ? e.date.getTime() - s.date.getTime() : durProp ?? (s.allDay ? DAY_MS : 3600000);
    if (dur < 0) dur = 0;
    // All-day length in calendar days, so DST 23h/25h days end at midnight.
    const durDays = s.allDay
      ? Math.max(0, e ? dayNum(e.wall.y, e.wall.mo, e.wall.d) - dayNum(s.wall.y, s.wall.mo, s.wall.d) : Math.round(dur / DAY_MS))
      : 0;
    const endOf = (startMs: number) => {
      if (!s.allDay) return startMs + dur;
      const d = new Date(startMs);
      return new Date(d.getFullYear(), d.getMonth(), d.getDate() + durDays).getTime();
    };
    const title = unescape(get("SUMMARY")?.value ?? "(No title)");
    const location = get("LOCATION") ? unescape(get("LOCATION")!.value) : undefined;
    const joinUrl = extractJoinUrl([
      get("X-GOOGLE-CONFERENCE")?.value,
      get("URL")?.value,
      location,
      get("DESCRIPTION") ? unescape(get("DESCRIPTION")!.value) : undefined,
    ]);
    const uid = get("UID")?.value ?? title + s.date.getTime();
    const rrule = get("RRULE");
    const isOverride = !!get("RECURRENCE-ID");
    const starts: number[] = [];
    if (rrule && !isOverride) {
      const ex = new Set<number>(overrides.get(uid) ?? []);
      for (const p of props.filter((p) => p.name === "EXDATE")) {
        for (const v of p.value.split(",")) {
          const d = parseDate({ ...p, value: v });
          if (d) ex.add(d.date.getTime());
        }
      }
      starts.push(...expand(s, rrule.value, rangeStart.getTime() - Math.max(dur, durDays * DAY_MS), rangeEnd.getTime(), ex, future.get(uid) ?? Infinity));
    } else if (endOf(s.date.getTime()) >= rangeStart.getTime() && s.date <= rangeEnd) {
      starts.push(s.date.getTime());
    }
    for (const st of starts) {
      events.push({ id: `${uid}@${st}`, title, start: new Date(st), end: new Date(endOf(st)), allDay: s.allDay, location, joinUrl, source });
    }
  }
  return events.sort((a, b) => a.start.getTime() - b.start.getTime());
}

/** Strip links/tokens/emails so a secret calendar address never shows on screen. */
function maskError(msg: string) {
  return msg
    .replace(/\b(?:https?|webcal):\/\/\S+/gi, "[calendar link]")
    .replace(/[\w.+-]+@[\w-]+\.[\w.]+/g, "[email]")
    .replace(/\bprivate-[^\s/]+/gi, "private-•••");
}

export async function loadCalendars(urls: string[], rangeStart: Date, rangeEnd: Date): Promise<{ events: CalEvent[]; errors: string[] }> {
  const events: CalEvent[] = [];
  const errors: string[] = [];
  await Promise.all(
    urls.map(async (raw, i) => {
      const u = raw?.trim();
      if (!u) return;
      try {
        const text = await getText(u.replace(/^webcal:\/\//i, "https://"));
        const lines = unfold(text).split(/\r?\n/);
        const firstEvent = lines.findIndex((l) => l === "BEGIN:VEVENT");
        const header = firstEvent < 0 ? lines : lines.slice(0, firstEvent);
        if (!header.some((l) => /^BEGIN:VCALENDAR$/i.test(l.trim()))) throw new Error("not an iCal file");
        const nameProp = header.map(parseProp).find((p) => p?.name === "X-WR-CALNAME");
        const name = (nameProp ? unescape(nameProp.value).trim() : "") || `Calendar ${i + 1}`;
        events.push(...parseIcs(text, name, rangeStart, rangeEnd));
      } catch (e) {
        errors.push(`Calendar ${i + 1}: ${maskError((e as Error).message ?? "could not load")}`);
      }
    }),
  );
  events.sort((a, b) => a.start.getTime() - b.start.getTime());
  return { events, errors };
}
