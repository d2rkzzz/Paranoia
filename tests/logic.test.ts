// Run: npm run test:logic  (pure logic checks, no Tauri needed)
import { evaluate } from "../src/lib/math";
import { parseLrc, lineAt, cleanTitle } from "../src/lib/lyrics";
import { parseIcs } from "../src/lib/ical";
import { moon, methodFor, prayerInstant, pickNextPrayer } from "../src/lib/world";

let fail = 0;
const eq = (name: string, got: unknown, want: unknown) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) fail++;
  console.log(`${ok ? "PASS" : "FAIL"} ${name}: got ${JSON.stringify(got)}${ok ? "" : ` want ${JSON.stringify(want)}`}`);
};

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


// Prayer instants: Aladhan offset suffix is authoritative (Africa/Casablanca
// tz databases disagree for Dec 2026 — suffix +00 vs Windows clock +01).
const pday = { y: 2026, m: 12, d: 13 };
eq("prayer suffix +00", prayerInstant(pday, "17:16 (+00)", "Africa/Casablanca").toISOString(), "2026-12-13T17:16:00.000Z");
eq("prayer suffix +01", prayerInstant(pday, "18:16 (+01)", "Africa/Casablanca").toISOString(), "2026-12-13T17:16:00.000Z");
eq("prayer suffix -05", prayerInstant(pday, "17:16 (-05)", "America/New_York").toISOString(), "2026-12-13T22:16:00.000Z");
eq("prayer suffix no colon", prayerInstant(pday, "17:16 (+0530)", "Asia/Kolkata").toISOString(), "2026-12-13T11:46:00.000Z");
eq("prayer no suffix zone fallback", prayerInstant(pday, "20:00", "Asia/Dubai").toISOString(), "2026-12-13T16:00:00.000Z");
const tangier = ["Fajr 05:48 (+00)", "Sunrise 07:24 (+00)", "Dhuhr 12:22 (+00)", "Asr 14:53 (+00)", "Maghrib 17:16 (+00)", "Isha 18:37 (+00)"]
  .map((x) => { const [name, ...rest] = x.split(" "); return { name, at: prayerInstant(pday, rest.join(" "), "Africa/Casablanca") }; });
eq("next 5m before Maghrib", pickNextPrayer(tangier, Date.parse("2026-12-13T17:11:00Z"))?.name, "Maghrib");
eq("next after Maghrib", pickNextPrayer(tangier, Date.parse("2026-12-13T17:20:00Z"))?.name, "Isha");
eq("next after Isha none", pickNextPrayer(tangier, Date.parse("2026-12-13T19:00:00Z")), undefined);
eq("next skips Sunrise", pickNextPrayer(tangier, Date.parse("2026-12-13T06:00:00Z"))?.name, "Dhuhr");

console.log(fail ? `${fail} FAILED` : "ALL PASSED");
process.exit(fail ? 1 : 0);
