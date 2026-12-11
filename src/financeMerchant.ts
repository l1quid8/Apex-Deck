import type { FinanceTransaction } from "./types";

/** What sits to the left of a transaction: a merchant's logo or initials, or a fixed icon. */
export type FinanceTxAvatarKind = "merchant" | "transfer" | "card-payment";

/**
 * Money moving between the person's own accounts is not a purchase, so it gets one fixed icon
 * instead of whichever logo the bank happened to attach. Category names are the host's
 * (`format_plaid_category` in finance.rs).
 */
export function financeTxAvatarKind(tx: Pick<FinanceTransaction, "category">, accountKind?: string): FinanceTxAvatarKind {
  if (tx.category === "Transfer in" || tx.category === "Transfer out") return "transfer";
  if (tx.category === "Loan payments" && accountKind === "credit") return "card-payment";
  return "merchant";
}

/** Up to two initials, from the first two words that hold a letter or digit. `""` when there are none. */
export function merchantInitials(name: string | null | undefined): string {
  const initials: string[] = [];
  for (const word of (name ?? "").split(/\s+/)) {
    const first = word.match(/[\p{L}\p{N}]/u)?.[0];
    if (!first) continue;
    initials.push(first.toLocaleUpperCase());
    if (initials.length === 2) break;
  }
  return initials.join("");
}

/** Up to two initials for a bank mark, using the first two letters of a single-word name ("Chase" -> "CH"). */
export function bankInitials(name: string | null | undefined): string {
  const words: string[][] = [];
  for (const word of (name ?? "").split(/\s+/)) {
    const chars = word.match(/[\p{L}\p{N}]/gu);
    if (!chars) continue;
    words.push(chars);
    if (words.length === 2) break;
  }
  if (words.length === 0) return "";
  if (words.length === 1) return words[0].slice(0, 2).join("").toLocaleUpperCase();
  return (words[0][0] + words[1][0]).toLocaleUpperCase();
}

const INSTITUTION_LOGO_PREFIX = "data:image/png;base64,";
/** Matches the host's 64 KiB base64 cap for Plaid bank logos. */
const MAX_INSTITUTION_LOGO_DATA_URL_LEN = INSTITUTION_LOGO_PREFIX.length + 65_536;
const INSTITUTION_LOGO_RE = /^data:image\/png;base64,iVBORw0KGgo[A-Za-z0-9+/]{20,}={0,2}$/;

/** A host-validated PNG data URL for a linked bank logo. Anything else falls back to initials. */
export function institutionLogoDataUrl(raw: string | null | undefined): string | null {
  if (typeof raw !== "string" || raw.length > MAX_INSTITUTION_LOGO_DATA_URL_LEN) return null;
  return INSTITUTION_LOGO_RE.test(raw) ? raw : null;
}

/** A logo address the phone may load: https only, no credentials. Anything else falls back to initials. */
export function merchantLogoUrl(raw: string | null | undefined): string | null {
  if (!raw || raw.length > 512) return null;
  try {
    const url = new URL(raw);
    if (url.protocol !== "https:" || url.origin !== "https://plaid-merchant-logos.plaid.com" || url.href.length > 512 || url.username || url.password) return null;
    return url.href;
  } catch {
    return null;
  }
}
