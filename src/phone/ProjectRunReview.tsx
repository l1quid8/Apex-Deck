import { useLayoutEffect, useRef, useState } from 'react';
import { reviewChecks } from '../AssistantReview';
import { projectReviewTarget, readProjectReview, type ProjectReviewInput, type ReviewData, type ReviewTarget } from './projectReview.ts';

export function ProjectRunReview(input: ProjectReviewInput) {
  const target = projectReviewTarget(input);
  return typeof target === 'string' ? <p role="status">{target}</p> : <Review key={target.key} target={target} />;
}

function Review({ target }: { target: ReviewTarget }) {
  const [state, setState] = useState<ReviewData | 'reading' | 'stale'>();
  const ticket = useRef(0);
  const { host, input: { grant, job } } = target;
  const clear = () => { ticket.current++; setState(undefined); };
  useLayoutEffect(() => {
    const status = host.connection.get().status;
    const unsubscribe = host.connection.subscribe(() => {
      if (status !== host.connection.get().status || host.tier !== 'full') clear();
    });
    document.addEventListener('visibilitychange', clear);
    return () => { clear(); unsubscribe(); document.removeEventListener('visibilitychange', clear); };
  }, [host]);

  async function open() {
    const attempt = ++ticket.current;
    const current = () => attempt === ticket.current && !document.hidden;
    setState('reading');
    try {
      const data = await readProjectReview(target, current);
      if (current()) setState(data);
    } catch {
      if (current()) setState('stale');
    }
  }
  if (!state || state === 'stale') return <>
    {state && <p role="status">Couldn’t verify this run. Refresh the project and try again.</p>}
    <button type="button" onClick={() => void open()}>Review {grant.computer} {job.mode === 'isolated' ? 'changes' : 'report'}</button>
  </>;
  const checks = state === 'reading' ? [] : reviewChecks(state.checks);
  return <div className="arp-review">
    <button type="button" onClick={clear}>{state === 'reading' ? 'Cancel review' : 'Close review'}</button>
    {state === 'reading' ? <p role="status">Reading from {host.machine.name}…</p> : <>
      <strong>{host.machine.name} · Revision {job.snapshot.taskRevision}</strong>
      <small>Read only · Run {job.snapshot.runId}</small>
      {checks.length ? <ul>{checks.map((check, index) => <li key={index}>{check.passed ? 'Passed' : 'Failed'} · {check.command}</li>)}</ul>
        : <p>No checks reported.</p>}
      {state.diff ? <><pre tabIndex={0} aria-label="Recorded changes">{state.diff}</pre><p>Apply changes on the project computer.</p></>
        : <p>{job.mode === 'readOnly' ? 'Read-only run. No changes to apply.' : 'Summary only. No recorded diff was available.'}</p>}
    </>}
  </div>;
}
