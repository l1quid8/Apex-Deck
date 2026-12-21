import { useState } from 'react';
import type { RunnerKind } from './types.ts';
import { formatInterval, parseIntervalSeconds } from './types.ts';
import './runner.css';

/** A detached inline start bar. Not welded to the composer, and no limit inputs. */
export function RunnerStartBar({ kind, objective, intervalSeconds, onInterval, onStart, onCancel }: {
  kind: RunnerKind;
  objective: string;
  intervalSeconds: number;
  onInterval(seconds: number): void;
  onStart(): void;
  onCancel(): void;
}) {
  const [editing, setEditing] = useState(false);
  const [raw, setRaw] = useState(formatInterval(intervalSeconds));
  const [error, setError] = useState('');
  const label = kind === 'goal' ? 'Goal' : 'Loop';
  const summary = objective.trim();
  const apply = () => {
    try {
      const seconds = parseIntervalSeconds(raw);
      setError('');
      setEditing(false);
      onInterval(seconds);
    } catch (e) {
      setError(String((e as Error).message ?? e));
    }
  };
  return <div className={`runner-start ${kind}`} role="group" aria-label={`Start ${kind}`}>
    <p className="runner-start-head"><strong>{label}</strong>{summary ? <span> · {summary}</span> : null}</p>
    {kind === 'loop' && <div className="runner-start-schedule">
      <span>Every {formatInterval(intervalSeconds)}</span>
      {editing
        ? <><label htmlFor="runner-start-interval" className="runner-start-sr">Schedule</label>
            <input id="runner-start-interval" value={raw} onChange={e => setRaw(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); apply(); } }} />
            <button type="button" onClick={apply}>OK</button></>
        : <button type="button" className="link" onClick={() => { setRaw(formatInterval(intervalSeconds)); setError(''); setEditing(true); }}>Change schedule</button>}
    </div>}
    {error && <p className="runner-start-error" role="alert">{error}</p>}
    <div className="runner-start-actions">
      <button type="button" className="primary" onClick={onStart} disabled={!summary}>Start {kind}</button>
      <button type="button" onClick={onCancel}>Cancel</button>
    </div>
  </div>;
}
