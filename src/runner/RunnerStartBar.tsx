import { useState } from 'react';
import type { RunnerKind } from './types.ts';
import { spokenEvery } from './ask.ts';
import { formatInterval, parseIntervalSeconds } from './types.ts';
import './runner.css';

/** The offer above the message box to turn what you typed into a goal or a loop. Only Start starts it. */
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
  const summary = objective.trim();
  const question = kind === 'goal'
    ? summary ? "Want me to keep working on this until it's done?" : "What should I keep working on until it's done?"
    : summary ? `Want me to do this ${spokenEvery(intervalSeconds)}?` : `What should I do ${spokenEvery(intervalSeconds)}?`;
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
  return <div className={`runner-start ${kind}`} role="group" aria-label={`Start a ${kind}`}>
    <p className="runner-start-head"><strong>{question}</strong>{summary ? <span>{summary}</span> : null}</p>
    {kind === 'loop' && <div className="runner-start-schedule">
      {editing
        ? <><label htmlFor="runner-start-interval">Every</label>
            <input id="runner-start-interval" value={raw} onChange={e => setRaw(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); apply(); } }} />
            <button type="button" onClick={apply}>OK</button></>
        : <button type="button" className="link" onClick={() => { setRaw(formatInterval(intervalSeconds)); setError(''); setEditing(true); }}>Change schedule</button>}
    </div>}
    {error && <p className="runner-start-error" role="alert">{error}</p>}
    <div className="runner-start-actions">
      <button type="button" className="primary" onClick={onStart} disabled={!summary}>Start {kind}</button>
      <button type="button" onClick={onCancel}>Not now</button>
    </div>
  </div>;
}
