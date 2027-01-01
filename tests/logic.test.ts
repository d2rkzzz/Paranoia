import { pruneCache } from "../src/lib/net";
// Run: npm run test:logic  (pure logic checks, no Tauri needed)
declare const process: { exit(code: number): never };
import { evaluate } from "../src/lib/math";
import { parseLrc, lineAt, cleanTitle, lyricsKey, lyricsFresh, LYRICS_MISS_TTL } from "../src/lib/lyrics";
import { sanitizeSettings, DEFAULT_SETTINGS, readableAccent } from "../src/lib/store";
import { sanitizeFocus, sanitizeWater } from "../src/lib/data";
import { parseIcs } from "../src/lib/ical";
import { extractJoinUrl, isMeetingUrl, meetingPhase } from "../src/lib/meeting";
import { moon, methodFor, prayerInstant, prayerOffset, pickNextPrayer } from "../src/lib/world";
import { isNewer, releaseReady } from "../src/lib/update";
import { springAt, springRetarget, springSettleMs } from "../src/lib/motion";
import { ByteLru } from "../src/lib/lru";
import { mediaEqual, type MediaLike } from "../src/lib/media-equal";
import { keyAction, askModeDir } from "../src/lib/keys";
import { awakeLabel, awakeLeftText, sanitizeAwakeMinutes, sanitizeAwakeStatus } from "../src/lib/awake";
import { GLASS_DEFAULT, GLASS_PRESETS, glassSendDue, sameGlass, sanitizeGlass } from "../src/lib/glass";
import { radioCanToggle, radioStatusText, radioTarget, sanitizeRadioStatus, sanitizeRadioTile } from "../src/lib/radio";
import { pillDisplay, formatFocusRemaining, focusProgress, liveActivities } from "../src/lib/focus-pill";
import { waveScale, magneticOffset, reorder, tooltipX } from "../src/lib/dock-motion";
import { enqueueFileCard, fileCardCopyLabel, fileCardExtLabel, fileCardMeta, fileCardTitle, formatFileSize, type FileCard } from "../src/lib/filecard";

let fail = 0;
const eq = (name: string, got: unknown, want: unknown) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) fail++;
  console.log(`${ok ? "PASS" : "FAIL"} ${name}: got ${JSON.stringify(got)}${ok ? "" : ` want ${JSON.stringify(want)}`}`);
};

// Dock motion invariants, 100 deterministic rounds: reorder is a
// permutation, wave/magnetic stay bounded, tooltip stays clamped.
// A planted drop/duplicate in reorder fails the sorted compare.
{
  let seed = 42;
  const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
  let ok = true;
  for (let i = 0; i < 100; i++) {
    const list = Array.from({ length: 2 + Math.floor(rnd() * 10) }, (_, k) => k);
    const from = Math.floor(rnd() * list.length);
    const to = Math.floor(rnd() * list.length);
    const out = reorder(list, from, to);
    if (JSON.stringify([...out].sort((a, b) => a - b)) !== JSON.stringify(list)) ok = false;
    if (out[to] !== list[from]) ok = false;
    const d = rnd() * 400 - 200;
    const w = waveScale(d);
    if (w < 1 || w > 1.55) ok = false;
    const m = magneticOffset(d);
    if (Math.abs(m) > 5 || (Math.abs(d) >= 135 && m !== 0)) ok = false;
    const x = tooltipX(rnd() * 1400 - 100, 120, 1180);
    if (x < 0 || x > 1060) ok = false;
  }
  eq("dock motion invariants x100", ok, true);
  eq("waveScale centre", waveScale(0), 1.55);
  eq("waveScale far", waveScale(500), 1);
  eq("reorder noop out of range", reorder([1, 2], 5, 0), [1, 2]);
}

eq("1+2*3", evaluate("1+2*3"), 7);
eq("(1+2)*3", evaluate("(1+2)*3"), 9);
eq("2^10", evaluate("2^10"), 1024);
eq("200+10%", evaluate("200+10%"), 220);
eq("50%", evaluate("50%"), 0.5);
eq("10 % 3", evaluate("10 % 3"), 1);
eq("1,250*12/5", evaluate("1,250*12/5"), 3000);
eq("sqrt(16)+2", evaluate("sqrt(16)+2"), 6);
eq("-3*-2", evaluate("-3*-2"), 6);
eq("2(3+1)", evaluate("2(3+1)"), 8);
eq("hello", evaluate("hello"), null);
eq("1/0", evaluate("1/0"), null);
eq("unclosed paren", evaluate("(2+3"), null);
eq("200+(10%)", evaluate("200+(10%)"), 220);
eq("200+10%*2", evaluate("200+10%*2"), 240);
eq("isNewer release>prerelease", isNewer("0.3.4", "0.3.4-beta.1"), true);
eq("isNewer prerelease<release", isNewer("0.3.4-beta.1", "0.3.4"), false);
eq("isNewer prerelease order", isNewer("v0.3.4-beta.2", "0.3.4-beta.10"), false);
eq("isNewer same", isNewer("0.3.3", "0.3.3"), false);
eq("releaseReady with latest.json", releaseReady([{ name: "Paranoia_0.5.3_x64-setup.exe" }, { name: "latest.json" }]), true);
eq("releaseReady without latest.json", releaseReady([{ name: "Paranoia_0.5.3_x64-setup.exe" }]), false);
eq("releaseReady no assets", releaseReady(undefined), false);

const lrc = parseLrc("[00:01.50]First\n[00:05.00]Second\n[01:02.25][01:10.00]Chorus\nnoise");
eq("lrc count", lrc.length, 4);
eq("lrc t", lrc.map((l) => l.t), [1.5, 5, 62.25, 70]);
eq("lineAt 0.5", lineAt(lrc, 0.5), -1);
eq("lineAt 6", lineAt(lrc, 6), 1);
eq("lineAt 65", lrc[lineAt(lrc, 65)].text, "Chorus");
eq("cleanTitle yt", cleanTitle("Coldplay - Yellow (Official Video)", "ColdplayVEVO"), { title: "Yellow", artist: "Coldplay" });
eq("cleanTitle spotify", cleanTitle("Yellow", "Coldplay"), { title: "Yellow", artist: "Coldplay" });

const ics = [
  "BEGIN:VCALENDAR", "X-WR-CALNAME:Work",
  "BEGIN:VEVENT", "UID:a", "SUMMARY:Standup", "DTSTART;TZID=Europe/Berlin:20261207T090000", "DTEND;TZID=Europe/Berlin:20261207T091500",
  "RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR;COUNT=6", "EXDATE;TZID=Europe/Berlin:20261209T090000", "END:VEVENT",
  "BEGIN:VEVENT", "UID:b", "SUMMARY:Holiday", "DTSTART;VALUE=DATE:20261225", "DTEND;VALUE=DATE:20261226", "END:VEVENT",
  "BEGIN:VEVENT", "UID:c", "SUMMARY:Call\\, with team", "DTSTART:20261210T150000Z", "DTEND:20261210T160000Z", "END:VEVENT",
  "END:VCALENDAR",
].join("\r\n");
const ev = parseIcs(ics, "Work", new Date("2026-12-01"), new Date("2026-12-31"));
eq("ics titles", ev.map((e) => e.title), ["Standup", "Call, with team", "Standup", "Standup", "Standup", "Standup", "Holiday"]);
eq("ics tz", ev[0].start.toISOString(), "2026-12-07T08:00:00.000Z");
eq("ics allday", ev[ev.length - 1].allDay, true);

const m = moon(new Date("2026-12-24T00:00:00Z"));
console.log("moon 2026-12-24:", m.name, Math.round(m.illum * 100) + "%");
eq("full moon ~ 2026-12-24", m.illum > 0.9, true);
eq("method ID", methodFor("ID"), 20);
eq("method unknown", methodFor("ZZ"), 3);
eq("method none", methodFor(""), null);


// Prayer instants: the offset Aladhan sends is authoritative. Africa/
// Casablanca Dec 2026: Aladhan + Moroccan clocks +00, ICU tz data +01 —
// recomputing from the zone name notified Fajr 05:52 at 04:52.
const pday = { y: 2026, m: 12, d: 13 };
eq("prayer suffix +00", prayerInstant(pday, "17:16 (+00)", "Africa/Casablanca").toISOString(), "2026-12-13T17:16:00.000Z");
eq("prayer suffix +01", prayerInstant(pday, "18:16 (+01)", "Africa/Casablanca").toISOString(), "2026-12-13T17:16:00.000Z");
eq("prayer suffix -05", prayerInstant(pday, "17:16 (-05)", "America/New_York").toISOString(), "2026-12-13T22:16:00.000Z");
eq("prayer suffix no colon", prayerInstant(pday, "17:16 (+0530)", "Asia/Kolkata").toISOString(), "2026-12-13T11:46:00.000Z");
eq("prayer iso8601 +00", prayerInstant({ y: 2026, m: 12, d: 20 }, "2026-12-20T05:52:00+00:00", "Africa/Casablanca").toISOString(), "2026-12-20T05:52:00.000Z");
eq("prayer offset iso", prayerOffset("2026-12-20T05:52:00+00:00"), 0);
eq("prayer offset none", prayerOffset("05:52"), null);
eq("prayer no suffix zone fallback", prayerInstant(pday, "20:00", "Asia/Dubai").toISOString(), "2026-12-13T16:00:00.000Z");
const tangier = ["Fajr 05:48 (+00)", "Sunrise 07:24 (+00)", "Dhuhr 12:22 (+00)", "Asr 14:53 (+00)", "Maghrib 17:16 (+00)", "Isha 18:37 (+00)"]
  .map((x) => { const [name, ...rest] = x.split(" "); return { name, at: prayerInstant(pday, rest.join(" "), "Africa/Casablanca") }; });
eq("next 5m before Maghrib", pickNextPrayer(tangier, Date.parse("2026-12-13T17:11:00Z"))?.name, "Maghrib");
eq("next after Maghrib", pickNextPrayer(tangier, Date.parse("2026-12-13T17:20:00Z"))?.name, "Isha");
eq("next after Isha none", pickNextPrayer(tangier, Date.parse("2026-12-13T19:00:00Z")), undefined);
eq("next skips Sunrise", pickNextPrayer(tangier, Date.parse("2026-12-13T06:00:00Z"))?.name, "Dhuhr");

// Settings sanitize: corrupt/hand-edited values never crash or poison numbers.
const bad = sanitizeSettings({
  geminiKey: 42, icalUrls: ["https://x/cal.ics", 7, null], place: { name: "T", lat: "35", lon: 0, country: "MA" },
  clocks: ["Europe/London", "Not/AZone", 5], focusMinutes: NaN, waterGoal: Infinity, notchStyle: "weird",
  prayerMethod: "x", clipboardHistory: "no", idleRotation: { worldTz: "Bogus/Zone" },
});
eq("sanitize geminiKey type", bad.geminiKey, "");
eq("sanitize icalUrls type only", bad.icalUrls, ["https://x/cal.ics"]);
eq("sanitize place.lat type", bad.place, null);
eq("sanitize clocks tz", bad.clocks, ["Europe/London"]);
eq("sanitize NaN focusMinutes", bad.focusMinutes, DEFAULT_SETTINGS.focusMinutes);
eq("sanitize Infinity waterGoal", bad.waterGoal, DEFAULT_SETTINGS.waterGoal);
eq("sanitize enum", bad.notchStyle, DEFAULT_SETTINGS.notchStyle);
eq("sanitize prayerMethod", bad.prayerMethod, "auto");
eq("sanitize clipboardHistory type", bad.clipboardHistory, true);
eq("sanitize worldTz", bad.idleRotation.worldTz, "");
eq("sanitize alarmFullscreen default on", sanitizeSettings({}).alarmFullscreen, true);
eq("sanitize alarmFullscreen off kept", sanitizeSettings({ alarmFullscreen: false }).alarmFullscreen, false);
eq("sanitize alarmFullscreen type", sanitizeSettings({ alarmFullscreen: "no" }).alarmFullscreen, true);
eq("sanitize spotlight default on", sanitizeSettings({}).spotlight, true);
eq("sanitize spotlight off kept", sanitizeSettings({ spotlight: false }).spotlight, false);
eq("sanitize spotlight type", sanitizeSettings({ spotlight: "no" as never }).spotlight, true);
eq("sanitize defaults intact", sanitizeSettings({}).prayerMethod, "auto");
eq("sanitize sectionOrder default", sanitizeSettings({}).sectionOrder, DEFAULT_SETTINGS.sectionOrder);
eq("sanitize sectionOrder dedupe+append", sanitizeSettings({ sectionOrder: ["shelf", "bogus", "shelf", "home"] as never }).sectionOrder,
  ["shelf", "home", "calendar", "tasks", "tools"]);
eq("sanitize clipboard merges into shelf", sanitizeSettings({ sections: { shelf: false, clipboard: true } as never, sectionOrder: ["clipboard", "home"] as never }).sectionOrder, ["shelf", "home", "calendar", "tasks", "tools"]);
eq("sanitize merged shelf visible", sanitizeSettings({ sections: { shelf: false, clipboard: true } as never }).sections.shelf, true);
eq("sanitize sectionOrder corrupt", sanitizeSettings({ sectionOrder: "shelf" as never }).sectionOrder, DEFAULT_SETTINGS.sectionOrder);
eq("sanitize place ok", sanitizeSettings({ place: { name: "Tangier", lat: 35.7, lon: -5.8, country: "MA", tz: "Africa/Casablanca" } }).place?.tz, "Africa/Casablanca");
eq("sanitize place lat range", sanitizeSettings({ place: { name: "X", lat: 999, lon: 0, country: "" } }).place, null);
eq("glass defaults", sanitizeSettings({}).glassFrost, 10);
eq("glass tint default", sanitizeSettings({}).glassTint, 50);
eq("glass opacity default", sanitizeSettings({}).glassOpacity, 100);
eq("glass clamp high", sanitizeSettings({ glassFrost: 999 }).glassFrost, 100);
eq("glass clamp low", sanitizeSettings({ glassTint: -3 }).glassTint, 0);
eq("glass corrupt NaN", sanitizeSettings({ glassFrost: NaN }).glassFrost, 10);
eq("glass corrupt type", sanitizeSettings({ glassOpacity: "80" as never }).glassOpacity, 100);
eq("glass sanitize rounds", sanitizeGlass({ frost: 10.6, tint: 49.4, opacity: 85 }), { frost: 11, tint: 49, opacity: 85 });
eq("glass sanitize missing", sanitizeGlass(null), GLASS_DEFAULT);
eq("glass balanced is reset", GLASS_PRESETS.find((p) => p.id === "balanced")?.look, GLASS_DEFAULT);
eq("glass presets in range", GLASS_PRESETS.every((p) => [p.look.frost, p.look.tint, p.look.opacity].every((v) => v >= 0 && v <= 100)), true);
eq("glass same", sameGlass(GLASS_DEFAULT, { ...GLASS_DEFAULT }), true);
eq("glass send unchanged never", glassSendDue(GLASS_DEFAULT, { ...GLASS_DEFAULT }, 0, 100000), false);
eq("glass send first", glassSendDue(null, GLASS_DEFAULT, 0, 0), true);
eq("glass send throttled", glassSendDue(GLASS_DEFAULT, { frost: 20, tint: 50, opacity: 100 }, 1000, 1030), false);
eq("glass send due", glassSendDue(GLASS_DEFAULT, { frost: 20, tint: 50, opacity: 100 }, 1000, 1064), true);

// Focus/water NaN guards.
eq("focus NaN", sanitizeFocus({ mode: "focus", endsAt: NaN, left: null, sessions: NaN, date: 3 }), { mode: "idle", endsAt: null, left: null, sessions: 0, date: "", total: undefined });
eq("water NaN", sanitizeWater({ date: "2026-12-17", count: NaN }), { date: "2026-12-17", count: 0 });

// Lyrics: album separates cache entries; misses expire, hits do not.
eq("lyrics key album", lyricsKey("A", "T", "One", 100) !== lyricsKey("A", "T", "Two", 100), true);
eq("lyrics miss fresh", lyricsFresh({ at: 1000, v: null }, 1000 + LYRICS_MISS_TTL - 1), true);
eq("lyrics miss expired", lyricsFresh({ at: 1000, v: null }, 1000 + LYRICS_MISS_TTL + 1), false);
eq("lyrics hit kept", lyricsFresh({ at: 0, v: { synced: [], plain: "x", instrumental: false } }, 10 ** 12), true);

// Accent-as-text contrast guard: dark custom colours lighten to AA on card2.
const lum = (hex: string) => {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((v) => (v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
for (const c of ["#000000", "#1a1a2e", "#8b5cf6", "#123456", "#ff6fae"]) {
  const out = readableAccent(c);
  eq(`readableAccent ${c} AA`, (lum(out) + 0.05) / (lum("#1e1e28") + 0.05) >= 4.5, true);
}
eq("readableAccent keeps bright", readableAccent("#ff6fae"), "#ff6fae");
eq("readableAccent passthrough", readableAccent("red"), "red");



// Calendar audit cases.
const mkIcs = (lines: string[]) => ["BEGIN:VCALENDAR", ...lines, "END:VCALENDAR"].join("\r\n");
const one = (body: string[], from: string, to: string) => parseIcs(mkIcs(body), "T", new Date(from), new Date(to));
// Foreign-zone series keeps its wall time across DST; EXDATE still matches.
const ny = one([
  "BEGIN:VEVENT", "UID:ny", "SUMMARY:NY 9am", "DTSTART;TZID=America/New_York:20260105T090000",
  "DTEND;TZID=America/New_York:20260105T100000", "RRULE:FREQ=WEEKLY;UNTIL=20260714T000000Z",
  "EXDATE;TZID=America/New_York:20260706T090000", "END:VEVENT",
], "2026-06-01", "2026-07-31");
eq("ny dst wall time", ny.map((e) => e.start.toISOString()), ["2026-06-01T13:00:00.000Z", "2026-06-08T13:00:00.000Z", "2026-06-15T13:00:00.000Z", "2026-06-22T13:00:00.000Z", "2026-06-29T13:00:00.000Z", "2026-07-13T13:00:00.000Z"]);
// Month-end anchor: Jan 31 monthly skips Feb, returns Mar 31.
const me = one([
  "BEGIN:VEVENT", "UID:me", "SUMMARY:Month end", "DTSTART:20260131T090000Z", "DTEND:20260131T100000Z",
  "RRULE:FREQ=MONTHLY;COUNT=4", "END:VEVENT",
], "2026-01-01", "2026-12-31");
eq("monthly jan31", me.map((e) => e.start.toISOString().slice(0, 10)), ["2026-01-31", "2026-03-31", "2026-05-31", "2026-07-31"]);
// Feb 29 yearly only in leap years.
const leap = one([
  "BEGIN:VEVENT", "UID:lp", "SUMMARY:Leap", "DTSTART:20240229T090000Z", "DTEND:20240229T100000Z",
  "RRULE:FREQ=YEARLY;COUNT=2", "END:VEVENT",
], "2024-01-01", "2030-01-01");
eq("yearly feb29", leap.map((e) => e.start.toISOString().slice(0, 10)), ["2024-02-29", "2028-02-29"]);
// Ordinal BYDAY + BYMONTHDAY=-1 + BYSETPOS.
const ord = one([
  "BEGIN:VEVENT", "UID:ord", "SUMMARY:2nd Tue", "DTSTART:20260113T090000Z", "DTEND:20260113T100000Z",
  "RRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=3", "END:VEVENT",
  "BEGIN:VEVENT", "UID:last", "SUMMARY:Last day", "DTSTART:20260131T090000Z", "DTEND:20260131T100000Z",
  "RRULE:FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3", "END:VEVENT",
], "2026-01-01", "2026-12-31");
eq("monthly 2tu", ord.filter((e) => e.title === "2nd Tue").map((e) => e.start.toISOString().slice(0, 10)), ["2026-01-13", "2026-02-10", "2026-03-10"]);
eq("monthly last day", ord.filter((e) => e.title === "Last day").map((e) => e.start.toISOString().slice(0, 10)), ["2026-01-31", "2026-02-28", "2026-03-31"]);
// Old daily series still reaches the visible range.
const old = one([
  "BEGIN:VEVENT", "UID:old", "SUMMARY:Old daily", "DTSTART:20100101T090000Z", "DTEND:20100101T100000Z",
  "RRULE:FREQ=DAILY", "END:VEVENT",
], "2026-12-20", "2026-12-22");
eq("old daily reaches range", old.length >= 2, true);
// VALARM props do not bleed; DURATION honoured; literal backslash-n kept.
const misc = one([
  "BEGIN:VEVENT", "UID:m", "BEGIN:VALARM", "SUMMARY:Alarm title", "END:VALARM",
  "SUMMARY:C:\\\\notes", "DTSTART:20261210T090000Z", "DURATION:PT30M", "END:VEVENT",
], "2026-12-01", "2026-12-31");
eq("valarm no bleed", misc[0].title, "C:\\notes");
eq("duration 30m", (misc[0].end.getTime() - misc[0].start.getTime()) / 60000, 30);
// Windows zone name + date-only UNTIL includes the last day.
const win = one([
  "BEGIN:VEVENT", "UID:w", "SUMMARY:Win zone", "DTSTART;TZID=Eastern Standard Time:20261207T090000",
  "DTEND;TZID=Eastern Standard Time:20261207T100000", "RRULE:FREQ=DAILY;UNTIL=20261209", "END:VEVENT",
], "2026-12-01", "2026-12-31");
eq("windows tz + until day", win.map((e) => e.start.toISOString()), ["2026-12-07T14:00:00.000Z", "2026-12-08T14:00:00.000Z", "2026-12-09T14:00:00.000Z"]);

// Batch 4a A3 spring: closed form, retarget keeps velocity, bounce=0.
{
  const s0 = { x: 0, v: 0, target: 100, t0: 0 };
  eq("spring start", springAt(s0, 0).x, 0);
  eq("spring settles on target", springAt(s0, 2000), { x: 100, v: 0, done: true });
  let overshoot = false, prev = -1, mono = true;
  for (let ms = 0; ms <= 1000; ms += 8) { const { x } = springAt(s0, ms); if (x > 100) overshoot = true; if (x < prev - 1e-9) mono = false; prev = x; }
  eq("spring bounce=0 no overshoot", overshoot, false);
  eq("spring monotonic from rest", mono, true);
  const mid = springAt(s0, 120);
  eq("spring mid-flight velocity nonzero", mid.v > 50, true);
  const re = springRetarget(s0, 120, 20);
  eq("spring retarget keeps position", Math.abs(re.x - mid.x) < 1e-9, true);
  eq("spring retarget keeps velocity", Math.abs(re.v - mid.v) < 1e-9, true);
  eq("spring retarget lands new target", springAt(re, 2120).x, 20);
  const settle = springSettleMs(s0);
  eq("spring settle finite ~tab glide", settle > 150 && settle < 700, true);
  eq("spring done at settle", springAt(s0, settle).done, true);
  eq("spring at rest done now", springSettleMs({ x: 5, v: 0, target: 5, t0: 0 }), 0);
}

// ByteLru: eviction order, recency refresh, byte cap
{
  const lru = new ByteLru<string>(100);
  lru.set("a", "A", 40);
  lru.set("b", "B", 40);
  eq("lru get refreshes", lru.get("a"), "A");
  lru.set("c", "C", 40); // evicts b (oldest), not a
  eq("lru evicted oldest", lru.get("b"), undefined);
  eq("lru kept refreshed", lru.get("a"), "A");
  eq("lru bytes capped", lru.bytes <= 100, true);
  lru.set("huge", "H", 500);
  eq("lru oversize skipped", lru.get("huge"), undefined);
  lru.set("a", "A2", 10);
  eq("lru replace value", lru.get("a"), "A2");
}

// A4 media equality gate: duplicates dropped, real changes pass.
{
  const base: MediaLike = { has: true, sessionId: "spotify", sessions: [], title: "T", artist: "A", album: "", app: "Spotify", playing: true, position: 10, duration: 200, coverKey: "k", playbackRate: 1, canSeek: true, titleFallback: false, sampledAt: 1000 };
  eq("mediaEqual duplicate", mediaEqual(base, { ...base, position: 10.5, sampledAt: 1500 }), true);
  eq("mediaEqual seek passes", mediaEqual(base, { ...base, position: 60, sampledAt: 1500 }), false);
  eq("mediaEqual pause passes", mediaEqual(base, { ...base, playing: false }), false);
  eq("mediaEqual title passes", mediaEqual(base, { ...base, title: "U" }), false);
  eq("mediaEqual rate passes", mediaEqual(base, { ...base, playbackRate: 2 }), false);
  eq("mediaEqual canSeek passes", mediaEqual(base, { ...base, canSeek: false }), false);
  eq("mediaEqual 2x drift duplicate", mediaEqual({ ...base, playbackRate: 2 }, { ...base, playbackRate: 2, position: 11, sampledAt: 1500 }), true);
  eq("mediaEqual paused same", mediaEqual({ ...base, playing: false }, { ...base, playing: false, sampledAt: 9999 }), true);
}

// C9 seeded mutation loop: parsers must never throw on mutated input.
{
  let seed = 0x2f6e2b1;
  const rnd = () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed / 0x7fffffff; };
  const seeds = [
    "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Standup\r\nDTSTART:20261207T090000Z\r\nRRULE:FREQ=WEEKLY;COUNT=6\r\nEND:VEVENT\r\nEND:VCALENDAR",
    "200+10%*sqrt(16)-(3^2)/7",
    "[00:01.50]First\n[01:02.25][01:10.00]Chorus\nnoise",
  ];
  const chars = "0123456789:;,.+-*/^()%[]TZENDSUMARYDT\\n\r ";
  let threw = 0;
  for (let i = 0; i < 600; i++) {
    const src = seeds[i % seeds.length].split("");
    const edits = 1 + Math.floor(rnd() * 6);
    for (let e = 0; e < edits; e++) {
      const at = Math.floor(rnd() * Math.max(1, src.length));
      const op = rnd();
      if (op < 0.4) src[at] = chars[Math.floor(rnd() * chars.length)];
      else if (op < 0.7) src.splice(at, 0, chars[Math.floor(rnd() * chars.length)]);
      else src.splice(at, 1);
    }
    const text = src.join("");
    try {
      parseIcs(text, "M", new Date("2026-12-01"), new Date("2026-12-31"));
      evaluate(text);
      parseLrc(text);
    } catch {
      threw++;
    }
  }
  eq("mutation loop no throws (600 seeded)", threw, 0);
}
const ka = (over: Partial<Parameters<typeof keyAction>[0]>) =>
  keyAction({ key: "1", ctrl: false, alt: false, meta: false, composing: false, repeat: false, target: "plain", tabCount: 5, ...over });
eq("key digit tab", ka({ key: "3" }), { type: "tab", index: 2 });
eq("key digit out of range", ka({ key: "9" }), null);
eq("key digit in field", ka({ key: "2", target: "field" }), null);
eq("key space plain", ka({ key: " " }), { type: "space" });
eq("key space on button", ka({ key: " ", target: "interactive" }), null);
eq("key space in scroll", ka({ key: " ", target: "scroll" }), null);
eq("key space in field", ka({ key: " ", target: "field" }), null);
eq("key composing", ka({ key: "2", composing: true }), null);
eq("key modifier", ka({ key: "2", ctrl: true }), null);
eq("key meta space", ka({ key: " ", meta: true }), null);
eq("key repeat space", ka({ key: " ", repeat: true }), null);
// Keep awake: duration sanitize mirrors the Rust reducer.
eq("awake 30", sanitizeAwakeMinutes(30), 30);
eq("awake until off", sanitizeAwakeMinutes(0), 0);
eq("awake clamp low", sanitizeAwakeMinutes(1), 30);
eq("awake clamp mid", sanitizeAwakeMinutes(45), 60);
eq("awake clamp high", sanitizeAwakeMinutes(9999), 120);
eq("awake invalid", sanitizeAwakeMinutes("x"), 60);
eq("awake label 1h", awakeLabel(60), "1h");
eq("awake label until", awakeLabel(0), "Until off");
eq("awake status off clears deadline", sanitizeAwakeStatus({ active: false, minutes: 30, endsAtMs: 123 }), { active: false, minutes: 30, endsAtMs: null });
eq("awake status junk", sanitizeAwakeStatus(null), { active: false, minutes: 60, endsAtMs: null });
eq("awake left mins", awakeLeftText({ active: true, minutes: 60, endsAtMs: 42 * 60_000 }, 0), "On · 42m left");
eq("awake left hours", awakeLeftText({ active: true, minutes: 120, endsAtMs: 65 * 60_000 }, 0), "On · 1h 5m left");
eq("awake left indefinite", awakeLeftText({ active: true, minutes: 0, endsAtMs: null }, 0), "On until you turn it off");
// Radio tiles: sanitize, toggle rules, honest status/error text.
eq("radio junk tile", sanitizeRadioTile(null), { state: "unknown", count: 0, onCount: 0, busy: false, error: null });
eq("radio bad state", sanitizeRadioTile({ state: "sideways", count: -2, onCount: 9 }).state, "unknown");
eq("radio onCount clamped", sanitizeRadioTile({ state: "on", count: 2, onCount: 9 }).onCount, 2);
eq("radio status junk", sanitizeRadioStatus("x").wifi.state, "unknown");
eq("radio can toggle on", radioCanToggle(sanitizeRadioTile({ state: "on" })), true);
eq("radio can toggle blocked retry", radioCanToggle(sanitizeRadioTile({ state: "blocked" })), true);
eq("radio cannot toggle unavailable", radioCanToggle(sanitizeRadioTile({ state: "unavailable" })), false);
eq("radio cannot toggle disabled", radioCanToggle(sanitizeRadioTile({ state: "disabled" })), false);
eq("radio cannot toggle busy", radioCanToggle(sanitizeRadioTile({ state: "off", busy: true })), false);
eq("radio target from on", radioTarget(sanitizeRadioTile({ state: "on" })), false);
eq("radio target from blocked", radioTarget(sanitizeRadioTile({ state: "blocked" })), true);
eq("radio status on", radioStatusText(sanitizeRadioTile({ state: "on", count: 1, onCount: 1 }), null), "On");
eq("radio status partial adapters", radioStatusText(sanitizeRadioTile({ state: "on", count: 2, onCount: 1 }), null), "On · 1 of 2 adapters");
eq("radio status pending wins", radioStatusText(sanitizeRadioTile({ state: "off" }), true), "Turning on…");
eq("radio status blocked", radioStatusText(sanitizeRadioTile({ state: "blocked" }), null), "Blocked by Windows. Tap to retry");
eq("radio error reverts off", radioStatusText(sanitizeRadioTile({ state: "off", error: "failed" }), null), "Could not change it. Still off");
eq("radio error reverts on", radioStatusText(sanitizeRadioTile({ state: "on", error: "timeout" }), null), "Windows did not answer. Still on");
eq("radio error denied", radioStatusText(sanitizeRadioTile({ state: "blocked", error: "denied-user" }), null), "Windows blocked this. Allow radio control, then tap again");

// File cards: default off, queue priority, labels, size format.
eq("fileCards default off", sanitizeSettings({}).fileCards, false);
eq("fileCards on kept", sanitizeSettings({ fileCards: true }).fileCards, true);
eq("fileCards junk off", sanitizeSettings({ fileCards: "yes" }).fileCards, false);
const fc = (kind: FileCard["kind"], name: string, ext: string, openBlocked = false): FileCard => ({
  kind, name, path: `C:\\x\\${name}`, dirLabel: kind === "screenshot" ? "Pictures / Screenshots" : "Downloads",
  size: 1536, ext, openBlocked, thumb: null, at: 1,
});
const dl1 = fc("download", "a.zip", "zip");
const dl2 = fc("download", "b.pdf", "pdf");
const shot = fc("screenshot", "Screenshot 1.png", "png");
eq("fc queue downloads fifo", enqueueFileCard([dl1], dl2).map((c) => c.name), ["a.zip", "b.pdf"]);
eq("fc screenshot jumps downloads", enqueueFileCard([dl1, dl2], shot).map((c) => c.name), ["Screenshot 1.png", "a.zip", "b.pdf"]);
eq("fc queue dedupes path", enqueueFileCard([dl1], dl1).length, 1);
eq("fc queue capped", enqueueFileCard([dl1, dl2, shot], fc("download", "c.mp3", "mp3")).length, 3);
eq("fc title screenshot", fileCardTitle(shot), "Screenshot saved");
eq("fc title download", fileCardTitle(dl1), "Download finished");
eq("fc copy png is image", fileCardCopyLabel(shot), "Copy image");
eq("fc copy zip is file", fileCardCopyLabel(dl1), "Copy file");
eq("fc ext label", fileCardExtLabel(fc("download", "setup.exe", "exe", true)), "EXE");
eq("fc ext label empty", fileCardExtLabel(fc("download", "README", "")), "FILE");
eq("fc size bytes", formatFileSize(512), "512 B");
eq("fc size kb", formatFileSize(1536), "1.5 KB");
eq("fc size mb", formatFileSize(12 * 1024 * 1024), "12.0 MB");
eq("fc meta blocked note", fileCardMeta(fc("download", "setup.exe", "exe", true)).includes("Open is off"), true);
eq("fc meta plain", fileCardMeta(shot), "Pictures / Screenshots \u00b7 1.5 KB");

// Collapsed pill priority: overlay > focus > media > clock.
eq("pill idle", pillDisplay({ overlay: false, focusMode: "idle", mediaHas: false }), { display: "clock", wavebeats: false });
eq("pill media", pillDisplay({ overlay: false, focusMode: "idle", mediaHas: true }), { display: "media", wavebeats: true });
eq("pill focus over media", pillDisplay({ overlay: false, focusMode: "focus", mediaHas: true }), { display: "focus", wavebeats: false });
eq("pill break over media", pillDisplay({ overlay: false, focusMode: "break", mediaHas: true }), { display: "focus", wavebeats: false });
eq("pill overlay over focus", pillDisplay({ overlay: true, focusMode: "focus", mediaHas: true }), { display: "overlay", wavebeats: false });
eq("pill stopped back to media", pillDisplay({ overlay: false, focusMode: "idle", mediaHas: true }).display, "media");
eq("fmt 0", formatFocusRemaining(0), "00:00");
eq("fmt 59s", formatFocusRemaining(59_000), "00:59");
eq("fmt 25m", formatFocusRemaining(25 * 60_000), "25:00");
eq("fmt hour", formatFocusRemaining(3_909_000), "1:05:09");
eq("fmt negative", formatFocusRemaining(-5_000), "00:00");
eq("fmt NaN", formatFocusRemaining(NaN), "00:00");
eq("progress half", focusProgress(500, 1000), 0.5);
eq("progress clamp", focusProgress(-1, 1000), 1);
eq("progress no total", focusProgress(500, undefined), 0);

// Cache prune: dated prayer keys must not pile up forever, but the stale
// offline fallback, the calendar cache and non-cache keys survive.
{
  const day = 86400_000;
  const now = 100 * day;
  const store = new Map<string, string>([
    ["c:pr3:01-01-2026:35.7,-5.8:21:0", JSON.stringify({ t: now - 31 * day, v: {} })],
    ["c:pr3:20-12-2026:35.7,-5.8:21:0", JSON.stringify({ t: now - 8 * day, v: {} })], // past 7d TTL, still fallback
    ["c:wx:35.70,-5.80:celsius", JSON.stringify({ t: now, v: {} })],
    ["c:broken", "not json"],
    ["c:notime", JSON.stringify({ v: 1 })],
    ["c:future", JSON.stringify({ t: now + day, v: 1 })],
    ["c:cal", JSON.stringify({ at: now - 90 * day, urls: "x", events: [], errors: [] })],
    ["last-ocr", "keep me"],
  ]);
  (globalThis as { localStorage?: unknown }).localStorage = {
    get length() { return store.size; },
    key: (i: number) => [...store.keys()][i] ?? null,
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  };
  pruneCache(now);
  eq("pruneCache keeps fallback/cal/other", [...store.keys()].sort(), [
    "c:cal", "c:future", "c:pr3:20-12-2026:35.7,-5.8:21:0", "c:wx:35.70,-5.80:celsius", "last-ocr",
  ]);
}
// Ask Tab: Ctrl+Tab switches, Shift reverses; plain Tab stays navigation.
const amd = (over: Partial<Parameters<typeof askModeDir>[0]>) =>
  askModeDir({ key: "Tab", ctrl: true, shift: false, alt: false, meta: false, composing: false, repeat: false, ...over });
eq("ask ctrl+tab forward", amd({}), 1);
eq("ask ctrl+shift+tab reverse", amd({ shift: true }), -1);
eq("ask plain tab is navigation", amd({ ctrl: false }), null);
eq("ask shift+tab is reverse navigation", amd({ ctrl: false, shift: true }), null);
eq("ask tab while composing (IME)", amd({ composing: true }), null);
eq("ask alt+tab left to OS", amd({ alt: true }), null);
eq("ask meta+tab left to OS", amd({ meta: true }), null);
eq("ask ctrl+tab repeat held", amd({ repeat: true }), null);
eq("ask ctrl+other key", amd({ key: "n" }), null);
// Stored idle "focus" (removed item) migrates out; other items/durations stay.
const migrated = sanitizeSettings({ idleRotation: { enabled: true, items: ["focus", "weather"], durations: { focus: 9, weather: 7 }, transition: "fade", worldTz: "" } as never });
eq("sanitize idle focus dropped", migrated.idleRotation.items, ["weather"]);
eq("sanitize idle weather duration kept", migrated.idleRotation.durations.weather, 7);
eq("sanitize idle focus duration gone", "focus" in migrated.idleRotation.durations, false);
eq("sanitize idle only-focus falls back", sanitizeSettings({ idleRotation: { items: ["focus"] } as never }).idleRotation.items, ["time"]);
console.log(fail ? `${fail} FAILED` : "ALL PASSED");
process.exit(fail ? 1 : 0);

eq("live focus+media split", liveActivities({ overlay: false, focusMode: "focus", mediaHas: true, meetingInMin: null }), { primary: "focus", secondary: "media" });
eq("live overlay wins", liveActivities({ overlay: true, focusMode: "focus", mediaHas: true, meetingInMin: 1 }), { primary: "overlay", secondary: null });
eq("live meeting urgent", liveActivities({ overlay: false, focusMode: "focus", mediaHas: true, meetingInMin: 2 }), { primary: "meeting", secondary: "focus" });
eq("live meeting bubble over media", liveActivities({ overlay: false, focusMode: "idle", mediaHas: true, meetingInMin: 9 }), { primary: "media", secondary: "meeting" });
eq("live clock", liveActivities({ overlay: false, focusMode: "idle", mediaHas: false, meetingInMin: null }), { primary: "clock", secondary: null });

eq("meeting meet link", extractJoinUrl(["Join: https://meet.google.com/abc-defg-hij."]), "https://meet.google.com/abc-defg-hij");
eq("meeting evil host rejected", extractJoinUrl(["https://meet.google.com.evil.com/x"]), undefined);
eq("meeting javascript rejected", isMeetingUrl("javascript:alert(1)"), false);
eq("meeting zoom subdomain", isMeetingUrl("https://us02web.zoom.us/j/123"), true);
eq("meeting phase soon", meetingPhase(9 * 60000, 0), "soon");
eq("meeting phase urgent", meetingPhase(60000, 0), "urgent");
eq("meeting phase live", meetingPhase(-60000, 0), "live");
const meetIcs = ["BEGIN:VCALENDAR","BEGIN:VEVENT","UID:m","SUMMARY:Call","DTSTART:20261210T150000Z","DTEND:20261210T160000Z","DESCRIPTION:Join https://teams.microsoft.com/l/meetup-join/xyz","END:VEVENT","END:VCALENDAR"].join("\r\n");
eq("ics joinUrl", parseIcs(meetIcs, "Work", new Date("2026-12-01"), new Date("2026-12-31"))[0].joinUrl, "https://teams.microsoft.com/l/meetup-join/xyz");

import { transformsFor, cleanUrl } from "../src/lib/transforms";
eq("clean url keeps id", cleanUrl("https://x.test/watch?id=42&utm_source=a&si=b"), "https://x.test/watch?id=42");
eq("clean url no tracking null", cleanUrl("https://x.test/watch?id=42"), null);
eq("transform json pretty", transformsFor('{"a":1}').map((x) => x.id), ["json-pretty", "json-min"]);
eq("transform json invalid", transformsFor("{nope").map((x) => x.id), ["json-invalid"]);
eq("transform color rgb", transformsFor("#7C5CFF")[0].output, "rgb(124, 92, 255)");
eq("transform timestamp", transformsFor("1735689600")[0].output, "2025-01-01T00:00:00.000Z");
eq("transform phone no timestamp", transformsFor("0612345678").some((x) => x.id === "timestamp"), false);
eq("transform cap", transformsFor("x".repeat(300000)), []);

import { pickAccent, PALETTE_FALLBACK } from "../src/lib/palette";
eq("palette gray fallback", pickAccent(new Uint8ClampedArray([128,128,128,255, 20,20,20,255])), PALETTE_FALLBACK);
eq("palette picks vivid red", pickAccent(new Uint8ClampedArray([230,30,40,255, 230,30,40,255, 120,120,120,255])).startsWith("rgb(2"), true);
eq("palette sanitize default on", sanitizeSettings({}).albumPalette, true);
eq("palette sanitize off kept", sanitizeSettings({ albumPalette: false }).albumPalette, false);

import { jwtTransform, redactSecrets } from "../src/lib/transforms";
const b64u = (s: string) => btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const jwtPayload = b64u(JSON.stringify({ sub: "42", name: "dark" }));
const jwtHeader = b64u(JSON.stringify({ alg: "HS256", typ: "JWT" }));
const jwt = `${jwtHeader}.${jwtPayload}.signaturepart`;
eq("jwt chip label warns", jwtTransform(jwt)?.label.includes("not verified"), true);
eq("jwt payload decoded", jwtTransform(jwt)?.output.includes('"sub": "42"'), true);
eq("jwt garbage null", jwtTransform("aaa.bbb.ccc"), null);
eq("redact bearer", redactSecrets("Authorization: Bearer abcdefgh12345678"), "Authorization: Bearer [redacted]");
eq("redact email and key", redactSecrets("mail me at a@b.co key sk-1234567890abcdefghij"), "mail me at [email redacted] key [secret redacted]");
eq("redact clean null", redactSecrets("hello world"), null);
eq("transform jwt first", transformsFor(jwt)[0].id, "jwt");

import { expandSnippet, sanitizeSnippets } from "../src/lib/snippets";
eq("snippet tokens", expandSnippet("on {date} at {time}: {clipboard}", new Date(2026, 11, 25, 9, 5), "hi", true), "on 2026-12-25 at 09:05: hi");
eq("snippet sanitize cap", sanitizeSnippets(Array.from({ length: 30 }, (_, i) => ({ id: String(i), label: "x", text: "y" }))).length, 20);
eq("snippet sanitize junk", sanitizeSnippets([{ nope: 1 }, "x", null]), []);

import { meetingElapsed } from "../src/lib/meeting";
eq("meeting elapsed mmss", meetingElapsed(0, 252_000), "Live · 04:12");
eq("meeting elapsed hours", meetingElapsed(0, 3_725_000), "Live · 1:02:05");
eq("meeting elapsed clamp", meetingElapsed(5000, 0), "Live · 00:00");

import { parseBadgeToken, yearBadge } from "../src/lib/badge";
const badgePayload = b64u(JSON.stringify({ v: 1, id: "og-1", tier: "og", holder: "alice", iat: 1, ver: "0.5.0" }));
const badgeSig = b64u("\x07".repeat(64));
eq("badge parse holder", parseBadgeToken(`PRN1.${badgePayload}.${badgeSig}`)?.badge.holder, "alice");
eq("badge parse junk", parseBadgeToken("PRN1.nope.nope"), null);
eq("badge parse wrong prefix", parseBadgeToken(`XX.${badgePayload}.${badgeSig}`), null);
eq("year badge", yearBadge(Date.UTC(2026, 0, 1)), "Local install since 2026");
eq("year badge none", yearBadge(0), null);

eq("redact luhn card", redactSecrets("card 4242 4242 4242 4242 ok"), "card [number redacted] ok");
eq("redact timestamp kept", redactSecrets("at 1735689600000 done"), null);

import { searchActions } from "../src/lib/actions";
eq("command empty daily first", searchActions("")[0].id, "panel:home");
eq("command glass settings", searchActions("glass")[0].id, "settings:widgets");
eq("command clipboard", searchActions("clipboard")[0].id, "panel:clipboard");
eq("command no match", searchActions("zzzzqq"), []);
