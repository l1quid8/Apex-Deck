// What Deck knows about API providers before anyone adds one, and how a
// provider on a machine is matched to the agents that use it.
import type { ProviderConnection } from "./backend";
import type { ParticipantBackend } from "./types";

export interface KnownProvider {
  name: string;
  baseUrl: string;
  needsKey: boolean;
  /** The logo it goes by, when it has one. */
  logo?: string;
}

/** Offered when adding a provider. The machine decides which key name each gets. */
export const KNOWN_PROVIDERS: KnownProvider[] = [
  { name: "OpenAI", baseUrl: "https://api.openai.com/v1", needsKey: true, logo: "codex" },
  { name: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1", needsKey: true },
  { name: "xAI", baseUrl: "https://api.x.ai/v1", needsKey: true, logo: "grok" },
  { name: "DeepSeek", baseUrl: "https://api.deepseek.com", needsKey: true, logo: "deepseek" },
  { name: "Venice", baseUrl: "https://api.venice.ai/api/v1", needsKey: true },
  { name: "Groq", baseUrl: "https://api.groq.com/openai/v1", needsKey: true },
  { name: "Gemini", baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai", needsKey: true, logo: "gemini" },
  { name: "Ollama", baseUrl: "http://localhost:11434/v1", needsKey: false, logo: "ollama" },
];

const hostOf = (address: string) => { try { return new URL(address.trim()).host.toLowerCase(); } catch { return ""; } };

/** The address without the parts that make two spellings of it differ. As the machine tidies it. */
export function tidyAddress(address: string): string {
  const plain = address.trim().replace(/\/+$/, "");
  try { return new URL(plain).href.replace(/\/+$/, ""); } catch { return plain; }
}

export const providerHost = hostOf;

/** The logo for a provider's address, or none. */
export function providerLogoFor(address: string): string | undefined {
  return knownAt(address)?.logo;
}

/** The well-known provider at this address, whose need for a key isn't asked about. */
export function knownAt(address: string): KnownProvider | undefined {
  const host = hostOf(address);
  return host ? KNOWN_PROVIDERS.find((known) => hostOf(known.baseUrl) === host) : undefined;
}

/** Whether an agent named this provider's key itself, so the name can be in use away from the provider. */
export const namedElsewhere = (item: ProviderConnection) =>
  item.keyName !== null && !/^PROVIDER_.*_[0-9A-F]{16}_API_KEY(_\d+)?$/.test(item.keyName);

/** The provider an agent runs on: the same address and the same key name. */
export function providerOf(list: readonly ProviderConnection[], backend: ParticipantBackend): ProviderConnection | undefined {
  if (backend.kind !== "open_ai_compatible") return undefined;
  const address = tidyAddress(backend.base_url);
  const key = backend.api_key_env?.trim() || null;
  return list.find((item) => item.baseUrl === address && item.keyName === key);
}

/** Whether a provider still needs its key before an agent can use it. */
export const lacksKey = (item: ProviderConnection) => item.keyName !== null && item.key === "missing";

export const agentsLine = (count: number) => (count === 1 ? "1 agent" : `${count} agents`);
