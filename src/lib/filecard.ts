// Screenshot / download live card: pure queue + label logic, kept out
// of Notch.tsx so it is unit-testable (tests/logic.test.ts). The Rust
// watcher (src-tauri/src/filecard.rs) emits "file-card" events; the
// pill shows one card at a time from this queue.

export type FileCard = {
  kind: "screenshot" | "download";
  name: string;
  path: string;
  dirLabel: string;
  size: number;
  ext: string;
  openBlocked: boolean;
  thumb: string | null;
  at: number;
};

export const FILE_CARD_QUEUE_MAX = 3;
export const FILE_CARD_MS = 8000;

/** Insert into the waiting queue: screenshots ahead of downloads,
 *  newest first within a kind, same path never queued twice, and the
 *  queue is capped so a burst of downloads cannot card forever. */
export function enqueueFileCard(queue: FileCard[], card: FileCard): FileCard[] {
  if (queue.some((c) => c.path.toLowerCase() === card.path.toLowerCase())) return queue;
  const next = [...queue];
  const at = card.kind === "screenshot"
    ? next.findIndex((c) => c.kind === "download")
    : -1;
  if (at === -1) next.push(card);
  else next.splice(at, 0, card);
  return next.slice(0, FILE_CARD_QUEUE_MAX);
}

export function fileCardTitle(card: FileCard): string {
  return card.kind === "screenshot" ? "Screenshot saved" : "Download finished";
}

/** PNG screenshots copy as an image (paste into chats); everything
 *  else copies as a file (paste in Explorer). */
export function fileCardCopyLabel(card: FileCard): string {
  return card.ext === "png" ? "Copy image" : "Copy file";
}

export function fileCardExtLabel(card: FileCard): string {
  const ext = card.ext.replace(/[^a-z0-9]/gi, "").slice(0, 5).toUpperCase();
  return ext || "FILE";
}

export function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

export function fileCardMeta(card: FileCard): string {
  const size = formatFileSize(card.size);
  const base = size ? `${card.dirLabel} · ${size}` : card.dirLabel;
  return card.openBlocked ? `${base} · Open is off for programs and shortcuts` : base;
}
