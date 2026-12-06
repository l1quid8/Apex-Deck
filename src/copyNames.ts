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
