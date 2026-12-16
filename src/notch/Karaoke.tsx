// Floating karaoke lyrics: one synced line, click-through, above the
// taskbar. Created lazily by Rust when the toggle turns on; renders
// nothing when no synced lyrics are playing.
import { useLyrics } from "../lib/lyrics";
import { useMedia } from "../lib/hooks";
import { useSettings } from "../lib/store";

export function Karaoke() {
  const [s] = useSettings();
  const { media, position } = useMedia(true);
  const { ly, idx } = useLyrics(media, position, s.karaoke);
  const cur = ly?.synced?.[idx]?.text;
  const next = ly?.synced?.[idx + 1]?.text;
  if (!s.karaoke || !media.has || !cur) return null;
  return (
    <div className="karaoke">
      <div className="karaoke-cur" key={idx}>{cur}</div>
      {next && <div className="karaoke-next">{next}</div>}
    </div>
  );
}
