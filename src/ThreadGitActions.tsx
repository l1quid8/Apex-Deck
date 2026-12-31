import { prWatchStatus, type GitState, type ThreadWorkflow } from './gitChanges';

export type ThreadGitAction = 'push' | 'request_merge' | 'cancel_merge' | 'ask_fix';

export function GitMergeControls({ phase, mergeClick, cancelClick, mergeDisabled, cancelDisabled, onMerge, onCancel, label = "Merge to main" }: {
  mergeClick?: string; cancelClick?: string;
  phase?: ThreadWorkflow["phase"]; mergeDisabled: boolean; cancelDisabled: boolean; label?: string;
  onMerge(): void; onCancel(): void;
}) {
  const pending = !!phase && ["preparing", "checks", "submitting", "cancelling", "syncing"].includes(phase);
  const pendingLabel = phase === "cancelling" ? "Confirming cancellation…" : phase === "submitting" ? "Confirming merge…"
    : phase === "syncing" ? "Syncing main…" : "Waiting for checks…";
  return <>
    <button type="button" className="git-primary primary" disabled={pending || mergeDisabled} data-deck-git={mergeClick} onClick={onMerge}>{pending ? pendingLabel : label}</button>
    {pending && <button type="button" aria-label="Cancel merge" disabled={cancelDisabled || phase === "cancelling" || phase === "syncing"} data-deck-git={cancelClick} onClick={onCancel}>Cancel</button>}
  </>;
}

export function ThreadGitActions({ state, blocked, perform, status, error }: {
  state: GitState | null; blocked: boolean; perform(kind: ThreadGitAction): Promise<void>;
  status: string; error: string;
}) {
  const flow = state?.workflow;
  // Merging needs passing checks only; a review is the author's job.
  const built = Boolean(flow && flow.head === state?.head);
  const pending = Boolean(flow && ['preparing', 'checks', 'submitting', 'cancelling','syncing'].includes(flow.phase));
  const current = flow?.head === state?.head ? flow : undefined;
  const watch = !pending && current && state?.prWatch && (current.pr == null || state.prWatch.pr === current.pr) ? state.prWatch : undefined;
  const baseDetail = (pending ? flow : current)?.detail.split('\n')[0];
  const detailLine = watch
    ? (!baseDetail || baseDetail === 'Waiting for checks' ? prWatchStatus(watch) : `${baseDetail} · ${prWatchStatus(watch)}`)
    : baseDetail ?? state?.workflowError ?? 'Waiting for the agent to finish this commit.';
  const actionable = state?.branch && state.branch !== 'main' && state.branch !== 'master' && (state.ahead > 0 || pending || current);
  return actionable && <div className="git-thread-actions" aria-label="Thread Git actions">
    {current?.phase !== 'merged' && current?.phase !== 'syncing' && <div className="git-branch-actions">
      <button type="button" title={`Push committed changes to ${state.originRepo ?? "origin"}/${state.branch}`} disabled={blocked || pending || current?.pushed || !state.originRepo} onClick={() => void perform('push')}>{current?.pushed ? 'Pushed' : 'Push'}</button>
      <GitMergeControls phase={flow?.phase} mergeDisabled={blocked || !!current?.fix_requested || !built || !['ready','cancelled'].includes(current?.phase ?? '')}
        cancelDisabled={blocked} onMerge={() => void perform('request_merge')} onCancel={() => void perform('cancel_merge')} />
      {current?.phase === 'failed' && <button type="button" disabled={blocked || current.fix_requested} onClick={() => void perform('ask_fix')}>{current.fix_requested ? 'Fix requested' : 'Ask agent to fix · uses one model turn'}</button>}
    </div>}
    <p className="git-menu-status" role="status">{detailLine}</p>
    {current?.phase === 'failed' && <details><summary>Show check output</summary><pre>{current.detail}</pre></details>}
    {status && !pending && (!flow || current?.phase === 'ready') && status !== flow?.detail && <p role="status">{status}</p>}
    {error && <p className="git-menu-error" role="alert">{error}</p>}
  </div>;
}
