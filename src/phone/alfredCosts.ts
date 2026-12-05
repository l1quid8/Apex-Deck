import type { CostEntry } from '../personalAssistant.ts';

const PROVIDERS: [RegExp, string][] = [
  [/(^|\.)anthropic\.com$/, 'Anthropic'],
  [/(^|\.)openai\.com$/, 'OpenAI'],
  [/(^|\.)googleapis\.com$/, 'Google'],
  [/(^|\.)deepseek\.com$/, 'DeepSeek'],
  [/(^|\.)venice\.ai$/, 'Venice'],
  [/(^|\.)openrouter\.ai$/, 'OpenRouter'],
  [/(^|\.)x\.ai$/, 'xAI'],
  [/(^|\.)mistral\.ai$/, 'Mistral'],
];

/** The cost record names an endpoint, not a model. Show the provider it belongs to, or its host. */
export function costProvider(endpoint: string): string {
  const raw = endpoint.trim();
  if (!raw) return 'Unknown provider';
  let host = raw;
  try { host = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(raw) ? raw : `https://${raw}`).hostname; } catch { /* Not a URL: show it as given. */ }
  host = host.toLowerCase();
  if (host === 'localhost' || host === '127.0.0.1' || host === '::1') return 'This computer';
  return PROVIDERS.find(([pattern]) => pattern.test(host))?.[1] ?? host;
}

export type CostDay = { key: string; at: number; priced: CostEntry[]; unknown: number };

/** Newest day first, newest entry first. Unknown-cost entries are counted per day, never listed one by one. */
export function costDays(costs: readonly CostEntry[], limit = 30): CostDay[] {
  const days = new Map<string, CostDay>();
  for (const entry of [...costs].sort((a, b) => b.at - a.at).slice(0, limit)) {
    const date = new Date(entry.at);
    if (!Number.isFinite(date.getTime())) continue;
    const key = date.toDateString();
    let day = days.get(key);
    if (!day) { day = { key, at: entry.at, priced: [], unknown: 0 }; days.set(key, day); }
    if (entry.source === 'unknown') day.unknown += 1;
    else day.priced.push(entry);
  }
  return [...days.values()];
}

const PURPOSE: Record<CostEntry['purpose'], string> = { reply: 'Reply', helper: 'Helper', summary: 'Summary', check: 'Check', avatar: 'Avatar' };
export const costPurpose = (entry: CostEntry) => PURPOSE[entry.purpose] ?? entry.purpose;
