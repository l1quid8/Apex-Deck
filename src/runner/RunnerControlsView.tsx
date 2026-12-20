import { useEffect, useId, useRef, useState } from 'react';
import type { RunnerSnapshot, RunnerActionTag } from './types.ts';
import { formatInterval, parseIntervalSeconds } from './types.ts';
import { runnerView } from './viewModel.ts';
import './runner.css';

/**
 * The body shared by the desktop right-panel tab and the phone bottom sheet.
 * Deliberately has no turn / invocation / lifetime / spend inputs: the host keeps those quiet.
 */
export function RunnerControlsView({ snapshot, hostNowOffsetMs, onAction, onReviewChanges, onUpdateInterval, nameOf = id => id }: {
  snapshot: RunnerSnapshot;
  hostNowOffsetMs: number;
  onAction(action: RunnerActionTag): void;
  onReviewChanges(): void;
  onUpdateInterval?(seconds: number): void;
  nameOf?(id: string): string;
}) {
  const [now, setNow] = useState(Date.now());
  const [confirm, setConfirm] = useState(false);
  const [cadence, setCadence] = useState(snapshot.intervalSeconds ? formatInterval(snapshot.intervalSeconds) : '');
  const [draft, setDraft] = useState('');
  const [error, setError] = useState('');
  const editing = useRef(false);
  const id = useId();
  const view = runnerView(snapshot, now + hostNowOffsetMs);

  useEffect(() => { setConfirm(false); setError(''); }, [snapshot.id, snapshot.revision]);
  useEffect(() => {
    if (editing.current) return;
    setCadence(snapshot.intervalSeconds ? formatInterval(snapshot.intervalSeconds) : '');
  }, [snapshot.intervalSeconds]);
  useEffect(() => {
    if (view?.isTerminal) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [view?.isTerminal]);

  if (!view) return null;
  const label = snapshot.kind === 'goal' ? 'Goal' : 'Loop';
  const criteria = snapshot.checkpoint?.criteria ?? [];
  const applyCadence = () => {
    try {
      const seconds = parseIntervalSeconds(draft.trim() || cadence);
      setError('');
      editing.current = false;
      setDraft('');
      onUpdateInterval?.(seconds);
    } catch (failure) {
      setError(String((failure as Error).message ?? failure));
    }
  };

  return <div className={`runner-controls ${snapshot.kind}`}>
    <h4 className="runner-controls-title">{label}</h4>
    <p className="runner-controls-objective">{view.objective}</p>

    {view.hasChecklist
      ? <ul className="runner-criteria">{criteria.map(c => <li key={c.id} className={`criteria-${c.status}`}>
          {c.status === 'done' ? '✓' : c.status === 'failed' ? '✗' : '○'} {c.id}
          {c.evidence.length > 0 && <small>{c.evidence.join(' · ')}</small>}
        </li>)}</ul>
      : <p className="runner-controls-activity">{view.activityLine}</p>}

    {view.isCheckIn && !view.hardLimit && <p className="runner-controls-checkin" role="note">
      Paused for a check-in. Use <strong>Keep going</strong> to continue, or end this {snapshot.kind}.
    </p>}
    {view.hardLimit && <p className="runner-controls-checkin hard" role="note">
      {view.limitKind === 'cost' ? 'The spend cap is used up.' : view.limitKind === 'invocations' ? 'The call cap is used up.' : 'A hard limit was reached.'} Resume cannot help;
      raise it in Settings, or end this {snapshot.kind} and start again.
    </p>}
    {view.waiting && <p className="runner-controls-checkin" role="note">
      Waiting on your answer in the chat. Chatting does not approve it by itself.
    </p>}
    {view.needsYou && !view.isCheckIn && !view.hardLimit && !view.waiting && <p className="runner-controls-checkin" role="note">Waiting for your answer in the chat.</p>}

    {snapshot.kind === 'goal'
      ? view.elapsedLabel && <p className="runner-controls-meta">Working for {view.elapsedLabel}</p>
      : <div className="runner-schedule">
          <p className="runner-controls-meta">{view.scheduleLabel || 'Not scheduled'} · {snapshot.usage.turns} {snapshot.usage.turns === 1 ? 'run' : 'runs'} so far</p>
          {!view.isTerminal && <div className="runner-schedule-edit">
            <label htmlFor={`${id}-interval`}>Every</label>
            <input id={`${id}-interval`} value={draft} placeholder={cadence || '10m'} onFocus={() => { editing.current = true; }} onChange={e => setDraft(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); applyCadence(); } }} aria-describedby={`${id}-hint`} />
            <button type="button" onClick={applyCadence} disabled={!onUpdateInterval}>Apply</button>
          </div>}
          {!view.isTerminal && <p id={`${id}-hint`} className="runner-controls-hint">10s to 24h, e.g. 10m. Changing the schedule keeps the history and does not resume a pause.</p>}
          {error && <p className="runner-controls-error" role="alert">{error}</p>}
        </div>}

    <div className="runner-controls-actions">
      {view.isTerminal
        ? <><button type="button" onClick={onReviewChanges}>Review changes</button><button type="button" onClick={() => onAction('dismiss')}>Dismiss</button></>
        : confirm
          ? <><span>End this {snapshot.kind}?</span><button type="button" className="danger" onClick={() => { setConfirm(false); onAction('end'); }}>End {snapshot.kind}</button><button type="button" onClick={() => setConfirm(false)}>Cancel</button></>
          : <>{view.paused
              ? view.canResume && <button type="button" onClick={() => onAction('resume')}>{view.isCheckIn ? 'Keep going' : 'Resume'}</button>
              : <button type="button" onClick={() => onAction('pause')}>Pause</button>}
            <button type="button" onClick={() => setConfirm(true)}>End {snapshot.kind}</button></>}
    </div>
    <p className="runner-controls-hint">Working: {snapshot.workers.map(nameOf).join(', ')}{snapshot.checker ? ` · Checker: ${nameOf(snapshot.checker)}` : ''}</p>
  </div>;
}
