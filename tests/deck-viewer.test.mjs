import test from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { createDeckViewer } from '../desktop/deckViewer.mjs';
import { openDeckViewer } from '../src/phone/deckViewerSession.ts';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { openPhoneHost } from '../src/phoneBackend.ts';
import { phoneShell } from '../src/phoneShell.ts';

const flush = () => new Promise(resolve => setImmediate(resolve));

test('the phone advertises viewing only on a current paired full-access welcome', async t => {
  for (const [paired, tier, supported] of [[false, 'full', false], [true, 'read_only', false], [true, undefined, false], [true, 'full', true]]) {
    const machine = { id: 'local', name: 'Computer', kind: 'mac', ...(paired ? { transport: 'iroh', hostEndpointId: 'b'.repeat(64) } : { token: 'fixture' }) };
    let hello, line;
    const host = openPhoneHost(machine, async () => ({
      send(text) { hello = JSON.parse(text); },
      onLine(cb) { line = cb; }, onClose() {}, close() {},
    }), phoneShell({ machineName: machine.name }));
    t.after(() => host.close());
    const started = host.start();
    await flush();
    line(JSON.stringify({ id: hello.id, ok: { host_id: 'computer', boot_id: 'boot', protocol: 1, last_seq: 0, resumed: false,
      access: { tier }, capabilities: ['deck_viewer_v1'] } }));
    await started;
    assert.equal(host.supports('deck_viewer_v1'), supported);
    host.close();
    assert.equal(host.supports('deck_viewer_v1'), false);
  }
});

async function computer(t) {
  const state = {
    panel: { owner: 'assistant', view: 'chat', rect: { x: 240, y: 100, width: 560, height: 480 } },
    endpoint: 'a'.repeat(64), requests: [], actions: [], prompts: [], frames: [], captures: [],
    locked: false, choice: 1, closed: false, reports: [],
  };
  const image = {
    isEmpty: () => false, getSize: () => ({ width: 1800, height: 1600 }),
    resize({ width }) { assert.equal(width, 900); return this; },
    toJPEG: () => Buffer.from([255, 216, 255, 218, 255, 217]),
  };
  const web = Object.assign(new EventEmitter(), {
    isDestroyed: () => false,
    send(name, token, _label, action) {
      if (name === 'viewer:stopped') { state.stopped = true; return; }
      assert.equal(name, 'viewer:probe');
      if (action) state.actions.push(action);
      viewer.region({}, token, null);
      viewer.region(web, token - 1, null);
      viewer.region(web, token, state.panel);
    },
    async capturePage(rect) {
      state.captures.push(rect);
      await state.duringCapture?.();
      return image;
    },
  });
  const win = Object.assign(new EventEmitter(), {
    webContents: web, getContentSize: () => [1000, 800], isFocused: () => true, isVisible: () => true,
    isMinimized: () => false, isDestroyed: () => false,
  });
  const viewer = createDeckViewer({
    open: async ({ onLine, onClose }) => {
      state.drop = onClose;
      return {
        close() { state.closed = true; },
        send(line) {
          const { id, cmd, args } = JSON.parse(line);
          const answer = ok => onLine(JSON.stringify({ id, ok }));
          switch (cmd) {
            case 'hello': return answer({ protocol: 1, host_id: 'local' });
            case 'provenance_execute': return answer({ opened: true });
            case 'devices_list': return answer({ devices: [{ label: 'Synthetic phone', endpointId: state.endpoint }] });
            case 'deck_viewer_desktop': {
              const request = args.request;
              state.requests.push(request);
              if (request.kind === 'tick') return answer(state.status);
              if (request.kind === 'frame') state.frames.push(request);
              return answer({ accepted: true });
            }
            default: throw new Error(cmd);
          }
        },
      };
    },
    attest: async frame => {
      assert.equal(frame.cmd, 'deck_viewer_offer');
      return { cmd: 'provenance_execute', args: { receipt: 'fixture' } };
    },
    unlocked: () => !state.locked,
    now: () => state.time ?? 0,
    confirm: async (_win, options) => { state.prompts.push(options); return { response: state.choice }; },
    changed() {},
    report: (_win, message) => state.reports.push(message),
    schedule(fn) { state.next = fn; },
  });
  state.status = { state: 'offered' };
  await viewer.start(win);
  t.after(viewer.stop);
  const step = async (mode, rest = {}) => {
    state.status = { state: mode, endpoint: state.endpoint, frame: state.frames.length, ...rest };
    await state.next();
  };
  return { state, viewer, win, step };
}

test('desktop discloses no frame or control before the two distinct native prompts', async t => {
  const { state, step, viewer } = await computer(t);
  assert.equal(viewer.active(), true);
  await step('confirm');
  assert.equal(state.captures.length, 0);
  assert.match(state.prompts[0].message, /Synthetic phone/);
  assert.equal(state.prompts[0].defaultId, 0);
  await step('viewing', { capture: true });
  assert.deepEqual(state.captures, [state.panel.rect]);
  assert.deepEqual(state.frames, [{ kind: 'frame', frame: 1, jpeg: '/9j/2v/Z' }]);
  await step('controls');
  assert.equal(state.prompts.length, 2);
  assert.match(state.prompts[1].message, /60 seconds/);
  assert.equal(state.prompts[1].cancelId, 0);
  assert.deepEqual(state.actions, []);
  for (const prompt of state.prompts) assert.doesNotMatch(prompt.detail, /task/i);
  assert.match(state.prompts[1].detail, /scroll/);
  await step('viewing', { controls: true, action: 'tasks' });
  assert.deepEqual(state.actions, []);
  assert.equal(viewer.active(), true);
  await step('viewing', { controls: true, action: 'chat' });
  await step('viewing', { controls: true, action: 'scrollUp' });
  assert.deepEqual(state.actions, ['chat', 'scrollUp']);
  state.time = 60_001;
  await step('viewing', { controls: true, action: 'scrollDown' });
  assert.deepEqual(state.actions, ['chat', 'scrollUp']);
  assert.equal(viewer.active(), true);
  await step('viewing', { controls: true, action: 'type' });
  assert.deepEqual(state.actions, ['chat', 'scrollUp']);
  assert.equal(viewer.active(), false);
  assert.ok(state.prompts[0].signal.aborted);
  assert.ok(state.stopped && state.closed);
});

test('a denied view ends the link and denied navigation cannot be enabled remotely', async t => {
  for (const controls of [false, true]) {
    const { state, step, viewer } = await computer(t);
    state.choice = controls ? 1 : 0;
    await step('confirm');
    await step('viewing', { capture: true });
    if (controls) {
      state.choice = 0;
      await step('controls');
      await step('viewing', { controls: true, action: 'scrollDown' });
    }
    assert.equal(state.frames.length, controls ? 1 : 0);
    assert.equal(viewer.active(), false);
    assert.deepEqual(state.actions, []);
  }
});

test('a stale owner, local takeover, lock, blur or disconnect drops an in-flight capture', async t => {
  for (const end of ['owner', 'lock', 'keyboard', 'mouse', 'blur', 'drop']) {
    const { state, step, viewer, win } = await computer(t);
    await step('confirm');
    state.duringCapture = () => {
      if (end === 'lock') state.locked = true;
      if (end === 'owner') state.panel.owner = 'another transcript';
      if (end === 'keyboard') win.webContents.emit('before-input-event');
      if (end === 'blur') win.emit('blur');
      if (end === 'mouse') viewer.takeover(win.webContents);
      if (end === 'drop') state.drop();
    };
    await step('viewing', { capture: true });
    assert.equal(viewer.active(), false, end);
    assert.equal(state.frames.length, 0, end);
    assert.ok(state.stopped && state.closed, end);
  }
});

function phone(t, answer) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const connection = hostConnectionStore('local', 'Computer');
  connection.setStatus({ kind: 'connected', hostId: 'home' });
  const calls = [], shown = [], ends = [];
  const host = { connection, supports: feature => feature === 'deck_viewer_v1', backend: {
    async call(command, { expectedHostId, request }) {
      assert.equal(command, 'deck_viewer_phone');
      assert.equal(expectedHostId, 'home');
      calls.push(request);
      return answer(request);
    },
  } };
  const session = openDeckViewer(host, 'home', view => shown.push(view), reason => ends.push(reason));
  t.after(session.stop);
  return { connection, session, calls, shown, ends, advance: async ms => { await flush(); t.mock.timers.tick(ms); await flush(); } };
}

test('the phone binds controls to one delivered frame and never resends on a new connection', async t => {
  let controls = false;
  const { connection, session, calls, shown, ends, advance } = phone(t, request => {
    if (request.kind === 'ask') return { id: 'session' };
    if (request.kind === 'controls') controls = true;
    if (request.kind === 'poll') return { state: 'viewing', frame: controls ? 2 : 1, controls, jpeg: '/9j/2v/Z' };
    return { accepted: true };
  });
  await advance(500);
  session.act('chat');
  assert.deepEqual(calls.map(call => call.kind), ['ask', 'poll']);
  session.requestControls();
  await advance(250);
  session.act('scrollUp');
  session.act('scrollUp');
  assert.deepEqual(calls.at(-1), { kind: 'act', id: 'session', frame: 2, action: 'scrollUp' });
  assert.equal(calls.filter(c => c.kind === 'act').length, 1);
  assert.equal(shown.at(-1).frame, 0);
  connection.setStatus({ kind: 'connected', hostId: 'home' });
  assert.equal(ends.length, 1);
  await advance(20_000);
  assert.equal(calls.length, 5);
});

test('stopping before a delayed offer releases it without polling or joining', async t => {
  const pending = Promise.withResolvers();
  const { session, calls, shown, ends, advance } = phone(t, () => pending.promise);
  session.stop();
  pending.resolve({ id: 'late' });
  await advance(10_000);
  assert.deepEqual(calls, [{ kind: 'ask' }, { kind: 'stop', id: 'late' }]);
  assert.equal(shown.length, 1);
  assert.deepEqual(ends, ['']);
});

test('a tap arriving just after the navigation lease expires returns to viewing without replay', async t => {
  let controls = true;
  const { session, calls, shown, ends, advance } = phone(t, request => {
    if (request.kind === 'ask') return { id: 'session' };
    if (request.kind === 'act') {
      controls = false;
      return { accepted: false, reason: 'controls_required' };
    }
    return { state: 'viewing', frame: controls ? 3 : 4, controls, jpeg: '/9j/2v/Z' };
  });
  await advance(500);
  session.act('tasks');
  assert.equal(calls.some(c=>c.kind==='act'),false);
  session.act('scrollDown');
  await advance(250);
  assert.equal(shown.at(-1).frame, 4);
  assert.equal(shown.at(-1).controls, false);
  assert.equal(calls.filter(c => c.kind === 'act').length, 1);
  assert.deepEqual(ends, []);
});

test('unsupported navigation keeps the phone in viewing mode without replay', async t => {
  const { session, calls, shown, ends, advance } = phone(t, request => {
    if (request.kind === 'ask') return { id: 'session' };
    if (request.kind === 'act') return { accepted: false, reason: 'unsupported' };
    return { state: 'viewing', frame: 3, controls: true, jpeg: '/9j/2v/Z' };
  });
  await advance(500);
  session.act('scrollDown');
  await advance(250);
  assert.equal(shown.at(-1).controls, true);
  assert.equal(shown.at(-1).state, 'viewing');
  assert.equal(calls.filter(c => c.kind === 'act').length, 1);
  assert.deepEqual(ends, []);
});

test('a stalled phone poll clears the viewer and rejects a late frame', async t => {
  const pending = Promise.withResolvers();
  const { calls, shown, ends, advance } = phone(t, request => request.kind === 'ask' ? { id: 'test' } : pending.promise);
  await advance(500);
  await advance(7000);
  assert.match(ends[0], /stopped responding/);
  pending.resolve({ state: 'viewing', jpeg: '/9j/2v/Z' });
  await advance(1000);
  assert.equal(shown.some(view => view.jpeg), false);
  assert.equal(calls.at(-1).kind, 'stop');
});

test('the phone fetches a new frame after a stale action without repeating it', async t => {
  let frame = 8;
  const { session, calls, shown, ends, advance } = phone(t, request => {
    if (request.kind === 'ask') return { id: 'session' };
    if (request.kind === 'act') return { accepted: false, reason: 'frame_changed' };
    return { state: 'viewing', frame: ++frame, controls: true, jpeg: '/9j/2v/Z' };
  });
  await advance(500);
  session.act('scrollUp');
  await advance(250);
  assert.equal(shown.at(-1).frame, 10);
  assert.equal(calls.filter(c => c.kind === 'act').length, 1);
  assert.deepEqual(ends, []);
});
