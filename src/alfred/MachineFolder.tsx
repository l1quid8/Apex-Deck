import { useEffect, useRef, useState } from 'react';
import { LOCAL_HOST_REFERENCE } from '../hostFacts.ts';
import type { MachineStatus, MachineTarget } from '../machineFolder.ts';

const labels = {
  reviewing: 'Review your TextEdit selection on this Mac',
  running: 'Running', connecting: 'Connecting…', disconnected: 'Disconnected', blocked: 'Paused by the assistant',
  stopped: 'Stopped', removing: 'Access removed here. Waiting for the host.', other: 'Another Alfred has this computer’s folder grant.',
  locked: 'Locked', asleep: 'Asleep', off: 'Off',
  unreadable: 'The saved folder permission cannot be read. Sharing is off.',
};

export function MachineFolder({ target, name, offline }: { target: MachineTarget; name: string; offline: boolean }) {
  const api = typeof window !== 'undefined' ? window.apexDeck?.machine : undefined;
  const { ownerId, assistantId, routeId, hostId } = target.ref;
  const [status, setStatus] = useState<MachineStatus | null>();
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);
  const ticket = useRef(0);
  useEffect(() => {
    if (!api || busy) return;
    const check = () => {
      const id = ++ticket.current;
      void api.status({ ownerId, assistantId, routeId, hostId }).then(value => {
        if (ticket.current === id) setStatus(value);
      }, () => { if (ticket.current === id) setStatus(null); });
    };
    check();
    const timer = setInterval(check, 5000);
    return () => { ++ticket.current; clearInterval(timer); };
  }, [api, ownerId, assistantId, routeId, hostId, busy]);
  const change = async (action: 'start' | 'stop' | 'remove') => {
    if (busy || !api) return;
    ++ticket.current;
    setBusy(true);
    setProblem('');
    try { setStatus(await api[action](target.ref)); }
    catch (error) { setProblem(error instanceof Error ? error.message : 'Couldn’t change folder access.'); }
    finally { setBusy(false); }
  };
  const active = status && !['off', 'other', 'stopped', 'removing', 'unreadable'].includes(status.state);
  const stopped = status?.state === 'stopped';
  return <section className="al-group" aria-label="Folder access">
    <div className="settings-card al-card">
      <div className="settings-row al-row">
        <div className="settings-label"><strong>Search and read on {LOCAL_HOST_REFERENCE}</strong>
          <small role="status">{!api ? 'Update this copy of Deck.' : status ? labels[status.state]
            : status === null ? 'Unlock this computer and check the system menu.' : 'Checking the folder service…'}</small>
          {status?.folder && <small className="al-mac-path">{status.folder}</small>}
          {target.problem && <small>{target.problem}</small>}
        </div>
        {(stopped || status?.state === 'off') && <button className="al-button" type="button" disabled={busy || offline || !!target.problem}
          onClick={() => void change('start')}>{stopped ? 'Start' : 'Choose folder…'}</button>}
        {active && <button className="al-button" type="button" disabled={busy} onClick={() => void change('stop')}>Stop</button>}
        {(stopped || status?.state === 'unreadable') && <button className="al-button" type="button" disabled={busy} onClick={() => void change('remove')}>Remove access</button>}
      </div>
    </div>
    {problem && <p className="al-group-note" role="alert">{problem}</p>}
    {status?.textEdit && <p className="al-group-note">Select text in TextEdit and ask {name} about it. Review each excerpt on this Mac before sending.</p>}
    <p className="al-group-note">{name} can receive text excerpts from one folder. Close the window to keep sharing. Lock, sleep or quit Deck to pause.</p>
  </section>;
}
