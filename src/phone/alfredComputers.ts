import type { LinkStatus, LinkView } from '../phoneRules.ts';

export type AlfredComputerStatus = LinkStatus | 'linked';

export type AlfredMenuComputer = {
  id: string;
  name: string;
  status: AlfredComputerStatus;
  isHost?: boolean;
};

export type PairedComputer = Pick<LinkView, 'id' | 'name' | 'status'> & {
  /** Verified daemon hostId while connected. */
  connectedHostId?: string;
  /** Last known daemon hostId from this session or saved hostIds, used only while disconnected. */
  knownHostId?: string;
};

export type LinkedAssistantMachine = {
  hostId: string;
  name: string;
};

/**
 * Only the machines an assistant can actually use: the host it runs on plus
 * any machines explicitly linked in `assistant.machines`. Unlinked paired
 * computers on the phone are excluded.
 */
export function alfredComputers({
  paired,
  homeRouteId,
  assistantHostId,
  assistantHostName,
  assistantOffline,
  linkedMachines,
}: {
  paired: readonly PairedComputer[];
  homeRouteId?: string;
  assistantHostId?: string;
  assistantHostName?: string;
  assistantOffline?: boolean;
  linkedMachines?: readonly LinkedAssistantMachine[];
}): AlfredMenuComputer[] {
  const computers: AlfredMenuComputer[] = [];
  const usedRouteIds = new Set<string>();
  const seenHostIds = new Set<string>();
  const hostId = assistantHostId?.trim() || undefined;

  if (hostId) seenHostIds.add(hostId);

  const matchPaired = (targetHostId: string): PairedComputer | undefined =>
    paired.find(computer => !usedRouteIds.has(computer.id) && computer.connectedHostId === targetHostId)
    ?? paired.find(computer => !usedRouteIds.has(computer.id) && !computer.connectedHostId && computer.knownHostId === targetHostId);

  const hostLink = (homeRouteId ? paired.find(computer => computer.id === homeRouteId) : undefined)
    ?? (hostId ? matchPaired(hostId) : undefined);

  if (hostLink) {
    usedRouteIds.add(hostLink.id);
    if (hostLink.connectedHostId) seenHostIds.add(hostLink.connectedHostId);
    computers.push({ id: hostLink.id, name: hostLink.name, status: hostLink.status, isHost: true });
  } else if (hostId && assistantHostName?.trim()) {
    computers.push({
      id: homeRouteId ?? `host:${hostId}`,
      name: assistantHostName.trim(),
      status: assistantOffline ? 'offline' : 'online',
      isHost: true,
    });
  }

  for (const machine of linkedMachines ?? []) {
    const linkedHostId = machine.hostId.trim();
    if (!linkedHostId || seenHostIds.has(linkedHostId)) continue;
    seenHostIds.add(linkedHostId);
    const matched = matchPaired(linkedHostId);
    if (matched) {
      usedRouteIds.add(matched.id);
      computers.push({ id: matched.id, name: matched.name, status: matched.status });
    } else {
      computers.push({ id: `linked:${linkedHostId}`, name: machine.name.trim() || linkedHostId, status: 'linked' });
    }
  }

  return computers;
}
