import { useEffect, useId, useState, type CSSProperties } from 'react';
import { Avatar } from '../Avatar';
import { assistantAppearance } from '../assistantIdentity';
import { elapsed } from '../composerStatus';
import type { PersonalLane, PersonalAssistantRecord } from '../personalAssistant';
import { PhoneActivitySteps, PhoneWorkingTurn } from './PhoneWorkingTurn';
import { MAX_STEPS } from '../phoneWorking';
import type { Backend } from '../backend';

export function AssistantWorkingTurn({ lane, event, queued, busy, onStop, subscribe }: {
  lane: PersonalLane; event: NonNullable<PersonalAssistantRecord['events']>[number];
  queued: number; busy: boolean; onStop?: () => void;
  subscribe?: Backend["onAssistantStream"];
}) {
  const [open, setOpen] = useState(false);
  const [now, setNow] = useState(Date.now);
  const progressId = useId();
  const owner = lane.assistant?.id;
  const [steps, setSteps] = useState<string[]>([]);
  useEffect(() => {
    setSteps([]);
    if (!subscribe || !owner || lane.offline) return;
    let live = true;
    const listening = subscribe(update => {
      const label = update.text;
      if (!live || update.assistantId !== owner || update.eventId !== event.id || update.kind !== 'work' || !label) return;
      setSteps(current => current.at(-1) === label ? current : [...current, label].slice(-MAX_STEPS));
    });
    return () => {
      live = false;
      void listening.then(stop => stop(), () => {});
    };
  }, [subscribe, owner, event.id, lane.offline]);
  useEffect(() => {
    if (lane.offline || event.receivedAt === undefined) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [lane.offline, event.receivedAt]);
  const ref = lane.ref ?? { hostId: lane.assistant!.hostId, assistantId: lane.assistant!.id };
  const look = assistantAppearance(ref, lane.assistant?.look);
  const active = event.state === 'processing' && !lane.offline;
  const doing = lane.offline ? 'Waiting for connection' : active ? `${lane.name} is working…` : `${lane.name} is waiting…`;
  return <PhoneWorkingTurn name={lane.name} doing={doing} open={open} progressId={progressId}
    stepCount={active ? steps.length : 0} onToggle={() => setOpen(!open)} asking={!active} onStop={onStop} stopDisabled={busy || lane.offline}
    time={!lane.offline && event.receivedAt !== undefined ? elapsed(Math.max(0, now - event.receivedAt)) : undefined}
    header={<div className="ph-by" style={{ '--agent-color': look.color } as CSSProperties}><Avatar seed={look.seed} color={look.color} size="sm" working={active} /><span>{lane.name}</span></div>}>
    {queued > 0 && <p className="ph-progress-none">{queued} queued</p>}
    {open && <div id={progressId} className="ph-progress">
      {active && steps.length > 0
        ? <PhoneActivitySteps name={lane.name} steps={steps} active />
        : <p className="ph-progress-none">{lane.offline ? `Reconnect to ${lane.hostName} to see ${lane.name}’s reply.` : active ? `${lane.name} is preparing a reply.` : 'Waiting for this message to be processed.'}</p>}
    </div>}
  </PhoneWorkingTurn>;
}
