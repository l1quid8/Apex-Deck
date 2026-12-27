import type { RemoteProjectMode, RemoteProjectSnapshot, RemoteProjectState } from '../generated/protocol';
import type { PersonalAssistantRecord, PersonalMessage } from '../personalAssistant';

export type SharedProject = {
  id: string; computerId: string; computer: 'Mac' | 'PC'; project: string; worker: string; isolated: boolean;
};
export type LinkedJob = {
  id: string; grantId: string; messageId: string; mode: RemoteProjectMode; revision: number;
  snapshot: RemoteProjectSnapshot; pending: boolean; updatedAt: number;
};
export type ProjectBook = { grants: SharedProject[]; jobs: LinkedJob[] };
export type ProjectLinkRef = { assistantId: string; ownerId: string; routeId: string };
export type ProjectChoice = {
  project: string; thread: string; worker: string;
  workspaceId: string; conversationId: string; threadId: string; workerId: string;
};
export type LocalProject = {
  grantId: string; computer: string; project: string; worker: string; thread?: string; isolated?: boolean;
  state: string; summary?: string; review?: string; text?: string;
};
export type ProjectDesktop = {
  status(ref: ProjectLinkRef): Promise<LocalProject[]>;
  choices(ref: ProjectLinkRef): Promise<ProjectChoice[]>;
  link(ref: ProjectLinkRef, choice: ProjectChoice, options: { isolated: boolean; useNotes: boolean }): Promise<boolean>;
  review(ref: ProjectLinkRef, grantId: string, expected: {jobId: string; revision: number; pending: boolean}): Promise<void>;
  remove(ref: ProjectLinkRef, grantId: string): Promise<void>;
};

export const projectLinkLabel = (computer: string, id: string) => computer + ' · Link ' + id.slice(0, 8).toUpperCase();

const ended = new Set<RemoteProjectState>(['cancelled', 'done', 'failed']);
export const activeJob = (job: LinkedJob) => !ended.has(job.snapshot.state);
export function projectSources(assistant: PersonalAssistantRecord) {
  const messages = assistant.messages.filter(m => !m.legacy && m.kind === 'chat' && m.at >= (assistant.conversationFrom ?? 0) &&
    (m.role === 'assistant' || m.role === 'human'));
  const done = new Map(assistant.events?.filter(e => e.state === 'done' && e.source?.kind === 'human').map(e => [e.id, e.source?.text]));
  const requests = messages.filter((m): m is PersonalMessage & { eventId: string } =>
    m.role === 'human' && !!m.eventId && done.get(m.eventId) === m.text);
  return { requests, messages };
}
export const projectStage: Record<RemoteProjectState, string> = {
  waiting: 'Waiting for the computer', proposed: 'Review proposal on the computer', queued: 'Queued on the computer',
  running: 'Working', question: 'Worker has a question', review: 'Review changes', paused: 'Needs attention on the computer',
  uncertain: 'Outcome unconfirmed', failed: 'Couldn’t finish', cancelled: 'Cancelled', done: 'Done',
};
export function projectResponse(snapshot: RemoteProjectSnapshot) {
  switch (snapshot.state) {
    case 'review': return { kind: 'requestChanges', label: 'Request changes' } as const;
    case 'question': return { kind: 'answer', label: 'Answer worker' } as const;
    case 'running': return snapshot.threadId && snapshot.runId ? { kind: 'followUp', label: 'Request follow-up' } as const : undefined;
    default: return undefined;
  }
}
