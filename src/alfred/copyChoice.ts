import type { PersonalAssistantRecord } from "../personalAssistant.ts";

export function copyIntent(text: string) {
  const request = text.trim().toLowerCase().replace(/[.!]$/, "");
  if (request === "use a copy" || request === "choose a copy") return "choose";
  if (request === "use this copy") return "use";
  if (request === "discard this copy") return "discard";
}

export function copyTarget(record: PersonalAssistantRecord, clearedAt = 0) {
  if (record.archivedAt != null || record.privacy?.localOnly || record.paused) return;
  const from = Math.max(clearedAt, record.conversationFrom ?? 0);
  const waiting = record.tasks.filter(task => task.deletedAt == null && (task.createdAt ?? task.updatedAt) > from &&
    task.status === "waiting" && task.wait?.kind === "machine" && task.wait.hostId === task.operation?.host &&
    task.decision?.status === "approved" && !!task.operation && ["machine.read", "machine.search"].includes(task.operation.tool) &&
    record.machines?.some(m => m.hostId === task.operation?.host && m.service));
  if (waiting.length !== 1) return;
  const task = waiting[0];
  const op = task.operation!;
  const scope = JSON.stringify([record.hostId, record.id, record.ownerTransfer?.attempt, record.revision, from,
    task.id, task.fromEvent, task.updatedAt, task.decision?.paramsHash, op.host]);
  const label = op.tool === "machine.search" ? "the search for " + JSON.stringify(op.argv[0]) : JSON.stringify(op.argv[0]);
  return {scope, taskId:task.id, revision:record.revision, label};
}
