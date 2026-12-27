import type { PersonalAssistantRecord, PersonalLane } from '../personalAssistant.ts';
import { draftAnswer, isHandoffAnswer, isWorkAnswer, needsFreshTurn, workerCommand } from './chatWork.ts';

type Turn = {
  lane: PersonalLane | null;
  key: string;
  questionShown: boolean;
};

export function draftTurn(lane: PersonalLane | null, questionShown: boolean, localRevision?: string | number): Turn {
  const record = lane?.assistant;
  const last = record?.messages.at(-1);
  const key = JSON.stringify([
    lane?.ref, lane?.draftKey, lane?.routeHostId, record?.hostId, record?.id,
    record?.conversationFrom, record?.counters, last?.id, last?.eventId, last?.outside,
    lane?.canAnswerWork, lane?.workQuestion, questionShown, record?.chatReplyTarget, record?.chatCancelTarget,
    record?.chatReviewNeeded, record?.pendingHandoffs, record?.handoffControlConfirmations, record?.threadActionConfirmation,
    record?.responsibilities?.map(({id,decision}) => [id,decision]),
    record?.remoteProjects?.grants, record?.remoteProjects?.jobs.map(({id, grantId, messageId, revision, snapshot, pending}) =>
      [id, grantId, messageId, revision, snapshot, pending]),
    localRevision,
  ]);
  return {lane, key, questionShown};
}

function routingSource(record: PersonalAssistantRecord) {
  const { conversationFrom, remoteProjects, pendingHandoffs, handoffControlConfirmations, threadActionConfirmation, responsibilities, chatReplyTarget, chatCancelTarget } = record;
  return structuredClone({
    conversationFrom, remoteProjects, pendingHandoffs, handoffControlConfirmations, threadActionConfirmation, responsibilities, chatReplyTarget, chatCancelTarget,
    messages: remoteProjects?.grants.length ? record.messages : [],
  });
}

export type DraftEdit = {
  key: string;
  source: ReturnType<typeof routingSource>;
  revision?: number;
  value: string;
};

export function editDraft(previous: DraftEdit | null, turn: Turn, before: string, value: string, beforeRevision?: number, revision?: number): DraftEdit | null {
  if (!value.trim() || !turn.lane?.assistant) return null;
  if (!before.trim()) return {key:turn.key, source:routingSource(turn.lane.assistant), revision, value};
  if (!previous || previous.revision !== beforeRevision || previous.value !== before) return null;
  return {...previous, revision, value};
}

export function draftProblem(edit: DraftEdit | null, turn: Turn, value: string, revision: number | undefined, outgoing: string, versionMatches = true) {
  const record = turn.lane?.assistant;
  if (turn.lane?.workQuestion && !turn.questionShown && (workerCommand(outgoing) ||
      ((record?.threadActionConfirmation || record?.handoffControlConfirmations?.length) && isHandoffAnswer(outgoing)) ||
      (record?.chatCancelTarget?.kind === 'draft' && draftAnswer(outgoing))))
    return 'Read the latest question about the worker and type your answer there.';
  if (turn.lane?.workQuestion && isWorkAnswer(outgoing) && !turn.questionShown)
    return 'Ask me “What needs approval?” to review it again.';
  if (!record || (!needsFreshTurn(record, outgoing) && !(edit && needsFreshTurn({...record, ...edit.source}, outgoing)))) return;
  if (!versionMatches || !edit || turn.key !== edit.key || edit.revision !== revision || edit.value !== value)
    return 'The conversation changed. Read the latest message, then clear and retype your reply.';
}
