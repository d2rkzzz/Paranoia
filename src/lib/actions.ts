// Command Bar 1A registry: Paranoia actions + Settings only.
// No Start Menu apps, shell, plugins, or web search in 1A. Rust
// re-checks every id in command_run, so this list is UI, not trust.

export type CommandAction = {
  id: string;
  title: string;
  hint: string;
  keywords: string;
  group: "Action" | "Settings";
};

const a = (id: string, title: string, hint: string, keywords: string): CommandAction =>
  ({ id, title, hint, keywords, group: "Action" });
const s = (id: string, title: string, keywords: string): CommandAction =>
  ({ id: `settings:${id}`, title: `Settings · ${title}`, hint: "Open section", keywords, group: "Settings" });

export const COMMAND_ACTIONS: CommandAction[] = [
  a("panel:home", "Open Home", "Notch panel", "music media home panel"),
  a("panel:calendar", "Open Calendar", "Notch panel", "calendar events meetings"),
  a("panel:tasks", "Open To-do", "Notch panel", "tasks todo list"),
  a("panel:tools", "Open Tools", "Notch panel", "tools keep awake ocr wifi bluetooth"),
  a("panel:shelf", "Open Shelf", "Notch panel", "shelf files drop"),
  a("panel:clipboard", "Open Clipboard", "Notch panel", "clipboard history copy paste"),
  a("mode:ask", "Ask Paranoia", "Switch mode", "ask gemini question ai"),
  a("mode:translate", "Translate", "Switch mode", "translate language"),
  a("ocr", "Smart OCR", "Capture text", "ocr screenshot text capture"),
  a("snip", "Snip & Redact", "Capture region", "snip screenshot redact blur annotate crop"),
  a("media:toggle", "Play / pause", "Media", "music play pause resume"),
  a("media:next", "Next track", "Media", "music next skip song"),
  a("media:prev", "Previous track", "Media", "music previous back song"),
  a("mic", "Mute / unmute microphone", "Audio", "mic microphone mute"),
  a("mute", "Mute / unmute output", "Audio", "speaker output volume mute"),
  a("awake:on", "Keep awake on", "Preferred duration", "keep awake prevent sleep"),
  a("awake:off", "Keep awake off", "Allow sleep", "keep awake off sleep"),
  a("hide", "Hide / show notch", "Island", "hide show notch pill island"),
  s("welcome", "Welcome", "setup gemini key city calendar start"),
  s("general", "General", "autostart hide fullscreen notifications updates developer mode"),
  s("widgets", "Notch & widgets", "glass style size monitor widgets weather focus"),
  s("media", "Media Player", "cover lyrics album source glow"),
  s("appearance", "Appearance", "theme accent colour color font glass frost tint opacity"),
  s("sections", "Sections", "show hide reorder tabs panel"),
  s("ask", "Ask & Translate", "gemini api key model translate language"),
  s("calendar", "Calendar", "google ical icloud calendar link"),
  s("prayer", "Location & prayer", "location city prayer times"),
  s("tools", "Clipboard & OCR", "clipboard history ocr snippets"),
  s("shortcuts", "Shortcuts", "hotkeys keys rebind command bar"),
  s("about", "About", "version coffee exit quit badges"),
];

const norm = (v: string) => v.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();

/** Subsequence-free scoring: title prefix > word prefix > contains >
 *  keywords. Empty query keeps registry order (daily actions first). */
export function searchActions(query: string, limit = 8): CommandAction[] {
  const q = norm(query);
  if (!q) return COMMAND_ACTIONS.slice(0, limit);
  const words = q.split(" ");
  return COMMAND_ACTIONS
    .map((act, i) => {
      const title = norm(act.title);
      const hay = `${title} ${norm(act.keywords)} ${norm(act.hint)}`;
      if (!words.every((w) => hay.includes(w))) return null;
      let score = -i / 1000;
      if (title.startsWith(q)) score += 100;
      else if (title.split(" ").some((w) => w.startsWith(words[0]))) score += 60;
      else if (title.includes(q)) score += 40;
      else score += 10;
      return { act, score };
    })
    .filter((x): x is { act: CommandAction; score: number } => x !== null)
    .sort((x, y) => y.score - x.score)
    .slice(0, limit)
    .map((x) => x.act);
}
