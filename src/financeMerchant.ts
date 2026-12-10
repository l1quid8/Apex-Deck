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
