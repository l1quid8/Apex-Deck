import { useEffect, useId, useState } from 'react';
import { runnerAsk } from './ask.ts';
import { RunnerSteps } from './RunnerSteps.tsx';
import type { RunnerSnapshot } from './types.ts';
import { nextRunLabel, runnerView } from './viewModel.ts';
import './runner.css';

/**
 * One quiet line at the end of the thread: what its goal or loop is doing right now. It holds no
 * buttons, because you steer a run by talking to it. A run with a question asks in its own bubble,
 * and one that is over has its note in the thread, so there the line is only read out.
 */
export function RunnerProgressLine({ snapshot, hostNowOffsetMs, onOpenControls, nameOf = id => id }: {
  snapshot: RunnerSnapshot | null;
  hostNowOffsetMs: number;
  /** Missing where there is no panel to open, as in a thread's own window. */
  onOpenControls?(): void;
  nameOf?(id: string): string;
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  useEffect(() => { setOpen(false); }, [snapshot?.id]);
  const view = runnerView(snapshot, Date.now() + hostNowOffsetMs);
  if (!snapshot || !view) return null;

  const label = snapshot.kind === 'goal' ? 'Goal' : 'Loop';
  const { checkpoint } = snapshot;
  const doing = checkpoint?.next || checkpoint?.done || '';
  const [state, detail] = view.waiting ? ['Waiting for your answer', '']
    : view.paused ? ['Paused', 'Say “keep going” to pick it back up']
      : snapshot.phase === 'scheduled' ? [snapshot.nextRunAt ? `Next run ${nextRunLabel(snapshot.nextRunAt - hostNowOffsetMs)}` : 'Waiting for the next run', '']
        : ['Working', doing];
  const ask = runnerAsk(snapshot);
  // Screen readers only hear a region that was already there change, so this one never goes away.
  const heard = <span className="runner-live-region" role="status">{view.isTerminal ? `${label} ${view.stateLabel.toLowerCase()}` : `${label}: ${ask?.short ?? state}`}</span>;
  if (ask || view.isTerminal) return <>{heard}</>;

  return <>{heard}<div className="runner-line">
    <button type="button" className="runner-line-head" aria-expanded={open} aria-controls={id} onClick={() => setOpen(v => !v)}>
      <span className={`runner-dot ${view.waiting ? 'needs' : view.paused ? 'paused' : 'running'}`} aria-hidden="true">●</span>
      <span className="runner-line-text"><strong>{state}</strong>{detail && ` · ${detail}`}</span>
      {view.hasChecklist && <span className="runner-line-count">{view.checklistDone} of {view.checklistTotal}</span>}
      <span className="runner-line-chevron" aria-hidden="true">{open ? '▾' : '▸'}</span>
    </button>
    {open && <div id={id} className="runner-line-trace">
      <p>{view.objective}</p>
      {view.hasChecklist ? <RunnerSteps steps={checkpoint!.criteria} /> : doing && doing !== detail && <p className="muted">{doing}</p>}
      <p className="muted">{snapshot.workers.length > 1 ? 'Agents' : 'Agent'}: {snapshot.workers.map(nameOf).join(', ')}{snapshot.checker ? ` · Checker: ${nameOf(snapshot.checker)}` : ''}</p>
      {onOpenControls && <button type="button" className="runner-open-controls" onClick={onOpenControls}>Open the {snapshot.kind}</button>}
    </div>}
  </div></>;
}
