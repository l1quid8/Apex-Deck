import type { ChatReplyTarget } from "../generated/protocol.ts";
import type { PersonalAssistantRecord } from "../personalAssistant.ts";
import { copyIntent } from "./copyChoice.ts";
import { taskMessageDeleted } from "../assistantTaskVisibility.ts";
import { projectChat, type ProjectChat } from "./projectChat.ts";

export const CHAT_WORK_CAPABILITY = "alfred_chat_work_v1";

const yes = new Set(["yes", "yes please", "yes, please", "yes go ahead", "yes, go ahead", "sure", "go ahead", "approve"]);
const approve = new Set([...yes, "i did it", "run again", "allow once"]);
const group = new Set(["yes to both", "both", "allow both"]);
const decline = new Set(["no", "no thanks", "no, thanks", "no thank you", "no, thank you", "not now", "skip", "deny", "decline"]);
const stop = new Set(["cancel", "cancel that", "cancel it", "stop", "stop it", "stop that", "stop working on that", "please stop"]);

type ChatWork = ProjectChat | {kind: "reply"; target: ChatReplyTarget};
const review: ChatWork = {kind: "reply", target: {kind: "review"}};

function phrase(text: string) {
  return text.trim().replace(/\s+/gu, " ").replace(/[A-Z]/g, letter => letter.toLowerCase()).replace(/[.!]$/, "");
}

const draftYes = new Set(["yes", "y", "yep", "yeah", "yup", "sure", "ok", "okay", "go", "go ahead", "start",
  "start it", "do it", "yes please", "please do", "sounds good", "go for it", "ship it", "👍"]);
const draftStop = new Set(["stop", "stop here", "cancel", "cancel that", "no stop here", "cancel the handoff",
  "cancel the pending handoff", "cancel this handoff", "cancel that handoff", "cancel the request", "cancel it",
  "never mind", "nevermind", "forget it", "forget that", "don’t hand it off", "don't hand it off", "dont hand it off",
  "don't start it", "dont start it"]);

export function draftAnswer(text: string) {
  const words = phrase(text);
  if (yes.has(words) || draftYes.has(words.replace(/[.!]+$/, "").trim())) return "confirm";
  if (stop.has(words) || (decline.has(words) && words !== "skip") ||
      draftStop.has(words.replace(/,/g, "").replace(/\s+/gu, " ").replace(/[.!…]+$/, "").trim())) return "cancel";
}

function hasDraft(record: PersonalAssistantRecord) {
  return record.chatReplyTarget?.kind === "draft" || record.chatCancelTarget?.kind === "draft";
}

export function isDecline(text: string) {
  return decline.has(phrase(text));
}

export function isWorkAnswer(text: string): boolean {
  const words = phrase(text);
  return approve.has(words) || group.has(words) || decline.has(words);
}

export function needsFreshTurn(record: PersonalAssistantRecord, text: string): boolean {
  const words = phrase(text);
  if (copyIntent(text) || isWorkAnswer(text) || stop.has(words) || words === "go" || words === "continue" ||
      /^(stop|continue) this worker$|^review (request|work) \d+$/.test(words)) return true;
  if (record.responsibilities?.some(row => row.decision?.status === "pending")
      && /^(?:ask |only ask |wait\b|hold off\b)/.test(words)) return true;
  if ((hasDraft(record) || record.pendingHandoffs?.length) &&
      (draftAnswer(text) || /^(?:start|go|confirm|cancel|continue|use|choose)\b/.test(words))) return true;
  return projectChat(record, text) !== undefined;
}

export function workerCommand(text: string) {
  const words = phrase(text);
  if (words === "stop this worker") return "stop";
  if (words === "continue this worker") return "continue";
}

function workerOffer(record: PersonalAssistantRecord) {
  const last = record.messages.at(-1);
  const event = record.events?.at(-1);
  if (!last?.eventId || last.role !== "assistant" || last.kind !== "chat" || last.outside || last.card || last.legacy ||
      last.at <= (record.conversationFrom ?? 0) || event?.id !== last.eventId || event.state !== "done" ||
      event.source?.kind !== "human" || taskMessageDeleted(last, record.tasks, record.deletedDelegatedTasks ?? [], record.purgedDelegatedTaskIds)) return;
  const offers = record.handoffControlConfirmations?.filter(c => c.eventId === last.eventId && c.binding?.assistantId === record.id);
  if (offers?.length !== 1) return;
  return { last, offer:offers[0] };
}

export function workQuestion(record: PersonalAssistantRecord) {
  const active = workerOffer(record);
  if (active) {
    const {last,offer} = active;
    const text = offer.questionText ? "The worker asks “" + offer.questionText + "”\n\n" + last.text : last.text;
    return {messageId:last.id, text, sourceText:last.text, replaces:[]};
  }
  const prompt = record.chatPrompt;
  if (!prompt || (!hasDraft(record) && record.chatReplyTarget?.kind !== "decisions")) return;
  const anchor = record.messages.find(row => row.id === prompt.messageId);
  if (!anchor || anchor.at <= (record.conversationFrom ?? 0) || anchor.legacy || anchor.outside || anchor.card ||
    taskMessageDeleted(anchor, record.tasks, record.deletedDelegatedTasks ?? [], record.purgedDelegatedTaskIds)) return;
  if (hasDraft(record) && (anchor !== record.messages.at(-1) || anchor.role !== "assistant")) return;
  if (anchor.role === "system" && (anchor.kind === "approval" || anchor.kind === "progress")) return prompt;
  if (anchor.role === "assistant" && anchor.kind === "chat" && anchor.text === prompt.text) return prompt;
}

export function isWorkStatus(text: string) {
  const words = phrase(text);
  return /^what (?:needs (?:my )?approval|is running)\??$/.test(words) || /^what['’]s running\??$/.test(words);
}

export function chatWork(record: PersonalAssistantRecord, text: string): ChatWork | undefined {
  const words = phrase(text);
  if (isWorkStatus(text) || /^review (?:request|work) [1-9]\d*$/.test(words)) return review;
  if (copyIntent(text)) return {kind:"clarify", text:"Choose a file in the main conversation before sharing a copy."};
  const action = workerCommand(text);
  if (action) {
    const active = workerOffer(record);
    if (active?.offer.action === action)
      return {kind:"reply", target:{kind:"handoff", eventId:active.offer.eventId}};
    return {kind:"clarify", text:"Which worker did you mean? Ask Alfred about that worker again before confirming."};
  }
  if (hasDraft(record)) {
    const answer = draftAnswer(text);
    if (answer) {
      const target = answer === "confirm" ? record.chatReplyTarget : record.chatCancelTarget;
      if (target?.kind === "draft" && workQuestion(record)) return {kind:"reply", target};
      return {kind:"clarify", text:"Read the latest question and tell me what you want the worker to do."};
    }
  }
  const cancel = stop.has(words);
  const both = group.has(words);
  if (cancel || isWorkAnswer(text)) {
    const target = cancel ? record.chatCancelTarget : record.chatReplyTarget;
    if (cancel && target?.kind === "cancel") return {kind:"reply", target};
    if (!cancel && target?.kind === "decisions" && workQuestion(record)) {
      return both && target.decisions.length !== 2 ? review : {kind:"reply", target};
    }
    if (record.chatReviewNeeded || target || record.chatPrompt || record.chatReplyTarget
        || record.messages.at(-1)?.kind === "approval") return review;
  }
  return projectChat(record, text);
}
