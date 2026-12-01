import type { ThreadWorkflow } from './gitChanges';
import type { Backend } from './backend';

export type TriageReviewEvent = 'COMMENT' | 'APPROVE' | 'REQUEST_CHANGES';

export interface TriagePull {
  number: number;
  title: string;
  description?: string;
  builderName?: string | null;
  mergeReady?: boolean;
  url: string;
  branch: string;
  base: string;
  baseHead: string;
  workflow: ThreadWorkflow | null;
  head: string;
  author: string;
  draft: boolean;
  checks: 'passed' | 'failed' | 'pending' | 'unknown';
  checkDetails?: { total: number; passed: number; failed: number; firstFailedName: string | null } | null;
  review: string;
  mergeState: string;
  updatedAt: string;
  roomId: string | null;
  additions: number;
  deletions: number;
  needsAttention: boolean;
  viewerIsAuthor: boolean;
  commentCount: number;
}

export interface TriageQueue {
  repository: string;
  items: TriagePull[];
  truncated: boolean;
}

export interface TriageDiff {
  text: string;
  comments?: { author: string; body: string }[];
  truncated: boolean;
}

type TriageBackend = Pick<Backend, 'call'>;

export function triageQueue(backend: TriageBackend, root: string) {
  return backend.call<TriageQueue>('project_triage_queue', { root });
}

export function triageDiff(backend: TriageBackend, root: string, repository: string, number: number, head: string, baseHead?: string) {
  return backend.call<TriageDiff>('project_triage_diff', { root, repository, number, head, baseHead });
}

export function triageReview(backend: TriageBackend, root: string, repository: string, number: number, head: string, event: TriageReviewEvent, body: string, baseHead?: string) {
  return backend.call<void>('project_triage_review', { root, repository, number, head, event, body, baseHead });
}

export async function triageFeedback(backend: TriageBackend, root: string, repository: string, pr: TriagePull, body: string) {
  if (!pr.roomId || !pr.workflow) throw new Error('This pull request has no linked builder.');
  const { root: checkout, repo, branch, head, generation } = pr.workflow;
  await backend.call<void>('project_triage_feedback', {
    root, repository, number: pr.number, baseHead: pr.baseHead, room: pr.roomId, body,
    expected: { root: checkout, repo, branch, head, generation },
  });
}
