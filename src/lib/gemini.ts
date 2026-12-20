// Google Gemini (free API key from Google AI Studio). The key is stored only on this PC
// and sent only to generativelanguage.googleapis.com.
import { fetch, readCapped } from "./net";

export type Turn = { role: "user" | "model"; text: string };

const BASE = "https://generativelanguage.googleapis.com/v1beta/models/";

type GenResponse = {
  candidates?: { content?: { parts?: { text?: string }[] }; finishReason?: string }[];
  promptFeedback?: { blockReason?: string };
  error?: { message?: string; status?: string };
};

async function generate(key: string, model: string, body: unknown, signal?: AbortSignal): Promise<string> {
  if (!key.trim()) throw new Error("NO_KEY");
  const r = await fetch(`${BASE}${encodeURIComponent(model || "gemini-flash-latest")}:generateContent`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "x-goog-api-key": key.trim() },
    body: JSON.stringify(body),
    signal,
    timeoutMs: 90_000,
  });
  let data: GenResponse = {};
  try {
    data = JSON.parse(await readCapped(r, 2 * 1024 * 1024)) as GenResponse;
  } catch {
    /* non-JSON or oversized error page */
  }
  if (!r.ok) {
    const msg = data.error?.message ?? `${r.status} ${r.statusText}`;
    if (r.status === 400 && /API key/i.test(msg)) throw new Error("That Gemini key was rejected. Check it in Settings > Ask & Translate.");
    if (r.status === 429) throw new Error("Gemini free-tier limit reached. Wait a minute and try again.");
    if (r.status === 404) throw new Error(`Model "${model}" was not found. Pick another model in Settings > Ask & Translate.`);
    throw new Error(msg);
  }
  if (data.promptFeedback?.blockReason) throw new Error(`Gemini blocked this request (${data.promptFeedback.blockReason}).`);
  const text = data.candidates?.[0]?.content?.parts?.map((p) => p.text ?? "").join("") ?? "";
  if (!text) throw new Error("Gemini returned an empty answer.");
  return text;
}

export function ask(key: string, model: string, history: Turn[], signal?: AbortSignal) {
  const today = new Date().toLocaleDateString("en-US", { weekday: "long", year: "numeric", month: "long", day: "numeric" });
  return generate(
    key,
    model,
    {
      systemInstruction: {
        parts: [
          {
            text:
              `You are Ask Paranoia, a fast desktop assistant on Windows. Today is ${today}. ` +
              "Answer directly and briefly. Use short paragraphs or bullet lists, and fenced code blocks for code. " +
              "Reply in the user's language.",
          },
        ],
      },
      contents: history.map((t) => ({ role: t.role, parts: [{ text: t.text }] })),
      generationConfig: { temperature: 0.7 },
    },
    signal,
  );
}

export async function translate(key: string, model: string, text: string, target: string, signal?: AbortSignal) {
  const out = await generate(
    key,
    model,
    {
      systemInstruction: {
        parts: [
          {
            text:
              "You are a translation engine. Detect the source language and translate the text into the target language. " +
              "Keep meaning, tone, formatting and line breaks. Do not add notes. " +
              'Reply only with JSON: {"detected": "<source language name in English>", "translation": "<text>"}. ' +
              "If the text is already in the target language, return it unchanged.",
          },
        ],
      },
      contents: [{ role: "user", parts: [{ text: `Target language: ${target}\n\nText:\n${text}` }] }],
      generationConfig: { temperature: 0.2, responseMimeType: "application/json" },
    },
    signal,
  );
  try {
    const j = JSON.parse(out) as { detected?: string; translation?: string };
    return { detected: j.detected ?? "", translation: j.translation ?? "" };
  } catch {
    return { detected: "", translation: out.trim() };
  }
}

export async function testKey(key: string, model: string) {
  await generate(key, model, { contents: [{ role: "user", parts: [{ text: "Reply with OK." }] }] });
}
