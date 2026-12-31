// The id identifies a copy's original, but neither its last nickname nor
// which other copies have used the same number.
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
export const MAX_COPIES_PER_AGENT = 20;
export const DEFAULT_COPY_POLICY: CopyPolicy = { enabled: true, maxPerAgent: 4 };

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

export interface ThreadRoster<T extends Mentionable = Mentionable> {
  participants: T[];
  formerParticipants?: Mentionable[];
}

/** Roster events only carry live participants. Capture departures from the
 * previous state, even when React batches a rename and removal together. */
export function changeRoster<T extends Mentionable>(before: ThreadRoster<T>, participants: T[]): ThreadRoster<T> {
  const former = new Map(before.formerParticipants?.map(p => [p.id, p]));
  for (const { id, display_name } of before.participants) former.set(id, { id, display_name });
  for (const p of participants) former.delete(p.id);
  return { participants, formerParticipants: [...former.values()] };
}

/** Keep in sync with apex_core::agent_label. Never use an id as a display fallback. */
export function speakerLabel(id: string, saved?: string): string {
  if (id === "deck") return "Deck";
  const name = saved?.trim();
  return !name || (name === id && (id.startsWith("agent-") || isCopyId(id))) ? "Former agent" : name;
}

export function agentLabel(id: string, people: readonly Mentionable[], former?: readonly Mentionable[]): string {
  const person = people.find(p => p.id === id) ?? former?.find(p => p.id === id);
  return speakerLabel(id, person?.display_name);
}

/** For transcript display and search only. Addressing and retrying use the live roster. */
export function threadNames({ participants, formerParticipants = [] }: ThreadRoster): Map<string, string> {
  const names = new Map<string, string>();
  for (const p of formerParticipants) names.set(p.id, speakerLabel(p.id, p.display_name));
  for (const p of participants) names.set(p.id, speakerLabel(p.id, p.display_name));
  return names;
}
