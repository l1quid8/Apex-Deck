import type { ProposedAction } from "./types";

export type Answer = "once" | "always" | "deny";

/** The buttons every approval card shows, in order. */
export const APPROVAL_CHOICES: Answer[] = ["once", "always", "deny"];

export const ANSWER_LABEL: Record<Answer, { ask: string; done: string }> = {
  once: { ask: "Allow once", done: "Allowed once" },
  always: { ask: "Always allow", done: "Always allowed" },
  deny: { ask: "Deny", done: "Denied" },
};

/** The buttons a card shows. Starting the work after a plan, spending money, and placing a trade are asked every time. */
export function choicesFor(action: ProposedAction): Answer[] {
  return action.kind === "plan" || action.kind === "spend" || action.every_time ? ["once", "deny"] : APPROVAL_CHOICES;
}

/** A button's words. A plan card's mean start the work, or keep planning. A spend card's mean make it, or don't. */
export function answerLabel(action: ProposedAction, answer: Answer): { ask: string; done: string } {
  if (action.kind === "plan" && answer === "once") return { ask: "Start the work", done: "Started" };
  if (action.kind === "plan" && answer === "deny") return { ask: "Keep planning", done: "Kept planning" };
  if (action.kind === "spend" && answer === "once") return { ask: "Make it", done: "Making it" };
  if (action.kind === "spend" && answer === "deny") return { ask: "Don't make it", done: "Not made" };
  return ANSWER_LABEL[answer];
}

/** What the backend is told: whether to go ahead, and whether to stop asking. */
export function decisionFor(answer: Answer): { approve: boolean; always: boolean } {
  return { approve: answer !== "deny", always: answer === "always" };
}

/** Failed delivery is still unanswered, so the person can retry. */
export async function sendApprovalAnswer(answer: Answer, send: (approve: boolean, always: boolean) => void | Promise<void>, update: (answer: Answer | null) => void): Promise<void> {
  update(answer);
  const { approve, always } = decisionFor(answer);
  try { await send(approve, always); }
  catch (error) { update(null); throw error; }
}

/** Said after the kind of action when it can cost money or go public. */
export const RISKY_NOTE = " · can spend money or publish";

/** Said on a trade, which has no Always allow. */
export const EVERY_TIME_NOTE = " · a trade, asked every time";

/** The card's small label: what kind of thing the bot wants, and whether it is risky. */
export function kindLabel(action: ProposedAction): string {
  // A spend card always says so, so the risky note would only repeat it.
  if (action.kind === "spend") return "Wants to spend money";
  const kind = action.kind === "plan" ? "Has a plan" : action.kind === "edit" ? "Wants to change a file" : action.kind === "command" ? "Wants to run a command" : action.kind === "tool" ? "Wants to call an MCP tool" : "Wants permission";
  if (action.every_time) return kind + EVERY_TIME_NOTE;
  return action.risky ? kind + RISKY_NOTE : kind;
}

/** The label as a sentence that names who is asking: "Builder wants to run a command". */
export function requestLabel(name: string, action: ProposedAction): string {
  const label = kindLabel(action);
  return `${name} ${label[0].toLowerCase()}${label.slice(1)}`;
}

/** Whether a card says what Always allow would cover. Spend cards and trades are never always-allowed, so they don't. */
export function showsScope(action: ProposedAction): boolean {
  return action.kind !== "spend" && !action.every_time && (Boolean(action.risky) || choicesFor(action).includes("always"));
}

/**
 * What Always allow would let `name` do from now on in this thread, in the
 * terms the saved rule really matches (`AllowedRule::new` in apex-core): a
 * tool by its name with any arguments, a command or permission question by
 * its exact text, an edit by its title.
 */
export function scopeLine(name: string, action: ProposedAction): string {
  const lets = `Always allow lets ${name}`;
  const here = "in this thread without asking.";
  switch (action.kind) {
    case "tool":
      return `${lets} call ${action.title} in this thread with any arguments, without asking.`;
    case "command":
      return `${lets} run this exact command ${here}`;
    case "other":
      return `${lets} have this exact permission ${here}`;
  }
  if (action.title === "Edit files") return `${lets} make edits it doesn't describe ${here}`;
  const several = /^Edit (\d+) files$/.exec(action.title);
  if (several) return `${lets} make any ${several[1]}-file edit ${here}`;
  const one = /^(Edit|Write) (.+)$/.exec(action.title);
  if (one) return `${lets} ${one[1].toLowerCase()} ${one[2]} ${here}`;
  return `${lets} make any edit titled “${action.title}” ${here}`;
}
