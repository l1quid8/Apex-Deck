import type { ParticipantConfig } from "./types";

export function providerEnabled(id: string, disabled: readonly string[]): boolean {
  if (id === "claude_code") return !disabled.includes("claude");
  if (id === "gemini" || id === "antigravity") return !disabled.includes("gemini") && !disabled.includes("antigravity");
  return !disabled.includes(id);
}

export const DEEPSEEK_BASE_URL = "https://api.deepseek.com";

/** API providers an assistant can use once their key is saved on its machine, without an agent made for them first.
 *  The host checks the same address and key name (crates/apex-adapters/src/known_apis.rs). */
export const KNOWN_APIS: readonly { label: string; baseUrl: string; keyEnv: string }[] = [
  { label: "OpenAI API", baseUrl: "https://api.openai.com/v1", keyEnv: "OPENAI_API_KEY" },
  { label: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1", keyEnv: "OPENROUTER_API_KEY" },
  { label: "xAI API", baseUrl: "https://api.x.ai/v1", keyEnv: "XAI_API_KEY" },
  { label: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", keyEnv: "DEEPSEEK_API_KEY" },
  { label: "Venice", baseUrl: "https://api.venice.ai/api/v1", keyEnv: "VENICE_API_KEY" },
  { label: "Groq", baseUrl: "https://api.groq.com/openai/v1", keyEnv: "GROQ_API_KEY" },
];
export const OLLAMA_BASE_URL = "http://localhost:11434/v1";

export function providerForConfig(config: ParticipantConfig): string {
  const backend = config.backend;
  if (backend.kind === "agent") return backend.tool;
  if (backend.kind === "cli") return "command";
  if (backend.kind === "scripted") return "scripted";
  const url = backend.base_url.trim().replace(/\/$/, "");
  if (url === OLLAMA_BASE_URL) return "ollama";
  let host = "";
  try { host = new URL(url).hostname.toLowerCase(); } catch { /* not a URL */ }
  return host === "api.deepseek.com" ? "deepseek" : "api";
}

/** Whether a saved agent can be offered. A machine that keeps API providers has no switch for them,
 *  so one turned off before it did can't hide its agents for good. */
export function savedAgentOn(config: ParticipantConfig, disabled: readonly string[], keepsApis = false): boolean {
  return (keepsApis && config.backend.kind === "open_ai_compatible") || providerEnabled(providerForConfig(config), disabled);
}
