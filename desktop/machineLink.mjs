import { verifiedCalls } from './verifiedCalls.mjs';

export async function machineLink({ open, ownerId, timeoutMs = 12000, signal }) {
  const wire = await verifiedCalls({ open, hostId: ownerId, signal, timeoutMs, capability: 'alfred_machine_v2', paired: true });
  return {
    close: wire.close,
    selection: wire.supports('alfred_selection_v1'),
    get connected() { return wire.connected; },
    request: ({ assistantId, hostId, grantId }, request) => wire.call('personal_machine_service', { assistantId, hostId, grantId, request }),
  };
}
