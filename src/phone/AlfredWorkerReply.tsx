import { useLayoutEffect, useRef, useState } from "react";
import type { RoomState } from "../types";
import { missingQuestionThread, missingThreadNotice, workerPrompt, workerAnswers, type AlfredQuestionLink } from "./alfredQuestion";
import type { PhoneHost } from "../phoneBackend";
import { ArrowUp, More, X } from "./icons";

type Prompt = NonNullable<ReturnType<typeof workerPrompt>>;
type Close = (message?: string) => void;

function WorkerReply({ prompt, sending, answer, close }: {
  prompt: Prompt; sending: boolean; answer: (reply: string[][] | null) => void; close: Close;
}) {
  const [step, setStep] = useState(0);
  const [options, setOptions] = useState(false);
  const [drafts, setDrafts] = useState(() => prompt.questions.map(() => ""));
  const question = prompt.questions[step];
  const more = step + 1 < drafts.length;
  const submit = () => {
    if (sending || !drafts[step].trim()) return;
    setOptions(false);
    if (more) { setStep(step + 1); return; }
    const answers = workerAnswers(prompt.questions, drafts);
    if (answers) answer(answers);
  };
  return <div className="ph-worker-reply">
    <div className="ph-worker-caption">
      <span>{prompt.name}{question.header && ` · ${question.header}`}</span>
      <button type="button" aria-label="Reply options" aria-expanded={options} disabled={sending} onClick={() => setOptions(!options)}><More /></button>
      <button type="button" aria-label="Back to Alfred" onClick={() => close()}><X /></button>
    </div>
    {options && <div className="ph-worker-actions">
      {step > 0 && <button type="button" disabled={sending} onClick={() => { setOptions(false); setStep(step - 1); }}>Edit previous reply</button>}
      <button type="button" disabled={sending} onClick={() => answer(null)}>{drafts.length === 1 ? "Skip question" : "Skip all questions"}</button>
    </div>}
    <div className="ph-worker-text" aria-live="polite" key={step}>
      <p>{question.question}</p>
      {question.options.map((option, index) => <p className="ph-worker-choice" key={index}>{option.label}{option.description && ` — ${option.description}`}</p>)}
      {question.multi_select && <p className="ph-worker-choice">Use one line per answer.</p>}
    </div>
    <div className="ph-input">
      <textarea aria-label={`Reply to ${prompt.name}`} placeholder={`Reply to ${prompt.name}`} rows={question.multi_select ? 2 : 1} value={drafts[step]}
        disabled={sending} onChange={event => {
          const text = event.target.value;
          setDrafts(previous => previous.map((value, i) => i === step ? text : value));
        }} />
      <button type="button" className="ph-send" aria-label={more ? "Continue" : "Send reply"}
        disabled={sending || !drafts[step].trim()} onClick={submit}><ArrowUp size={21} /></button>
    </div>
  </div>;
}

export function AlfredWorkerReply({ host, target, onClose }: { onClose: Close; host: PhoneHost; target: AlfredQuestionLink }) {
  const [prompt, setPrompt] = useState<Prompt | null>();
  const [problem, setProblem] = useState("");
  const [sending, setSending] = useState(false);
  const version = useRef(0);
  const pending = useRef<"checking" | "sending" | null>(null);
  const worker = useRef<string | null>(null);
  const { revision, seenAt } = host.connection.get();
  const reportError = (error: unknown, fallback: string) => {
    const message = error instanceof Error ? error.message : typeof error === "string" ? error : fallback;
    if (missingQuestionThread(message, target.roomId)) {
      setPrompt(null);
      setProblem(missingThreadNotice);
    } else setProblem(message);
  };
  const checkOwner = () => {
    const current = host.connection.get();
    if (current.status.kind !== "connected" || current.status.hostId !== target.hostId || current.revision !== revision || current.seenAt !== seenAt) {
      throw new Error("Reconnect to the worker's machine.");
    }
  };
  const read = async () => {
    checkOwner();
    const snapshot = await (host.backend.roomState?.(target.roomId) ?? host.backend.call<RoomState>("room_state", { id: target.roomId }));
    checkOwner();
    const next = workerPrompt(snapshot, target);
    if (worker.current && next?.id !== worker.current) return null;
    return next;
  };
  useLayoutEffect(() => {
    let live = true;
    let off: (() => void) | undefined;
    const refresh = async () => {
      if (pending.current === "sending") return;
      const interrupted = pending.current === "checking";
      const current = ++version.current;
      try {
        const next = await read();
        if (live && current === version.current) {
          if (next) worker.current = next.id;
          setPrompt(next);
          setProblem(next && interrupted ? "The worker sent an update. Check the question before sending again." : "");
        }
      } catch (error) {
        if (live && current === version.current) {
          setPrompt(null);
          reportError(error, "Unable to open this worker thread.");
        }
      }
    };
    void host.backend.onRoomEvent((room, event) => {
      if (!live || room !== target.roomId) return;
      if (event.type === "stopped" || (event.type === "question_resolved" && event.request === target.request)
        || (event.type === "participant_idle" && (!worker.current || event.id === worker.current))) void refresh();
    }).then(unlisten => {
      if (live) { off = unlisten; void refresh(); }
      else unlisten();
    }, () => { if (live) void refresh(); });
    return () => { live = false; pending.current = null; ++version.current; off?.(); };
  }, [host, target, revision, seenAt]);
  if (!prompt) return <div className="ph-question-route">
    <span role={problem ? "alert" : "status"}>{problem || (prompt === null ? "This question is no longer waiting for an answer." : "Connecting to the worker thread…")}</span>
    <button type="button" onClick={() => onClose()}>Back to Alfred</button>
  </div>;
  const answer = async (answers: string[][] | null) => {
    if (pending.current) return;
    const current = ++version.current;
    pending.current = "checking";
    setProblem("");
    setSending(true);
    try {
      const fresh = await read();
      if (current !== version.current) return;
      if (fresh?.key !== prompt.key) {
        setPrompt(fresh);
        setProblem(fresh ? "This question changed. Review it again before replying." : "");
        return;
      }
      checkOwner();
      pending.current = "sending";
      await host.backend.roomAnswer(target.roomId, target.request, answers);
      if (pending.current !== "sending") return;
      ++version.current;
      onClose(answers ? `Sent your reply to ${prompt.name}.` : "Skipped the question.");
    } catch (error) {
      if (current === version.current) reportError(error, "Unable to send your answer.");
    } finally { pending.current = null; setSending(false); }
  };
  return <>
    {problem && <div className="ph-question-route" role="alert">{problem}</div>}
    <div className="ph-composer apex-agent-all-composer">
      <WorkerReply key={prompt.key} prompt={prompt} sending={sending} answer={answer} close={onClose} />
    </div>
  </>;
}
