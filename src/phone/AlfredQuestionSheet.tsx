import { useEffect, useState } from "react";
import { QuestionForm } from "../QuestionForm";
import { restoreQuestions } from "../questions";
import type { RoomState } from "../types";
import { linkedQuestionForm, missingQuestionThread, missingThreadNotice, type AlfredQuestionLink } from "./alfredQuestion";
import type { PhoneHost } from "../phoneBackend";

export function AlfredQuestionSheet({ host, target, onBack }: { onBack: () => void; host: PhoneHost; target: AlfredQuestionLink }) {
  const [state, setState] = useState<RoomState | null>(null);
  const [problem, setProblem] = useState("");
  const [sending, setSending] = useState(false);
  const reportError = (error: unknown, fallback: string) => {
    const message = error instanceof Error ? error.message : typeof error === "string" ? error : fallback;
    if (missingQuestionThread(message, target.roomId)) {
      setState(null);
      setProblem(missingThreadNotice);
    } else setProblem(message);
  };
  const checkOwner = () => {
    const status = host.connection.get().status;
    if (status.kind !== "connected" || status.hostId !== target.hostId) throw new Error("Reconnect to the worker's machine.");
  };
  const read = async () => {
    checkOwner();
    const snapshot = await (host.backend.roomState?.(target.roomId) ?? host.backend.call<RoomState>("room_state", { id: target.roomId }));
    checkOwner();
    if (snapshot.assistantTaskId !== target.taskId || snapshot.assistantOwner?.hostId !== target.assistant.hostId
      || snapshot.assistantOwner.assistantId !== target.assistant.assistantId) {
      throw new Error("This worker thread is no longer available for this assistant.");
    }
    return snapshot;
  };
  const form = (snapshot: RoomState | null) => linkedQuestionForm(
    snapshot ? restoreQuestions({}, target.roomId, snapshot, Date.now())[target.roomId] : undefined,
    snapshot?.runId, target,
  );
  useEffect(() => {
    let live = true;
    let version = 0;
    let off: (() => void) | undefined;
    const refresh = async () => {
      const current = ++version;
      try {
        const snapshot = await read();
        if (live && current === version) { setState(snapshot); setProblem(""); }
      } catch (error) {
        if (live && current === version) {
          setState(null);
          reportError(error, "Unable to open this worker thread.");
        }
      }
    };
    void host.backend.onRoomEvent((room, event) => {
      if (room === target.roomId && (event.type === "question_resolved" || event.type === "stopped" || event.type === "participant_idle")) void refresh();
    }).then(unlisten => {
      if (live) { off = unlisten; void refresh(); }
      else unlisten();
    }, () => { if (live) void refresh(); });
    return () => { live = false; off?.(); };
  }, [host, target]);
  const view = form(state);
  if (problem && !state) return <><p role="alert">{problem}</p>{problem === missingThreadNotice && <button type="button" onClick={onBack}>Back to Alfred</button>}</>;
  if (!state || view.kind !== "question") return <p role="status">
    {state ? "This question is no longer waiting for an answer." : "Connecting to the worker thread…"}
  </p>;
  const answer = async (request: string, answers: string[][] | null) => {
    if (sending || request !== target.request) return;
    setSending(true);
    try {
      const current = await read();
      if (form(current).kind !== "question") { setState(current); return; }
      await host.backend.roomAnswer(target.roomId, request, answers);
      // A concurrent room event reloads the view. Hide this form immediately on acknowledgement.
      setState({ ...current, questions: current.questions?.filter(question => question.request !== request) });
      setProblem("");
    } catch (error) {
      reportError(error, "Unable to send your answer.");
    } finally { setSending(false); }
  };
  return <>
    {problem && <p role="alert">{problem}</p>}
    <fieldset disabled={sending}>
      <QuestionForm phone view={view} nameOf={id => state.snapshot.participants.find(person => person.id === id)?.display_name ?? id}
        highlighted={-1} collapsed={false} notice={null} onHighlight={() => {}} onExpand={() => {}}
        onAnswer={(request, answers) => { void answer(request, answers); }} onStep={() => {}} onDismiss={() => {}} />
    </fieldset>
  </>;
}
