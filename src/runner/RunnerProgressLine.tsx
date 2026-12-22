import { useEffect, useId, useState } from 'react';
import type { RunnerSnapshot } from './types.ts';
import { runnerView } from './viewModel.ts';
import './runner.css';

/** A quiet one-line transcript marker. Never holds controls or a reply box. */
export function RunnerProgressLine({ snapshot, hostNowOffsetMs, onOpenControls, nameOf = id => id }: {
  snapshot: RunnerSnapshot | null;
  hostNowOffsetMs: number;
  onOpenControls(): void;
  nameOf?(id: string): string;
}) {
  const [open, setOpen] = useState(false);
  const [now, setNow] = useState(Date.now());
  const id = useId();
  const view = runnerView(snapshot, now + hostNowOffsetMs);
  const terminal = view?.isTerminal ?? false;

  useEffect(() => { setOpen(false); }, [snapshot?.id]);
  // Collapse by itself the moment the run finishes, so a done goal leaves no open panel behind.
  useEffect(() => { if (terminal) setOpen(false); }, [terminal]);
  useEffect(() => {
    if (terminal) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [terminal]);

  if (!snapshot || !view) return null;
  const label = snapshot.kind === 'goal' ? 'Goal' : 'Loop';
  const dot = view.isCheckIn ? 'check' : view.needsYou ? 'needs' : view.paused ? 'paused' : 'running';
  const headline = view.isTerminal
    ? (snapshot.phase === 'completed' ? `${label} completed` : `${label} ended`)
    : view.isCheckIn ? `${label} check-in` : view.needsYou ? `${label} is waiting for you` : view.activityLine;
  const criteria = snapshot.checkpoint?.criteria ?? [];

  return <div className={`runner-line${view.needsYou || view.isCheckIn ? ' needs-you' : ''}${view.isTerminal ? ' terminal' : ''}`}>
    <button type="button" className="runner-line-head" aria-expanded={open} aria-controls={id} onClick={() => setOpen(v => !v)}>
      <span className={`runner-dot ${dot}`} aria-hidden>●</span>
      <span className="runner-line-text">{headline}</span>
      {view.hasChecklist && !view.isTerminal && <span className="runner-line-count">{view.checklistDone}/{view.checklistTotal}</span>}
      {view.isTerminal && view.hasChecklist && <span className="runner-line-count">{view.checklistTotal} {view.checklistTotal === 1 ? 'step' : 'steps'}</span>}
      <span className="runner-line-chevron" aria-hidden>{open ? '▾' : '▸'}</span>
    </button>
    <span className="runner-live-region" role="status">{label}: {headline}</span>
    {open && <div id={id} className="runner-line-trace">
      {criteria.length > 0
        ? <ul className="runner-criteria">{criteria.map(c => <li key={c.id} className={`criteria-${c.status}`}>
            {c.status === 'done' ? '✓' : c.status === 'failed' ? '✗' : '○'} {c.id}
            {c.evidence.length > 0 && <small>{c.evidence.join(' · ')}</small>}
          </li>)}</ul>
        : <p className="runner-line-activity">{view.activityLine}</p>}
      {snapshot.checkpoint?.blocker && <p className="runner-line-blocker">Blocked: {snapshot.checkpoint.blocker}</p>}
      <p className="runner-line-workers">Working: {snapshot.workers.map(nameOf).join(', ')}{snapshot.checker ? ` · Checker: ${nameOf(snapshot.checker)}` : ''}</p>
      <button type="button" className="runner-open-controls" onClick={onOpenControls}>Open controls</button>
    </div>}
  </div>;
}
