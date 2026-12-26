import { useEffect, useMemo, useRef, useState } from 'react';
import type { Backend } from './backend';
import type { AssistantTask } from './assistantTaskModel';
import { ReplyDecisionCard, useReplyOffer } from './ReplyDecisionCard';
import { guardWorkspaceTaskBackend, workspaceTaskHostMatches } from './workspaceTasks';
import { delegatedReplyOffer, delegatedWaitRun, liveDelegatedWaits, answerDelegatedWait, guardDelegatedReplyBackend, type DelegatedWait } from './delegatedCardModel';
import { ApprovalCard } from './ApprovalCard';
import { QuestionForm } from './QuestionForm';
import { deadlineNote } from './approvals';
import type { ReplyOffer } from './replyDecision';

/** Mirror the worker's native decisions, keeping the existing action and approval routes. */
export function HandoffPullRequestDecision({ task, backend, phone, onOffer }: { task: AssistantTask; backend: Backend | null; phone?: boolean; onOffer?: (task: AssistantTask, offer: ReplyOffer | null) => void }) {
  const hostId = task.lineage?.project.hostId ?? null;
  const room = task.executionThreadId ?? '';
  const guarded = useMemo(() => backend && hostId ? guardWorkspaceTaskBackend({ verifiedHostId: hostId }, backend) : null, [backend, hostId]);
  const enabled = !!room && !!guarded && workspaceTaskHostMatches({ verifiedHostId: hostId }, guarded.host?.connection.get().status);
  const { offer, refresh } = useReplyOffer(guarded, room, enabled, task.revision, false);
  const visible = enabled && guarded ? delegatedReplyOffer(offer) : null;
  const actionBackend = useMemo(() => guarded ? guardDelegatedReplyBackend(guarded,task) : null, [guarded, task.id, task.revision, room]);
  const offerRef = useRef(onOffer); offerRef.current = onOffer;
  const taskRef = useRef(task); taskRef.current = task;
  useEffect(() => {
    offerRef.current?.(taskRef.current, visible);
    return () => offerRef.current?.(taskRef.current, null);
  }, [room, hostId, task.id, visible]);
  const [result, setResult] = useState<{ text: string; error: boolean } | null>(null);
  const [waitSnapshot, setWaitSnapshot] = useState<{ run: string; revision: number; room: string; waits: DelegatedWait[] } | null>(null);
  const [waitVersion, setWaitVersion] = useState(0);
  const pending = useRef(new Set<string>());
  const activeRun = delegatedWaitRun(task);
  const waits = waitSnapshot && waitSnapshot.run === activeRun && waitSnapshot.revision === task.revision && waitSnapshot.room === room ? waitSnapshot.waits : [];
  useEffect(() => {
    setWaitSnapshot(null);
    if (!enabled || !guarded?.roomState || !activeRun) return;
    let live = true; let timer: number;
    const read = async () => {
      try { const state = await guarded.roomState!(room); if (live) setWaitSnapshot({run:activeRun,revision:task.revision,room,waits:liveDelegatedWaits(task,state)}); }
      catch { if (live) setWaitSnapshot(null); }
      finally { if (live) timer = window.setTimeout(read, 5000); }
    };
    void read();
    return () => { live = false; window.clearTimeout(timer); };
  }, [enabled, guarded, room, activeRun, task.revision, waitVersion]);
  const respond = async (wait: DelegatedWait, answer: boolean | string[][] | null) => {
    const key = `${wait.kind}:${wait.entry.request}`;
    if (!guarded || pending.current.has(key)) return;
    pending.current.add(key);
    try {
      await answerDelegatedWait(guarded, task, wait, answer);
      setWaitSnapshot(current => current ? {...current, waits: current.waits.filter(entry => entry.entry.request !== wait.entry.request || entry.kind !== wait.kind)} : null);
      setResult({text:'Sent to the worker.',error:false});
    } catch (error) {
      setResult({text:String(error),error:true});
      throw error;
    } finally { pending.current.delete(key); setWaitVersion(v => v + 1); }
  };
  if (!enabled || !guarded || !actionBackend) return null;
  if (!visible && !waits.length && !result) return null;
  return <div className="assistant-handoff-pr" aria-label="Delegated worker decisions">
    {visible && <><small>{visible.decision?.kind === 'question' ? 'Question' : 'Pull request'} · delegated task</small>
      <ReplyDecisionCard key={visible.decision!.key} offer={visible} backend={actionBackend} room={room} refresh={refresh} focused={false} phone={phone} who={task.workerNames?.[visible.decision?.to ?? '']} report={(text,error) => setResult({text,error})} /></>}
    {activeRun && waits.map((wait,index) => wait.kind === 'approval' ? <ApprovalCard onceOnly key={`approval:${activeRun}:${wait.entry.request}`} name={task.workerNames?.[wait.entry.id] ?? wait.entry.id} hostName={guarded.host?.name} request={wait.entry.request} by={wait.entry.id} action={wait.entry.action} deadline={deadlineNote(wait.entry.action.expires_at,Date.now())} onDecide={approve => respond(wait,approve)} /> : <QuestionForm key={`question:${activeRun}:${wait.entry.request}`} view={{kind:'question',ask:wait.entry,position:index+1,of:waits.length}} nameOf={id=>task.workerNames?.[id] ?? id} highlighted={-1} collapsed={false} notice={null} onHighlight={()=>{}} onExpand={()=>{}} onAnswer={(_request,answers)=>{void respond(wait,answers).catch(()=>{});}} onStep={()=>{}} onDismiss={()=>{}} phone={phone} />)}
    {result && <p role={result.error ? 'alert' : 'status'}>{result.text}</p>}
  </div>;
}
