import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useEvent } from "./hooks";

/** Keep awake status from Rust. minutes 0 = until turned off. Only the
 *  preferred duration persists; the app always boots Off. */
export type AwakeStatus = { active: boolean; minutes: number; endsAtMs: number | null };

export const AWAKE_DURATIONS = [30, 60, 120, 0] as const;

export const awakeLabel = (minutes: number) =>
  minutes === 0 ? "Until off" : minutes === 60 ? "1h" : minutes === 120 ? "2h" : `${minutes}m`;

/** Snap any value to an offered duration (mirrors the Rust sanitizer). */
export function sanitizeAwakeMinutes(minutes: unknown): number {
  const m = typeof minutes === "number" && Number.isFinite(minutes) ? Math.floor(minutes) : 60;
  if (m === 0) return 0;
  if (m <= 30) return 30;
  if (m <= 60) return 60;
  return 120;
}

export function sanitizeAwakeStatus(v: unknown): AwakeStatus {
  const o = (v ?? {}) as Partial<AwakeStatus>;
  const active = o.active === true;
  const endsAtMs =
    active && typeof o.endsAtMs === "number" && Number.isFinite(o.endsAtMs) ? o.endsAtMs : null;
  return { active, minutes: sanitizeAwakeMinutes(o.minutes), endsAtMs };
}

/** "42m left" / "1h 5m left" / "until you turn it off". */
export function awakeLeftText(status: AwakeStatus, nowMs: number): string {
  if (!status.active) return "Off";
  if (status.endsAtMs === null) return "On until you turn it off";
  const left = Math.max(0, status.endsAtMs - nowMs);
  const mins = Math.ceil(left / 60_000);
  if (mins >= 60) return `On · ${Math.floor(mins / 60)}h ${mins % 60}m left`;
  return `On · ${mins}m left`;
}

const OFF: AwakeStatus = { active: false, minutes: 60, endsAtMs: null };

export function useAwake(): AwakeStatus {
  const [status, setStatus] = useState<AwakeStatus>(OFF);
  useEvent<AwakeStatus>("keep-awake", (s) => setStatus(sanitizeAwakeStatus(s)));
  useEffect(() => {
    let live = true;
    invoke<AwakeStatus>("keep_awake_get")
      .then((s) => {
        if (live) setStatus(sanitizeAwakeStatus(s));
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  return status;
}

export const keepAwakeOn = (minutes: number) =>
  invoke("keep_awake_on", { minutes: sanitizeAwakeMinutes(minutes) });
export const keepAwakeOff = () => invoke("keep_awake_off");
