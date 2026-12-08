import { Capacitor, registerPlugin } from "@capacitor/core";

/** How Apple's in-app sign-in sheet ended. `busy`: one was already open. */
export type BankSignInOutcome = "completed" | "cancelled" | "busy";
export type BankSignInOpener = (url: string) => Promise<BankSignInOutcome>;

type Native = { open(options: { url: string }): Promise<{ outcome: BankSignInOutcome }> };
let native: Native | null = null;

/**
 * Plaid sign-in inside Apex (iphone/App/App/BankSignInPlugin.swift), or null
 * on builds without it (older TestFlight, Safari) so the caller keeps the
 * Safari hand-off.
 */
export function nativeBankSignIn(): BankSignInOpener | null {
  if (!Capacitor.isPluginAvailable("ApexBankSignIn")) return null;
  native ??= registerPlugin<Native>("ApexBankSignIn");
  const plugin = native;
  return async (url) => (await plugin.open({ url })).outcome;
}
