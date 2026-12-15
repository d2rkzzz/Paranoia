// Read-only Google Calendar through the calendar's "Secret address in iCal format".
// Minimal iCalendar parser: VEVENT with DTSTART/DTEND/SUMMARY/LOCATION, TZID, all-day
// events, RRULE (DAILY/WEEKLY/MONTHLY/YEARLY with INTERVAL, COUNT, UNTIL, BYDAY), EXDATE.
import { getText } from "./net";

export type CalEvent = { id: string; title: string; start: Date; end: Date; allDay: boolean; location?: string; source: string };

type Prop = { name: string; params: Record<string, string>; value: string };

function unfold(text: string) {
  return text.replace(/\r?\n[ \t]/g, "");
}

function parseProp(line: string): Prop | null {
  const idx = line.search(/:(?=(?:[^"]*"[^"]*")*[^"]*$)/);
  if (idx < 0) return null;
  const left = line.slice(0, idx);
  const value = line.slice(idx + 1);
  const [name, ...ps] = left.split(";");
  const params: Record<string, string> = {};
  for (const p of ps) {
    const [k, v] = p.split("=");
    if (k && v !== undefined) params[k.toUpperCase()] = v.replace(/^"|"$/g, "");
  }
  return { name: name.toUpperCase(), params, value };
}

function unescape(v: string) {
  return v.replace(/\\n/gi, "\n").replace(/\\([,;\\])/g, "$1");
}

/** Offset (minutes) of an IANA zone at a given UTC instant. */
export function zoneOffset(tz: string, utcMs: number) {
  try {
    const dtf = new Intl.DateTimeFormat("en-US", {
      timeZone: tz, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit",
    });
    const parts = Object.fromEntries(dtf.formatToParts(new Date(utcMs)).map((p) => [p.type, p.value]));
    const asUtc = Date.UTC(+parts.year, +parts.month - 1, +parts.day, +parts.hour, +parts.minute, +parts.second);
    return (asUtc - utcMs) / 60000;
  } catch {
    return -new Date(utcMs).getTimezoneOffset();
  }
}

function parseDate(p: Prop): { date: Date; allDay: boolean } | null {
  const v = p.value.trim();
  const m = v.match(/^(\d{4})(\d{2})(\d{2})(?:T(\d{2})(\d{2})(\d{2})(Z)?)?$/);
  if (!m) return null;
  const [, y, mo, d, h, mi, s, z] = m;
  if (!h || p.params.VALUE === "DATE") return { date: new Date(+y, +mo - 1, +d), allDay: true };
  if (z) return { date: new Date(Date.UTC(+y, +mo - 1, +d, +h, +mi, +s)), allDay: false };
  const tz = p.params.TZID;
  if (tz) {
    const guess = Date.UTC(+y, +mo - 1, +d, +h, +mi, +s);
    let off = zoneOffset(tz, guess);
    off = zoneOffset(tz, guess - off * 60000);
    return { date: new Date(guess - off * 60000), allDay: false };
  }
  return { date: new Date(+y, +mo - 1, +d, +h, +mi, +s), allDay: false };
}

const DAYS = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];

function expand(start: Date, rrule: string, rangeStart: Date, rangeEnd: Date, exdates: Set<number>): Date[] {
  const r: Record<string, string> = {};
  for (const part of rrule.split(";")) {
    const [k, v] = part.split("=");
    r[k] = v;
  }
  const freq = r.FREQ;
  const interval = Math.max(1, parseInt(r.INTERVAL ?? "1", 10));
  const count = r.COUNT ? parseInt(r.COUNT, 10) : Infinity;
  const until = r.UNTIL ? parseDate({ name: "", params: {}, value: r.UNTIL })?.date.getTime() ?? Infinity : Infinity;
  const byday = r.BYDAY ? r.BYDAY.split(",").map((d) => DAYS.indexOf(d.slice(-2))).filter((d) => d >= 0) : [];
  const out: Date[] = [];
  let n = 0;
  const push = (d: Date) => {
    if (d.getTime() > until || n >= count) return false;
    n++;
    if (!exdates.has(d.getTime()) && d >= rangeStart && d <= rangeEnd) out.push(d);
    return true;
  };
  const cur = new Date(start);
  for (let guard = 0; guard < 5000; guard++) {
    if (cur > rangeEnd || cur.getTime() > until || n >= count) break;
    if (freq === "WEEKLY" && byday.length) {
      const weekStart = new Date(cur);
      weekStart.setDate(cur.getDate() - cur.getDay());
      for (const wd of byday.sort()) {
        const d = new Date(weekStart);
        d.setDate(weekStart.getDate() + wd);
        d.setHours(start.getHours(), start.getMinutes(), start.getSeconds());
        if (d < start) continue;
        if (!push(d)) break;
      }
      cur.setDate(cur.getDate() + 7 * interval);
      continue;
    }
    if (!push(new Date(cur))) break;
    if (freq === "DAILY") cur.setDate(cur.getDate() + interval);
    else if (freq === "WEEKLY") cur.setDate(cur.getDate() + 7 * interval);
    else if (freq === "MONTHLY") cur.setMonth(cur.getMonth() + interval);
    else if (freq === "YEARLY") cur.setFullYear(cur.getFullYear() + interval);
    else break;
  }
  return out;
}

export function parseIcs(text: string, source: string, rangeStart: Date, rangeEnd: Date): CalEvent[] {
  const lines = unfold(text).split(/\r?\n/);
  const events: CalEvent[] = [];
  const overrides = new Map<string, Set<number>>();
  let cur: Prop[] | null = null;
  const raw: Prop[][] = [];
  for (const line of lines) {
    if (line === "BEGIN:VEVENT") cur = [];
    else if (line === "END:VEVENT") {
      if (cur) raw.push(cur);
      cur = null;
    } else if (cur) {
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
        if (!overrides.has(uidp.value)) overrides.set(uidp.value, new Set());
        overrides.get(uidp.value)!.add(d.date.getTime());
      }
    }
  }
  for (const props of raw) {
    const get = (n: string) => props.find((p) => p.name === n);
    const ds = get("DTSTART");
    if (!ds) continue;
    if (get("STATUS")?.value === "CANCELLED") continue;
    const s = parseDate(ds);
    if (!s) continue;
    const de = get("DTEND");
    const e = de ? parseDate(de) : null;
    const dur = e ? e.date.getTime() - s.date.getTime() : s.allDay ? 86400000 : 3600000;
    const title = unescape(get("SUMMARY")?.value ?? "(No title)");
    const location = get("LOCATION") ? unescape(get("LOCATION")!.value) : undefined;
    const uid = get("UID")?.value ?? title + s.date.getTime();
    const rrule = get("RRULE");
    const isOverride = !!get("RECURRENCE-ID");
    const starts: Date[] = [];
    if (rrule && !isOverride) {
      const ex = new Set<number>(overrides.get(uid) ?? []);
      for (const p of props.filter((p) => p.name === "EXDATE")) {
        for (const v of p.value.split(",")) {
          const d = parseDate({ ...p, value: v });
          if (d) ex.add(d.date.getTime());
        }
      }
      starts.push(...expand(s.date, rrule.value, new Date(rangeStart.getTime() - dur), rangeEnd, ex));
    } else if (s.date.getTime() + dur >= rangeStart.getTime() && s.date <= rangeEnd) {
      starts.push(s.date);
    }
    for (const st of starts) {
      events.push({ id: `${uid}@${st.getTime()}`, title, start: st, end: new Date(st.getTime() + dur), allDay: s.allDay, location, source });
    }
  }
  return events.sort((a, b) => a.start.getTime() - b.start.getTime());
}

export async function loadCalendars(urls: string[], rangeStart: Date, rangeEnd: Date): Promise<{ events: CalEvent[]; errors: string[] }> {
  const events: CalEvent[] = [];
  const errors: string[] = [];
  await Promise.all(
    urls.filter(Boolean).map(async (u, i) => {
      try {
        const url = u.trim().replace(/^webcal:\/\//i, "https://");
        const text = await getText(url);
        if (!text.includes("BEGIN:VCALENDAR")) throw new Error("not an iCal file");
        const name = text.match(/^X-WR-CALNAME:(.*)$/m)?.[1]?.trim() || `Calendar ${i + 1}`;
        events.push(...parseIcs(text, name, rangeStart, rangeEnd));
      } catch (e) {
        errors.push(`Calendar ${i + 1}: ${(e as Error).message}`);
      }
    }),
  );
  events.sort((a, b) => a.start.getTime() - b.start.getTime());
  return { events, errors };
}
