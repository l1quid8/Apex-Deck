import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { AssistantCreationDialog } from "../AssistantCreationDialog";
import type { AssistantRef } from "../assistantIdentity";
import { MovePicker } from "./MovePicker";
import type { AlfredTransferRoute as Route, AlfredScheduleReview, AlfredTransferAsset } from "../generated/protocol";
import { LOCATIONS, cancellableOffer, cancelOffer, checkSavedReturn, performMove, availableSteps, inspectMove, reviewSchedule, type Connections, type Move, type Step } from "./transfer";

type Props = Connections & { expected?: AssistantRef; manage(): void; onClose(): void; onOpen(ref: AssistantRef): void; refresh(): Promise<void> };

const labels: Record<Step, string> = {
  offer: "Prepare a copy",
  stage: "Send and verify the copy",
  discard: "Keep agent here",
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
  const [paired] = useState(() => !!props.backend("local").supports?.(LOCATIONS));
  const [selected, setSelected] = useState<Route>();
  const [expected, setExpected] = useState(props.expected);
  function chooseAgain(current?: AssistantRef) {
    if (selected) setExpected(current ?? {hostId: selected.sourceHostId, assistantId: selected.sourceAssistantId});
    setSelected(undefined);
  }
  return <AssistantCreationDialog title="Move agent" onClose={props.onClose}>
    {paired && !selected
      ? <MovePicker {...props} expected={expected} select={setSelected} />
      : <MoveReview {...props} expected={expected} selected={selected} chooseAgain={chooseAgain} />}
  </AssistantCreationDialog>;
}

const progressLabel: Record<Step, string> = {
  offer: "Preparing chat and memory", stage: "Verifying the copy", freeze: "Pausing the original",
  activate: "Starting the agent", release: "Checking the return", restore: "Restoring the agent", discard: "Discarding the copy",
};

function MoveReview(props: Props & {selected?: Route; chooseAgain(current?: AssistantRef): void}) {
  const live = useRef(props);
  live.current = props;
  const [move, setMove] = useState<Move>();
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<Step>();
  const [problem, setProblem] = useState("");
  const [files, setFiles] = useState<AlfredTransferAsset[]>([]);
  const [job, setJob] = useState<AlfredScheduleReview>();
  const [command, setCommand] = useState("");
  const argv = command.split("\n");
  const pending = useRef(false);
  const open = useRef(true);
  // Keep the released checkpoint through a failed read. A fresh visit to
  // this same route must still allow a new move after a previous return.
  const [returning, setReturning] = useState<Move>();
  const [cancelTarget, setCancelTarget] = useState<string>();
  useLayoutEffect(() => {
    open.current = true;
    return () => { open.current = false; };
  }, []);
  // Closing the dialog stops the sequence at its last durable step.
  const routes = () => {
    if (!open.current) throw new Error("Move closed.");
    return live.current;
  };
  const run = async (step?: Step, replacement?: AlfredScheduleReview) => {
    if (pending.current || (step && !confirmed && step !== "discard" && !(step === "release" && move?.destination.approval.phase === "staged"))) return;
    pending.current = true;
    setBusy(true);
    setProblem("");
    setCancelTarget(undefined);
    setConfirmed(false);
    try {
      const next = replacement && move ? await reviewSchedule(routes, move, replacement, argv)
        : step && move ? await performMove(routes, move, step, files, (action, checkpoint) => {
            if (action === "restore") setReturning(checkpoint);
            setProgress(action);
          })
        : returning ? await checkSavedReturn(routes, returning)
        : await inspectMove(routes, props.selected);
      const expected = routes().expected;
      const { sourceHostId, sourceAssistantId, destinationHostId } = next.source.approval.route;
      if (expected && !(expected.hostId === sourceHostId && expected.assistantId === sourceAssistantId)
          && !(expected.hostId === destinationHostId && expected.assistantId === next.source.targetId)) {
        throw new Error("This assistant is outside the configured move. Keep using it here.");
      }
      setMove(next);
      // Both machines already confirmed this checkpoint. A slow or offline
      // third machine in the sidebar must not keep the move dialog busy.
      if (step || replacement || returning) void routes().refresh().catch(() => {});
    } catch (error) {
      setMove(undefined);
      setProblem(error instanceof Error ? error.message : "Check both machines to resume.");
      if (props.selected && open.current) {
        setCancelTarget(await cancellableOffer(routes, props.selected).catch(() => undefined));
      }
    } finally {
      setProgress(undefined);
      setFiles([]);
      setJob(undefined);
      setCommand("");
      pending.current = false;
      setBusy(false);
    }
  };
  useEffect(() => { void run(); }, []);
  const keepHere = async () => {
    if (!props.selected || !cancelTarget || pending.current) return;
    pending.current = true;
    setBusy(true);
    try {
      await cancelOffer(routes, props.selected, cancelTarget);
      routes();
      props.chooseAgain();
    } catch {
      setCancelTarget(undefined);
      setProblem("Check the original computer to see if the move stopped.");
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const openCurrent = async (ref: AssistantRef) => {
    if (pending.current || !move) return;
    pending.current = true;
    setBusy(true);
    let deadline: ReturnType<typeof setTimeout> | undefined;
    try {
      // A list refresh includes unrelated machines. Give it a bounded head
      // start, then verify the owner immediately before opening the agent.
      await Promise.race([routes().refresh(), new Promise<void>(resolve => {
        deadline = setTimeout(resolve, 30_000);
      })]);
      const next = await inspectMove(routes, props.selected);
      if (next.sourceBackend !== move.sourceBackend || next.destinationBackend !== move.destinationBackend ||
          next.source.targetId !== move.source.targetId || next.destination.targetId !== move.destination.targetId ||
          next.source.approval.attempt !== move.source.approval.attempt ||
          next.destination.approval.attempt !== move.destination.approval.attempt ||
          next.source.approval.phase !== move.source.approval.phase ||
          next.destination.approval.phase !== move.destination.approval.phase) throw new Error("The owner changed.");
      routes().onOpen(ref);
    } catch {
      setMove(undefined);
      setProblem("Reconnect both machines to verify the current owner.");
    } finally {
      clearTimeout(deadline);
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
  const finished = !!props.selected && !!returning && from?.approval.phase === "restored";
  const actions = move && !finished ? availableSteps(move) : [];
  const selecting = actions.includes("offer") ? from : active && actions.includes("release") ? to : undefined;
  const returned = locked && to?.approval.phase === "released";
  const selected = returned ? to.selectedFiles : from?.selectedFiles;
  const limit = files.reduce((sum, file) => sum + file.bytes, 0) > 20 * 1024 * 1024;
  const verified = locked && active && from.targetId && from.targetId === to.targetId && from.approval.attempt === to.approval.attempt;
  const sourceLabel = route?.controller ? move?.sourceName : "this computer";
  const actionLabel = (step: Step) => {
    if (step === "release" && staged) return "Discard the staged copy";
    if (!props.selected) return labels[step];
    if (step === "release") return "Move back to " + sourceLabel;
    if (step === "restore") return "Restore on " + sourceLabel;
    if (step === "discard") return "Keep agent on " + sourceLabel;
    return (step === "offer" ? "Move to " : "Continue move to ") + move?.destinationName;
  };
  return <section className="assistant-transfer">
      {move && route && from && to && <>
        <h3>{finished ? "Back on " + sourceLabel : verified ? "Agent location · " + move.destinationName :
          returned ? move.destinationName + " → " + move.sourceName : move.sourceName + " → " + move.destinationName}</h3>
        <p>{finished ? "Your chat and memory are back on " + sourceLabel + "." :
          verified ? <>Your agent lives on <strong>{move.destinationName}</strong>.</> :
          returned ? "The destination stopped. Restore the original to finish the return." :
          staged ? "The destination has a copy. It cannot run until the move finishes." :
          locked ? "The original is read-only. Reconnect both machines to verify the owner." :
          <>Your agent stays on {sourceLabel} until the destination verifies the copy. Only one machine can run it at a time.</>}</p>
        {!returned && !finished && <p>Provider on {move.destinationName} · <strong>{to.provider || "Unavailable"}</strong></p>}
        {actions.includes("offer") && <p>Check that this provider is signed in on {move.destinationName}. Logins stay on their machine.</p>}
        {summary && <details className="agent-move-summary">
          <summary>{summary.messages} messages · {summary.memories} memory records</summary>
          <ul>
            <li>{summary.corrections} memory corrections and {summary.deletions} deletions</li>
            <li>{summary.events} request records, {summary.preferences} preferences and {summary.completedEffects} completed operations</li>
            <li>{summary.schedules} schedules with {summary.occurrences} runs. Review schedules before they run again.</li>
          </ul>
        </details>}
        {!finished && <p>Projects, tasks, logins, approvals and commands stay on their machine. Review unsent drafts after the move.</p>}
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
        {(active || finished) && (!!(active ? to : from).verifiedFiles || !!(active ? to : from).bindings.length) &&
          <p>{(active ? to : from).verifiedFiles} file verification receipts · {(active ? to : from).bindings.length} schedule reviews saved</p>}
        {actions.includes("stage") && to.received > 0 && <p>A copy was started. Continue to verify it.</p>}
        {active && from.received > 0 && <p>A return was started. Review your selection before continuing.</p>}
        {returned && from.received > 0 && <p>Return data saved. Restore the original to finish.</p>}
        {actions.includes("offer") && !!summary?.schedules &&
          <p>{from.jobs.length} eligible for a new command after activation. Other schedules move as history only.</p>}
        {!active && !returned && !finished && <p>History and memory may contain private text. The agent starts with read-only access. Grant folder access on the new machine.</p>}
        {!finished && (from.blocker || (!returned && to.blocker)) && <p role="alert">{from.blocker || to.blocker}</p>}
        {verified && <button type="button" disabled={busy} onClick={() => void openCurrent({hostId: route.destinationHostId, assistantId: from.targetId!})}>Open agent on {move.destinationName}</button>}
        {verified && props.selected && <button type="button" disabled={busy} onClick={() => props.chooseAgain({hostId: route.destinationHostId, assistantId: from.targetId!})}>Choose another location</button>}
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
        {(finished || (!props.selected && from.approval.phase === "restored")) && <button type="button" className="agent-move-primary" disabled={busy} onClick={() => void openCurrent({hostId: route.sourceHostId, assistantId: route.sourceAssistantId})}>{route.controller ? "Open agent on " + move.sourceName : "Open agent here"}</button>}
        {props.selected && !locked && !staged && from.approval.phase !== "offered" &&
          <button type="button" disabled={busy} onClick={() => props.chooseAgain()}>Choose another location</button>}
        {actions.length > 0 && !job && <>
          {active && <p>Deck will verify chat and memory on {sourceLabel} before stopping the agent on {move.destinationName}.</p>}
          <label><input type="checkbox" checked={confirmed} disabled={busy} onChange={e => setConfirmed(e.currentTarget.checked)}/>
            {active ? " Move my agent back to " + sourceLabel + " with its latest chat and memory." :
              actions.includes("restore") ? " I reviewed the return and want to restore the original." :
              props.selected && actions.some(s => ["offer", "stage", "freeze", "activate"].includes(s))
                ? ` Share this history with ${move.destinationName}, make the original read-only and start the agent there.`
                : " I reviewed both machines and the access changes for this step."}</label>
          <div>{actions.map(step => <button type="button" key={step} className={step === "discard" || (step === "release" && staged) ? "" : "agent-move-primary"}
            disabled={busy || (!(step === "discard" || (step === "release" && staged)) && (!confirmed || limit))} onClick={() => void run(step)}>
            {actionLabel(step)}
          </button>)}</div>
        </>}
      </>}
      {problem && <p role="alert">{problem} An interrupted move stays at its last saved step. Check both machines to continue.</p>}
      {problem && cancelTarget && <>
        <p>The source is still writable. A partial copy may remain on the other machine, but it can’t run.</p>
        <button type="button" disabled={busy} onClick={() => void keepHere()}>{props.selected?.controller ? "Stop move and keep agent on source" : "Stop move and keep agent here"}</button>
      </>}
      {busy ? <p role="status">{progress ? progressLabel[progress] : "Checking the move"}…</p>
        : !finished && <button type="button" className="agent-move-check" onClick={() => void run()}>Check both machines</button>}
      {problem && props.selected && <button type="button" disabled={busy} onClick={props.manage}>Manage machines</button>}
    </section>;
}
