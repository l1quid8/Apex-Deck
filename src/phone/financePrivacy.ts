export const FINANCE_SHOW_BALANCES_KEY = "apex-deck.phone.finance-show-balances.v1";

/** Defaults hidden until the user explicitly chooses to show Finance balances. */
export function loadFinanceShowBalances(storage: Pick<Storage, "getItem"> | null | undefined): boolean {
  if (!storage) return false;
  try {
    return storage.getItem(FINANCE_SHOW_BALANCES_KEY) === "shown";
  } catch {
    return false;
  }
}

export function saveFinanceShowBalances(
  storage: Pick<Storage, "setItem"> | null | undefined,
  show: boolean,
): boolean {
  if (!storage) return false;
  try {
    storage.setItem(FINANCE_SHOW_BALANCES_KEY, show ? "shown" : "hidden");
    return true;
  } catch {
    return false;
  }
}
