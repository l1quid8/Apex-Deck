import { normalizeDiffPath } from './diffPaths.ts';
export interface GitFile { path: string; added: number; removed: number; patch: string; stagedOnly: boolean; patchOmitted?: boolean }
export interface ThreadWorkflow {
  head: string; branch: string; root: string; repo: string; builder: string; builder_model: string;
  reviewer: string | null; result_oid?: string | null; phase: 'syncing' | 'ready' | 'preparing' | 'checks' | 'submitting' | 'cancelling' | 'cancelled' | 'failed' | 'blocked' | 'merged';
  local_check_failed?: boolean;
  generation: number; pr: number | null; detail: string; pushed: boolean; fix_requested: boolean;
  /** The reply whose receipt Deck accepted for this commit. */
  receipt_seq?: number | null;
}
export type PrWatchState = 'watching' | 'passed' | 'failed' | 'conflict' | 'gave_up';
export interface PrWatchSummary {
  pr: number;
  state: PrWatchState;
  wakesUsed: number;
  maxWakes: number;
  detail?: string | null;
}
export function prWatchStatus(watch: PrWatchSummary): string {
  const wakes = watch.wakesUsed > 0 ? ` · ${watch.wakesUsed}/${watch.maxWakes} wakes used` : '';
  switch (watch.state) {
    case 'passed': return `Watching PR #${watch.pr} · Checks passed${wakes}`;
    case 'failed': return `Watching PR #${watch.pr} · Check failed${watch.detail ? ` (${watch.detail})` : ''}${wakes}`;
    case 'conflict': return `Watching PR #${watch.pr} · Conflicts with main${wakes}`;
    case 'gave_up': return `PR #${watch.pr} · Auto-fix paused (${watch.wakesUsed}/${watch.maxWakes} wakes used)`;
    default: return `Watching PR #${watch.pr}${wakes}`;
  }
}
export interface GitState {
  workflowError?: string | null; originRepo?: string | null; workflow?: ThreadWorkflow;
  prWatch?: PrWatchSummary | null;
  root: string; head: string; tree: string; branch: string | null; target: string | null; targetHead: string | null;
  ahead: number; behind: number; files: GitFile[]; checksPassed: boolean; clean: boolean;
}
export type GitAction =
  | { kind: 'commit'; expected: GitState; paths: string[]; message: string }
  | { kind: 'checks' | 'pr' | 'merge'; expected: GitState };
export interface GitOutcome { state: GitState; message: string }

type SelectableFile = { path: string; stagedOnly?: boolean };
export function selectTurnFiles(files: SelectableFile[], paths: string[], root: string, cwd: string): string[] {
  const wanted = new Set(paths.map(path => normalizeDiffPath(root, path.startsWith('/') ? path : `${cwd}/${path}`)));
  return files.filter(file => !file.stagedOnly && wanted.has(file.path)).map(file => file.path);
}
export function reconcileSelection(files: SelectableFile[], selected: string[]): string[] {
  const wanted = new Set(selected);
  return files.filter(file => !file.stagedOnly && wanted.has(file.path)).map(file => file.path);
}
export function gitGates(state: Pick<GitState, 'branch' | 'target' | 'ahead' | 'behind' | 'clean' | 'checksPassed'>) {
  const branch = Boolean(state.branch && state.target && state.branch !== state.target && state.ahead > 0);
  return {
    pr: branch,
    // Checks read an isolated checkout of the commit, so unrelated uncommitted
    // work neither blocks them nor vouches for code that was never tested.
    checks: branch && !state.checksPassed,
    merge: branch && state.checksPassed && state.behind === 0,
  };
}

/**
 * The reply the thread's Git card opens under. With a receipt the host
 * accepted, only that reply (or none, when it isn't shown): a newer reply,
 * even one with changed files or a rejected receipt, never takes the card.
 * Without one (null), the card stands alone. Only an older host that doesn't
 * report receipts (undefined) falls back to the newest agent reply with changed files.
 */
export function gitCardReply(replies: readonly { seq: number; bot: boolean; files: boolean }[], receiptSeq: number | null | undefined): number | null {
  if (receiptSeq === null) return null;
  if (receiptSeq !== undefined) return replies.some(reply => reply.bot && reply.seq === receiptSeq) ? receiptSeq : null;
  for (let i = replies.length - 1; i >= 0; i--) if (replies[i].bot && replies[i].files) return replies[i].seq;
  return null;
}

/**
 * Whether the open Git card offers branch actions such as Push: only the
 * standalone card (seq -1) and the card under the thread's Git reply. A newer
 * reply's changed-files strip opens its own diff without them.
 */
export function gitCardBranchActions(cardSeq: number | null, cardReply: number | null): boolean {
  return cardSeq === -1 || (cardSeq !== null && cardSeq === cardReply);
}
