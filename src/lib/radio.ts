import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { useEvent } from "./hooks";

/** Wi-Fi / Bluetooth tile state from Rust. The state is always what
 *  Windows last reported, never the target of a click: a refused
 *  toggle reverts to the re-read state with an error category. */
export type RadioKind = "wifi" | "bluetooth";
export type RadioState = "unknown" | "unavailable" | "blocked" | "on" | "off" | "disabled";
export type RadioTile = {
  state: RadioState;
  count: number;
  onCount: number;
  busy: boolean;
  error: string | null;
};
export type RadioStatus = { wifi: RadioTile; bluetooth: RadioTile };

const STATES: RadioState[] = ["unknown", "unavailable", "blocked", "on", "off", "disabled"];
const UNKNOWN: RadioTile = { state: "unknown", count: 0, onCount: 0, busy: false, error: null };

export function sanitizeRadioTile(v: unknown): RadioTile {
  const o = (v ?? {}) as Partial<RadioTile>;
  const num = (n: unknown) =>
    typeof n === "number" && Number.isFinite(n) && n > 0 ? Math.floor(n) : 0;
  const count = num(o.count);
  return {
    state: STATES.includes(o.state as RadioState) ? (o.state as RadioState) : "unknown",
    count,
    onCount: Math.min(num(o.onCount), count),
    busy: o.busy === true,
    error: typeof o.error === "string" && o.error ? o.error : null,
  };
}

export function sanitizeRadioStatus(v: unknown): RadioStatus {
  const o = (v ?? {}) as Partial<RadioStatus>;
  return { wifi: sanitizeRadioTile(o.wifi), bluetooth: sanitizeRadioTile(o.bluetooth) };
}

/** Blocked and Unknown stay clickable: the click is the explicit
 *  retry that may re-ask Windows for access. Unavailable (no adapter)
 *  and Disabled (airplane mode / hardware switch) cannot change. */
export function radioCanToggle(tile: RadioTile): boolean {
  return !tile.busy && tile.state !== "unavailable" && tile.state !== "disabled";
}

/** Clicking On turns off; anything else asks for On. */
export const radioTarget = (tile: RadioTile): boolean => tile.state !== "on";

export function radioErrorText(error: string, tile: RadioTile): string {
  const still = tile.state === "on" ? "Still on" : tile.state === "off" ? "Still off" : "No change";
  switch (error) {
    case "denied-user":
      return "Windows blocked this. Allow radio control, then tap again";
    case "denied-system":
      return "Blocked by Windows policy";
    case "disabled":
      return "Disabled by Windows. Check airplane mode";
    case "partial":
      return `Some adapters did not change. ${still === "No change" ? "" : still}`.trim();
    case "timeout":
      return `Windows did not answer. ${still}`;
    default:
      return tile.state === "unknown"
        ? "Could not read radio state. Tap to retry"
        : `Could not change it. ${still}`;
  }
}

export function radioStatusText(tile: RadioTile, pending: boolean | null): string {
  if (pending !== null) return pending ? "Turning on…" : "Turning off…";
  if (tile.busy) return "Working…";
  if (tile.error) return radioErrorText(tile.error, tile);
  switch (tile.state) {
    case "on":
      return tile.count > 1 && tile.onCount < tile.count
        ? `On · ${tile.onCount} of ${tile.count} adapters`
        : "On";
    case "off":
      return "Off";
    case "blocked":
      return "Blocked by Windows. Tap to retry";
    case "unavailable":
      return "No adapter found";
    case "disabled":
      return "Disabled by Windows";
    default:
      return "Checking…";
  }
}

/** Tiles + toggle. Mounting asks Rust to refresh (access is requested
 *  once there, never in a loop); StateChanged events keep the tiles in
 *  sync with Quick Settings afterwards. */
export function useRadios(): {
  status: RadioStatus;
  pending: Record<RadioKind, boolean | null>;
  toggle: (kind: RadioKind) => void;
} {
  const [status, setStatus] = useState<RadioStatus>({ wifi: UNKNOWN, bluetooth: UNKNOWN });
  const [pending, setPending] = useState<Record<RadioKind, boolean | null>>({
    wifi: null,
    bluetooth: null,
  });
  const acked = useRef<Record<RadioKind, boolean>>({ wifi: false, bluetooth: false });
  const seenBusy = useRef<Record<RadioKind, boolean>>({ wifi: false, bluetooth: false });
  const latest = useRef<RadioStatus>({ wifi: UNKNOWN, bluetooth: UNKNOWN });
  const timers = useRef<Record<RadioKind, number>>({ wifi: 0, bluetooth: 0 });

  useEffect(() => {
    void invoke("radio_refresh").catch(() => {
      setStatus((s) => ({
        wifi: { ...s.wifi, error: s.wifi.error ?? "failed" },
        bluetooth: { ...s.bluetooth, error: s.bluetooth.error ?? "failed" },
      }));
    });
    const t = timers.current;
    return () => {
      window.clearTimeout(t.wifi);
      window.clearTimeout(t.bluetooth);
    };
  }, []);

  useEvent<RadioStatus>("radios", (raw) => {
    const next = sanitizeRadioStatus(raw);
    latest.current = next;
    for (const kind of ["wifi", "bluetooth"] as const) {
      if (next[kind].busy) seenBusy.current[kind] = true;
    }
    setStatus(next);
    // A settled (not busy) event after our command was queued ends the
    // spinner; events before the ack are someone else's change.
    setPending((p) => {
      const out = { ...p };
      for (const kind of ["wifi", "bluetooth"] as const) {
        if (p[kind] !== null && acked.current[kind] && !next[kind].busy) {
          out[kind] = null;
          acked.current[kind] = false;
    seenBusy.current[kind] = false;
          window.clearTimeout(timers.current[kind]);
        }
      }
      return out.wifi === p.wifi && out.bluetooth === p.bluetooth ? p : out;
    });
  });

  const toggle = (kind: RadioKind) => {
    const tile = status[kind];
    if (pending[kind] !== null || !radioCanToggle(tile)) return;
    const on = radioTarget(tile);
    acked.current[kind] = false;
    seenBusy.current[kind] = false;
    setPending((p) => ({ ...p, [kind]: on }));
    // Spinner must not spin forever if Windows never answers: clear
    // it and say so; a late event still corrects the tile.
    window.clearTimeout(timers.current[kind]);
    timers.current[kind] = window.setTimeout(() => {
      setPending((p) => ({ ...p, [kind]: null }));
      setStatus((s) => ({ ...s, [kind]: { ...s[kind], busy: false, error: "timeout" } }));
    }, 12_000);
    void invoke("radio_set", { kind, on })
      .then(() => {
        acked.current[kind] = true;
        // The worker may have finished before this ack landed (instant
        // denial): if no busy event shows up shortly and the tile is
        // settled, the toggle is already done.
        window.setTimeout(() => {
          if (!seenBusy.current[kind] && !latest.current[kind].busy) {
            window.clearTimeout(timers.current[kind]);
            setPending((p) => (p[kind] === null ? p : { ...p, [kind]: null }));
          }
        }, 600);
      })
      .catch(() => {
        window.clearTimeout(timers.current[kind]);
        setPending((p) => ({ ...p, [kind]: null }));
        setStatus((s) => ({ ...s, [kind]: { ...s[kind], error: "failed" } }));
      });
  };

  return { status, pending, toggle };
}
