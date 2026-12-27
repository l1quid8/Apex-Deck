import { useEffect, useRef, useState } from "react";
import { AssistantCreationDialog } from "../AssistantCreationDialog";
import type { AssistantRef } from "../assistantIdentity";
import type { AlfredScheduleReview, AlfredTransferAsset } from "../generated/protocol";
import { advanceMove, availableSteps, inspectMove, reviewSchedule, type Connections, type Move, type Step } from "./transfer";

type Props = Connections & { expected?: AssistantRef; onClose(): void; onOpen(ref: AssistantRef): void; refresh(): Promise<void> };

const labels: Record<Step, string> = {
  offer: "Prepare a test copy",
  stage: "Send and verify the copy",
  discard: "Keep Alfred here",
  freeze: "Make the original read-only",
  activate: "Activate on destination",
  release: "Stop the destination",
  restore: "Restore on this computer",
};

function recurrence(job: AlfredScheduleReview) {
  return job.dailyAt ? `Daily at ${job.dailyAt} ${job.timezone}` : `Every ${(job.everyMs ?? 0) / 60000} minutes`;
}

function fileLabel(item: AlfredTransferAsset) {
  return `${item.name} · ${item.bytes.toLocaleString()} bytes · ${item.messageId} · ${item.sha256.slice(0, 12)}`;
}

export function TransferDialog(props: Props) {
  const live = useRef(props);
  live.current = props;
  const [move, setMove] = useState<Move>();
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [files, setFiles] = useState<AlfredTransferAsset[]>([]);
  const [job, setJob] = useState<AlfredScheduleReview>();
  const [command, setCommand] = useState("");
  const argv = command.split("\n");
  const pending = useRef(false);
  const run = async (step?: Step, replacement?: AlfredScheduleReview) => {
    if (pending.current || (step && !confirmed)) return;
    pending.current = true;
    setBusy(true);
    setProblem("");
    setConfirmed(false);
    try {
      const routes = () => live.current;
      const next = replacement && move ? await reviewSchedule(routes, move, replacement, argv)
        : step && move ? await advanceMove(routes, move, step, files) : await inspectMove(routes);
      const expected = live.current.expected;
      const { sourceHostId, sourceAssistantId, destinationHostId } = next.source.approval.route;
      if (expected && !(expected.hostId === sourceHostId && expected.assistantId === sourceAssistantId)
          && !(expected.hostId === destinationHostId && expected.assistantId === next.source.targetId)) {
        throw new Error("This assistant is outside the configured move. Keep using it here.");
      }
      setMove(next);
      if (step || replacement) await live.current.refresh();
    } catch (error) {
      setMove(undefined);
      setProblem(error instanceof Error ? error.message : "Check both machines to resume.");
    } finally {
      setFiles([]);
      setJob(undefined);
      setCommand("");
      pending.current = false;
      setBusy(false);
    }
  };
  useEffect(() => { void run(); }, []);
  const openCurrent = async (ref: AssistantRef) => {
    if (pending.current || !move) return;
    pending.current = true;
    setBusy(true);
    try {
      const next = await inspectMove(() => live.current);
      if (next.source.approval.attempt !== move.source.approval.attempt ||
          next.destination.approval.attempt !== move.destination.approval.attempt ||
          next.source.approval.phase !== move.source.approval.phase ||
          next.destination.approval.phase !== move.destination.approval.phase) throw new Error("The owner changed.");
      await live.current.refresh();
      live.current.onOpen(ref);
    } catch {
      setMove(undefined);
      setProblem("Reconnect both machines to verify the current owner.");
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const from = move?.source, to = move?.destination;
  const route = from?.approval.route;
  const locked = from?.approval.phase === "frozen";
  const active = to?.approval.phase === "active";
  const staged = to?.approval.phase === "staged";
  const summary = active || (locked && to?.approval.phase === "released") ? to?.summary : from?.summary;
  const actions = move ? availableSteps(move) : [];
  const selecting = actions.includes("offer") ? from : active && actions.includes("release") ? to : undefined;
  const returned = locked && to?.approval.phase === "released";
  const selected = returned ? to.selectedFiles : from?.selectedFiles;
  const limit = files.reduce((sum, file) => sum + file.bytes, 0) > 20 * 1024 * 1024;
  const verified = locked && active && from.targetId && from.targetId === to.targetId && from.approval.attempt === to.approval.attempt;
  return <AssistantCreationDialog title="Move Alfred" onClose={props.onClose}>
    <section className="assistant-transfer">
      {move && route && from && to && <>
        <h3>{move.sourceName} → {move.destinationName}</h3>
        <p>Original assistant {route.sourceAssistantId} on {move.sourceName} is {locked ? "read-only" : "still here"}.
          {" "}{active ? "The destination is running Alfred." : staged ? to.blocker ? "The staged copy cannot run. You can discard it." : "The destination has a verified copy. It cannot run yet." :
            locked ? "Check the destination before restoring." : "The destination is inactive."}</p>
        <p>Destination provider {to.provider || "unavailable"} · Profile from {route.profileAssistantId}</p>
        {summary && <ul>
          <li>{summary.messages} messages and {summary.events} request records</li>
          <li>{summary.memories} memory records, including {summary.corrections} corrections and {summary.deletions} deletions</li>
          <li>{summary.preferences} preferences and {summary.completedEffects} completed operations</li>
          <li>{summary.schedules} schedule records with {summary.occurrences} runs. Set up jobs again before they can run.</li>
        </ul>}
        <p>Projects, tasks, logins, approvals and commands stay on their machine. Review unsent drafts after the move.</p>
        {selecting && selecting.localArtifacts > 0 && <fieldset disabled={busy}>
          <legend>{active ? "Files to bring back" : "Files to send"}</legend>
          <p>Select only the files you need. They may contain private information. The space available depends on the history already saved on both machines.</p>
          {selecting.assets.map(file => <label key={`${file.messageId}-${file.line}`}>
            <input type="checkbox" checked={files.includes(file)} onChange={event => {
              setFiles(event.currentTarget.checked ? [...files, file] : files.filter(item => item !== file));
              setConfirmed(false);
            }}/> {fileLabel(file)}
          </label>)}
          <p>{files.length} selected. Only managed PNG, JPEG, WebP, plain text and PDF attachments are eligible. Unsupported items, designs and unselected files stay in place.</p>
          {limit && <p role="alert">Select fewer files to stay within 20 MB.</p>}
        </fieldset>}
        {!!selected?.length && !selecting && <details>
          <summary>{selected.length} selected files{staged ? ` · ${to.verifiedFiles} verified` : ""}</summary>
          <ul>{selected.map(file => <li key={`${file.messageId}-${file.line}`}>{fileLabel(file)}</li>)}</ul>
        </details>}
        {(active || from.approval.phase === "restored") && <p>{active ? to.verifiedFiles : from.verifiedFiles} file verification receipts · {active ? to.bindings.length : from.bindings.length} schedule reviews saved</p>}
        {actions.includes("stage") && to.received > 0 && <p>A copy was started. Continue to verify it.</p>}
        {active && from.received > 0 && <p>A return was started. Review your selection before continuing.</p>}
        {returned && from.received > 0 && <p>Return data saved. Restore the original to finish.</p>}
        {actions.includes("offer") && !!summary?.schedules &&
          <p>{from.jobs.length} eligible for a new command after activation. Other schedules move as history only.</p>}
        <p>History and memory can contain private text. The destination starts with read-only access and asks before actions. Set up folders and other access there.</p>
        {(from.blocker || to.blocker) && <p role="alert">{from.blocker || to.blocker}</p>}
        {verified && <button type="button" disabled={busy} onClick={() => void openCurrent({hostId: route.destinationHostId, assistantId: from.targetId!})}>Open Alfred on {move.destinationName}</button>}
        {verified && to.jobs.length > 0 && <fieldset disabled={busy}>
          <legend>Review schedules on {move.destinationName}</legend>
          <p>Enter a new command for each schedule you want. Approve it separately in chat. Only future runs are scheduled.</p>
          {!to.folder && <p>Grant a folder in the destination assistant’s settings first, then check both machines again.</p>}
          {to.jobs.map(item => {
            const proposed = to.bindings.find(b => b.attempt === to.approval.attempt && b.sourceId === item.sourceId);
            return <div key={item.version}>
              <span>{item.sourceId} · {recurrence(item)} · {item.runs} prior runs</span>
              {proposed ? <span>Reviewed as {proposed.destinationId}. Check chat for the decision.</span> :
                <button type="button" disabled={!to.folder || !!to.blocker} onClick={() => { setCommand(""); setJob(item); setConfirmed(false); }}>Review replacement</button>}
            </div>;
          })}
          {job && to.folder && <>
            <label>Executable and arguments, one per line
              <textarea rows={4} value={command} onChange={event => setCommand(event.currentTarget.value)}/>
            </label>
            <p>{job.sourceId} · {recurrence(job)} · {move.destinationName} · {to.folder}</p>
            <code>{JSON.stringify(argv)}</code>
            <div>
              <button type="button" disabled={!argv[0].trim()} onClick={() => void run(undefined, job)}>Propose in chat</button>
              <button type="button" onClick={() => { setJob(undefined); setCommand(""); }}>Cancel</button>
            </div>
          </>}
        </fieldset>}
        {from.approval.phase === "restored" && <button type="button" disabled={busy} onClick={() => void openCurrent({hostId: route.sourceHostId, assistantId: route.sourceAssistantId})}>Open Alfred here</button>}
        {actions.length > 0 && !job && <>
          {active && <p>Deck will check the return copy on this computer before stopping Alfred on {move.destinationName}.</p>}
          <label><input type="checkbox" checked={confirmed} disabled={busy} onChange={e => setConfirmed(e.currentTarget.checked)}/>
            {active ? " I want to stop the VPS copy and return Alfred to this computer." :
              actions.includes("restore") ? " I reviewed the returned history and want to restore the original." :
              " I reviewed both machines, the provider and the access changes for this step."}</label>
          <div>{actions.map(step => <button type="button" key={step} disabled={!confirmed || busy || limit} onClick={() => void run(step)}>
            {step === "release" && staged ? "Discard the staged copy" : labels[step]}
          </button>)}</div>
        </>}
      </>}
      {problem && <p role="alert">{problem} An interrupted move stays at its last saved step. Check both machines to continue.</p>}
      {busy ? <p role="status">Checking the move…</p> : <button type="button" onClick={() => void run()}>Check both machines</button>}
    </section>
  </AssistantCreationDialog>;
}
