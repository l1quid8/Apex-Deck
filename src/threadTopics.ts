import type { ChatEntry } from "./chatCatalog.ts";
import type { Message } from "./types.ts";

export function grouped<T>(items: T[], lookup: (item: T) => ChatEntry | null | undefined) {
  const buckets = new Map<string, T[]>();
  const groups: T[][] = [];
  for (const item of items) {
    const row = lookup(item);
    if (!row?.topicTitle || row.topicTitle !== row.title || row.archived || row.trashedAt ||
        row.movedTo || row.promotedFrom || row.promotedTo || (row.kind === "work" && !row.cwd)) {
      groups.push([item]);
      continue;
    }
    const title = row.title.toLowerCase().trim().replace(/[\s_-]+/gu, " ");
    const key = JSON.stringify([row.hostId, row.kind, row.projectCwd, row.cwd, title]);
    let group = buckets.get(key);
    if (!group) {
      group = [];
      buckets.set(key, group);
      groups.push(group);
    }
    group.push(item);
  }
  return groups;
}

const terms = (text: string) => (text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [])
  .filter(word => word.length >= 3 && !/^(the|and|for|with|can|you|that|this|from|how|why|what|who|when|where|does|are|about|please|could|would|tell|explain|new|work|thread|chat|there|have|our|was|did|will|much|many)$/.test(word));

/** Stay in the source room on uncertain references, commands and mixed requests. */
export function differentTopic(title: string, history: readonly Message[], raw: string): boolean {
  const body = raw.trim();
  if (!body || body.length > 350 || /[@\x60\n]|^[/!#]|https?:|[?!.]\s+\S/.test(body)) return false;
  const prompts = history.filter(m => m.speaker.kind === "human").slice(-12);
  if (!prompts.length) return false;
  if (/^(?:off[ -]?topic|unrelated (?:question|topic)|separate question|change of subject|switching gears)\b[\s,:-]+\S/i.test(body)) return true;
  if (!/^(?:who|what|when|where|why|how|is|are|do|does|did|can you (?:explain|tell me)|tell me about|explain)\b/i.test(body)
    || /\b(it|its|they|them|their|he|she|his|her|we|our|us|my|your|this|that|these|those|here|there|also|instead|again|next|else|more|previous|same|current|above|below|change|add|fix|update|use|using|support|work|working|code|error|test|tests|build|implement|deploy|cost|take|long|better|best|option|approach|possible|happens|wrong)\b/i.test(body)) return false;
  const keys = terms(title);
  const previous = new Set(prompts.flatMap(m => terms(m.text.slice(0, 1200))));
  if (new Set(keys.filter(k => previous.has(k))).size < 2) return false;
  const known = new Set([...previous, ...keys, ...history.slice(-4).flatMap(m => terms(m.text.slice(-2000)))]);
  const fresh = terms(body);
  const namedSubject = /^(?:what is|tell me about|explain) the [a-z]{6,}[?.!]?$/i.test(body);
  return (fresh.length >= 2 || (namedSubject && fresh.length === 1)) && fresh.every(word => !known.has(word));
}
