import { taskQuestionLinks, type AlfredQuestionTarget } from "./phone/alfredQuestion";
/**
 * Task 7: Slim handoff pill, read-only popover, clarification UI
 * - One sentence + small pill + hover/focus Stop (quiet, same height)
 * - View-only 40-cell tape popover (Round1: Try again only, no branch)
 * - Ordered agent/team with lead badge, preview before Start
 * - No ghost horizon colored border, fixed 24px composer auxiliary space handled by parent
 */
import { forwardRef, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import type { AssistantTask } from './assistantTaskModel';
import type { PersonalLane, PendingHandoff, HandoffQuestion, PendingControlConfirmation } from './personalAssistant';
import { deriveHandoffPill, deriveHandoffPopover, classifyPlainHandoffReply, handoffQuestionKey, preserveTypedAgentOrder, type TaskConversationProgress, type TaskConversationEvent } from './assistantHandoffModel';

export function HandoffPillView({
  task,
  progress,
  events = [],
  threadLabel,
  sentence,
  offline = false,
  onStop,
  onRetry,
  onOpen,
}: {
  task: AssistantTask;
  progress?: TaskConversationProgress;
  events?: TaskConversationEvent[];
  threadLabel?: string;
  sentence?: string;
  offline?: boolean;
  onStop?: (taskId: string, revision: number) => void;
  onRetry?: (taskId: string, revision: number) => void;
  onOpen?: (taskId: string) => void;
}) {
  const pill = deriveHandoffPill(task, progress, threadLabel, offline);
  const [open, setOpen] = useState(false);
  const anchorRef = useRef<HTMLSpanElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const closeDetails = () => { setOpen(false); triggerRef.current?.focus(); };

  // Close on outside / Esc
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (popRef.current && !popRef.current.contains(e.target as Node) && anchorRef.current && !anchorRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeDetails(); }
    };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey, true);
    return () => { document.removeEventListener('mousedown', onDown); document.removeEventListener('keydown', onKey, true); };
  }, [open]);

  const showStop = !!onStop && pill.availableActions.includes('stop');

  return (
    <span className="assistant-handoff-line">
      {(sentence ?? pill.sentence) && <><span className="assistant-handoff-sentence">{sentence ?? pill.sentence}</span>{' '}</>}
      <span className="assistant-handoff-pill-wrap" ref={anchorRef}>
        <button
          type="button"
          ref={triggerRef}
          className="assistant-handoff-pill"
          aria-label={`Progress: ${pill.label}. Click to see details.`}
          aria-expanded={open}
          aria-haspopup="dialog"
          onClick={() => setOpen(v => !v)}
        >
          {pill.label} <span aria-hidden>▾</span>
        </button>
        {showStop && (
          <button
            type="button"
            className="assistant-handoff-stop quiet"
            aria-label={pill.stopA11yLabel}
            onClick={() => onStop?.(pill.taskId, pill.revision)}
          >
            Stop
          </button>
        )}
      </span>
      {open && createPortal(
        <HandoffPopover
          ref={popRef}
          anchorRef={anchorRef}
          task={task}
          progress={progress}
          events={events}
          offline={offline}
          onClose={closeDetails}
          onRetry={onRetry ? () => { onRetry(pill.taskId, pill.revision); closeDetails(); } : undefined}
          onOpenTask={() => { onOpen?.(pill.taskId); closeDetails(); }}
        />, document.body
      )}
    </span>
  );
}

type PopoverProps = {
  anchorRef: RefObject<HTMLSpanElement | null>;
  task: AssistantTask;
  progress?: TaskConversationProgress;
  events: TaskConversationEvent[];
  offline?: boolean;
  onClose: () => void;
  onRetry?: () => void;
  onOpenTask: () => void;
};

const HandoffPopoverImpl = forwardRef<HTMLDivElement, PopoverProps>(function HandoffPopoverImpl(
  { anchorRef, task, progress, events, offline = false, onClose, onRetry, onOpenTask },
  ref
) {
  const model = deriveHandoffPopover(task, progress, events);
  const pill = deriveHandoffPill(task, progress, undefined, offline);
  const [selectedIndex, setSelectedIndex] = useState(model.currentIndex);
  const layoutRef = useRef<HTMLDivElement | null>(null);
  const [position, setPosition] = useState({ left: 8, top: 8 });
  useLayoutEffect(() => {
    layoutRef.current?.querySelector<HTMLButtonElement>('button')?.focus({ preventScroll: true });
  }, []);
  useLayoutEffect(() => {
    const place = () => {
      const anchor = anchorRef.current?.getBoundingClientRect();
      const pop = layoutRef.current?.getBoundingClientRect();
      if (!anchor || !pop) return;
      const viewport = window.visualViewport;
      const x = viewport?.offsetLeft ?? 0, y = viewport?.offsetTop ?? 0;
      const width = viewport?.width ?? window.innerWidth, height = viewport?.height ?? window.innerHeight;
      const top = anchor.bottom + 6 + pop.height <= y + height - 8 ? anchor.bottom + 6 : anchor.top - pop.height - 6;
      setPosition({ left: Math.max(x + 8, Math.min(anchor.left, x + width - pop.width - 8)), top: Math.max(y + 8, Math.min(top, y + height - pop.height - 8)) });
    };
    place();
    const observer = new ResizeObserver(place);
    if (layoutRef.current) observer.observe(layoutRef.current);
    window.addEventListener('resize', place);
    window.addEventListener('scroll', place, true);
    window.visualViewport?.addEventListener('resize', place);
    window.visualViewport?.addEventListener('scroll', place);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', place);
      window.removeEventListener('scroll', place, true);
      window.visualViewport?.removeEventListener('resize', place);
      window.visualViewport?.removeEventListener('scroll', place);
    };
  }, [anchorRef]);

  // Keep selected in bounds when task updates
  useEffect(() => { setSelectedIndex(model.currentIndex); }, [model.currentIndex, model.taskId]);

  const selectedStep = model.steps.find(s => s.index === selectedIndex);

  return (
    <div className="assistant-handoff-popover" style={position} role="dialog" aria-label={`Progress for ${task.brief.slice(0, 60)}`} ref={node => { layoutRef.current = node; if (typeof ref === 'function') ref(node); else if (ref) ref.current = node; }}>
      <div className="assistant-handoff-popover-head">
        <strong>{model.steps.length ? `${offline ? 'Last reported: ' : ''}${model.steps.filter(s => s.state === 'done').length} of ${model.steps.length} done` : pill.label}</strong>
        <button type="button" className="assistant-handoff-close" aria-label="Close details" onClick={onClose}>✕</button>
      </div>

      {model.steps.length > 0 && (
        <div className="assistant-handoff-tape" role="group" aria-label="Execution steps">
          {model.steps.map(step => (
            <button
              key={step.index}
              type="button"
              className={`assistant-handoff-cell ${step.state}${selectedIndex === step.index ? ' is-selected' : ''}`}
              aria-label={`Step ${step.index}${step.state === 'done' ? ' done' : step.state === 'active' ? ' active' : step.state === 'cancelled' ? ' cancelled' : step.state === 'failed' ? ' failed' : ''}`}
              onClick={() => setSelectedIndex(step.index)}
            />
          ))}
        </div>
      )}

      {selectedStep && (
        <div className="assistant-handoff-step-detail">
          <div className="assistant-handoff-step-title">Step {selectedStep.index}{selectedStep.state === 'done' ? ' · done' : selectedStep.state === 'active' ? ' · running' : selectedStep.state === 'cancelled' ? ' · cancelled' : selectedStep.state === 'failed' ? ' · failed' : ' · queued'}</div>
          {selectedStep.text && <div className="assistant-handoff-step-text">{selectedStep.text}</div>}
          {!selectedStep.text && <div className="assistant-handoff-step-text">No output recorded for this step.</div>}
        </div>
      )}

      <div className="assistant-handoff-actions">
        {model.canRetry && !offline && onRetry && <button type="button" className="primary" onClick={onRetry}>Try again</button>}
        <button type="button" onClick={onOpenTask}>Open task</button>
        <button type="button" onClick={onClose}>Close</button>
      </div>

      <div className="assistant-handoff-footer">View-only. Selecting a past step does not change execution.</div>
    </div>
  );
});

const HandoffPopover = HandoffPopoverImpl;

// ---------------------------------------------------------------------------
// Paused question handling — explicit Continue/Stop only
// ---------------------------------------------------------------------------
export function PausedQuestion({
  workerName,
  questionText,
  questionId,
  taskRev,
  onContinue,
  onStop,
  onAsk,
}: {
  workerName: string;
  questionText: string;
  questionId: string;
  taskRev: number;
  onContinue: (questionId: string, rev: number) => void;
  onStop: (questionId: string, rev: number) => void;
  onAsk: (text: string) => Promise<boolean> | void;
}) {
  const [draft, setDraft] = useState('');
  const submit = async () => {
    const t = draft.trim();
    if (!t) return;
    // Only the authenticated host may classify a free-text control.
    if (await onAsk(t) !== false) setDraft(current => current === draft ? '' : current);
  };

  return (
    <div className="assistant-handoff-paused" data-question-id={questionId}>
      <div className="assistant-handoff-paused-head">Waiting for you · {workerName}: {questionText}</div>
      <div className="assistant-handoff-paused-actions">
        <button type="button" className="primary" onClick={() => onContinue(questionId, taskRev)}>Keep going</button>
        <button type="button" onClick={() => onStop(questionId, taskRev)}>Stop here</button>
      </div>
      <div className="assistant-handoff-composer">
        <input type="text" value={draft} onChange={e => setDraft(e.target.value)} placeholder="Ask about step 12, or say Keep going / Stop here" onKeyDown={e => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); submit(); } }} />
        <button type="button" onClick={submit}>Send</button>
      </div>
      <div className="assistant-handoff-hint">Closing this or typing anything else leaves {workerName} waiting.</div>
    </div>
  );
}

// Utility for typed agent order preservation used by conversation parser
export { preserveTypedAgentOrder, classifyPlainHandoffReply };


export function HandoffDraftView({draft, lane}: {draft: PendingHandoff; lane: PersonalLane}) {
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    setProblem('');
  }, [draft.id, draft.revision, lane.ref?.hostId, lane.ref?.assistantId]);
  if (draft.missing !== 'confirm') return null;
  const off = busy || lane.offline || !lane.handoffSelect;
  const select = async (selection: 'confirm' | 'cancel') => {
    if (off) return;
    setBusy(true);
    setProblem('');
    try { await lane.handoffSelect!(draft, selection); }
    catch (error) { setProblem(error instanceof Error ? error.message : String(error)); }
    finally { setBusy(false); }
  };
  return <section className="assistant-handoff-paused" aria-label="Confirm starting task" aria-busy={busy}>
    <p>{draft.plan || draft.originalRequest}</p>
    {problem && <p role="alert">{problem}</p>}
    <div className="assistant-handoff-paused-actions">
      <button type="button" className="primary" disabled={off} onClick={() => void select('confirm')}>Start</button>
      <button type="button" disabled={off} onClick={() => void select('cancel')}>Cancel</button>
    </div>
  </section>;
}

export function HandoffTaskQuestion({task, lane, onOpenQuestion}: {task: AssistantTask; lane: PersonalLane; onOpenQuestion?: (target: AlfredQuestionTarget) => void}) {
  const [question, setQuestion] = useState<HandoffQuestion | null>(null);
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let current = true; setQuestion(null);
    if (task.status === 'needs_you' || task.resultData?.pendingQuestions?.length) lane.handoffQuestion?.(task.id).then(value => { if(current) setQuestion(value); }).catch(error => { if(current) setProblem(String(error)); });
    return () => {current = false;};
  }, [handoffQuestionKey(task), lane.ref?.hostId, lane.ref?.assistantId]);
  const threadLinks = onOpenQuestion && taskQuestionLinks(task).map((target, index, all) =>
    <button className="apex-agent-task-link" type="button" key={target.request} onClick={() => onOpenQuestion(target)}>
      {all.length === 1 ? "Open question in thread" : `Open question ${index + 1} in thread`}
    </button>);
  if (!question) return <>{problem && <p role="alert">{problem}</p>}{threadLinks}</>;
  const control = async (action: 'continue' | 'stop') => {
    if (busy || !lane.handoffControl) return; setBusy(true); setProblem('');
    try { await lane.handoffControl({taskId:task.id,expectedTaskRevision:task.revision,action,questionId:question.questionId,expectedQuestionRevision:question.questionRevision}); } catch(error) {setProblem(error instanceof Error ? error.message : String(error));} finally {setBusy(false);}
  };
  const ask = async (text: string) => {
    if (busy) return false;
    setBusy(true);
    setProblem('');
    try {
      await (lane.queueMessage ?? lane.send)(text);
      return true;
    } catch (error) {
      setProblem(error instanceof Error ? error.message : String(error));
      return false;
    } finally {
      setBusy(false);
    }
  };
  return <fieldset disabled={busy || lane.offline}>
    {problem && <p role="alert">{problem}</p>}
    {question.canContinue ? <PausedQuestion workerName={question.workerName} questionText={question.text} questionId={question.questionId} taskRev={task.revision} onContinue={() => void control('continue')} onStop={() => void control('stop')} onAsk={ask} /> : <p>Waiting for you · {question.workerName}: {question.text}</p>}
    {threadLinks}
  </fieldset>;
}


export function HandoffControlConfirmationView({pending, lane}: {pending: PendingControlConfirmation; lane: PersonalLane}) {
  const [dismissed, setDismissed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  if (dismissed) return null;
  const confirm = async () => {
    if (busy || !lane.handoffControl) return; setBusy(true); setProblem('');
    try {
      await lane.handoffControl({taskId:pending.binding.taskId,expectedTaskRevision:pending.expectedTaskRevision,action:pending.action,confirmation:pending.binding,...(pending.binding.questionId ? {questionId:pending.binding.questionId,expectedQuestionRevision:pending.binding.questionRevision}: {})});
      setDismissed(true);
    } catch(error) {setProblem(error instanceof Error ? error.message : String(error));} finally {setBusy(false);}
  };
  return <section className="assistant-handoff-paused" aria-label="Confirm task control">
    <p>{pending.label}</p>{problem && <p role="alert">{problem}</p>}
    <button type="button" disabled={busy || lane.offline} onClick={() => void confirm()}>Confirm</button>
    <button type="button" disabled={busy} onClick={() => setDismissed(true)}>Leave it waiting</button>
  </section>;
}
