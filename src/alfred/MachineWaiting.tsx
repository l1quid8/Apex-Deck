import { useRef, useState } from 'react';
import type { PersonalAssistantRecord, PersonalLane, PersonalTask } from '../personalAssistant.ts';
import { machinePresence, previewCopy } from '../machineFolder.ts';

type Machine = NonNullable<PersonalAssistantRecord['machines']>[number];

function WaitingStep({ lane, task, machine, revision }: { lane: PersonalLane; task: PersonalTask; machine: Machine; revision: number }) {
  const file = useRef<HTMLInputElement>(null);
  const pickedAt = useRef(0);
  const [preview, setPreview] = useState<{ text: string; revision: number }>();
  const [pending, setPending] = useState('');
  const [problem, setProblem] = useState('');
  const selection = task.operation?.tool === 'machine.selection';
  const off = !!pending || lane.offline || (!selection && !lane.copyMachineFile);
  const review = async (copy: File) => {
    setProblem('');
    setPending('Checking the copy…');
    try { setPreview({ text: await previewCopy(copy), revision: pickedAt.current }); }
    catch (error) { setProblem(error instanceof Error ? error.message : 'Couldn’t open that file.'); }
    finally { setPending(''); }
  };
  const apply = async (copy: boolean) => {
    if (off) return;
    setProblem('');
    setPending(copy ? 'Sending your copy…' : 'Cancelling…');
    try {
      if (copy) {
        if (!preview || !lane.copyMachineFile || preview.revision !== revision) throw new Error('The task changed. Review the copy again.');
        await lane.copyMachineFile(task.id, preview.revision, preview.text);
        setPreview(undefined);
        setPending('Copy received');
      } else await lane.cancel(task.id);
    } catch (error) {
      setPending('');
      setProblem(error instanceof Error ? error.message : 'Check the latest task before trying again.');
    }
  };
  return <article className="assistant-chat-message assistant apex-agent-personal" data-waiting-machine={task.id}>
    <strong>Waiting for your {machine.name}</strong> · {machinePresence(machine)}
    <p>{task.goal}</p>
    {selection && <p>Select text in TextEdit on your Mac and review it there. Only Send once shares the text.</p>}
    {pending && <p role="status">{pending}</p>}
    {problem && <p role="alert">{problem}</p>}
    {preview ? <>
      <p>Send only the text below to {lane.name} on {lane.hostName} for this read? It may be shared with its model.</p>
      <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', maxHeight: '12rem', overflow: 'auto' }}>{preview.text}</pre>
      {preview.revision !== revision && <p role="alert">Alfred changed. Choose the file again to review the current task.</p>}
      <div className="apex-agent-buttons">
        <button type="button" disabled={!!pending} onClick={() => setPreview(undefined)}>Discard</button>
        <button type="button" className="primary" disabled={off || !lane.copyMachineFile || preview.revision !== revision} onClick={() => void apply(true)}>Use this copy</button>
      </div>
    </> : <div className="apex-agent-buttons">
      <button type="button" disabled={off} onClick={() => void apply(false)}>{task.parent ? 'Cancel step' : 'Cancel task'}</button>
      {!selection && lane.copyMachineFile && !lane.assistant?.privacy.localOnly && <>
        <button type="button" disabled={off} onClick={() => { pickedAt.current = revision; file.current?.click(); }}>Attach a copy</button>
        <input hidden type="file" ref={file} accept=".txt,.md,.csv,.tsv" onChange={event => {
          const copy = event.currentTarget.files?.[0];
          event.currentTarget.value = '';
          if (copy) void review(copy);
        }} />
      </>}
    </div>}
  </article>;
}

export function MachineWaiting({ lane, visibleFrom }: { lane: PersonalLane; visibleFrom: number }) {
  const assistant = lane.assistant;
  if (!assistant?.machines?.length) return null;
  return <>{assistant.tasks.map(task => {
    const selection = task.operation?.tool === 'machine.selection';
    const waiting = task.status === 'waiting' && task.wait?.kind === 'machine' && task.wait.hostId === task.operation?.host;
    if (task.deletedAt != null || !(waiting || (selection && task.status === 'running')) ||
      !task.operation || (!selection && !['machine.read', 'machine.search'].includes(task.operation.tool)) ||
      (task.createdAt ?? task.updatedAt) <= visibleFrom) return null;
    const machine = assistant.machines?.find(m => m.hostId === task.operation?.host && m.service);
    if (!machine) return null;
    return <WaitingStep key={JSON.stringify([assistant.hostId, assistant.id, task.id, machine.hostId, task.decision?.paramsHash])}
      lane={lane} task={task} machine={machine} revision={assistant.revision} />;
  })}</>;
}
