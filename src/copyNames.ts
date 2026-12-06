// A temporary agent copy ("Thadious 2") leaves the thread when its work is done,
// but its replies stay. Its id is `<original id>-copy<N>-<6 hex>` (see
// crates/apex-core/src/agent_copies.rs), so the label can be rebuilt from the
// original's name even after the copy is gone from the roster.
import { mentionFor, type Mentionable } from "./slug.ts";
const COPY_ID = /^(.+)-copy([2-9]|[1-9]\d+)-[0-9a-f]{6}$/;

/** Whether `id` is a temporary copy's id. */
export function isCopyId(id: string): boolean {
  return COPY_ID.test(id);
}

/** The original's id for a copy's id, or null for any other id. */
export function copyOriginalId(id: string): string | null {
  return COPY_ID.exec(id)?.[1] ?? null;
}

/** This machine's copy setting (settings.json `agentCopies`), as the host reads it. */
export interface CopyPolicy { enabled: boolean; maxPerAgent: number }
export const MAX_COPIES_PER_AGENT = 4;
export const DEFAULT_COPY_POLICY: CopyPolicy = { enabled: true, maxPerAgent: MAX_COPIES_PER_AGENT };

/** Read the setting from raw settings; missing or out-of-range parts fall back (agent_instances::CopyPolicy). */
export function copyPolicy(raw: unknown): CopyPolicy {
  const saved = (raw as { agentCopies?: { enabled?: unknown; maxPerAgent?: unknown } } | null)?.agentCopies;
  const max = saved?.maxPerAgent;
  return {
    enabled: typeof saved?.enabled === "boolean" ? saved.enabled : DEFAULT_COPY_POLICY.enabled,
    maxPerAgent: typeof max === "number" && Number.isInteger(max) && max >= 1 && max <= MAX_COPIES_PER_AGENT ? max : DEFAULT_COPY_POLICY.maxPerAgent,
  };
}

/** The number the next copy of `original` would get, as the host picks it
 *  (agent_copies::plan_copy): the first from 2 that no one answers to. Null
 *  for a copy, or when the agent already has `max` copies. */
export function nextCopyNumber(original: Mentionable, people: readonly Mentionable[], max = MAX_COPIES_PER_AGENT): number | null {
  if (isCopyId(original.id)) return null;
  if (people.filter((p) => copyOriginalId(p.id) === original.id).length >= max) return null;
  const taken = new Set(people.map(mentionFor));
  for (let n = 2; ; n++) {
    if (!taken.has(mentionFor({ id: original.id, display_name: `${original.display_name} ${n}` }))) return n;
  }
}

/** The roster in order with each copy right under its original. */
export function copiesUnderOriginals<T extends Mentionable>(people: readonly T[]): T[] {
  const originals = people.filter((p) => !people.some((o) => o.id === copyOriginalId(p.id)));
  return originals.flatMap((o) => [o, ...people.filter((p) => copyOriginalId(p.id) === o.id)]);
}

/** A "new copy" entry in the @ list: picking it writes `@<name>-<N>`, and the host starts the copy when it's sent. */
export interface NewCopyPick { id: string; display_name: string; mention: string }

/** The @ list with a "new copy" entry after each agent's own copies, only in
 *  work threads with copies on and while the agent is below the limit. */
export function withNewCopyPicks<T extends Mentionable>(people: readonly T[], policy: CopyPolicy, work: boolean): Array<T | NewCopyPick> {
  if (!work || !policy.enabled) return [...people];
  const out: Array<T | NewCopyPick> = [];
  for (const p of copiesUnderOriginals(people)) {
    out.push(p);
    const original = people.find((o) => o.id === copyOriginalId(p.id)) ?? p;
    const family = people.filter((q) => q.id === original.id || copyOriginalId(q.id) === original.id);
    if (p !== family[family.length - 1]) continue;
    const next = nextCopyNumber(original, people, policy.maxPerAgent);
    if (next !== null) out.push({ id: `new-copy:${original.id}`, display_name: `${original.display_name} ${next} · new copy`, mention: `${mentionFor(original)}-${next}` });
  }
  return out;
}

/**
 * The original agent a mention like "thadious-2" asks a new copy of, when no
 * one answers to it yet, as the host reads it (agent_copies::requested_copy):
 * canonical number 2 or more, and the original is not itself a copy.
 */
export function requestedCopyOriginal(word: string, people: readonly Mentionable[]): string | null {
  if (people.some((p) => mentionFor(p) === word)) return null;
  const match = /^(.+)-([2-9]|[1-9]\d+)$/.exec(word);
  const original = match && people.find((p) => mentionFor(p) === match[1] && !isCopyId(p.id));
  return original ? original.id : null;
}

/** The label for `id`: the roster name, else "<original name> <N>" for a copy that left, else the id. */
export function agentLabel(id: string, people: ReadonlyArray<{ id: string; display_name: string }>): string {
  const known = people.find((p) => p.id === id);
  if (known) return known.display_name;
  const match = COPY_ID.exec(id);
  const original = match && people.find((p) => p.id === match[1]);
  return original ? `${original.display_name} ${match[2]}` : id;
}
