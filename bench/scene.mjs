// Three busy chats in the real App, built for production, with a fake host.
export const ROOMS = ['a', 'b', 'c'];
export const reply = (i) => `## Step ${i}: the sync path

I looked at \`src/sync/engine.ts\` and \`crates/apex-host/src/host.rs\`. The retry **doubles** each time, which is why the second run felt slow.

- The queue drains one item at a time, so a slow item holds the rest back.
- \`flushPending()\` runs on every event, even when nothing changed.
- Two callers of [the docs](https://example.com/docs/${i}) disagree about who owns the lock.

\`\`\`ts
export function flush(items: Item[]) {
  for (const item of items) {
    if (!item.dirty) continue;
    write(item.path, item.body);
  }
}
\`\`\`

| Case | Before | After |
| --- | --- | --- |
| Small folder | 120 ms | 40 ms |
| Large folder | 2.4 s | 310 ms |

Next I will run the tests again and check the numbers for case ${i}.`;
export function transcript(count) {
  return Array.from({ length: count }, (_, seq) => seq % 2
    ? { seq, speaker: { kind: 'bot', id: 'bot' }, text: reply(seq), at: 1_760_000_000_000 + seq * 60_000 }
    : { seq, speaker: { kind: 'human' }, text: `Please look at case ${seq} and tell me what changed.`, at: 1_760_000_000_000 + seq * 60_000 });
}
/** Vite plugin: the App's own browser backend, with these rooms and an emit(). */
export function busyRooms(messages) {
  return { name: 'busy-rooms', enforce: 'pre', transform(code, id) {
    if (!id.replaceAll('\\', '/').endsWith('/src/backend.ts')) return;
    const at = 'Promise.resolve(demoBackend())';
    if (!code.includes(at)) throw new Error('getBackend changed');
    return code.replace(at, 'Promise.resolve(busyBackend(demoBackend()))') + `
const BUSY_TRANSCRIPT: any = ${JSON.stringify(transcript(messages))};
function busyBackend(backend: any): any {
  const listeners = new Set<any>();
  (window as any).emitRoom = (room: string, event: any) => listeners.forEach((cb) => cb(room, event));
  const bot = { id: 'bot', display_name: 'Builder', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['ok'] } };
  return { ...backend,
    roomState: async () => ({ snapshot: { participants: [bot], options: { policy: 'mention', max_bot_hops: 0 }, changes: [], transcript: BUSY_TRANSCRIPT }, active: [], approvals: [], questions: [], mounts: [] }),
    onRoomEvent: async (cb: any) => { listeners.add(cb); return () => listeners.delete(cb); } };
}
`;
  } };
}
export const session = { version: 1, workspaces: [{ id: 'w', name: 'Sample', path: '' }],
  panes: ROOMS.map((id) => ({ id, workspaceId: 'w', kind: 'chat', title: 'Thread ' + id })), profiles: [], profileRevision: 0,
  activeWorkspace: 'w', focusedPane: 'a', section: 'threads',
  arrangements: { ':threads': { mode: 'vertical', order: ROOMS, zoom: 1, focusShare: .58 } },
  rightPanel: { open: false, tabs: [], active: 'dashboard' }, canvasVersion: 1 };
