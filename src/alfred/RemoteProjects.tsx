import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Folder as FolderOpen, X } from '../phone/icons';
import type { PersonalAssistantRecord, PersonalLane } from '../personalAssistant';
import type { RemoteProjectAction, RemoteProjectControl, RemoteProjectMode } from '../generated/protocol';
import { activeJob, projectLinkLabel, projectResponse, projectSources, projectStage, type LinkedJob, type LocalProject, type ProjectChoice, type SharedProject } from './projectLinks';
import './remote-projects.css';

export type RenderProjectReview = (grant: SharedProject, job: LinkedJob) => ReactNode;
type Submit = (grantId: string, request: RemoteProjectAction) => Promise<void>;

function Job({ job, grant, busy, send, renderReview }: { renderReview?: RenderProjectReview; job: LinkedJob; grant?: SharedProject; busy: boolean; send: Submit }) {
  const [text, setText] = useState('');
  const [confirmCancel, setConfirmCancel] = useState(false);
  const status = job.snapshot;
  const response = projectResponse(status);
  const control = (control: RemoteProjectControl) => send(job.grantId, { kind: 'control', jobId: job.id, revision: job.revision, snapshot: status, control });
  return <section>
    <strong>{grant?.project ?? 'Previous project'} · {projectStage[status.state]}</strong>
    <small>{[grant?.worker, grant && projectLinkLabel(grant.computer, grant.id), job.mode === 'isolated' ? 'Isolated changes' : 'Read only'].filter(Boolean).join(' · ')}</small>
    {status.summary && <p className="arp-evidence">{status.summary}</p>}
    {status.state === 'review' && !job.pending && (grant && renderReview ? renderReview(grant, job) :
      <p>{renderReview ? 'Summary only. This project is no longer linked.'
        : 'Review the worker’s report here. Inspect the diff and apply changes in the original project.'}</p>)}
    {status.taskId && <details><summary>Job details</summary><p>Job {status.taskId} · revision {status.taskRevision}</p>
      {status.threadId && <p>Thread {status.threadId}</p>}{status.runId && <p>Run {status.runId}</p>}
    </details>}
    {job.pending && <p role="status">Response saved. Waiting for the original computer to confirm.</p>}
    {activeJob(job) && grant && <>
      {!job.pending && response && <label>{response.label}<textarea value={text} disabled={busy} rows={3} onChange={event => setText(event.target.value)} /></label>}
      {!job.pending && response && <small>{response.kind === 'followUp'
        ? 'On the project computer, confirm stopping the current turn, then review and send your follow-up.'
        : 'Confirm this response on the project computer before the worker receives it.'}</small>}
      {confirmCancel && job.pending && <small>Requesting cancellation replaces the pending response. It won’t undo work already started.</small>}
      <div className="arp-row">
        {!job.pending && response && <button type="button" className="primary" disabled={busy || !text.trim()} onClick={() => void control({ kind: response.kind, text: text.trim() })}>{response.label}</button>}
        {confirmCancel ? <>
          <button type="button" disabled={busy} onClick={() => void control({ kind: 'cancel' })}>Request cancellation</button>
          <button type="button" disabled={busy} onClick={() => setConfirmCancel(false)}>Keep working</button>
        </> : <button type="button" disabled={busy} onClick={() => setConfirmCancel(true)}>Cancel job…</button>}
      </div>
    </>}
  </section>;
}

export function RemoteProjects({ lane, assistant, phone, renderReview }: { renderReview?: RenderProjectReview; lane: PersonalLane; assistant: PersonalAssistantRecord; phone: boolean }) {
  const desktop = !phone && typeof window !== 'undefined' ? window.apexDeck?.projects : undefined;
  const ref = useMemo(() => ({ ownerId: assistant.hostId, assistantId: assistant.id, routeId: lane.routeHostId ?? '' }),
    [assistant.hostId, assistant.id, lane.routeHostId]);
  const grants = assistant.remoteProjects?.grants ?? [];
  const jobs = assistant.remoteProjects?.jobs ?? [];
  const active = jobs.filter(activeJob);
  const review = phone ? renderReview ?? (() => <p>Summary only. Reconnect to review this run.</p>) : undefined;
  const [open, setOpen] = useState(false);
  const [local, setLocal] = useState<LocalProject[]>([]);
  const [choices, setChoices] = useState<ProjectChoice[]>();
  const [choiceIndex, setChoiceIndex] = useState(0);
  const [allowEdits, setAllowEdits] = useState(false);
  const [useNotes, setUseNotes] = useState(false);
  const [disconnect, setDisconnect] = useState<{ id: string; revision: number }>();
  const [target, setTarget] = useState('');
  const [source, setSource] = useState('');
  const [quotes, setQuotes] = useState<string[]>([]);
  const [mode, setMode] = useState<RemoteProjectMode>('readOnly');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const sheet = useRef<HTMLDialogElement>(null);
  const refresh = useRef(0);
  const disabled = busy || lane.offline || assistant.paused === true || !lane.requestProject;
  const grant = grants.find(g => g.id === target);
  const { requests, messages } = useMemo(() => projectSources(assistant), [assistant]);
  const original = requests.find(m => m.id === source);
  const choice = choices?.[choiceIndex];
  const available = grants.filter(g => !active.some(j => j.grantId === g.id));
  const waiting = active.find(j => j.pending || j.snapshot.state === 'question' || j.snapshot.state === 'review') ?? active[0];
  const label = waiting ? (waiting.pending ? 'Review project response' : projectStage[waiting.snapshot.state]) : 'Project work';
  const localReview = local.find(v => !!v.review);

  useEffect(() => {
    if (!open) return;
    const dialog = sheet.current;
    if (dialog && !dialog.open) dialog.showModal();
    return () => { if (dialog?.open) dialog.close(); };
  }, [open]);
  useEffect(() => {
    if (!desktop || (!open && !active.length)) return;
    async function read() {
      const stamp = ++refresh.current;
      try {
        const links = await desktop!.status(ref);
        if (stamp === refresh.current) setLocal(links);
      } catch (err) { if (open && stamp === refresh.current) setError(String(err)); }
    }
    void read();
    const timer = setInterval(() => void read(), 4000);
    return () => { ++refresh.current; clearInterval(timer); };
  }, [desktop, ref, open, active.length]);

  async function run(work: () => Promise<void>) {
    if (lock.current) return;
    lock.current = true;
    ++refresh.current;
    setBusy(true); setError(''); setNotice('');
    try { await work(); if (desktop) setLocal(await desktop.status(ref)); }
    catch (err) { setError(err instanceof Error ? err.message : String(err)); }
    finally { lock.current = false; setBusy(false); }
  }
  const send: Submit = (id, request) => run(async () => {
    if (busy || lane.offline || !lane.requestProject || (disabled && request.kind !== 'disconnect')) throw new Error('Reconnect to the original assistant to continue.');
    await lane.requestProject(id, request);
    if (request.kind === 'disconnect') {
      setDisconnect(undefined);
      setNotice('Project disconnected. The original computer may still be running a job.');
    } else if (request.kind === 'queue') {
      setSource(''); setTarget(''); setQuotes([]); setMode('readOnly');
      setNotice('Request saved. Check the proposal on the project computer before work starts.');
    } else setNotice('Response saved. The project computer will confirm the outcome.');
  });
  if (!desktop && !grants.length && !jobs.length) return null;
  return <div className="arp">
    <button type="button" className="arp-open" aria-haspopup="dialog" onClick={() => setOpen(true)}>
      <FolderOpen size={15} aria-hidden="true" />{localReview?.review ?? label}{active.length > 1 && ' · ' + active.length}
    </button>
    {open && <dialog ref={sheet} aria-label="Project work" onCancel={event => { event.preventDefault(); setOpen(false); }}>
      <header><div><strong>Project work</strong><small>{lane.name} · {lane.hostName}</small></div>
        <button type="button" aria-label="Close project work" onClick={() => setOpen(false)}><X size={18} /></button></header>
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {assistant.paused && <p>Resume {lane.name} to sync project work.</p>}
      {lane.offline && <p>Waiting for {lane.hostName} to reconnect.</p>}
      {desktop && local.map(row => <section key={row.grantId}>
        <strong>{row.project} · {row.worker}</strong>
        <small>{row.thread} · {projectLinkLabel(row.computer, row.grantId)} · {row.state === 'removing' ? 'Stopped here. Waiting for the host to remove the link.' : row.state === 'idle' ? 'Linked on this computer' : row.state}</small>
        {row.summary && <p>{row.summary}</p>}
        {row.text && <p className="arp-evidence">{row.text}</p>}
        <div className="arp-row">
          {row.review && <button type="button" className="primary" disabled={disabled} onClick={() => void run(() => desktop.review(ref, row.grantId))}>Review on this computer</button>}
          {row.state !== 'removing' && <button type="button" disabled={busy} onClick={() => void run(async () => {
            await desktop.remove(ref, row.grantId); setNotice('Link stopped here. Check the original project for any jobs already running.');
          })}>Remove link</button>}
        </div>
      </section>)}
      {active.map(job => <Job key={job.id + ':' + job.revision} renderReview={review} job={job} grant={grants.find(g => g.id === job.grantId)} busy={disabled} send={send} />)}
      {!!available.length && <section>
        <strong>Request a project job</strong>
        <label>Project and worker<select disabled={disabled} value={target} onChange={e => { setTarget(e.target.value); setMode('readOnly'); }}>
          <option value="">Choose a linked project</option>
          {available.map(g => <option key={g.id} value={g.id}>{g.project} · {g.worker} · {projectLinkLabel(g.computer, g.id)}</option>)}
        </select></label>
        {grant && <>
          <label>Your request<select disabled={disabled} value={source} onChange={e => { setSource(e.target.value); setQuotes([]); }}>
            <option value="">{requests.length ? 'Choose a finished chat message' : 'Send a message in chat first'}</option>
            {[...requests].reverse().map(m => <option key={m.id} value={m.id}>{m.text.slice(0, 90)}</option>)}
          </select></label>
          {original && <>
            <p className="arp-evidence">{original.text}</p>
            <details><summary>Include other messages ({quotes.length})</summary>
              {messages.filter(m => m.id !== source).reverse().map(m => <label className="arp-check" key={m.id}><input type="checkbox" disabled={disabled} checked={quotes.includes(m.id)}
                onChange={event => setQuotes(event.target.checked ? [...quotes, m.id] : quotes.filter(id => id !== m.id))}/><span>{m.role === 'human' ? 'You' : lane.name} · {m.text}</span></label>)}
            </details>
            {grant.isolated && <label>Access<select value={mode} disabled={disabled} onChange={e => setMode(e.target.value === 'isolated' ? 'isolated' : 'readOnly')}>
              <option value="readOnly">Read only</option><option value="isolated">Isolated changes</option>
            </select></label>}
            <small>{mode === 'readOnly' ? 'Read only.' : 'Changes stay in a separate checkout.'} Sends the selected text to the {grant.computer}. Attachments stay on {lane.hostName}. Approve the proposal on the {grant.computer} before work starts.</small>
            <button type="button" disabled={disabled || !available.includes(grant)} className="primary" onClick={() =>
              void send(grant.id, { kind: 'queue', eventId: original.eventId, messageId: original.id, mode, context: quotes })}>Request work on {grant.computer}</button>
          </>}
        </>}
      </section>}
      {desktop && <section>
        {choices === undefined ? <button type="button" disabled={disabled} onClick={() => void run(async () => {
          setChoiceIndex(0); setChoices(await desktop.choices(ref));
        })}>Link a project on this computer</button> : <>
          {choices.length ? <>
            <label>Local project, chat and worker<select value={choiceIndex} disabled={busy} onChange={e => { setChoiceIndex(Number(e.target.value)); setAllowEdits(false); setUseNotes(false); }}>
              {choices.map((v, i) => <option key={i} value={i}>{v.project} · {v.thread} · {v.worker}</option>)}
            </select></label>
            <label className="arp-check"><input type="checkbox" checked={allowEdits} onChange={e => setAllowEdits(e.target.checked)} />Allow isolated changes after review</label>
            <label className="arp-check"><input type="checkbox" checked={useNotes} onChange={e => setUseNotes(e.target.checked)} />Include the project’s decisions and preferences for the local worker</label>
            <button type="button" disabled={disabled || !choice} className="primary" onClick={() => void run(async () => {
              if (choice && await desktop.link(ref, choice, { isolated: allowEdits, useNotes })) {
                setChoices(undefined); setAllowEdits(false); setUseNotes(false); setNotice('Project linked. Pick a finished message to request work.');
              }
            })}>Review link</button>
          </> : <p>Connect a local project to ApexAgent and add a worker to a saved project chat first.</p>}
          <button type="button" disabled={busy} onClick={() => setChoices(undefined)}>Back</button>
        </>}
      </section>}
      {!!grants.length && <details><summary>Disconnect a project</summary>
        {grants.map(row => <section key={row.id}>
          <strong>{row.project} · {row.worker} · {projectLinkLabel(row.computer, row.id)}</strong>
          {disconnect?.id === row.id && disconnect.revision === assistant.revision ? <>
            <p>Disconnect this project from {lane.name}? Any job already started may still run on the {row.computer}. Check it there before starting again.</p>
            <div className="arp-row">
              <button type="button" disabled={busy || lane.offline} onClick={() => void send(row.id, { kind: 'disconnect', expectedRevision: disconnect.revision })}>Disconnect</button>
              <button type="button" onClick={() => setDisconnect(undefined)}>Keep linked</button>
            </div>
          </> : <button type="button" disabled={busy || lane.offline} onClick={() => setDisconnect({ id: row.id, revision: assistant.revision })}>Disconnect…</button>}
        </section>)}
      </details>}
      {jobs.some(j => !activeJob(j)) && <details><summary>Finished jobs</summary>
        {jobs.filter(j => !activeJob(j)).reverse().map(job => <Job key={job.id} job={job} grant={grants.find(g => g.id === job.grantId)} busy={disabled} send={send} />)}
      </details>}
    </dialog>}
  </div>;
}
