// Places, weather (Open-Meteo), prayer times (Aladhan), moon phase. All free, no keys.
import { invoke } from "@tauri-apps/api/core";
import { zoneOffset } from "./ical";
import { cached, getJson } from "./net";
import type { Place } from "./store";

export async function searchPlaces(q: string): Promise<Place[]> {
  if (q.trim().length < 2) return [];
  type R = { results?: { name: string; latitude: number; longitude: number; country_code?: string; country?: string; admin1?: string; timezone?: string }[] };
  const r = await getJson<R>(`https://geocoding-api.open-meteo.com/v1/search?name=${encodeURIComponent(q.trim())}&count=8&language=en&format=json`);
  return (r.results ?? []).map((x) => ({
    name: [x.name, x.admin1, x.country].filter(Boolean).filter((v, i, a) => a.indexOf(v) === i).join(", "),
    lat: x.latitude,
    lon: x.longitude,
    country: (x.country_code ?? "").toUpperCase(),
    tz: x.timezone,
  }));
}

// PC timezone -> country, for the prayer-method countries only: Windows
// location gives coordinates, and without a country the method fell back
// to Aladhan's guess and "today" used the wrong zone near midnight.
const COUNTRY_BY_TZ: Record<string, string> = {
  "Asia/Jakarta": "ID", "Asia/Makassar": "ID", "Asia/Jayapura": "ID", "Asia/Kuala_Lumpur": "MY",
  "Asia/Singapore": "SG", "Asia/Brunei": "BN", "Europe/Istanbul": "TR", "Asia/Riyadh": "SA",
  "Asia/Aden": "YE", "Asia/Dubai": "AE", "Asia/Qatar": "QA", "Asia/Kuwait": "KW", "Asia/Bahrain": "BH",
  "Asia/Muscat": "OM", "Africa/Cairo": "EG", "Africa/Khartoum": "SD", "Africa/Tripoli": "LY",
  "Asia/Beirut": "LB", "Asia/Damascus": "SY", "Asia/Karachi": "PK", "Asia/Kolkata": "IN",
  "Asia/Dhaka": "BD", "Asia/Kabul": "AF", "Asia/Colombo": "LK", "Asia/Kathmandu": "NP",
  "Asia/Tehran": "IR", "Europe/London": "GB", "Europe/Paris": "FR", "Europe/Moscow": "RU",
  "Asia/Almaty": "KZ", "Asia/Tashkent": "UZ", "Africa/Casablanca": "MA", "Africa/Algiers": "DZ",
  "Africa/Tunis": "TN", "Asia/Amman": "JO", "Asia/Hebron": "PS", "Europe/Lisbon": "PT",
  // US and Canada share method 2, so the exact one does not matter here.
  "America/New_York": "US", "America/Chicago": "US", "America/Denver": "US",
  "America/Los_Angeles": "US", "America/Toronto": "CA", "America/Vancouver": "CA",
};

export async function myLocation(): Promise<Place> {
  const [lat, lon] = await invoke<[number, number]>("geolocate");
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
  const country = (tz && COUNTRY_BY_TZ[tz]) || "";
  return { name: "My location", lat, lon, country, tz };
}

/** The place used by weather and prayer widgets: My location (cached 1h) or the chosen city. */
export async function resolvePlace(useMy: boolean, place: Place | null): Promise<Place | null> {
  if (useMy) {
    try {
      return await cached("myloc", 3600_000, myLocation);
    } catch {
      return place;
    }
  }
  return place;
}

// ---------------------------------------------------------------- weather

export type Weather = {
  temp: number;
  feels: number;
  code: number;
  isDay: boolean;
  wind: number;
  hi: number;
  lo: number;
  unit: string;
  tz: string;
};

export async function weather(p: Place, unit: "celsius" | "fahrenheit"): Promise<Weather> {
  const key = `wx:${p.lat.toFixed(2)},${p.lon.toFixed(2)}:${unit}`;
  return cached(key, 20 * 60_000, async () => {
    type R = {
      timezone: string;
      current: { temperature_2m: number; apparent_temperature: number; weather_code: number; is_day: number; wind_speed_10m: number };
      daily: { temperature_2m_max: number[]; temperature_2m_min: number[] };
    };
    const r = await getJson<R>(
      `https://api.open-meteo.com/v1/forecast?latitude=${p.lat.toFixed(2)}&longitude=${p.lon.toFixed(2)}` +
        `&current=temperature_2m,apparent_temperature,weather_code,is_day,wind_speed_10m` +
        `&daily=temperature_2m_max,temperature_2m_min&forecast_days=1&timezone=auto&temperature_unit=${unit}`,
    );
    return {
      temp: r.current.temperature_2m,
      feels: r.current.apparent_temperature,
      code: r.current.weather_code,
      isDay: r.current.is_day === 1,
      wind: r.current.wind_speed_10m,
      hi: r.daily.temperature_2m_max[0],
      lo: r.daily.temperature_2m_min[0],
      unit: unit === "celsius" ? "°C" : "°F",
      tz: r.timezone,
    };
  });
}

export function weatherText(code: number) {
  if (code === 0) return "Clear";
  if (code <= 2) return "Partly cloudy";
  if (code === 3) return "Overcast";
  if (code <= 48) return "Fog";
  if (code <= 57) return "Drizzle";
  if (code <= 67) return "Rain";
  if (code <= 77) return "Snow";
  if (code <= 82) return "Showers";
  if (code <= 86) return "Snow showers";
  return "Thunderstorm";
}

export function weatherKind(code: number): "sun" | "partly" | "cloud" | "fog" | "rain" | "snow" | "storm" {
  if (code === 0) return "sun";
  if (code <= 2) return "partly";
  if (code === 3) return "cloud";
  if (code <= 48) return "fog";
  if (code <= 67 || (code >= 80 && code <= 82)) return "rain";
  if (code <= 77 || code === 85 || code === 86) return "snow";
  return "storm";
}

// ---------------------------------------------------------------- prayer

/** Aladhan method ids, picked per country so each place uses its own authority. */
const METHOD_BY_COUNTRY: Record<string, number> = {
  ID: 20, MY: 17, SG: 11, BN: 11, TR: 13, SA: 4, YE: 4, AE: 16, QA: 10, KW: 9, BH: 8, OM: 8,
  EG: 5, SD: 5, LY: 5, LB: 5, SY: 5, PK: 1, IN: 1, BD: 1, AF: 1, LK: 1, NP: 1, IR: 7,
  US: 2, CA: 2, GB: 15, FR: 12, RU: 14, KZ: 14, UZ: 14, MA: 21, DZ: 19, TN: 18, JO: 23, PS: 23, PT: 22,
};

export const METHODS: [number, string][] = [
  [3, "Muslim World League"], [2, "ISNA (North America)"], [5, "Egyptian General Authority"], [4, "Umm Al-Qura, Makkah"],
  [1, "University of Islamic Sciences, Karachi"], [7, "Institute of Geophysics, Tehran"], [0, "Shia Ithna-Ashari (Jafari)"],
  [8, "Gulf Region"], [9, "Kuwait"], [10, "Qatar"], [11, "MUIS Singapore"], [12, "UOIF France"], [13, "Diyanet Turkey"],
  [14, "Spiritual Administration of Muslims of Russia"], [15, "Moonsighting Committee Worldwide"], [16, "Dubai"],
  [17, "JAKIM Malaysia"], [18, "Tunisia"], [19, "Algeria"], [20, "KEMENAG Indonesia"], [21, "Morocco"],
  [22, "Comunidade Islamica de Lisboa"], [23, "Jordan Ministry of Awqaf"],
];

export function methodFor(country: string): number | null {
  return country ? METHOD_BY_COUNTRY[country.toUpperCase()] ?? 3 : null;
}

export type PrayerDay = { times: { name: string; at: Date }[]; tz: string; method: string; off: number };

const NAMES = ["Fajr", "Sunrise", "Dhuhr", "Asr", "Maghrib", "Isha"];

/** Calendar date at the prayer place (its own timezone when known), so a PC
 * clock in another timezone does not shift "today" near midnight. */
function placeDate(p: Place, addDays: number): { y: number; m: number; d: number } {
  const base = new Date(Date.now() + addDays * 86400_000);
  // Same zone as the PC: the Windows clock is authoritative. ICU tz data can
  // disagree with it (Africa/Casablanca), shifting "today" near midnight.
  if (p.tz && p.tz !== Intl.DateTimeFormat().resolvedOptions().timeZone) {
    try {
      const parts = Object.fromEntries(
        new Intl.DateTimeFormat("en-US", { timeZone: p.tz, year: "numeric", month: "2-digit", day: "2-digit" })
          .formatToParts(base)
          .map((x) => [x.type, x.value]),
      );
      return { y: +parts.year, m: +parts.month, d: +parts.day };
    } catch { /* fall through to local date */ }
  }
  return { y: base.getFullYear(), m: base.getMonth() + 1, d: base.getDate() };
}

/** UTC offset (minutes) Aladhan used for a timing, or null if it sent none.
 *  With iso8601=true timings look like "2026-12-20T05:52:00+00:00". That
 *  offset is authoritative: recomputing it from the IANA zone name breaks
 *  when tz databases disagree (Africa/Casablanca in Dec 2026: Aladhan and
 *  Moroccan clocks run +00, ICU still says +01), which shifted every prayer
 *  an hour early — Fajr 05:52 notified at 04:52. */
export function prayerOffset(timing: string): number | null {
  const m = timing.trim().match(/(?:T\d{2}:\d{2}(?::\d{2})?|\s\()([+-])(\d{2})(?::?(\d{2}))?\)?$/);
  if (!m) return /Z$/.test(timing.trim()) ? 0 : null;
  return (m[1] === "-" ? -1 : 1) * (+m[2] * 60 + +(m[3] ?? 0));
}

/** Instant for one Aladhan timing (ISO8601 with offset, legacy "17:16 (+00)",
 *  or bare "17:16" falling back to the zone offset). */
export function prayerInstant(day: { y: number; m: number; d: number }, timing: string, tz: string): Date {
  const m = timing.trim().match(/(?:^|T)(\d{1,2}):(\d{2})/);
  if (!m) return new Date(NaN);
  const guess = Date.UTC(day.y, day.m - 1, day.d, +m[1], +m[2]);
  const off = prayerOffset(timing);
  if (off !== null) return new Date(guess - off * 60000);
  let zoff = zoneOffset(tz, guess);
  zoff = zoneOffset(tz, guess - zoff * 60000);
  return new Date(guess - zoff * 60000);
}

/** First prayer (Sunrise excluded) strictly after `nowMs`. */
export function pickNextPrayer<T extends { name: string; at: Date }>(times: T[], nowMs: number): T | undefined {
  return times.find((t) => t.name !== "Sunrise" && t.at.getTime() > nowMs);
}

async function prayerDay(p: Place, addDays: number, method: number | "auto", school: number): Promise<PrayerDay> {
  const day = placeDate(p, addDays);
  const dd = `${String(day.d).padStart(2, "0")}-${String(day.m).padStart(2, "0")}-${day.y}`;
  const m = method === "auto" ? methodFor(p.country) : method;
  // pr3: pr2 cached instants recomputed the offset from ICU tz data, which
  // disagrees with Aladhan for Africa/Casablanca (prayers an hour early).
  const key = `pr3:${dd}:${p.lat.toFixed(3)},${p.lon.toFixed(3)}:${m ?? "x"}:${school}`;
  return cached(key, 7 * 86400_000, async () => {
    type R = { data: { timings: Record<string, string>; meta: { timezone: string; method?: { name?: string } } } };
    const q = new URLSearchParams({ latitude: p.lat.toFixed(2), longitude: p.lon.toFixed(2), school: String(school), iso8601: "true" });
    if (m !== null) q.set("method", String(m));
    const r = await getJson<R>(`https://api.aladhan.com/v1/timings/${dd}?${q}`);
    const tz = r.data.meta.timezone;
    const times = NAMES.map((name) => ({
      name,
      at: prayerInstant(day, r.data.timings[name], tz).toISOString() as unknown as Date,
    }));
    // Display offset from the API too: formatting via the IANA name in ICU
    // would re-shift the shown time even with the instant fixed.
    const off = prayerOffset(r.data.timings.Fajr) ?? zoneOffset(tz, Date.parse(times[0].at as unknown as string));
    return { times, tz, method: r.data.meta.method?.name ?? "", off };
  }).then((d) => ({ ...d, times: d.times.map((t) => ({ name: t.name, at: new Date(t.at) })) }));
}

export async function prayerToday(p: Place, method: number | "auto", school: number) {
  return prayerDay(p, 0, method, school);
}

export async function nextPrayer(p: Place, method: number | "auto", school: number) {
  const now = Date.now();
  const today = await prayerDay(p, 0, method, school);
  const next = pickNextPrayer(today.times, now);
  if (next) return { next, day: today };
  const t2 = await prayerDay(p, 1, method, school);
  return { next: t2.times[0], day: t2 };
}

// ---------------------------------------------------------------- moon

const SYNODIC = 29.530588853;
const REF_NEW_MOON = Date.UTC(2000, 0, 6, 18, 14);

export function moon(at = new Date()) {
  const days = (at.getTime() - REF_NEW_MOON) / 86400000;
  const age = ((days % SYNODIC) + SYNODIC) % SYNODIC;
  const illum = (1 - Math.cos((2 * Math.PI * age) / SYNODIC)) / 2;
  const names = ["New Moon", "Waxing Crescent", "First Quarter", "Waxing Gibbous", "Full Moon", "Waning Gibbous", "Last Quarter", "Waning Crescent"];
  const idx = Math.floor(((age + SYNODIC / 16) / SYNODIC) * 8) % 8;
  const toFull = (SYNODIC / 2 - age + SYNODIC) % SYNODIC;
  const toNew = SYNODIC - age;
  return {
    age,
    illum,
    name: names[idx],
    waxing: age < SYNODIC / 2,
    nextFull: new Date(at.getTime() + toFull * 86400000),
    nextNew: new Date(at.getTime() + toNew * 86400000),
  };
}
