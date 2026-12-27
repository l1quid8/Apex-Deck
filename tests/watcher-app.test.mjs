import test from 'node:test';
import assert from 'node:assert/strict';
import { withAppearanceApp } from './helpers/appearance-app.mjs';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

const watcherDesktopHost = {
  name: 'watcher-desktop-host',
  enforce: 'pre',
  transform(code, id) {
    if (!id.endsWith('/src/App.tsx')) return;
    const next = code.replace('import { getBackend, type Backend', 'import { getBackend as demoBackend, type Backend');
    assert.notEqual(next, code);
    return next + `
const bgByRoom: Record<string, any[]> = {
  'closed-thread': [{ id: 'cw-closed', bot: 'ada', command: 'npm run build', startedMs: Date.now() - 45_000, status: 'running' }],
};
const bgListeners = new Set<any>();
const stopCalls: any[] = [];
const holdCalls: any[] = [];
Object.assign(window, {
  bgByRoom,
  stopCalls,
  holdCalls,
  setBg(room: string, commands: any[]) {
    if (commands.length) bgByRoom[room] = commands;
    else delete bgByRoom[room];
    const now = Date.now();
    for (const cb of bgListeners) cb(room, commands, now);
  },
});
async function getBackend() {
  const base: any = await demoBackend();
  const baseRoomStop = base.roomStop.bind(base);
  return Object.assign(base, {
    ...(base.roomState ? {
      roomState: async (room: string) => ({
        ...(await base.roomState(room)),
        backgroundCommands: bgByRoom[room] ?? [],
        hostNow: Date.now(),
      }),
    } : {}),
    roomBackgroundCommandsList: async () => ({ commands: { ...bgByRoom }, hostNow: Date.now() }),
    onRoomBackgroundCommandsChanged: async (cb: any) => {
      bgListeners.add(cb);
      return () => bgListeners.delete(cb);
    },
    roomStop: async (room: string, participant?: string) => {
      stopCalls.push({ room, participant });
      (window as any).setBg(room, (bgByRoom[room] ?? []).filter((c: any) => participant && c.bot !== participant));
      return baseRoomStop(room, participant);
    },
    roomHoldPause: async (room: string, participant: string) => {
      holdCalls.push({ room, participant });
      return { pauseId: 'unexpected' };
    },
  });
}
`;
  },
};

test('desktop: background watchers light up open and closed threads, ignore Esc, and stop via roomStop', { timeout: 150000 }, async () => {
  await withAppearanceApp('watcher-desktop', String.raw`
    const session = {
      version: 1,
      workspaces: [{ id: 'w', name: 'Sample', path: '' }],
      panes: [
        { id: 'open-thread', workspaceId: 'w', kind: 'chat', title: 'Open watcher', sample: true },
        { id: 'closed-thread', workspaceId: 'w', kind: 'chat', title: 'Closed watcher', sample: true, closed: true },
      ],
      profiles: [],
      profileRevision: 0,
      activeWorkspace: 'w',
      focusedPane: 'open-thread',
      section: 'threads',
      arrangements: { ':threads': { mode: 'grid', order: ['open-thread'], zoom: 1, focusShare: 0.58 } },
      rightPanel: { open: false, tabs: [], active: 'dashboard' },
      canvasVersion: 1,
    };
    await win.loadURL(new URL('/branding/mark.svg', win.webContents.getURL()).href);
    await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",' + JSON.stringify(JSON.stringify(session)) + ')');
    await load();

    // Closed thread lights up in the sidebar from roomBackgroundCommandsList even without ChatPane mounted.
    await until('!!document.querySelector("[data-pane-row=closed-thread] .dot.working")', 'closed thread dot working');
    assert.equal(await run('!!document.querySelector("[data-pane-row=open-thread] .dot.working")'), false);

    // Emit a live background command on the open thread.
    await run('window.setBg("open-thread", [{ id: "cw-open", bot: "ada", command: "cargo test --workspace", startedMs: Date.now() - 134000, status: "running" }])');
    await until('!!document.querySelector("[data-pane-row=open-thread] .dot.working")', 'open thread dot working');
    await until('document.querySelector("[data-pane-id=open-thread] .pane-head")?.textContent.includes("Watching: cargo test --workspace")', 'pane head watching status');
    await until('document.querySelector("[data-pane-id=open-thread] .working-line")?.textContent.includes("Watching: cargo test --workspace")', 'in-thread working-line');

    // Composer stays in normal message mode (not queued) and Escape leaves the watcher running.
    const placeholder = await run('document.querySelector(".composer-dock textarea")?.getAttribute("placeholder") ?? ""');
    assert.ok(!/Queue/i.test(placeholder), 'composer should not switch to queue mode: ' + placeholder);
    await run('const ta = document.querySelector(".composer-dock textarea"); ta.focus(); ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));');
    await sleep(150);
    assert.deepEqual(await run('window.stopCalls'), [], 'Escape must not cancel a background watcher');
    assert.equal(await run('!!document.querySelector("[data-pane-id=open-thread] .working-line")'), true);

    // Clicking the inline Stop button calls roomStop directly (not roomHoldPause) and clears the indicators.
    await run('document.querySelector("[data-pane-id=open-thread] .working-line .bubble-stop").click()');
    await until('!document.querySelector("[data-pane-id=open-thread] .working-line")', 'working-line cleared');
    await until('!document.querySelector("[data-pane-row=open-thread] .dot.working")', 'sidebar dot cleared');
    assert.deepEqual(await run('window.stopCalls'), [{ room: 'open-thread', participant: 'ada' }]);
    assert.deepEqual(await run('window.holdCalls'), []);
  `, { plugins: [watcherDesktopHost] });
});

const claude = {
  id: 'claude',
  display_name: 'Claude',
  persona: '',
  backend: { kind: 'agent', tool: 'claude', model: 'opus' },
  appearance: { seed: 'claude', color: '#80ceca' },
  access: 'full',
};

const phoneMachine = {
  capabilities: ['keep_default_v1', 'participant_holds_v1'],
  session: {
    version: 1,
    workspaces: [{ id: 'w', name: 'Sample', path: '/sample' }],
    panes: [{ id: 'room', workspaceId: 'w', kind: 'chat', title: 'Watcher thread' }],
    profiles: [claude],
    profileRevision: 0,
  },
  rooms: {
    room: {
      participants: [claude],
      options: { policy: 'mention', max_bot_hops: 2 },
      transcript: [],
      pins: [],
      compaction: null,
      usage: {},
    },
  },
  bg: {
    room: [{ id: 'cw-1', bot: 'claude', command: 'cargo test --workspace', startedMs: Date.now() - 90_000, status: 'running' }],
  },
};

const phoneCommands = (host) => ({
  room_state: ({ id }) => ({
    snapshot: host.rooms[id],
    active: [],
    approvals: [],
    questions: [],
    plan: false,
    backgroundCommands: host.bg[id] ?? [],
    hostNow: Date.now(),
  }),
  room_background_commands_list: () => ({ commands: host.bg, hostNow: Date.now() }),
  room_stop: ({ id, participant }) => {
    host.calls.push(['room_stop', id, participant]);
    host.bg[id] = (host.bg[id] ?? []).filter((cmd) => participant && cmd.bot !== participant);
    host.emit('room-background-commands-changed', { room: id, commands: host.bg[id], hostNow: Date.now() });
    return null;
  },
  room_hold_pause: ({ id, participant }) => {
    host.calls.push(['room_hold_pause', id, participant]);
    return { pauseId: 'unexpected' };
  },
});

test('phone: ThreadList shows watching status and PhoneWorkingTurn stops via room_stop', { timeout: 150000 }, async () => {
  await withPhoneApp('watcher-phone', phoneMachine, phoneCommands, String.raw`
    // ThreadList shows "Claude is watching" with the mint working dot before opening the thread.
    await until('document.body.innerText.includes("Claude is watching")', 'Claude is watching in thread list');
    assert.equal(await run('!!document.querySelector(".ph-tl-dot.work")'), true);

    await open('Watcher thread');
    await until('document.querySelector(".ph-working")?.innerText.includes("Watching: cargo test --workspace")', 'PhoneWorkingTurn watching line');

    // Tapping Stop cancels via room_stop (not room_hold_pause) and clears the row.
    await run('document.querySelector(".ph-working .ph-stop").click()');
    await until('!document.querySelector(".ph-working")', 'PhoneWorkingTurn cleared after Stop');
    assert.deepEqual(await calls(), [['room_stop', 'room', 'claude']]);
  `);
});

test('phone: reconnect drops stale background watchers that finished while offline', { timeout: 150000 }, async () => {
  await withPhoneApp('watcher-phone-reconnect', phoneMachine, phoneCommands, String.raw`
    await until('document.body.innerText.includes("Claude is watching")', 'initial watching status');
    assert.equal(await run('!!document.querySelector(".ph-tl-dot.work")'), true);

    // Command finishes on the host while the phone is disconnected (no live event delivered).
    await run('delete window.host.bg.room; window.host.drop();');
    await until('document.body.innerText.includes("Offline") || document.body.innerText.includes("Paused")', 'phone noticed disconnect');

    // After automatic reconnect, room_background_commands_list returns empty and clears the stale watcher row.
    await until('!document.body.innerText.includes("Offline") && !document.body.innerText.includes("Paused")', 'phone reconnected');
    await until('!document.body.innerText.includes("Claude is watching") && !document.querySelector(".ph-tl-dot.work")', 'stale watcher cleared after reconnect');

    // Opening the thread confirms PhoneWorkingTurn is also gone.
    await open('Watcher thread');
    assert.equal(await run('!!document.querySelector(".ph-working")'), false);
  `);
});
