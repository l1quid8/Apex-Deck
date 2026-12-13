// Reading API-key and Finance status for the settings page: one place that
// knows the difference between "no key saved" and "the check itself failed",
// so the desktop UI never shows an inviting "Add key" when it simply could not
// look. Shared by KeyRow, ProvidersSection, PlaidSettingsCard and CallsSection.

import type { KeyState } from "./backend";

/** Where one credential check stands: still asking, answered, or the ask failed. */
export type CredentialStatus = { phase: "loading" } | { phase: "ready"; state: KeyState } | { phase: "error"; message: string };

export const CREDENTIAL_LOADING: CredentialStatus = { phase: "loading" };

export function credentialError(error: unknown): CredentialStatus {
  return { phase: "error", message: errorText(error) };
}

/** The human sentence for a rejection, which is not always an Error. */
export function errorText(error: unknown): string {
  if (error instanceof Error && error.message) return error.message;
  const text = typeof error === "string" ? error : error == null ? "" : String(error);
  return text || "Deck could not reach the daemon to check this.";
}

/** What to say about a credential check: its state, or why there is none. */
export function credentialNote(status: CredentialStatus, ready: (state: KeyState) => string, checking = "Checking…"): string {
  if (status.phase === "loading") return checking;
  if (status.phase === "error") return `Couldn't check for a saved key: ${status.message}`;
  return ready(status.state);
}

/** True only when a key is known to be usable; unknown never counts as present. */
export function credentialSaved(status: CredentialStatus): boolean {
  return status.phase === "ready" && (status.state === "saved" || status.state === "environment");
}

/** True when Deck knows for certain that nothing is saved. */
export function credentialMissing(status: CredentialStatus): boolean {
  return status.phase === "ready" && status.state === "missing";
}

/**
 * Replace the "Add key" action with a Retry while a check is unknown.
 * Saving over a key you cannot see is the one thing the UI must not invite.
 */
export function canOfferAddKey(status: CredentialStatus): boolean {
  return status.phase === "ready";
}

/** Read a batch of key states into per-name statuses without losing failures. */
export function statusesFromLookup(names: string[], lookup: () => Promise<KeyState[]>): Promise<Record<string, CredentialStatus>> {
  return lookup().then(
    (list) => Object.fromEntries(names.map((name, index) => [name, { phase: "ready", state: list[index] ?? "missing" } as CredentialStatus])),
    (error: unknown) => Object.fromEntries(names.map((name) => [name, credentialError(error)] as const)),
  );
}

Object.assign(globalThis, {
  credentialError,
  errorText,
  credentialNote,
  credentialSaved,
  credentialMissing,
  canOfferAddKey,
  statusesFromLookup,
});
