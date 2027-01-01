import type { Backend } from "./backend";
import type { Mode } from "./generated/protocol";
import type { GitOutcome, ThreadWorkflow } from "./gitChanges";

export type SuggestionsMode = Mode;
export function suggestionsMode(raw: unknown): SuggestionsMode {
  const mode = (raw as { replySuggestions?: unknown } | null)?.replySuggestions;
  return mode === "off" || mode === "next_steps" ? mode : "decision_card";
}

export interface ReplyDecision {
  key: string;
  kind: "question" | "pull_request" | "merge" | "fix_checks" | "fix_failed" | "merging";
  context: string;
  question: string;
  primary?: string;
  turns: number;
  dismissible: boolean;
  cancellable: boolean;
  detail?: string;
  head?: string;
  pr?: number;
  to?: string;
  prompt?: string;
  /** A question with 2 to 4 answers, in the agent's order. Absent for a yes. */
  choices?: string[];
  /** Why the main button is off: what GitHub would refuse, found before asking. */
  blocked?: string;
  /** A pull request's checks, conflicts and review, one row each. */
  status?: PullStatusLine[];
}
export interface PullStatusLine { label: string; text: string; state: "ok" | "wait" | "bad" | "unknown" }

/** A pull request's card under an assistant's reply that mentions it. */
export interface ShipOffer {
  pr: number;
  messageId: string;
  state: "ready" | "waiting" | "blocked" | "merging" | "merged";
  room?: string;
  checkout?: Pick<ThreadWorkflow, "generation" | "root" | "branch" | "repo">;
  card?: ReplyDecision | null;
  /** A merged pull request: what Deck knows about how it ended. */
  message?: string;
}
/** Whether a conversation's recent replies name a pull request at all, so nothing is asked when none do. */
export function mentionsPullRequest(texts: string[]): boolean {
  return texts.some(text => /\bPR\s*#?\d|\/pull\/\d|\bpull request\s*#?\d/i.test(text));
}
export interface ReplyOffer {
  mode: SuggestionsMode;
  replySeq: number | null;
  /** The reply the decision sits under: for a Git card, the one whose receipt Deck accepted, or null to stand alone after the thread. Older hosts omit it. */
  decisionSeq?: number | null;
  checkout: Pick<ThreadWorkflow, "generation" | "root" | "branch" | "repo"> | null;
  decision: ReplyDecision | null;
}

/**
 * Where the decision card goes. `fresh`: the offer was read for the newest
 * reply, so it may show. `at`: the shown agent reply it sits under (a Git card
 * under the reply whose receipt Deck accepted, never a newer one), or null to
 * show it after the thread.
 */
export function decisionPlace(offer: Pick<ReplyOffer, "replySeq" | "decisionSeq"> | null, replies: readonly { seq: number; bot: boolean }[]): { fresh: boolean; at: number | null } {
  const last = replies.at(-1);
  const fresh = Boolean(offer && last?.bot && offer.replySeq === last.seq);
  // Only an omitted decisionSeq (an older host) falls back to the newest reply; null means standalone.
  const want = offer ? (offer.decisionSeq === undefined ? offer.replySeq : offer.decisionSeq) : null;
  const at = want !== null && replies.some(reply => reply.bot && reply.seq === want) ? want : null;
  return { fresh, at };
}

/** The answer picked from the agent's list, or the person's own words instead. */
export type DecisionAnswer = { choice: string } | { typed: string };

export const decisionActions = { pull_request: "open_pull_request", merge: "merge_ready", fix_checks: "fix_checks", fix_failed: "ask_fix", merging: "cancel_merge" } as const;

export function gitButton(backend: Backend, room: string, kind: string, head?: string, pr?: number) {
  const host = backend.host?.id;
  return host && host !== "local" && room && head
    ? JSON.stringify([host, room, kind, head, pr]) : undefined;
}

export async function actOnDecision(backend: Backend, id: string, shown: ReplyOffer, dismiss: boolean, answer?: DecisionAnswer) {
  const card = shown.decision;
  if (!card) throw new Error("This decision is no longer available.");
  if (dismiss) {
    await backend.call("room_reply_decision_dismiss", { id, key: card.key });
    return "";
  }
  // Cancel addresses the original workflow generation even if the latest reply or mode changed.
  // Host reconciles it with GitHub and returns the actual outcome if the merge already landed.
  if (card.kind !== "merging") {
    const fresh = await backend.call<ReplyOffer>("room_reply_decision", { id });
    if (fresh.decision?.key !== card.key || fresh.decision.pr !== card.pr)
      throw new Error("This decision changed. Review the updated reply.");
  }
  if (card.kind === "question" && card.to && card.prompt) {
    if (answer && "typed" in answer) {
      const text = answer.typed.trim();
      if (!text) throw new Error("Type an answer first.");
      // The host takes a decision key only with an answer the agent offered. The person's
      // own words go as their message to that agent: one reply, the thread's default agent kept.
      await backend.call("room_post_to", { id, targets: [card.to], text, clientMessageId: crypto.randomUUID(), maxBotHops: 0, keepDefault: true });
      return "";
    }
    const text = answer?.choice ?? card.prompt;
    if (text !== card.prompt && !card.choices?.includes(text)) throw new Error("That answer was not offered.");
    await backend.call("room_post_to", { id, targets: [card.to], text, decisionKey: card.key });
    return "";
  }
  if (card.kind === "question") throw new Error("There is no executable action.");
  const kind = decisionActions[card.kind];
  if (!kind || (kind === "cancel_merge" && !card.cancellable))
    throw new Error("This action is no longer available.");
  // The card names the merge request it showed, which may be in an agent's task
  // folder; the Mac checks that folder's HEAD itself.
  const checkout = shown.checkout;
  if (!checkout || !card.head) throw new Error("The checkout or merge request changed. Refresh the decision.");
  return actOnWorkflow(backend, id, kind, { ...checkout, head: card.head });
}

export async function actOnWorkflow(backend: Backend, id: string,
  kind: "open_pull_request" | "merge_ready" | "fix_checks" | "ask_fix" | "cancel_merge",
  shown: Pick<ThreadWorkflow, "root" | "branch" | "repo" | "generation" | "head">, reviewedPr?: number) {
  const { root, branch, repo, generation, head } = shown;
  const checkout = { root, branch, repo, generation, head };
  const expected = kind === "merge_ready" && reviewedPr !== undefined ? { checkout, pr: reviewedPr } : checkout;
  const result = await backend.call<GitOutcome>("room_thread_git_action", { id, action: { kind, expected } });
  return result.message;
}

/** A Git receipt ending a reply, as the host reads it (`thread_git::marker`):
 * 7 to 40 hex digits in either case, with an optional closing period. */
export const RECEIPT_LINE = /(?:^|\n)Deck (?:built|ship|review passed) [0-9a-fA-F]{7,40}\.?\s*$/u;

// Hide Deck's protocol lines from completed reply prose: the `Deck asks:` line
// and the trailing Git receipt. Copy uses the same text, so it matches the screen.
export function visibleReply(text: string): string {
  let shown = text;
  if (RECEIPT_LINE.test(shown)) shown = shown.replace(RECEIPT_LINE, "");
  if (!shown.includes("Deck asks: ")) return shown === text ? text : shown.trimEnd();
  return shown.replace(/(?:^|\n)Deck asks: (?=[^\n|`]*\?)[^\n|`]{8,160}(?: \| [^\n|`]{2,40}){1,4}\s*$/u, "").trimEnd();
}
