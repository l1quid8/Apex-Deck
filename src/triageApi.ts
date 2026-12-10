import type { ThreadWorkflow } from './gitChanges';
import type { Backend } from './backend';

export type TriageReviewEvent = 'COMMENT' | 'APPROVE' | 'REQUEST_CHANGES';

export interface TriageReviewer {
  id: string;
  name: string;
  provider: string;
  model: string;
  access?: 'read' | 'ask' | 'edits' | 'full';
  linked: boolean;
  eligible: boolean;
  reason: string | null;
  note?: string | null;
  destination: string;
}

export interface TriageReviewRequest {
  roomId: string;
  reviewerName: string;
  status: 'requested' | 'passed';
}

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
  /** `none`: no check reported on the head commit; GitHub requires none when it calls the PR CLEAN. */
  checks: 'passed' | 'failed' | 'pending' | 'unknown' | 'none';
  checkDetails?: { total: number; passed: number; failed: number; firstFailedName: string | null } | null;
  review: string;
  reviewRequested?: boolean;
  canMerge?: boolean;
  reviewRequests?: TriageReviewRequest[];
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

export interface TriageMergeResult {
  number: number;
  base: string;
  sha: string;
  message: string;
}

type TriageRevision = Pick<TriagePull, 'number' | 'head' | 'baseHead'>;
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

export function triageReviewers(backend: TriageBackend, root: string, repository: string, pr: TriageRevision) {
  return backend.call<{ reviewers: TriageReviewer[] }>('project_triage_reviewers', {
    root, repository, number: pr.number, baseHead: pr.baseHead, head: pr.head,
  });
}

export function triageDispatchReview(backend: TriageBackend, root: string, repository: string, pr: TriageRevision, reviewer: string, body = '') {
  return backend.call<TriageReviewRequest>('project_triage_dispatch_review', {
    root, repository, number: pr.number, baseHead: pr.baseHead, head: pr.head, reviewer, body,
  });
}

export function triageMerge(backend: TriageBackend, root: string, repository: string, pr: TriageRevision) {
  return backend.call<TriageMergeResult>('project_triage_merge', {
    root, repository, number: pr.number, baseHead: pr.baseHead, head: pr.head,
  });
}

export function triageReady(backend: TriageBackend, root: string, repository: string, pr: TriageRevision) {
  return backend.call<{ number: number; message: string }>('project_triage_ready', {
    root, repository, number: pr.number, baseHead: pr.baseHead, head: pr.head,
  });
}
