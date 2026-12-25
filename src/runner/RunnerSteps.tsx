import type { RunnerCheckpoint } from './types.ts';
import './runner.css';

const SAID = { done: 'Done', failed: 'Failed', pending: 'To do' } as const;
const MARK = { done: '✓', failed: '!', pending: '' } as const;

/** The steps a run reported for itself, with what it said proves each one. */
export function RunnerSteps({ steps }: { steps: RunnerCheckpoint['criteria'] }) {
  return <ul className="runner-steps">{steps.map((step) => <li key={step.id} className={step.status}>
    <span className="runner-step-mark" aria-hidden="true">{MARK[step.status]}</span>
    <span><span className="runner-live-region">{SAID[step.status]}: </span>{step.id}{step.evidence.length > 0 && <small>{step.evidence.join(' · ')}</small>}</span>
  </li>)}</ul>;
}
