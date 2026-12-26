import { keyNameFor } from "./settings.ts";
import { slug } from "./slug.ts";
import type { ParticipantConfig } from "./types.ts";

/**
 * Which saved key an agent form uses. A key is saved under a name, and belongs to the provider it was
 * saved for. So when the address in the form moves to another provider the name doesn't go along:
 * listing models or saving there would hand the first provider's key to the second.
 */
export interface KeyDraft {
  name: string;
  baseUrl: string;
  keyEnv: string;
  /** The key name the form came with or last used, and the provider it is for. */
  keyHome?: KeyHome;
}
/** A saved key's name, and the provider it is used at. */
export interface KeyHome { at: string; name: string }

/** The provider an address belongs to: its scheme, host and port. "" while it isn't an address yet. */
export function providerAt(baseUrl: string): string {
  try { const url = new URL(baseUrl.trim()); return url.host ? `${url.protocol}//${url.host}` : ""; } catch { return ""; }
}

const word = (text: string) => text.toUpperCase().replace(/[^A-Z0-9]+/g, "_").replace(/^_+|_+$/g, "");

/** The keys that `agents` use, and where. */
export const keyHomes = (agents: readonly ParticipantConfig[]): KeyHome[] => agents.flatMap(({ backend }) =>
  backend.kind === "open_ai_compatible" && backend.api_key_env ? [{ name: backend.api_key_env, at: providerAt(backend.base_url) }] : []);

/** The name a draft's key is saved under: the one typed, else one from the address, else one from the agent's name. `homes` are the keys other agents use. */
export function keyNameOf(draft: KeyDraft, homes: readonly KeyHome[] = []): string {
  if (draft.keyEnv.trim()) return draft.keyEnv.trim();
  const named = keyNameFor(draft.baseUrl) || (slug(draft.name) ? `${word(slug(draft.name))}_API_KEY` : "");
  const at = providerAt(draft.baseUrl);
  // Two providers can come out as one name, such as two ports of one machine. The second gets its whole host.
  const users = [...homes, ...(draft.keyHome ? [draft.keyHome] : [])].filter((home) => home.name === named);
  return at && users.length > 0 && !users.some((home) => home.at === at) ? `KEY_${word(at)}_API_KEY` : named;
}

/** The draft with its key tied to the provider it is for. */
export const withKeyHome = <D extends KeyDraft>(draft: D, name = draft.keyEnv.trim()): D => {
  const at = providerAt(draft.baseUrl);
  return name && at ? { ...draft, keyHome: { at, name } } : draft;
};

/** The draft at another address. Its key name stays behind when the provider changes, and is back when the address is. */
export function atAddress<D extends KeyDraft>(draft: D, baseUrl: string): D {
  const moved = { ...draft, baseUrl };
  const home = draft.keyHome, at = providerAt(baseUrl);
  if (!home || at === providerAt(draft.baseUrl)) return moved;
  if (at === home.at) return draft.keyEnv.trim() ? moved : { ...moved, keyEnv: home.name };
  return draft.keyEnv.trim() === home.name ? { ...moved, keyEnv: "" } : moved;
}
