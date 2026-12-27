import test from 'node:test';
import assert from 'node:assert/strict';
import { alfredComputers } from '../src/phone/alfredComputers.ts';

test('includes only the host machine when no other machines are linked to Alfred', () => {
  const computers = alfredComputers({
    paired: [
      { id: 'local', name: 'MacBook Pro', status: 'online', connectedHostId: 'mac-1' },
      { id: 'win', name: 'l1quid8', status: 'online', connectedHostId: 'win-1' },
      { id: 'backup', name: 'Backup Server', status: 'offline' },
    ],
    homeRouteId: 'local',
    assistantHostId: 'mac-1',
    linkedMachines: [],
  });

  assert.deepEqual(computers, [
    { id: 'local', name: 'MacBook Pro', status: 'online', isHost: true },
  ]);
});

test('matches linked machines to paired online or previously verified offline computers and keeps unpaired links', () => {
  const computers = alfredComputers({
    paired: [
      { id: 'vps', name: 'Cloud VPS', status: 'online', connectedHostId: 'vps-1' },
      { id: 'local', name: 'MacBook Pro', status: 'online', connectedHostId: 'mac-1' },
      { id: 'studio', name: 'Studio Mac', status: 'offline', knownHostId: 'studio-1' },
      { id: 'other', name: 'Unlinked PC', status: 'online', connectedHostId: 'other-1' },
    ],
    homeRouteId: 'vps',
    assistantHostId: 'vps-1',
    linkedMachines: [
      { hostId: 'mac-1', name: 'Mac' },
      { hostId: 'studio-1', name: 'Mac' },
      { hostId: 'remote-pc', name: 'Work PC' },
    ],
  });

  assert.deepEqual(computers, [
    { id: 'vps', name: 'Cloud VPS', status: 'online', isHost: true },
    { id: 'local', name: 'MacBook Pro', status: 'online' },
    { id: 'studio', name: 'Studio Mac', status: 'offline' },
    { id: 'linked:remote-pc', name: 'Work PC', status: 'linked' },
  ]);
});

test('never matches a stale knownHostId when that paired machine is connected as a different host', () => {
  const computers = alfredComputers({
    paired: [
      { id: 'vps', name: 'Cloud VPS', status: 'online', connectedHostId: 'vps-1' },
      { id: 'studio', name: 'Studio Mac', status: 'online', connectedHostId: 'new-studio-2', knownHostId: 'old-studio-1' },
    ],
    homeRouteId: 'vps',
    assistantHostId: 'vps-1',
    linkedMachines: [{ hostId: 'old-studio-1', name: 'Old Studio' }],
  });

  assert.deepEqual(computers, [
    { id: 'vps', name: 'Cloud VPS', status: 'online', isHost: true },
    { id: 'linked:old-studio-1', name: 'Old Studio', status: 'linked' },
  ]);
});

test('deduplicates linked machines and ignores the host machine if repeated in linkedMachines', () => {
  const computers = alfredComputers({
    paired: [{ id: 'local', name: 'MacBook Pro', status: 'online', connectedHostId: 'mac-1' }],
    homeRouteId: 'local',
    assistantHostId: 'mac-1',
    linkedMachines: [
      { hostId: 'mac-1', name: 'Duplicate Host' },
      { hostId: 'work-1', name: 'Work Mac' },
      { hostId: ' work-1 ', name: 'Work Mac Duplicate' },
      { hostId: '   ', name: 'Blank' },
    ],
  });

  assert.deepEqual(computers, [
    { id: 'local', name: 'MacBook Pro', status: 'online', isHost: true },
    { id: 'linked:work-1', name: 'Work Mac', status: 'linked' },
  ]);
});

test('falls back to assistant host metadata when homeRouteId is missing from paired links', () => {
  const computers = alfredComputers({
    paired: [{ id: 'other', name: 'Unlinked PC', status: 'online', connectedHostId: 'other-1' }],
    assistantHostId: 'vps-1',
    assistantHostName: 'Cloud VPS',
    assistantOffline: true,
    linkedMachines: [{ hostId: 'work-1', name: '' }],
  });

  assert.deepEqual(computers, [
    { id: 'host:vps-1', name: 'Cloud VPS', status: 'offline', isHost: true },
    { id: 'linked:work-1', name: 'work-1', status: 'linked' },
  ]);

  assert.deepEqual(alfredComputers({ paired: [] }), []);
});
