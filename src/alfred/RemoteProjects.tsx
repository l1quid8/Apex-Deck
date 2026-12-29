import { useEffect, useMemo, useRef, useState } from 'react';
import { Folder as FolderOpen, X } from '../phone/icons';
import type { PersonalAssistantRecord, PersonalLane } from '../personalAssistant';
import { projectLinkLabel, type LocalProject, type ProjectChoice } from './projectLinks';
import './remote-projects.css';

export function RemoteProjects({ lane, assistant }: { lane: PersonalLane; assistant: PersonalAssistantRecord }) {
  const desktop = typeof window !== 'undefined' ? window.apexDeck?.projects : undefined;
  const ref = useMemo(() => ({ ownerId: assistant.hostId, assistantId: assistant.id, routeId: lane.routeHostId ?? '' }),
    [assistant.hostId, assistant.id, lane.routeHostId]);
  const grants = assistant.remoteProjects?.grants ?? [];
  const [open, setOpen] = useState(false);
  const [local, setLocal] = useState<LocalProject[]>([]);
  const [choices, setChoices] = useState<ProjectChoice[]>();
  const [choiceIndex, setChoiceIndex] = useState(0);
  const [allowEdits, setAllowEdits] = useState(false);
  const [useNotes, setUseNotes] = useState(false);
  const [disconnect, setDisconnect] = useState<{ id: string; revision: number }>();
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const sheet = useRef<HTMLDialogElement>(null);
  const refresh = useRef(0);
  const disabled = busy || lane.offline || assistant.paused === true || !lane.requestProject;
  const choice = choices?.[choiceIndex];

  useEffect(() => {
    if (!open) return;
    const dialog = sheet.current;
    if (dialog && !dialog.open) dialog.showModal();
    return () => { if (dialog?.open) dialog.close(); };
  }, [open]);
  useEffect(() => {
    if (!desktop || !open) return;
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
  }, [desktop, ref, open]);

  async function run(work: () => Promise<void>) {
    if (lock.current) return;
    lock.current = true;
    ++refresh.current;
    setBusy(true); setError(''); setNotice('');
    try { await work(); if (desktop) setLocal(await desktop.status(ref)); }
    catch (err) { setError(err instanceof Error ? err.message : String(err)); }
    finally { lock.current = false; setBusy(false); }
  }
  const remove = (id: string, expectedRevision: number) => run(async () => {
    if (busy || lane.offline || !lane.requestProject) throw new Error('Reconnect to the original assistant to continue.');
    await lane.requestProject(id, {kind:'disconnect', expectedRevision});
    setDisconnect(undefined);
    setNotice('Project disconnected. Work already in progress may continue on its computer.');
  });
  if (!desktop && !grants.length) return null;
  return <div className="arp">
    <button type="button" className="arp-open" aria-haspopup="dialog" onClick={() => setOpen(true)}>
      <FolderOpen size={15} aria-hidden="true" />Linked projects
    </button>
    {open && <dialog ref={sheet} aria-label="Linked projects" onCancel={event => { event.preventDefault(); setOpen(false); }}>
      <header><div><strong>Linked projects</strong><small>{lane.name} · {lane.hostName}</small></div>
        <button type="button" aria-label="Close linked projects" onClick={() => setOpen(false)}><X size={18} /></button></header>
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}
      {assistant.paused && <p>Resume {lane.name} to sync project work.</p>}
      {lane.offline && <p>Waiting for {lane.hostName} to reconnect.</p>}
      {desktop && local.map(row => <section key={row.grantId}>
        <strong>{row.project} · {row.worker}</strong>
        <small>{row.thread} · {projectLinkLabel(row.computer, row.grantId)} · {row.state === 'removing' ? 'Disconnecting' : row.isolated ? 'Isolated changes after review' : 'Read only'}</small>
        <div className="arp-row">
          {row.state !== 'removing' && <button type="button" disabled={busy} onClick={() => void run(async () => {
            await desktop.remove(ref, row.grantId); setNotice('Link removed. Work already in progress may continue on this computer.');
          })}>Remove link</button>}
        </div>
      </section>)}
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
                setChoices(undefined); setAllowEdits(false); setUseNotes(false); setNotice('Project linked. In chat, ask ' + choice.project + ' to check something for you.');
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
            <p>Disconnect this project from {lane.name}? Work already in progress may continue on the {row.computer}.</p>
            <div className="arp-row">
              <button type="button" disabled={busy || lane.offline} onClick={() => void remove(row.id, disconnect.revision)}>Disconnect</button>
              <button type="button" onClick={() => setDisconnect(undefined)}>Keep linked</button>
            </div>
          </> : <button type="button" disabled={busy || lane.offline} onClick={() => setDisconnect({ id: row.id, revision: assistant.revision })}>Disconnect…</button>}
        </section>)}
      </details>}
    </dialog>}
  </div>;
}
