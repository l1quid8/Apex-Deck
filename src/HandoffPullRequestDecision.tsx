import { useMemo, useState } from 'react';
import type { Backend } from './backend';
import type { AssistantTask } from './assistantTaskModel';
import { ReplyDecisionCard, useReplyOffer } from './ReplyDecisionCard';
import { guardWorkspaceTaskBackend, workspaceTaskHostMatches } from './workspaceTasks';

/** Surface the existing worker-thread Open PR card, not a model-generated request. */
export function HandoffPullRequestDecision({ task, backend, phone }: { task: AssistantTask; backend: Backend | null; phone?: boolean }) {
  const hostId = task.lineage?.project.hostId ?? null;
  const room = task.executionThreadId ?? '';
  const guarded = useMemo(() => backend && hostId ? guardWorkspaceTaskBackend({ verifiedHostId: hostId }, backend) : null, [backend, hostId]);
  const enabled = !!room && !!guarded && workspaceTaskHostMatches({ verifiedHostId: hostId }, guarded.host?.connection.get().status);
  const { offer, refresh } = useReplyOffer(guarded, room, enabled, task.revision, false);
  const [result, setResult] = useState<{ text: string; error: boolean } | null>(null);
  // Merge cards are already relayed by the existing assistant ship surface. Do not duplicate them or act on any other decision here.
  if (!enabled || !guarded || !offer || offer.decision?.kind !== 'pull_request' || !offer.checkout || !offer.decision.head) {
    return result && enabled ? <p role={result.error ? 'alert' : 'status'}>{result.text}</p> : null;
  }
  return <div className="assistant-handoff-pr" aria-label="Delegated pull request decision">
    <small>Pull request · delegated task</small>
    <ReplyDecisionCard key={offer.decision.key} offer={offer} backend={guarded} room={room} refresh={refresh} focused={false} phone={phone} report={(text, error) => setResult({ text, error })} />
    {result && <p role={result.error ? 'alert' : 'status'}>{result.text}</p>}
  </div>;
}
