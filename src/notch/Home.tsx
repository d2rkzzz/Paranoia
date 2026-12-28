import { invoke } from "@tauri-apps/api/core";
import { memo, useEffect, useRef, useState, type CSSProperties } from "react";
import { Icon } from "../ui/Icon";
import { fmtDur, mediaControl, mediaSelect, useEvent, usePanelOpen, type Media } from "../lib/hooks";
import { useLyrics, type Lyrics } from "../lib/lyrics";
import { useSettings, type WidgetId } from "../lib/store";
import { useMotionOK } from "../lib/motion";
import { Widget, WIDGETS } from "../widgets/Widgets";

function LyricsView({ ly, idx, onSeek, minimal }: { ly: Lyrics | undefined; idx: number; onSeek: (timeSec: number) => void; minimal?: boolean }) {
  if (ly === undefined) return (
    <div className="lyrics ly-skel" role="status" aria-busy="true" aria-label="Loading lyrics">
      {(minimal ? [44, 68, 82, 57, 71] : [52, 76, 61]).map((w, i) => (
        <div key={i} className={`ly-skel-row${i === (minimal ? 2 : 1) ? " cur" : ""}`}><span style={{ width: `${w}%` }} /></div>
      ))}
    </div>
  );
  if (ly === null) return <div className="lyrics ly-state"><div className="ly">No lyrics found on LRCLIB</div></div>;
  if (ly.instrumental) return <div className="lyrics ly-state"><div className="ly ly-pulse">♪ Instrumental ♪</div></div>;
  if (!ly.synced.length) {
    const first = ly.plain.split("\n").filter(Boolean).slice(0, 3);
    return (
      <div className="lyrics ly-unsynced">
        {first.map((l, i) => <div key={i} className="ly">{l}</div>)}
        <div className="ly" style={{ fontSize: 11 }}>Unsynced lyrics</div>
      </div>
    );
  }
  // Before the first line (idx < 0) the "next" line is the first synced line.
  const prev = idx > 0 ? ly.synced[idx - 1] : undefined;
  const cur = idx >= 0 ? ly.synced[idx] : undefined;
  const next = idx < 0 ? ly.synced[0] : ly.synced[idx + 1];
  const line = (cls: string, l: { t: number; text: string } | undefined, fallback = "") =>
    l ? (
      <button key={`${cls}-${l.t}-${l.text}`} type="button" className={`ly ${cls} ellipsis ly-seek`} title={`Jump to ${fmtDur(l.t)}`} aria-label={`Jump to ${fmtDur(l.t)}: ${l.text || "instrumental"}`} onClick={() => onSeek(l.t)}>
        {l.text || "♪"}
      </button>
    ) : (
      <div key={`${cls}-empty`} className={`ly ${cls} ellipsis`}>{fallback}</div>
    );
  return (
    <div className="lyrics ly-synced">
      {line("ly-prev", prev)}
      {cur ? line("cur ly-in", cur) : <div className="ly cur ly-in ellipsis">♪</div>}
      {line("ly-next", next)}
    </div>
  );
}

/** System volume: speaker button (mute/unmute) + slider, in the controls row. */
function VolumeBar() {
  const [vol, setVol] = useState<number | null>(null); // 0-100, null until the first read lands
  const [muted, setMuted] = useState<boolean | null>(null); // null = unknown, never shown as unmuted
  const dragging = useRef(false);
  const muteSeq = useRef(0);
  useEffect(() => {
    invoke<[number, boolean]>("volume_get")
      .then(([v, m]) => {
        setVol(Math.round(v * 100));
        setMuted(m);
      })
      .catch(() => { /* stays unknown/disabled until an overlay event lands */ });
    const up = () => {
      dragging.current = false;
    };
    const switched = () => {
      invoke<[number, boolean]>("volume_get")
        .then(([v, m]) => { setVol(Math.round(v * 100)); setMuted(m); })
        .catch(() => {});
    };
    window.addEventListener("paranoia-output-switched", switched);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    window.addEventListener("blur", up);
    return () => {
      window.removeEventListener("paranoia-output-switched", switched);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      window.removeEventListener("blur", up);
    };
  }, []);
  // The sysmon poller broadcasts every volume/mute change (media keys, other
  // apps, and echoes of our own slider), so no polling is needed here. While
  // dragging, local state leads and echoes are ignored so they can't fight it.
  useEvent<{ kind: string; value: number; on: boolean }>("overlay", (o) => {
    if (o.kind !== "volume" || dragging.current) return;
    setVol(Math.round(o.value * 100));
    setMuted(o.on);
  });
  const shown = vol ?? 0;
  return (
    <span className={`volume-bar${muted ? " muted" : ""}`}>
      <button
        className="sec volume-btn"
        title={muted ? "Unmute" : "Mute"}
        aria-label={muted ? "Unmute" : "Mute"}
        aria-pressed={!!muted}
        disabled={muted === null}
        onClick={() => {
          if (muted === null) return;
          const m = !muted;
          const seq = ++muteSeq.current;
          setMuted(m);
          // Optimistic, but a failed set reverts instead of lying. A newer
          // toggle wins: its state must not be reverted by this failure.
          void invoke("volume_set_mute", { muted: m }).catch(() => { if (muteSeq.current === seq) setMuted(!m); });
        }}
      >
        <span className={`morph-icon morph-sm ${muted || shown === 0 ? "is-b" : "is-a"}`} aria-hidden="true">
          <span className="morph-a"><Icon name="volume" size={19} /></span>
          <span className="morph-b"><Icon name="mute" size={19} /></span>
        </span>
      </button>
      <input
        className="volume-slider"
        type="range"
        min={0}
        max={100}
        step={1}
        value={shown}
        disabled={vol === null}
        style={{ "--vol": `${shown}%` } as CSSProperties}
        title={`Volume ${shown}%`}
        aria-label="Volume"
        onPointerDown={() => {
          dragging.current = true;
        }}
        onChange={(e) => {
          const v = Number(e.target.value);
          setVol(v);
          if (muted && v > 0) {
            const seq = ++muteSeq.current;
            setMuted(false);
            void invoke("volume_set_mute", { muted: false }).catch(() => { if (muteSeq.current === seq) setMuted(true); });
          }
          void invoke("volume_set", { value: v / 100 }).catch(() => {
            // Re-read the real level so the slider does not lie.
            void invoke<[number, boolean]>("volume_get").then(([rv, rm]) => { setVol(Math.round(rv * 100)); setMuted(rm); }).catch(() => {});
          });
        }}
      />
    </span>
  );
}

/** Discord-style mic / output mute toggles, top-right of the player. */
function AudioToggles() {
  const [mic, setMic] = useState<boolean | null>(null);
  const [out, setOut] = useState<boolean | null>(null);
  useEffect(() => {
    invoke<boolean | null>("mic_get").then(setMic).catch(() => { /* unknown: stays disabled */ });
    invoke<[number, boolean]>("volume_get").then(([, m]) => setOut(m)).catch(() => { /* unknown: stays disabled */ });
    const switched = () => {
      invoke<[number, boolean]>("volume_get").then(([, m]) => setOut(m)).catch(() => {});
    };
    window.addEventListener("paranoia-output-switched", switched);
    return () => window.removeEventListener("paranoia-output-switched", switched);
  }, []);
  // Output mute also changes from the slider speaker / media keys.
  useEvent<{ kind: string; value: number; on: boolean }>("overlay", (o) => {
    if (o.kind === "volume") setOut(o.on);
    if (o.kind === "mic") setMic(o.on);
  });
  const btn = (
    muted: boolean | null,
    icon: string,
    label: string,
    toggle: (m: boolean) => void,
  ) => (
    <button
      className={`audio-toggle${muted ? " muted" : ""}`}
      title={muted ? `Unmute ${label}` : `Mute ${label}`}
      aria-label={muted ? `Unmute ${label}` : `Mute ${label}`}
      aria-pressed={!!muted}
      disabled={muted === null}
      onClick={() => muted !== null && toggle(!muted)}
    >
      <span className="audio-ico"><Icon name={icon} size={17} /></span>
    </button>
  );
  return (
    <span className="audio-toggles">
      {btn(mic, "mic", "microphone", (m) => { setMic(m); void invoke<boolean>("mic_set_mute", { muted: m }).then(setMic).catch(() => { void invoke<boolean | null>("mic_get").then(setMic).catch(() => setMic(!m)); }); })}
      {btn(out, "headset", "output", (m) => { setOut(m); void invoke("volume_set_mute", { muted: m }).catch(() => setOut(!m)); })}
    </span>
  );
}

type AudioOutput = { id: string; name: string; isDefault: boolean };

/** Quick output switcher: current device chip beside the mute toggles,
 *  popover list below it. Switching is optimistic; a refused switch
 *  reverts the check and says so in the popover instead of lying. */
function OutputSwitcher() {
  const [devices, setDevices] = useState<AudioOutput[] | null>(null);
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState("");
  const rootRef = useRef<HTMLSpanElement>(null);
  const chipRef = useRef<HTMLButtonElement>(null);
  const timer = useRef(0);
  const panelOpen = usePanelOpen();
  const refresh = () => {
    invoke<AudioOutput[]>("audio_outputs")
      .then((list) => { setDevices(list); setError(""); })
      .catch(() => setError("Audio devices are unavailable."));
  };
  // Fresh list each time the panel opens: headsets come and go while the
  // pill is collapsed, and a stale list would offer dead devices.
  useEffect(() => {
    if (panelOpen) refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [panelOpen]);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const close = () => {
    if (!open) return;
    setOpen(false);
    setClosing(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setClosing(false), 160);
  };
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) close();
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  const current = devices?.find((d) => d.isDefault) ?? devices?.[0];
  const pick = (d: AudioOutput) => {
    if (busy || d.isDefault) { close(); return; }
    const before = devices;
    setBusy(d.id);
    setError("");
    setDevices((list) => list?.map((x) => ({ ...x, isDefault: x.id === d.id })) ?? list);
    invoke<AudioOutput[]>("audio_output_set", { id: d.id })
      .then((list) => {
        setDevices(list);
        setBusy(null);
        close();
        // Volume/mute belong to the new device now; nudge the slider and
        // toggles to re-read instead of showing the old device's level.
        void invoke<[number, boolean]>("volume_get").catch(() => {});
        window.dispatchEvent(new CustomEvent("paranoia-output-switched"));
      })
      .catch((e) => {
        setDevices(before);
        setBusy(null);
        setError(typeof e === "string" ? e : "Windows refused the output switch.");
      });
  };
  return (
    <span className="output-switch" ref={rootRef}>
      <button
        ref={chipRef}
        type="button"
        className={`output-chip${open ? " open" : ""}`}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={current ? `Audio output: ${current.name}. Switch output` : "Audio output. Switch output"}
        title={current ? `Output: ${current.name}` : "Switch audio output"}
        onClick={() => {
          if (open) return close();
          setClosing(false);
          setOpen(true);
          refresh();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape" && open) { e.preventDefault(); e.stopPropagation(); close(); }
        }}
      >
        <Icon name="headset" size={15} />
        <span className="output-name ellipsis">{current?.name ?? "Output"}</span>
        <span className="drop-chev"><Icon name="chevR" size={12} /></span>
      </button>
      {(open || closing) && (
        <div
          role="listbox"
          aria-label="Audio output"
          className={`drop-menu output-menu${open ? " is-open" : " is-closing"}`}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              close();
              chipRef.current?.focus();
            }
          }}
        >
          <div className="output-head">Audio output</div>
          {devices === null && !error && <div className="output-note">Looking for outputs…</div>}
          {devices !== null && devices.length === 0 && <div className="output-note">No active outputs found.</div>}
          {devices?.map((d) => (
            <button
              key={d.id}
              type="button"
              role="option"
              aria-selected={d.isDefault}
              disabled={busy !== null}
              className={`drop-item${d.isDefault ? " on" : ""}`}
              title={d.name}
              onClick={() => pick(d)}
            >
              <span className="ellipsis">{d.name}</span>
              {busy === d.id ? <span className="output-busy">Switching…</span> : d.isDefault && <Icon name="check" size={12} />}
            </button>
          ))}
          {devices !== null && devices.length === 1 && !error && (
            <div className="output-note">Only one output is active.</div>
          )}
          {error && <div className="output-note error" role="alert">{error}</div>}
        </div>
      )}
    </span>
  );
}

export const Home = memo(function Home({ media, cover, position }: { media: Media; cover: string | null; position: number }) {
  const [s, patch] = useSettings();
  // One source of truth: s.lyrics drives the panel slot AND the collapsed
  // pill in both modes. A separate slot state desynced from the pill, and
  // the pill also gates on lyricsInPill, so turning lyrics on here must
  // set both flags or the off-pill stays on the clock.
  const toggleLyrics = (v: boolean) => patch({ lyrics: v, lyricsInPill: v });
  const { ly, idx } = useLyrics(media, position, s.lyrics);
  // Forced skeleton on the lyrics toggle: cached lyrics resolve instantly,
  // so without this hold the skeleton never paints and the split just pops
  // in. 900ms minimum, every toggle-on, cache or not.
  const [skelHold, setSkelHold] = useState(false);
  const prevLyrics = useRef(false);
  useEffect(() => {
    const was = prevLyrics.current;
    prevLyrics.current = s.lyrics;
    if (!s.lyrics || was) return;
    setSkelHold(true);
    const t = window.setTimeout(() => setSkelHold(false), 900);
    return () => window.clearTimeout(t);
  }, [s.lyrics]);
  const selectWidget = (slot: 0 | 1, id: WidgetId) => {
    if (s.widgets[slot === 0 ? 1 : 0] === id) return;
    const w: [WidgetId, WidgetId] = [...s.widgets];
    w[slot] = id;
    patch({ widgets: w });
  };
  const swap = (slot: 0 | 1) => {
    const ids = WIDGETS.map((w) => w.id);
    const other = s.widgets[slot === 0 ? 1 : 0];
    let i = ids.indexOf(s.widgets[slot]);
    let next: WidgetId;
    do {
      i = (i + 1) % ids.length;
      next = ids[i];
    } while (next === other);
    const w: [WidgetId, WidgetId] = [...s.widgets];
    w[slot] = next;
    patch({ widgets: w });
  };

  const musicStyle = {
    "--spin-seconds": `${s.coverSpinSeconds}s`,
    "--gradient-seconds": `${s.gradientSeconds}s`,
    "--glitch-amount": `${s.glitchIntensity / 25}px`,
    "--bounce-amount": `${2 + s.bouncyIntensity / 10}px`,
  } as CSSProperties;
  const pct = media.duration > 0 ? (position / media.duration) * 100 : 0;
  // Optimistic seek target: fill/thumb glide to the clicked point at once
  // instead of waiting for the media session to report the new position
  // (that round trip made seeks look like a snap). Dropped once playback
  // catches up or after a short grace period.
  const [seekPct, setSeekPct] = useState<number | null>(null);
  const seekTimer = useRef(0);
  const seekTo = (sec: number) => {
    if (!media.canSeek) return;
    if (media.duration > 0) {
      setSeekPct(Math.min(100, Math.max(0, (sec / media.duration) * 100)));
      window.clearTimeout(seekTimer.current);
      seekTimer.current = window.setTimeout(() => setSeekPct(null), 1600);
    }
    void mediaControl("seek", sec);
  };
  useEffect(() => {
    if (seekPct != null && Math.abs(pct - seekPct) < 1.5) setSeekPct(null);
  }, [pct, seekPct]);
  // Drag scrubbing: pointer down + move makes fill/thumb follow the cursor
  // exactly; seek fires on release. A plain click (no real movement) keeps
  // the glide. While scrubbing, the position poll cannot fight the cursor.
  const [scrubPct, setScrubPct] = useState<number | null>(null);
  const scrubRef = useRef<{ x: number; moved: boolean } | null>(null);
  const pctAt = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    if (!(r.width > 0)) return scrubPct ?? pct;
    return Math.min(100, Math.max(0, ((e.clientX - r.left) / r.width) * 100));
  };
  // A new track (or unmount) must not inherit a scrub/seek glide.
  useEffect(() => {
    scrubRef.current = null;
    setScrubPct(null);
    setSeekPct(null);
    window.clearTimeout(seekTimer.current);
  }, [media.title, media.duration]);
  useEffect(() => () => window.clearTimeout(seekTimer.current), []);
  const targetPct = scrubPct ?? seekPct ?? pct;
  // JS-driven glide: the CSS transition used --ease (cubic-bezier(0.16,1,
  // 0.3,1)), which covers ~80% of the distance in the first 100ms, so a
  // seek read as a snap. Animate the displayed value with rAF instead:
  // smoothstep over up to 550ms, retargeting from the current value if
  // clicked again mid-glide. While seekPct is held, the 500ms position
  // poll cannot override the target. Playback steps glide the same way.
  const [displayPct, setDisplayPct] = useState(targetPct);
  const displayRef = useRef(targetPct);
  const rafRef = useRef(0);
  const panelOpen = usePanelOpen();
  const motionOK = useMotionOK();
  useEffect(() => {
    // Closed panel: no rAF glide behind the pill; snap so reopening is current.
    if (!panelOpen) {
      const v = Math.min(100, Math.max(0, targetPct));
      displayRef.current = v;
      setDisplayPct(v); // reopen must not show the pre-close position
      return;
    }
    const from = displayRef.current;
    const to = Math.min(100, Math.max(0, targetPct));
    if (Math.abs(to - from) < 0.01) return;
    // Normal playback ticks snap: gliding every 500ms step kept a 60fps
    // rAF + full Home re-render running the whole song. Only a seek glides.
    const instant =
      scrubPct != null ||
      seekPct == null ||
      !motionOK;
    if (instant) {
      displayRef.current = to;
      setDisplayPct(to);
      return;
    }
    const dur = Math.min(550, Math.max(160, Math.abs(to - from) * 18));
    const start = performance.now();
    cancelAnimationFrame(rafRef.current);
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / dur);
      const e = t * t * (3 - 2 * t); // smoothstep: visible throughout
      const v = from + (to - from) * e;
      displayRef.current = v;
      setDisplayPct(v);
      if (t < 1) rafRef.current = requestAnimationFrame(step);
    };
    rafRef.current = requestAnimationFrame(step);
    return () => cancelAnimationFrame(rafRef.current);
  }, [targetPct, panelOpen, scrubPct, seekPct, motionOK]);
  const coverCls = `cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`;
  const titleCls = `m-title ellipsis title-${s.titleEffect}`;
  return (
    <div className={`home ${s.minimal ? "minimal" : ""} ${s.minimal && s.lyrics && media.has ? "minimal-lyrics" : ""}`}>
      <div className="music" style={musicStyle}>
        {media.has ? (
          <>
            {!s.minimal && media.sessions.length > 1 && (
              <div className="session-chips" role="group" aria-label="Music apps">
                {media.sessions.map((x) => (
                  <button
                    key={x.id}
                    aria-pressed={x.selected}
                    className={`session-chip ${x.selected ? "on" : ""}`}
                    aria-label={`${x.app}${x.title ? ` — ${x.title}` : ""}${x.playing ? " (playing)" : ""}`} title={`${x.app}${x.title ? ` — ${x.title}` : ""}${x.playing ? " (playing)" : ""}`}
                    onClick={() => { patch({ preferredMediaApp: x.id, followPlayingApp: false }); void mediaSelect(x.id); }}
                  >
                    <span className={`session-dot ${x.playing ? "playing" : ""}`} />
                    <span className="ellipsis">{x.app}</span>
                  </button>
                ))}
                {!s.followPlayingApp && (
                  <button className="session-chip follow" aria-label="Follow whichever app is playing" title="Follow whichever app is playing" onClick={() => patch({ followPlayingApp: true })}>
                    Follow playing
                  </button>
                )}
              </div>
            )}
            <div className="music-top">
              {s.coverStyle !== "off" &&
                (cover ? (
                  <img key={cover} className={coverCls} src={cover} alt="" />
                ) : (
                  <div className={coverCls}><Icon name="music" size={30} /></div>
                ))}
              <div className="grow">
                {s.titleEffect !== "off" && (
                  <div key={media.title} className={`${titleCls} title-swap`} title={media.title} data-text={media.title}>{media.title}</div>
                )}
                {s.showArtist && <div className="m-artist ellipsis">{media.artist || "Unknown artist"}</div>}
                {((s.showSourceApp && !s.minimal) || (s.showAlbum && media.album)) && (
                  <div className="m-app">
                    {s.showSourceApp && !s.minimal && media.app && <span className="chip">{media.app}</span>}
                    {s.showAlbum && media.album && <span className="ellipsis">{media.album}</span>}
                  </div>
                )}
              </div>
              <span className="music-top-actions">
                {!s.minimal && <AudioToggles />}
                <OutputSwitcher />
              </span>
            </div>
            {media.duration > 0 && (
              <div className="progress tnum">
                <span>{fmtDur(scrubPct != null ? (scrubPct / 100) * media.duration : position)}</span>
                <div
                  className={`track${seekPct != null ? " seeking" : ""}${scrubPct != null ? " scrubbing" : ""}${media.canSeek ? "" : " no-seek"}`}
                  role="slider"
                  aria-label="Seek"
                  aria-valuemin={0}
                  aria-valuemax={Math.round(media.duration)}
                  aria-valuenow={Math.round((targetPct / 100) * media.duration)}
                  aria-valuetext={`${fmtDur((targetPct / 100) * media.duration)} of ${fmtDur(media.duration)}`}
                  tabIndex={media.canSeek ? 0 : -1}
                  aria-disabled={!media.canSeek}
                  onKeyDown={(e) => {
                    // Seek keys belong to the slider, not panel tab cycling.
                    if (["ArrowRight", "ArrowLeft", "Home", "End"].includes(e.key)) e.stopPropagation();
                    const step = e.shiftKey ? 30 : 5;
                    if (e.key === "ArrowRight") { e.preventDefault(); seekTo(Math.min(media.duration, position + step)); }
                    else if (e.key === "ArrowLeft") { e.preventDefault(); seekTo(Math.max(0, position - step)); }
                    else if (e.key === "Home") { e.preventDefault(); seekTo(0); }
                    else if (e.key === "End") { e.preventDefault(); seekTo(media.duration); }
                  }}
                  onPointerDown={(e) => {
                    if (!media.canSeek || e.button !== 0) return; // right-click / live stream must not seek
                    scrubRef.current = { x: e.clientX, moved: false };
                    e.currentTarget.setPointerCapture(e.pointerId);
                  }}
                  onPointerMove={(e) => {
                    const s = scrubRef.current;
                    if (!s) return;
                    if (!s.moved && Math.abs(e.clientX - s.x) < 3) return;
                    s.moved = true;
                    setScrubPct(pctAt(e));
                  }}
                  onPointerUp={(e) => {
                    const s = scrubRef.current;
                    scrubRef.current = null;
                    if (!s) return;
                    const p = pctAt(e);
                    setScrubPct(null);
                    seekTo((p / 100) * media.duration);
                  }}
                  onPointerCancel={() => {
                    scrubRef.current = null;
                    setScrubPct(null);
                  }}
                >
                  <div className="track-fill" style={{ transform: `scaleX(${Math.min(100, Math.max(0, displayPct)) / 100})` }} />
                  <span className="track-thumb" style={{ "--thumb-p": Math.min(100, Math.max(0, displayPct)) } as React.CSSProperties} />
                </div>
                <span>-{fmtDur(Math.max(0, media.duration - (scrubPct != null ? (scrubPct / 100) * media.duration : position)))}</span>
              </div>
            )}
            <div className="controls">
              <button
                className={`sec lyrics-btn ${s.lyrics ? "on" : ""}`}
                onClick={() => toggleLyrics(!s.lyrics)}
                aria-label={s.lyrics ? "Hide lyrics" : "Show lyrics"} title={s.lyrics ? "Hide lyrics" : "Show lyrics"}
                aria-pressed={s.lyrics}
              >
                <Icon name="lyrics" size={19} />
              </button>
              <button className="sec" onClick={() => mediaControl("prev")} aria-label="Previous" title="Previous">
                <Icon name="prev" size={20} />
              </button>
              <button className="main" onClick={() => mediaControl("toggle")} aria-label={media.playing ? "Pause" : "Play"} title={media.playing ? "Pause" : "Play"}>
                <span className={`morph-icon ${media.playing ? "is-b" : "is-a"}`} aria-hidden="true">
                  <span className="morph-a"><Icon name="play" size={20} /></span>
                  <span className="morph-b"><Icon name="pause" size={20} /></span>
                </span>
              </button>
              <button className="sec" onClick={() => mediaControl("next")} aria-label="Next" title="Next">
                <Icon name="next" size={20} />
              </button>
              <VolumeBar />
            </div>
            {s.minimal ? (
              <div className="lyrics-slot" aria-hidden={!s.lyrics}>
                {s.lyrics && (
                  <LyricsView key={skelHold || ly === undefined ? "skel" : "lyrics"} ly={skelHold ? undefined : ly} idx={idx} onSeek={seekTo} minimal />
                )}
              </div>
            ) : s.lyrics ? (
              <LyricsView ly={ly} idx={idx} onSeek={seekTo} />
            ) : (
              <div className="ambient">
                {cover ? <img className="ambient-bg" src={cover} alt="" /> : <div className="ambient-fallback" />}
                <div className="ambient-shade" />
                <div className="ambient-body track-details">
                  <div className="track-head">
                    <span>Track details</span>
                    <span key={String(media.playing)} className="chip w-val">{media.playing ? "Playing" : "Paused"}</span>
                  </div>
                  <dl className="track-grid">
                    <div><dt>Album</dt><dd key={media.album} className="ellipsis w-val">{media.album || "Not reported"}</dd></div>
                    <div><dt>Length</dt><dd className="tnum">{media.duration > 0 ? fmtDur(media.duration) : "Live / unknown"}</dd></div>
                  </dl>
                  <div className="ambient-actions">
                    <button className="btn sm" onClick={() => toggleLyrics(true)}>
                      <Icon name="lyrics" size={14} /> Turn lyrics on
                    </button>
                    <button className="btn sm ask-demoted" onClick={() => invoke("ask_open", { mode: "ask", prefill: `Tell me about "${media.title}"${media.artist ? ` by ${media.artist}` : ""}` })}>
                      <Icon name="spark" size={14} /> Ask about this song
                    </button>
                  </div>
                </div>
              </div>
            )}
          </>
        ) : (
          <div className="col" style={{ flex: 1, alignItems: "center", justifyContent: "center", textAlign: "center" }}>
            <div className="cover" style={{ width: 72, height: 72 }}><Icon name="music" size={26} /></div>
            <div style={{ fontWeight: 600, marginTop: 6 }}>Nothing playing</div>
            <div className="faint" style={{ maxWidth: 300, lineHeight: 1.5, fontSize: 12 }}>
              Play something in Spotify, Apple Music or YouTube in your browser. It shows up here with lyrics.
            </div>
            <div style={{ marginTop: 10 }}><OutputSwitcher /></div>
          </div>
        )}
      </div>
      <div className="widgets">
        <Widget id={s.widgets[0]} other={s.widgets[1]} onSwap={() => swap(0)} onSelect={(id) => selectWidget(0, id)} />
        <Widget id={s.widgets[1]} other={s.widgets[0]} onSwap={() => swap(1)} onSelect={(id) => selectWidget(1, id)} />
      </div>
    </div>
  );
});
