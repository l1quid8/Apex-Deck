import { useState } from "react";
import { financeTxAvatarKind, merchantInitials, merchantLogoUrl } from "../financeMerchant";
import type { FinanceTransaction } from "../types";
import { Coins, CreditCard } from "./icons";

/** Logos that failed once stay failed for this session, so a scrolled-back row does not retry and flicker. */
const failedLogos = new Set<string>();

function TransferIcon() {
  return (
    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M4 8h15" />
      <path d="m15 4 4 4-4 4" />
      <path d="M20 16H5" />
      <path d="m9 12-4 4 4 4" />
    </svg>
  );
}

/**
 * The round mark at the left of a transaction. It is decoration only: the row's own text already
 * names the merchant, so the whole mark is hidden from screen readers.
 * The initials stay underneath until the logo has loaded, so a slow or broken logo never leaves a hole.
 */
export function FinanceTxAvatar({ tx, accountKind, large }: { tx: FinanceTransaction; accountKind?: string; large?: boolean }) {
  const kind = financeTxAvatarKind(tx, accountKind);
  const logo = kind === "merchant" ? merchantLogoUrl(tx.logoUrl) : null;
  const [loaded, setLoaded] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const showLogo = logo !== null && failed !== logo && !failedLogos.has(logo);
  const isLoaded = showLogo && loaded === logo;
  const initials = merchantInitials(tx.merchantName || tx.name);
  return (
    <span
      className={`ph-fin-logo${large ? " ph-fin-logo-lg" : ""}${isLoaded ? " ph-fin-logo-loaded" : ""}`}
      data-kind={isLoaded ? "logo" : kind === "merchant" ? "initials" : kind}
      aria-hidden="true"
    >
      {kind === "transfer" ? (
        <TransferIcon />
      ) : kind === "card-payment" ? (
        <CreditCard size={20} />
      ) : !isLoaded ? (
        initials || <Coins size={20} />
      ) : null}
      {showLogo && (
        <img
          key={logo}
          src={logo}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          referrerPolicy="no-referrer"
          onLoad={() => setLoaded(logo)}
          onError={() => {
            failedLogos.add(logo);
            setFailed(logo);
          }}
        />
      )}
    </span>
  );
}
