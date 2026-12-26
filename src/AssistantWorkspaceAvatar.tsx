import { useMemo } from 'react';
import { Avatar } from './Avatar';
import { createAssistantAvatarApi } from './assistantAvatar';
import { assistantAppearance } from './assistantIdentity';
import type { Backend } from './backend';
import type { PersonalLane } from './personalAssistant';

export function workspaceAvatarLook(lane: PersonalLane) {
  const ref = lane.ref ?? { hostId: lane.assistant?.hostId ?? lane.hostName, assistantId: lane.assistant?.id ?? lane.name };
  return { ref, look: assistantAppearance(ref, lane.assistant?.look) };
}

export function AssistantWorkspaceAvatar({ lane, backend, size = 'sm', working = false }: {
  lane: PersonalLane; backend?: Backend; size?: 'sm' | 'md'; working?: boolean;
}) {
  const { ref, look } = workspaceAvatarLook(lane);
  const api = useMemo(() => backend ? createAssistantAvatarApi(backend) : undefined, [backend]);
  return <Avatar seed={look.seed} color={look.color} image={look.kind === 'image' ? look.image : undefined}
    assistant={ref} avatarApi={api} size={size} working={working} />;
}
