// Badges: a local install-year badge plus an optional signed OG /
// Supporter token. The token is a cosmetic thank-you, not DRM and not
// proof of identity: Paranoia is MIT and local, so anyone can patch
// this check in a source build. Holder-name binding instead of a
// device fingerprint: a leaked token shows the wrong name, and a new
// PC just pastes the same string.
//
// Token: PRN1.<base64url(canonical JSON)>.<base64url(Ed25519 sig)>
// Payload: { v, id, tier, holder, iat, ver }. The private key stays
// offline with the maintainer and is never the updater key; only the
// public key below ships. It is empty until the maintainer generates
// the badge keypair offline and pastes the public half here, so no
// token verifies before then.
export const BADGE_PUBLIC_KEY_B64 = "";
export const BADGE_CLAIM_ENABLED = BADGE_PUBLIC_KEY_B64.length > 0;

export type BadgeTier = "og" | "supporter";
export type Badge = { id: string; tier: BadgeTier; holder: string; iat: number; ver: string };

const REVOKED_IDS: string[] = [];

const b64urlBytes = (s: string): Uint8Array => {
  const b64 = s.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(s.length / 4) * 4, "=");
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
};

/** Parse and shape-check a token. Signature check is separate. */
export function parseBadgeToken(token: string): { badge: Badge; signed: Uint8Array; sig: Uint8Array } | null {
  const m = token.trim().match(/^PRN1\.([A-Za-z0-9_-]+)\.([A-Za-z0-9_-]+)$/);
  if (!m) return null;
  try {
    const signed = b64urlBytes(m[1]);
    const sig = b64urlBytes(m[2]);
    if (sig.length !== 64) return null;
    const p = JSON.parse(new TextDecoder().decode(signed)) as Record<string, unknown>;
    if (p.v !== 1 || typeof p.id !== "string" || !p.id) return null;
    if (p.tier !== "og" && p.tier !== "supporter") return null;
    if (typeof p.holder !== "string" || !p.holder.trim() || p.holder.length > 64) return null;
    if (typeof p.iat !== "number" || !Number.isFinite(p.iat)) return null;
    return {
      badge: { id: p.id.slice(0, 64), tier: p.tier, holder: p.holder.replace(/[\u0000-\u001f\u007f<>]/g, "").trim().slice(0, 48), iat: p.iat, ver: typeof p.ver === "string" ? p.ver : "" },
      signed,
      sig,
    };
  } catch {
    return null;
  }
}

/** Verify a token offline with WebCrypto Ed25519. Returns the badge
 *  only when the signature checks out and the id is not revoked. */
export async function verifyBadgeToken(token: string): Promise<Badge | null> {
  const parsed = parseBadgeToken(token);
  if (!parsed || REVOKED_IDS.includes(parsed.badge.id)) return null;
  if (!BADGE_PUBLIC_KEY_B64) return null;
  try {
    const key = await crypto.subtle.importKey(
      "raw",
      b64urlBytes(BADGE_PUBLIC_KEY_B64) as BufferSource,
      { name: "Ed25519" },
      false,
      ["verify"],
    );
    const ok = await crypto.subtle.verify(
      { name: "Ed25519" },
      key,
      parsed.sig as BufferSource,
      parsed.signed as BufferSource,
    );
    return ok ? parsed.badge : null;
  } catch {
    return null;
  }
}

/** Year badge label from the first-run timestamp, or null. */
export function yearBadge(firstRunUtc: number): string | null {
  if (!Number.isFinite(firstRunUtc) || firstRunUtc <= 0) return null;
  const y = new Date(firstRunUtc).getUTCFullYear();
  return y >= 2020 && y <= 2100 ? `Local install since ${y}` : null;
}
