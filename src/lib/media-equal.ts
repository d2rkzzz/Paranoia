// Equality gate for media events (A4): the backend polls playing media
// 2x/s and already suppresses unchanged emits; this drops any duplicate
// that still arrives so React does not re-render the whole notch.
// sampledAt is ignored and position may drift up to 1.5s (the frontend
// extrapolates position from sampledAt, so keeping the older sample is
// still accurate); a bigger jump is a real seek and passes through.

export type MediaLike = {
  has: boolean;
  sessionId: string;
  sessions: { id: string; app: string; title: string; artist: string; playing: boolean; selected: boolean }[];
  title: string;
  artist: string;
  album: string;
  app: string;
  playing: boolean;
  position: number;
  duration: number;
  coverKey: string;
  playbackRate: number;
  canSeek: boolean;
  titleFallback: boolean;
  sampledAt: number;
};

export function mediaEqual(a: MediaLike, b: MediaLike): boolean {
  if (
    a.has !== b.has || a.sessionId !== b.sessionId || a.title !== b.title ||
    a.artist !== b.artist || a.album !== b.album || a.app !== b.app ||
    a.playing !== b.playing || a.duration !== b.duration || a.coverKey !== b.coverKey ||
    a.playbackRate !== b.playbackRate || a.canSeek !== b.canSeek || a.titleFallback !== b.titleFallback
  ) return false;
  if (a.sessions.length !== b.sessions.length) return false;
  for (let i = 0; i < a.sessions.length; i++) {
    const x = a.sessions[i], y = b.sessions[i];
    if (x.id !== y.id || x.title !== y.title || x.artist !== y.artist || x.playing !== y.playing || x.selected !== y.selected) return false;
  }
  const rate = a.playbackRate > 0 && Number.isFinite(a.playbackRate) ? a.playbackRate : 1;
  const expected = a.position + (a.playing ? (Math.max(0, b.sampledAt - a.sampledAt) / 1000) * rate : 0);
  return Math.abs(b.position - expected) <= 1.5;
}
