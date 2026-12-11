import { useState } from "react";
import { bankInitials, institutionLogoDataUrl } from "../financeMerchant";
import { Coins } from "./icons";

/** Bank logos that failed once stay failed for this session so scrolled rows never flicker. */
const failedBankLogos = new Set<string>();

/**
 * The round bank mark at the left of an account row and its detail sheet.
 * Decoration only (the row already names the bank), so it stays hidden from screen readers.
 * Initials remain underneath until the PNG has decoded, so a corrupt logo falls back cleanly.
 */
export function FinanceBankAvatar({
  name,
  logo,
  large,
}: {
  name: string;
  logo?: string | null;
  large?: boolean;
}) {
  const src = institutionLogoDataUrl(logo);
  const [loaded, setLoaded] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const showLogo = src !== null && failed !== src && !failedBankLogos.has(src);
  const isLoaded = showLogo && loaded === src;
  const initials = bankInitials(name);
  return (
    <span
      className={`ph-fin-logo ph-fin-bank-logo${large ? " ph-fin-logo-lg" : ""}${isLoaded ? " ph-fin-logo-loaded" : ""}`}
      data-kind={isLoaded ? "logo" : "initials"}
      aria-hidden="true"
    >
      {!isLoaded ? initials || <Coins size={20} /> : null}
      {showLogo && (
        <img
          key={src}
          src={src}
          alt=""
          decoding="async"
          draggable={false}
          onLoad={() => setLoaded(src)}
          onError={() => {
            failedBankLogos.add(src);
            setFailed(src);
          }}
        />
      )}
    </span>
  );
}
