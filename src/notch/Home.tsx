import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { Icon } from "../ui/Icon";
import { fmtDur, mediaControl, mediaSelect, useEvent, type Media } from "../lib/hooks";
import { useLyrics, type Lyrics } from "../lib/lyrics";
import { useSettings, type WidgetId } from "../lib/store";
import { Widget, WIDGETS } from "../widgets/Widgets";

function LyricsView({ ly, idx, onSeek }: { ly: Lyrics | undefined; idx: number; onSeek: (timeSec: number) => void }) {
  if (ly === undefined) return <div className="lyrics"><div className="ly">Looking for lyrics…</div></div>;
  if (ly === null) return <div className="lyrics"><div className="ly">No lyrics found on LRCLIB</div></div>;
  if (ly.instrumental) return <div className="lyrics"><div className="ly">♪ Instrumental ♪</div></div>;
  if (!ly.synced.length) {
    const first = ly.plain.split("\n").filter(Boolean).slice(0, 3);
    return (
      <div className="lyrics">
        {first.map((l, i) => <div key={i} className="ly">{l}</div>)}
        <div className="ly" style={{ fontSize: 11 }}>Unsynced lyrics</div>
      </div>
    );
  }
  // Before the first line (idx < 0) the "next" line is the first synced line.
  const prev = idx > 0 ? ly.synced[idx - 1] : undefined;
  const cur = idx >= 0 ? ly.synced[idx] : undefined;
  const next = idx < 0 ? ly.synced[0] : ly.synced[idx + 1];
  return (
    <div className="lyrics" key={idx}>
      <div
        className={`ly ly-prev ellipsis${prev ? " ly-seek" : ""}`}
        title={prev ? `Jump to ${fmtDur(prev.t)}` : undefined}
        onClick={prev ? () => onSeek(prev.t) : undefined}
      >
        {prev ? prev.text || "♪" : ""}
      </div>
      <div
        className={`ly cur grad-text ly-in${cur ? " ly-seek" : ""}`}
        title={cur ? `Jump to ${fmtDur(cur.t)}` : undefined}
        onClick={cur ? () => onSeek(cur.t) : undefined}
      >
        {cur ? cur.text || "♪" : "♪"}
      </div>
      <div
        className={`ly ly-next ellipsis${next ? " ly-seek" : ""}`}
        title={next ? `Jump to ${fmtDur(next.t)}` : undefined}
        onClick={next ? () => onSeek(next.t) : undefined}
      >
        {next ? next.text || "♪" : ""}
      </div>
    </div>
  );
}

type AppVolume = { value: number; muted: boolean; scope: "app" | "system"; label: string };

/** Volume for the shown media app's own audio session (Spotify, Brave, ...),
 *  like the Windows volume mixer, with system output as the labelled
 *  fallback when no session matches. Note the mixer level is its own layer:
 *  it does not move Spotify's in-app slider, the two multiply. */
function VolumeBar({ media }: { media: Media }) {
  const [vol, setVol] = useState<number | null>(null); // 0-100, null until the first read lands
  const [muted, setMuted] = useState(false);
  const [scope, setScope] = useState<AppVolume>({ value: 0, muted: false, scope: "system", label: "System" });
  const dragging = useRef(false);
  const appId = media.sessionId;
  const appName = media.app;
  useEffect(() => {
    let alive = true;
    invoke<AppVolume>("app_volume_get", { appId, appName })
      .then((v) => {
        if (!alive || dragging.current) return;
        setVol(Math.round(v.value * 100));
        setMuted(v.muted);
        setScope(v);
      })
      .catch(() => {});
    const up = () => {
      dragging.current = false;
    };
    window.addEventListener("pointerup", up);
    return () => {
      alive = false;
      window.removeEventListener("pointerup", up);
    };
  }, [appId, appName]);
  // System volume broadcasts only drive the slider in system-fallback scope;
  // in app scope they are a different layer and must not move it.
  useEvent<{ kind: string; value: number; on: boolean }>("overlay", (o) => {
    if (o.kind !== "volume" || dragging.current || scope.scope !== "system") return;
    setVol(Math.round(o.value * 100));
    setMuted(o.on);
  });
  const setMute = (m: boolean) => {
    setMuted(m);
    if (scope.scope === "app") {
      void invoke<boolean>("app_volume_set_mute", { appId, appName, muted: m }).then((ok) => {
        if (!ok) void invoke("volume_set_mute", { muted: m });
      });
    } else {
      void invoke("volume_set_mute", { muted: m });
    }
  };
  const shown = vol ?? 0;
  return (
    <span className={`volume-bar${muted ? " muted" : ""}`}>
      <button
        className="sec volume-btn"
        title={muted ? `Unmute ${scope.label}` : `Mute ${scope.label}`}
        aria-label={muted ? `Unmute ${scope.label}` : `Mute ${scope.label}`}
        aria-pressed={muted}
        onClick={() => setMute(!muted)}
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
        title={`${scope.label} volume ${shown}%`}
        aria-label={`${scope.label} volume`}
        onPointerDown={() => {
          dragging.current = true;
        }}
        onChange={(e) => {
          const v = Number(e.target.value);
          setVol(v);
          if (muted && v > 0) setMute(false);
          if (scope.scope === "app") {
            void invoke<boolean>("app_volume_set", { appId, appName, value: v / 100 }).then((ok) => {
              if (!ok) void invoke("volume_set", { value: v / 100 });
            });
          } else {
            void invoke("volume_set", { value: v / 100 });
          }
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
    invoke<boolean>("mic_get").then(setMic).catch(() => setMic(false));
    invoke<[number, boolean]>("volume_get").then(([, m]) => setOut(m)).catch(() => setOut(false));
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
      {btn(mic, "mic", "microphone", (m) => { setMic(m); void invoke("mic_set_mute", { muted: m }); })}
      {btn(out, "headset", "output", (m) => { setOut(m); void invoke("volume_set_mute", { muted: m }); })}
    </span>
  );
}

export function Home({ media, cover, position }: { media: Media; cover: string | null; position: number }) {
  const [s, patch] = useSettings();
  const { ly, idx } = useLyrics(media, position, s.lyrics);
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
  // Optimistic seek target: the fill/thumb glide to the clicked point at
  // once instead of waiting for the media session to report the new
  // position (that round trip made seeks look like a snap). The target is
  // dropped once playback position catches up or after a short grace.
  const [seekPct, setSeekPct] = useState<number | null>(null);
  const seekTimer = useRef(0);
  const seekTo = (sec: number) => {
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
  const displayPct = seekPct ?? pct;
  const coverCls = `cover cover-${s.coverStyle} ${media.playing ? "playing" : "paused-cover"}`;
  const titleCls = `m-title ellipsis title-${s.titleEffect}`;
  return (
    <div className="home">
      <div className="music" style={musicStyle}>
        {media.has ? (
          <>
            {media.sessions.length > 1 && (
              <div className="session-chips" role="tablist" aria-label="Music apps">
                {media.sessions.map((x) => (
                  <button
                    key={x.id}
                    role="tab"
                    aria-selected={x.selected}
                    className={`session-chip ${x.selected ? "on" : ""}`}
                    title={`${x.app}${x.title ? ` — ${x.title}` : ""}${x.playing ? " (playing)" : ""}`}
                    onClick={() => { patch({ preferredMediaApp: x.id, followPlayingApp: false }); void mediaSelect(x.id); }}
                  >
                    <span className={`session-dot ${x.playing ? "playing" : ""}`} />
                    <span className="ellipsis">{x.app}</span>
                  </button>
                ))}
                {!s.followPlayingApp && (
                  <button className="session-chip follow" title="Follow whichever app is playing" onClick={() => patch({ followPlayingApp: true })}>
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
                  <div className={titleCls} title={media.title} data-text={media.title}>{media.title}</div>
                )}
                {s.showArtist && <div className="m-artist ellipsis">{media.artist || "Unknown artist"}</div>}
                {(s.showSourceApp || (s.showAlbum && media.album)) && (
                  <div className="m-app">
                    {s.showSourceApp && media.app && <span className="chip">{media.app}</span>}
                    {s.showAlbum && media.album && <span className="ellipsis">{media.album}</span>}
                  </div>
                )}
              </div>
              <AudioToggles />
            </div>
            {media.duration > 0 && (
              <div className="progress tnum">
                <span>{fmtDur(position)}</span>
                <div
                  className={`track${seekPct != null ? " seeking" : ""}`}
                  onClick={(e) => {
                    const r = e.currentTarget.getBoundingClientRect();
                    seekTo(((e.clientX - r.left) / r.width) * media.duration);
                  }}
                >
                  <div className="track-fill" style={{ transform: `scaleX(${Math.min(100, Math.max(0, displayPct)) / 100})` }} />
                  <span className="track-thumb" style={{ left: `${Math.min(100, Math.max(0, displayPct))}%` }} />
                </div>
                <span>-{fmtDur(Math.max(0, media.duration - position))}</span>
              </div>
            )}
            <div className="controls">
              <button
                className={`sec lyrics-btn ${s.lyrics ? "on" : ""}`}
                onClick={() => patch({ lyrics: !s.lyrics })}
                title={s.lyrics ? "Hide lyrics" : "Show lyrics"}
                aria-pressed={s.lyrics}
              >
                <Icon name="lyrics" size={19} />
              </button>
              <button className="sec" onClick={() => mediaControl("prev")} title="Previous">
                <Icon name="prev" size={20} />
              </button>
              <button className="main" onClick={() => mediaControl("toggle")} title={media.playing ? "Pause" : "Play"}>
                <span className={`morph-icon ${media.playing ? "is-b" : "is-a"}`} aria-hidden="true">
                  <span className="morph-a"><Icon name="play" size={20} /></span>
                  <span className="morph-b"><Icon name="pause" size={20} /></span>
                </span>
              </button>
              <button className="sec" onClick={() => mediaControl("next")} title="Next">
                <Icon name="next" size={20} />
              </button>
              <VolumeBar media={media} />
            </div>
            {s.lyrics ? (
              <LyricsView ly={ly} idx={idx} onSeek={seekTo} />
            ) : (
              <div className="ambient">
                {cover ? <img className="ambient-bg" src={cover} alt="" /> : <div className="ambient-fallback" />}
                <div className="ambient-shade" />
                <div className="ambient-body">
                  <div className={`eq ${media.playing ? "" : "paused"}`} aria-hidden="true">
                    {Array.from({ length: 9 }, (_, i) => <i key={i} />)}
                  </div>
                  <div className="ambient-title ellipsis">{media.title}</div>
                  {s.showArtist && media.artist && <div className="ambient-sub ellipsis">{media.artist}</div>}
                  {((s.showAlbum && media.album) || (s.showSourceApp && media.app)) && (
                    <div className="ambient-sub ellipsis">
                      {[s.showAlbum ? media.album : "", s.showSourceApp ? media.app : ""].filter(Boolean).join(" · ")}
                    </div>
                  )}
                  <div className="ambient-actions">
                    <button className="btn sm" onClick={() => patch({ lyrics: true })}>
                      <Icon name="lyrics" size={14} /> Turn lyrics on
                    </button>
                    <button className="btn sm primary" onClick={() => invoke("ask_open", { mode: "ask" })}>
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
          </div>
        )}
      </div>
      <div className="widgets">
        <Widget id={s.widgets[0]} onSwap={() => swap(0)} />
        <Widget id={s.widgets[1]} onSwap={() => swap(1)} />
      </div>
    </div>
  );
}
