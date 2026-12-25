// Background jobs that run in the notch window (it is always alive):
// to-do reminders, focus timer transitions, and calendar alerts.
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FOCUS0, focusAction, useCalendar, useFocus, type Focus, sanitizeFocus } from "../lib/data";
import { fmtTime } from "../lib/hooks";
import { kvGet, kvSet, pushNote, updateTodos, useSettings, type Todo } from "../lib/store";
import { checkForUpdate } from "../lib/update";
import { prayerToday, resolvePlace } from "../lib/world";

export const OV_EVENT = "paranoia-overlay";

export type Ov = { kind: string; value: number; on: boolean; label: string; icon?: string; at: number; snoozeTodoId?: string; updateVersion?: string; meetingUrl?: string; meetingId?: string };

export function flash(label: string, icon = "bell", snoozeTodoId?: string) {
  window.dispatchEvent(new CustomEvent(OV_EVENT, { detail: { kind: "note", value: 0, on: true, label, icon, snoozeTodoId } }));
}

/** Push a to-do reminder 10 minutes out and re-arm it. */
export async function snoozeTodo(id: string) {
  const at = new Date(Date.now() + 10 * 60_000);
  const pad = (n: number) => String(n).padStart(2, "0");
  await updateTodos((todos) => todos.map((t) =>
    t.id === id
      ? { ...t, reminded: false, date: `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}`, time: `${pad(at.getHours())}:${pad(at.getMinutes())}` }
      : t,
  ));
  flash("Snoozed 10 minutes", "bell");
}

async function notify(title: string, body: string, kind: string, icon: string, updateVersion?: string) {
  if (updateVersion) {
    window.dispatchEvent(new CustomEvent(OV_EVENT, { detail: { kind: "note", value: 0, on: true, label: `Update v${updateVersion} dropped`, icon, updateVersion } }));
  } else flash(`${title}${body ? " · " + body : ""}`, icon);
  await pushNote(title, body, kind);
  try {
    let ok = await isPermissionGranted();
    if (!ok) ok = (await requestPermission()) === "granted";
    if (ok) sendNotification({ title, body });
  } catch {
    /* toast not available; the notch flash and Today list still show it */
  }
}

export function Services({ panelOpen = false }: { panelOpen?: boolean }) {
  // First-run stamp for the install-year badge: written once, never moved.
  useEffect(() => {
    void kvGet<number>("firstRunUtc", 0).then((v) => {
      if (!v) void kvSet("firstRunUtc", Date.now());
    }).catch(() => {});
  }, []);
  const [s] = useSettings();
  const [focus] = useFocus();
  const { events } = useCalendar(s.icalUrls);
  const alerted = useRef(new Set<string>());

  // To-do reminders.
  const checkingTodos = useRef(false);
  useEffect(() => {
    const check = async () => {
      if (checkingTodos.current) return; // no overlapping reminder passes
      checkingTodos.current = true;
      try {
        const now = Date.now();
        const due: { t: Todo; missed: boolean }[] = [];
        // Merge by id on the freshest list, serialized with panel edits.
        await updateTodos((todos) => {
          let changed = false;
          const next = todos.map((t) => {
            if (!t.remind || t.reminded || t.done || !t.date) return t;
            const [y, m, d] = t.date.split("-").map(Number);
            const [hh, mm] = (/^\d{2}:\d{2}$/.test(t.time ?? "") ? t.time! : "09:00").split(":").map(Number);
            const at = new Date(y, m - 1, d, hh, mm).getTime();
            if (!Number.isFinite(at) || at > now) return t;
            changed = true;
            due.push({ t, missed: now - at >= 6 * 3600_000 });
            return { ...t, reminded: true };
          });
          return changed ? next : todos;
        });
        for (const { t, missed } of due) {
          if (missed) {
            void pushNote("Missed reminder", t.text, "reminder");
          } else {
            flash(`Reminder · ${t.text}`, "bell", t.id);
            void pushNote("Reminder", t.text, "reminder");
            void (async () => { try { let ok = await isPermissionGranted(); if (!ok) ok = (await requestPermission()) === "granted"; if (ok) sendNotification({ title: "Reminder", body: t.text }); } catch { /* flash + note still show */ } })();
          }
        }
      } catch { /* next pass retries */ } finally {
        checkingTodos.current = false;
      }
    };
    check();
    const id = setInterval(check, 15_000);
    return () => clearInterval(id);
  }, []);

  // Focus timer: when time is up, move focus -> break -> idle.
  useEffect(() => {
    if (!focus.endsAt) return;
    const ms = focus.endsAt - Date.now();
    const id = setTimeout(async () => {
      if (focus.mode === "focus") {
        await focusAction("skip", s.focusMinutes, s.breakMinutes);
        const body = `Take a ${s.breakMinutes}-minute break.`;
        // Ring only for a session that just ended, not one that ran out while Paranoia was closed.
        if (s.focusAlarm && Date.now() - (focus.endsAt ?? 0) < 2 * 60_000) {
          await pushNote("Focus session done", body, "focus");
          const sessions = sanitizeFocus(await kvGet<Focus>("focus", FOCUS0)).sessions;
          try {
            await invoke("alarm_ring", {
              info: { kind: "focus", title: "Focus session done", body: `${body} Session ${sessions} today.` },
              pauseMusic: s.alarmPauseMusic,
              fullscreen: s.alarmFullscreen,
            });
          } catch {
            await notify("Focus session done", body, "focus", "timer");
          }
        } else {
          await notify("Focus session done", body, "focus", "timer");
        }
      } else {
        await focusAction("reset", s.focusMinutes, s.breakMinutes);
        await notify("Break is over", "Ready for the next focus session?", "focus", "timer");
      }
    }, Math.max(0, ms));
    return () => clearTimeout(id);
  }, [focus.endsAt, focus.mode, s.focusMinutes, s.breakMinutes, s.focusAlarm, s.alarmPauseMusic, s.alarmFullscreen]);

  // Calendar: alert 10 minutes before timed events. Joinable meetings
  // get a second, actionable card inside 2 minutes (Join / Snooze 5m /
  // Dismiss), keyed by occurrence so recurring series dismiss per date.
  // id -> snooze-until value the card was last shown for. Snoozing
  // writes a new until, so the card can fire again once it passes
  // instead of the first showing swallowing the re-alert forever.
  const meetingAlerted = useRef(new Map<string, number>());
  useEffect(() => {
    let alive = true;
    const check = async () => {
      const now = Date.now();
      for (const e of events) {
        if (e.allDay) continue;
        const dt = e.start.getTime() - now;
        if (dt > 0 && dt <= 10 * 60_000 && !alerted.current.has(e.id)) {
          alerted.current.add(e.id);
          void notify(e.title, `Starts at ${fmtTime(e.start, s.use24h)}${e.location ? " · " + e.location : ""}`, "calendar", "today");
        }
        if (e.joinUrl && dt <= 2 * 60_000 && dt >= -5 * 60_000) {
          const [dismissed, snoozedUntil] = await Promise.all([
            kvGet<boolean>(`meetingDismiss:${e.id}`, false),
            kvGet<number>(`meetingSnooze:${e.id}`, 0),
          ]).catch(() => [false, 0] as const);
          if (!alive || dismissed || snoozedUntil > now) continue;
          if (meetingAlerted.current.get(e.id) === snoozedUntil) continue;
          meetingAlerted.current.set(e.id, snoozedUntil);
          const mins = Math.max(0, Math.ceil(dt / 60_000));
          window.dispatchEvent(new CustomEvent(OV_EVENT, {
            detail: { kind: "note", value: 0, on: true, icon: "today", meetingUrl: e.joinUrl, meetingId: e.id,
              label: dt > 0 ? `${e.title} in ${mins}m` : `${e.title} started` },
          }));
        }
      }
    };
    void check();
    const id = setInterval(() => void check(), 15_000);
    return () => { alive = false; clearInterval(id); };
  }, [events, s.use24h]);

  // Prayer time: Windows toast + notch flash when a prayer arrives.
  const prayerAlerted = useRef(new Set<string>());
  const checkingPrayer = useRef(false);
  useEffect(() => {
    let alive = true;
    const check = async () => {
      if (checkingPrayer.current) return;
      checkingPrayer.current = true;
      try {
      const place = await resolvePlace(s.useMyLocation, s.place).catch(() => null);
      if (!place || !alive) return;
      const r = await prayerToday(place, s.prayerMethod, s.prayerSchool).catch(() => null);
      if (!r || !alive) return;
      for (const t of r.times) {
        if (t.name === "Sunrise") continue;
        const key = `${t.name}:${t.at.getTime()}`;
        const dt = t.at.getTime() - Date.now();
        if (dt <= 0 && dt > -5 * 60_000 && !prayerAlerted.current.has(key)) {
          prayerAlerted.current.add(key);
          void notify(`${t.name} prayer`, fmtTime(t.at, s.use24h), "prayer", "moon");
        }
      }
      } finally {
        checkingPrayer.current = false;
      }
    };
    void check();
    // A8: align minute ticks to the :00 boundary, then every 60s.
    let id = 0;
    const arm = () => {
      const d = new Date();
      id = window.setTimeout(() => { void check(); id = window.setInterval(check, 60_000); },
        60_000 - (d.getSeconds() * 1000 + d.getMilliseconds()) + 30);
    };
    arm();
    return () => { alive = false; window.clearTimeout(id); window.clearInterval(id); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [s.useMyLocation, JSON.stringify(s.place), s.prayerMethod, s.prayerSchool, s.use24h]);

  // Windows notifications mirrored into the island (opt-in, default off).
  // Backend reads GetAccessStatus only (never prompts on poll); denied is
  // an explicit state the Calendar list shows, not a silent empty list.
  // Poll 15s while the panel is open, 60s hint otherwise. First read is
  // history (no flash); Paranoia's own toasts are skipped by AUMID.
  const seenWin = useRef<Set<number> | null>(null);
  const checkingWin = useRef(false);
  const winStatus = useRef("");
  useEffect(() => {
    if (!s.winNotifications) { seenWin.current = null; return; }
    let alive = true;
    const check = async () => {
      if (checkingWin.current) return; // no overlapping poll passes
      checkingWin.current = true;
      try {
        const r = await invoke<{ status: string; items: { id: number; app: string; aumid: string; title: string; body: string; ts: number }[] }>(
          "win_notifications_recent",
        );
        if (!alive) return;
        if (r.status !== winStatus.current) {
          winStatus.current = r.status;
          void kvSet("winNoteStatus", r.status);
        }
        if (r.status !== "allowed") return;
        if (seenWin.current === null) {
          seenWin.current = new Set(r.items.map((i) => i.id));
          return;
        }
        for (const i of r.items) {
          if (seenWin.current.has(i.id)) continue;
          seenWin.current.add(i.id);
          if (/paranoia/i.test(i.aumid || i.app)) continue;
          const label = [i.app, i.title].filter(Boolean).join(" · ");
          flash(label || "Notification", "bell");
          void pushNote(i.title || i.app || "Notification", i.body, "windows", i.ts > 0 ? i.ts : undefined, i.id);
        }
      } catch {
        /* listener unavailable: stay quiet */
      } finally {
        checkingWin.current = false;
      }
    };
    void check();
    const id = setInterval(check, panelOpen ? 15_000 : 60_000);
    return () => { alive = false; clearInterval(id); };
  }, [s.winNotifications, panelOpen]);

  // Water reminder: off by default, pill flash every chosen interval.
  useEffect(() => {
    if (!s.waterReminder) return;
    const id = setInterval(() => flash("Time to drink water", "drop"), s.waterReminderMinutes * 60_000);
    return () => clearInterval(id);
  }, [s.waterReminder, s.waterReminderMinutes]);

  // Update check: at most once a day, silent unless a newer release exists
  // (no release published yet = 404 = no nag). Notify once per version.
  useEffect(() => {
    if (!s.autoUpdateCheck) return;
    let alive = true;
    let checking = false;
    const check = async () => {
      if (checking) return;
      checking = true;
      try {
      const last = await kvGet<number>("lastUpdateCheck", 0);
      if (Date.now() - last < 24 * 3600_000) return;
      const r = await checkForUpdate();
      if (!alive) return;
      // Only a successful check starts the 24h clock; an error retries
      // on the next periodic pass instead of going quiet for a day.
      if (r.state !== "error") await kvSet("lastUpdateCheck", Date.now());
      if (r.state !== "update") return;
      const told = await kvGet<string>("notifiedUpdateVersion", "");
      if (told === r.version) return;
      await kvSet("notifiedUpdateVersion", r.version);
      void notify("Paranoia update available", `Version ${r.version} is out.`, "update", "spark", r.version);
      } finally {
        checking = false;
      }
    };
    const t = setTimeout(() => void check(), 30_000);
    const id = setInterval(() => void check(), 6 * 3600_000);
    return () => { alive = false; clearTimeout(t); clearInterval(id); };
  }, [s.autoUpdateCheck]);

  return null;
}
