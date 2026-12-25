import type { RunnerNote } from './notes.ts';
import './runner.css';

/** What Deck notes about a run, as one quiet line. A finished run keeps its details a click away. */
export function RunnerNoteLine({ note, onReviewChanges }: {
  note: Exclude<RunnerNote, { event: 'started' }>;
  /** Set while the files this run changed can still be looked over. */
  onReviewChanges?(): void;
}) {
  const line = <><strong>{note.line}</strong>{note.detail && ` ${note.detail}`}</>;
  return <div className={`runner-note ${note.event}`}>
    <span className="runner-note-mark" aria-hidden="true">{note.event === 'finished' ? '✓' : '●'}</span>
    {note.more ? <details><summary>{line}</summary><p>{note.more}</p></details> : <span>{line}</span>}
    {onReviewChanges && <button type="button" className="link" onClick={onReviewChanges}>Review changes</button>}
  </div>;
}

/** Under the person's own words, when those words started a goal or loop. */
export function RunnerStartedLabel({ note }: { note: Extract<RunnerNote, { event: 'started' }> }) {
  return <small className="runner-started">{note.kind === 'goal' ? 'Started as a goal' : `Started as a loop${note.every ? `, ${note.every}` : ''}`}</small>;
}
