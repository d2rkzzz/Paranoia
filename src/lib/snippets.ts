// Quick Snippets: saved text pasted from the Clipboard tab without
// activating Paranoia first. Tokens are plain substitutions, no eval:
// {date} {time} {datetime} {clipboard}.

export type Snippet = { id: string; label: string; text: string };

export const SNIPPET_MAX = 20;

export function sanitizeSnippets(raw: unknown): Snippet[] {
  if (!Array.isArray(raw)) return [];
  const out: Snippet[] = [];
  for (const r of raw) {
    if (!r || typeof r !== "object") continue;
    const s = r as Partial<Snippet>;
    if (typeof s.text !== "string") continue; // empty rows survive while being edited
    out.push({
      id: typeof s.id === "string" && s.id ? s.id.slice(0, 64) : `snip-${out.length}`,
      label: (typeof s.label === "string" && s.label.trim() ? s.label.trim() : s.text.trim().split("\n")[0]).slice(0, 40),
      text: s.text.slice(0, 2000),
    });
    if (out.length >= SNIPPET_MAX) break;
  }
  return out;
}

export function expandSnippet(text: string, now: Date, clipboard: string, use24h: boolean): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  const date = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
  const h = use24h ? now.getHours() : now.getHours() % 12 || 12;
  const time = `${pad(h)}:${pad(now.getMinutes())}${use24h ? "" : now.getHours() >= 12 ? " PM" : " AM"}`;
  return text
    .replaceAll("{datetime}", `${date} ${time}`)
    .replaceAll("{date}", date)
    .replaceAll("{time}", time)
    .replaceAll("{clipboard}", clipboard);
}
