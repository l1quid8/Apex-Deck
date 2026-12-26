// Who gets the message in the composer, for its placeholder and its lit bot
// badges. The room decides (roomTargets); this names its answer.

import type { TurnPolicy } from "./types";
import { joinNames } from "./composerStatus.ts";
import { mentionFor, type Mentionable } from "./slug.ts";
import { requestedCopyOriginal } from "./copyNames.ts";

const LETTER_OR_DIGIT = /[\p{L}\p{N}]/u;

/**
 * Every @word in `text`, lower-cased, in order, the way the room reads them
 * (apex_core::mentioned_words), with where it was written: from the @ to the
 * end of the word. An @ right after a letter or digit (an email address) is
 * not a mention, and trailing dots are sentence punctuation.
 */
export function mentionSpans(text: string): { word: string; start: number; end: number }[] {
  const spans: { word: string; start: number; end: number }[] = [];
  for (const match of text.matchAll(/@([\p{L}\p{N}_.-]*)/gu)) {
    const at = match.index ?? 0;
    // By whole characters: some letters take two places in a string.
    if (at > 0 && LETTER_OR_DIGIT.test([...text.slice(Math.max(0, at - 2), at)].at(-1) ?? "")) continue;
    const written = match[1].replace(/\.+$/, "");
    if (written) spans.push({ word: written.toLowerCase(), start: at, end: at + 1 + written.length });
  }
  return spans;
}

/** The @words mentionSpans reads, in order. */
export function mentionedWords(text: string): string[] {
  return mentionSpans(text).map((span) => span.word);
}

/** The picked agents' current mentions, added only when a one-send item posts. */
export function pickLead(to: string[], people: readonly Mentionable[]): string {
  const names = to.flatMap(id => {
    const person = people.find(person => person.id === id);
    return person ? [`@${mentionFor(person)}`] : [];
  });
  return names.length ? `${names.join(" ")} ` : "";
}

/** Individual agents named in the text, first mention first; broadcasts name nobody. */
export function namedIn(text: string, people: readonly Mentionable[]): string[] {
  const found: string[] = [];
  for (const word of mentionedWords(text)) {
    if (word === "all" || word === "everyone") continue;
    const id = people.find(person => mentionFor(person) === word)?.id;
    if (id && !found.includes(id)) found.push(id);
  }
  return found;
}

/**
 * Whether `text` only asks for a new copy of `lane` ("@negron-2 look" while
 * only Negron is here) without naming Negron itself or everyone. The host
 * starts the copy and gives it the message, so it needn't wait for Negron.
 */
export function asksOnlyNewCopyOf(text: string, people: readonly Mentionable[], lane: string): boolean {
  const words = mentionedWords(text);
  if (words.some(word => word === "all" || word === "everyone")) return false;
  if (namedIn(text, people).includes(lane)) return false;
  return words.some(word => requestedCopyOriginal(word, people) === lane);
}

/**
 * Who `text` @mentions, by the room's rules: "everyone" for @all or
 * @everyone, otherwise the bots mentioned, first mention first. A word is a
 * bot's current mention (see mentionFor) and nothing else, so a renamed
 * bot's old name reaches nobody. A new copy's mention ("@thadious-2" before
 * Thadious 2 exists) names its original, whose lane the message queues in
 * until the host starts the copy (agent_copies::preview_targets).
 */
export function mentionTarget(text: string, people: readonly Mentionable[]): "everyone" | string[] {
  const found: string[] = [];
  let everyone = false;
  for (const word of mentionedWords(text)) {
    if (word === "all" || word === "everyone") everyone = true;
    else {
      const id = people.find((p) => mentionFor(p) === word)?.id ?? requestedCopyOriginal(word, people) ?? undefined;
      if (id && !found.includes(id)) found.push(id);
    }
  }
  return everyone ? "everyone" : found;
}

/** Whether `text` @mentions anyone in the room, or everyone. */
export function hasMention(text: string, people: readonly Mentionable[]): boolean {
  const target = mentionTarget(text, people);
  return target === "everyone" || target.length > 0;
}

export interface RecipientInput {
  /** Who roomTargets said gets the message, in the order they answer. */
  targets: string[];
  /** Everyone in the room, in roster order. */
  roster: { id: string; name: string }[];
  policy: TurnPolicy;
}

/** Who gets the message: "Null", "Null and Ada", "everyone", "Jigga, then Null". Null without bots or a target. */
export function recipientName({ targets, roster, policy }: RecipientInput): string | null {
  if (roster.length === 0 || targets.length === 0) return null;
  const name = (id: string) => roster.find((p) => p.id === id)?.name ?? id;
  // Everyone in turn answers one at a time, each seeing the reply before it.
  if (policy === "round_robin" && targets.length > 1) return targets.map(name).join(", then ");
  const everyone = roster.length > 1 && roster.every((p) => targets.includes(p.id));
  return everyone ? "everyone" : joinNames(targets.map(name));
}

/** Starter rows for an empty room, built from a real mention. Clicking one puts `text` in the composer; it is never sent for you. */
export function exampleRows(people: readonly Mentionable[]): { label: string; text: string }[] {
  if (people.length === 0) return [];
  return ["@all what would you change first?", `@${mentionFor(people[0])} review the last commit`, "/export markdown"]
    .map((text) => ({ label: `e.g. ${text}`, text }));
}


/** Typed media mentions survive a mod rewriting their words. */
export function keptNames(typed: string, rewritten: string, people: readonly Mentionable[]): string {
  const kept = namedIn(rewritten, people);
  return pickLead(namedIn(typed, people).filter(id => !kept.includes(id)), people);
}
