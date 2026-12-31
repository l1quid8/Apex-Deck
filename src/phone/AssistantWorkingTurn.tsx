import type { CSSProperties } from 'react';
import { AssistantWorkspaceAvatar, workspaceAvatarLook } from '../AssistantWorkspaceAvatar';
import type { Backend } from '../backend';
import type { PersonalLane, PersonalAssistantRecord } from '../personalAssistant';
import { ParticleActivity } from '../ParticleActivity';
import type { ThinkingIndicator } from '../thinkingMotion';

export function AssistantWorkingTurn({ lane, backend, event, busy, thinkingIndicator, onStop }: {
  lane: PersonalLane; backend?: Backend; event: NonNullable<PersonalAssistantRecord['events']>[number];
  thinkingIndicator: ThinkingIndicator; busy: boolean; onStop?: () => void;
}) {
  const { ref, look } = workspaceAvatarLook(lane);
  const active = event.state === 'processing' && !lane.offline;
  return <section className="ph-msg ph-live" aria-busy="true">
    <div className="ph-by" style={{ '--agent-color': look.color } as CSSProperties}><AssistantWorkspaceAvatar lane={lane} backend={backend} working={active} /><span className="ph-by-text">{lane.name}</span></div>
    <div className="ph-working">
      <div className="ph-grow">
        {active ? <ParticleActivity runKey={`assistant:${ref.hostId}:${ref.assistantId}:${event.id}`} prefs={thinkingIndicator} status="Thinking" />
          : <span role="status">{lane.offline ? 'Waiting for connection' : 'Waiting for a reply…'}</span>}
      </div>
      {onStop && <button type="button" className="ph-stop" aria-label={`Stop ${lane.name}`} disabled={busy || lane.offline} onClick={onStop}>Stop</button>}
    </div>
  </section>;
}
