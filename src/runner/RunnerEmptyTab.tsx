import type { RunnerKind } from './types.ts';
import './runner.css';

const TEACH = {
  goal: { what: 'A goal keeps an agent working until something is done.', say: ['Keep going until all the tests pass', 'Work on the login bug until it is fixed'] },
  loop: { what: 'A loop has an agent do something again and again.', say: ['Check CI every 10 minutes', 'Look for new issues every hour'] },
} as const;

/** The Goal or Loop tab of a thread that has none: how to start one, by just saying it. */
export function RunnerEmptyTab({ kind, other, onOpenOther }: {
  kind: RunnerKind;
  /** This thread has the other kind going. */
  other: boolean;
  onOpenOther(): void;
}) {
  const { what, say } = TEACH[kind];
  const otherKind = kind === 'goal' ? 'loop' : 'goal';
  if (other) return <div className="runner-empty">
    <p>This thread has a {otherKind}, not a {kind}. It does one at a time.</p>
    <button type="button" onClick={onOpenOther}>Open the {otherKind}</button>
  </div>;
  return <div className="runner-empty">
    <p>No {kind} in this thread.</p>
    <p className="muted">{what} Ask for one in the chat, like:</p>
    <ul>{say.map((line) => <li key={line}>“{line}”</li>)}</ul>
  </div>;
}
