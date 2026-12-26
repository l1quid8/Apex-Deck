import type { AssistantRef } from "../assistantIdentity";
import type { AssistantTask } from "../assistantTaskModel";
import type { FormView, ThreadAsks } from "../questions";

export type AlfredQuestionTarget = {
  taskId: string;
  roomId: string;
  hostId: string;
  request: string;
  runId: string;
};

export type NotificationChoice = { index: number; labels: string[] };
export type AlfredQuestionLink = AlfredQuestionTarget & { assistant: AssistantRef; choice?: NotificationChoice };

export function readNotificationChoice(action: unknown, labels: unknown): NotificationChoice | undefined {
  if (typeof action !== "string" || !Array.isArray(labels) || labels.length < 1 || labels.length > 3
    || !labels.every(label => typeof label === "string" && label.trim() && label.length <= 256)
    || new Set(labels).size !== labels.length) return;
  const match = /^apex\.question\.choice\.([0-2])$/.exec(action);
  if (match && Number(match[1]) < labels.length) return { index: Number(match[1]), labels: [...labels] };
}

export function sameNotificationChoice(current: AlfredQuestionLink | null, next: AlfredQuestionLink | undefined): boolean {
  if (!current?.choice || !next?.choice) return false;
  const choice = next.choice;
  return current.hostId === next.hostId && current.roomId === next.roomId && current.runId === next.runId
    && current.taskId === next.taskId && current.request === next.request
    && current.assistant.hostId === next.assistant.hostId && current.assistant.assistantId === next.assistant.assistantId
    && current.choice.index === choice.index && current.choice.labels.length === choice.labels.length
    && current.choice.labels.every((label, i) => label === choice.labels[i]);
}

type ChoiceResult = { kind: "answer"; answers: string[][] } | { kind: "changed" } | { kind: "resolved" };

export function notificationDecision(snapshot: import("../types").RoomState, target: AlfredQuestionLink): ChoiceResult {
  if (snapshot.runId !== target.runId || snapshot.assistantTaskId !== target.taskId
    || snapshot.assistantOwner?.hostId !== target.assistant.hostId
    || snapshot.assistantOwner.assistantId !== target.assistant.assistantId) return { kind: "resolved" };
  const ask = snapshot.questions?.find(question => question.request === target.request);
  if (!ask) return { kind: "resolved" };
  const choice = target.choice;
  if (!choice || ask.questions.length !== 1 || ask.questions[0].multi_select) return { kind: "changed" };
  const options = ask.questions[0].options;
  if (choice.index < 0 || choice.index >= options.length || options.length !== choice.labels.length
    || !options.every((option, i) => option.label === choice.labels[i])) return { kind: "changed" };
  return { kind: "answer", answers: [[options[choice.index].label]] };
}

export function readAlfredQuestion(value: unknown): AlfredQuestionTarget | null {
  if (!value || typeof value !== "object") return null;
  const { taskId, roomId, hostId, request, runId } = value as Partial<AlfredQuestionTarget>;
  const id = (part: unknown): part is string => typeof part === "string" && part.length > 0 && part.length <= 512;
  return id(taskId) && id(roomId) && id(hostId) && id(request) && id(runId) ? { taskId, roomId, hostId, request, runId } : null;
}

export function taskQuestionLinks(task: AssistantTask): AlfredQuestionTarget[] {
  const attempt = task.attempts.at(-1);
  const hostId = task.lineage?.project.hostId;
  if (!hostId || !task.executionThreadId || !attempt || attempt.finishedAtMs != null) return [];
  return (task.resultData?.pendingQuestions ?? []).flatMap(question => {
    if (!question || typeof question !== "object" || !("request" in question)) return [];
    const target = readAlfredQuestion({ taskId: task.id, roomId: task.executionThreadId, hostId, request: question.request, runId: attempt.runId });
    return target ? [target] : [];
  });
}

export function linkedQuestionForm(asks: ThreadAsks | undefined, liveRunId: string | undefined, link: AlfredQuestionTarget): FormView {
  if (liveRunId !== link.runId || !asks) return { kind: "none" };
  const position = asks.questions.findIndex(ask => ask.request === link.request);
  const ask = asks.questions[position];
  return ask ? { kind: "question", ask, position: position + 1, of: asks.questions.length } : { kind: "none" };
}

export function missingQuestionThread(message: string, roomId: string): boolean {
  return message === `no group chat with id ${roomId}`
    || message === "This thread was permanently deleted. Create a new thread instead."
    || message === "This execution thread was deleted.";
}

export const missingThreadNotice = "This thread is no longer available.";

/** True when a worker question lives on another machine than Alfred's own host. */
export function isRemoteWorkerQuestion(
  target: Pick<AlfredQuestionTarget, "hostId">,
  assistantHostId?: string | null,
): boolean {
  return Boolean(assistantHostId && target.hostId !== assistantHostId);
}

/** The saved display name of the machine holding a remote worker question. */
export function remoteQuestionMachine(
  target: Pick<AlfredQuestionTarget, "hostId">,
  machines?: { hostId: string; name: string }[],
): string {
  const name = machines?.find(machine => machine.hostId === target.hostId)?.name?.trim();
  return name || "that machine";
}

/** Plain guidance on the phone when a worker question lives on another machine. */
export function remoteQuestionLine(
  target: Pick<AlfredQuestionTarget, "hostId">,
  machines?: { hostId: string; name: string }[],
): string {
  return `Open Deck on ${remoteQuestionMachine(target, machines)} to answer this question.`;
}
