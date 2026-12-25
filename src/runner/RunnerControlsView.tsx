import { useEffect, useId, useState } from 'react';
import type { RunnerSnapshot, RunnerActionTag } from './types.ts';
import { formatInterval, parseIntervalSeconds } from './types.ts';
import { counted, runnerAsk, spokenEvery, spokenTime, type RunnerAnswer } from './ask.ts';
import { RunnerQuestion } from './RunnerQuestion.tsx';
import { RunnerSteps } from './RunnerSteps.tsx';
import { runnerView } from './viewModel.ts';
import './runner.css';

const listed = (names: string[]) => names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;

/**
 * The body shared by the desktop Goal and Loop tabs and the phone bottom sheet: where the run is,
 * in sentences, and the same few things you can say to it in the chat.
 * Deliberately has no turn / invocation / lifetime / spend inputs: the host keeps those quiet.
 */
export function RunnerControlsView({ snapshot, hostNowOffsetMs, disabled = false, onAction, onAnswer, onReviewChanges, onUpdateInterval, nameOf = id => id }: {
  snapshot: RunnerSnapshot;
  hostNowOffsetMs: number;
  disabled?: boolean;
  onAction(action: RunnerActionTag): void;
  /** An answer to the run's question. It goes into the chat as the person's own words. */
  onAnswer(answer: RunnerAnswer): void;
  onReviewChanges(): void;
  onUpdateInterval?(seconds: number): void;
  nameOf?(id: string): string;
}) {
  const [now, setNow] = useState(Date.now());
  const [confirm, setConfirm] = useState(false);
  /** The schedule being typed, or null while it only reads as a sentence. */
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState('');
  const id = useId();
  const view = runnerView(snapshot, now + hostNowOffsetMs);

  useEffect(() => { setConfirm(false); setError(''); }, [snapshot.id, snapshot.revision]);
  useEffect(() => { setDraft(null); }, [snapshot.id, snapshot.intervalSeconds]);
  useEffect(() => {
    if (view?.isTerminal) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [view?.isTerminal]);

  if (!view) return null;
  const { kind, usage } = snapshot;
  const ask = runnerAsk(snapshot);
  const who = listed(snapshot.workers.map(nameOf));
  const several = snapshot.workers.length > 1;
  const state = ask ? ask.state
    : view.waiting ? 'Waiting for your answer in the chat'
      : view.paused ? 'Paused'
        : view.isTerminal ? (snapshot.phase === 'completed' ? 'Finished' : 'Ended')
          : snapshot.phase === 'scheduled' ? `Next run in ${view.countdown || 'a moment'}`
            : `${who} ${several ? 'are' : 'is'} working on this`;
  const dot = ask || view.waiting ? 'needs' : view.isTerminal || view.paused ? 'paused' : 'running';
  const soFar = usage.turns > 0 ? counted(usage.turns, kind === 'goal' ? 'turn' : 'run') : '';
  const meta = view.isTerminal ? [usage.elapsedMs > 0 && `Took ${spokenTime(usage.elapsedMs)}`, soFar]
    : [`Started ${spokenTime(now + hostNowOffsetMs - snapshot.startedAt)} ago`, soFar && `${soFar} so far`];
  const saveSchedule = () => {
    try {
      const seconds = parseIntervalSeconds(draft ?? '');
      setError('');
      setDraft(null);
      onUpdateInterval?.(seconds);
    } catch (failure) {
      setError(String((failure as Error).message ?? failure));
    }
  };

  return <div className={`runner-controls ${kind}`}>
    <p className="runner-controls-state"><span className={`runner-dot ${dot}`} aria-hidden="true">●</span>{state}</p>
    <p className="runner-controls-objective">{view.objective}</p>
    {view.hasChecklist && <div className={`runner-meter${ask ? ' needs' : ''}`} aria-hidden="true"><i style={{ width: `${100 * view.checklistDone / view.checklistTotal}%` }} /></div>}

    {kind === 'loop' && !view.isTerminal && <div className="runner-schedule">
      {draft === null
        ? <p>Runs {snapshot.intervalSeconds ? spokenEvery(snapshot.intervalSeconds) : 'on no schedule yet'}. {onUpdateInterval && <button type="button" className="link" disabled={disabled} onClick={() => setDraft('')}>Change</button>}</p>
        : <div className="runner-schedule-edit">
            <label htmlFor={`${id}-interval`}>Every</label>
            <input id={`${id}-interval`} autoFocus value={draft} placeholder={snapshot.intervalSeconds ? formatInterval(snapshot.intervalSeconds) : '10m'} onChange={e => setDraft(e.target.value)}
              onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); saveSchedule(); } else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); setDraft(null); setError(''); } }} aria-describedby={`${id}-hint`} />
            <button type="button" onClick={saveSchedule}>Save</button>
            <button type="button" onClick={() => { setDraft(null); setError(''); }}>Cancel</button>
            <p id={`${id}-hint`} className="runner-controls-hint">From 10s to 24h, like 90s, 10m or 2h.</p>
          </div>}
      {error && <p className="runner-controls-error" role="alert">{error}</p>}
    </div>}

    {view.hasChecklist && <RunnerSteps steps={snapshot.checkpoint!.criteria} />}
    {!ask && !view.isTerminal && snapshot.checkpoint?.next && <p className="runner-controls-activity">Next up: {snapshot.checkpoint.next}</p>}
    {meta.some(Boolean) && <p className="runner-controls-meta">{meta.filter(Boolean).join(' · ')}</p>}

    {ask ? <RunnerQuestion ask={ask} disabled={disabled} onAnswer={onAnswer} />
      : <div className="runner-controls-actions">
          {view.isTerminal
            ? <>{!!snapshot.changedPaths?.length && <button type="button" onClick={onReviewChanges}>Review changes</button>}<button type="button" onClick={() => onAction('dismiss')}>Dismiss</button></>
            : confirm
              ? <><span>End this {kind}?</span><button type="button" className="danger" onClick={() => { setConfirm(false); onAction('end'); }}>End {kind}</button><button type="button" onClick={() => setConfirm(false)}>Cancel</button></>
              : <>{view.paused
                  ? <button type="button" className="primary" disabled={disabled} onClick={() => onAction('resume')}>Keep going</button>
                  : <button type="button" disabled={disabled} onClick={() => onAction('pause')}>Pause</button>}
                <button type="button" disabled={disabled} onClick={() => setConfirm(true)}>End {kind}</button></>}
        </div>}
    {!view.isTerminal && <p className="runner-controls-hint">You can just say it in the chat: “pause”, “keep going”, {kind === 'loop' && '“every 30 minutes”, '}or “end the {kind}”.</p>}
    <p className="runner-controls-hint">{several ? 'Agents' : 'Agent'}: {who}{snapshot.checker ? ` · Checker: ${nameOf(snapshot.checker)}` : ''}</p>
  </div>;
}
