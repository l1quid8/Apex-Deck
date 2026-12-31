import test from 'node:test';
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign } from 'node:crypto';
import { EventEmitter } from 'node:events';
import net from 'node:net';
import { setImmediate as flush } from 'node:timers/promises';
import { createAlfredEnrollment, enrollmentMenu, testAlfredEnrollment } from '../desktop/alfredEnrollment.mjs';
import { channel } from '../desktop/channel.mjs';
import { issue } from '../desktop/provenance.mjs';

const attemptId = '0123456789abcdef'.repeat(2);
const prompt = { audience: 'desktop', step: 'confirm', attemptId, phone: '4'.repeat(64),
  code: '010203', token: 'a'.repeat(32) };
const shown = { ...prompt, step: 'show-number', token: 'b'.repeat(32) };
const kinds = { alfred_state: 'alfred.state.v1', alfred_off: 'alfred.off.v1', alfred_answer: 'alfred.answered.v1' };

function fixture(platform = 'darwin') {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const raw = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  const dataDir = platform === 'win32' ? 'C:/installed' : '/installed';
  const uid = platform === 'win32' ? 0 : 501;
  const win = Object.assign(new EventEmitter(), {
    isDestroyed: () => false, isFocused: () => true, isVisible: () => true, isMinimized: () => false,
  });
  const f = {
    win, calls: [], sheets: [], reasons: [], time: 0, elapsed: 500, response: 1,
    begin: () => win.emit('sheet-begin'),
    sign(body) {
      const payload = JSON.stringify(body);
      return { payload, signature: sign(null, Buffer.from(payload), privateKey).toString('base64') };
    },
    state: { phase: 'pending', attemptId, prompt },
    mutations: () => f.calls.filter(request => request.op !== 'alfred_state'),
    open: () => testAlfredEnrollment(win, '/synthetic', f.native),
  };
  f.native = {
    platform, uid, now: () => f.time,
    app: Object.assign(new EventEmitter(), { isActive: () => true }),
    powerMonitor: Object.assign(new EventEmitter(), { getSystemIdleState: () => 'active' }),
    windowsIdentity: async () => ({ uid, dataDir, publicKey: raw.toString('base64') }),
    realpath: dir => { assert.equal(dir, '/synthetic'); return dataDir; },
    protectedPublicKey: () => raw,
    linuxIdentity: async () => ({ role: 'app', dataDir }),
    async issue(request, options) {
      const { op, nonce, ...fields } = request;
      assert.deepEqual(options, { platform, publicKey: raw });
      assert.equal(fields.dataDir, dataDir);
      assert.match(nonce, /^[a-f0-9]{32}$/);
      assert.ok(!f.calls.some(other => other.nonce === nonce));
      f.calls.push(request);
      const body = { domain: channel.DOMAIN, kind: kinds[op], uid, nonce, ...fields };
      if (op === 'alfred_state') {
        assert.deepEqual(fields, { dataDir });
        body.state = structuredClone(f.state);
      }
      f.beforeSign?.(body, op);
      return f.sign(body);
    },
    dialog: {
      async showMessageBox(parent, options) {
        assert.equal(parent, win);
        assert.equal(options.cancelId, 0);
        assert.equal(options.defaultId, 0);
        f.sheets.push(options);
        await Promise.resolve();
        if (platform === 'darwin') f.begin();
        f.time += f.elapsed;
        return f.click ? f.click(options) : { response: f.response };
      },
    },
    systemPreferences: {
      canPromptTouchID: () => true,
      async promptTouchID(reason) { f.reasons.push(reason); return f.touch?.(); },
    },
  };
  return f;
}

function menu(f, focused = () => f.win) {
  const notices = [];
  const [, item] = enrollmentMenu({
    focused, open: win => { assert.equal(win, f.win); return f.open(); },
    dialog: { showMessageBox: async (win, options) => { assert.equal(win, f.win); notices.push(options.message); } },
  });
  return { check: item.submenu[0].click, off: item.submenu[1].click, notices };
}

test('the native menu shows signed states without implying that a match grants access', async () => {
  const f = fixture();
  const actions = menu(f);
  for (const [phase, message] of [
    ['off', /off on this computer/], ['matched', /alone does not enable/],
    ['pending', /check is pending/], ['removalPending', /still needs to confirm removal/],
  ]) {
    f.state = { phase, attemptId, prompt: null };
    await actions.check();
    assert.match(actions.notices.pop(), message);
  }
  assert.deepEqual(f.mutations(), []);
  f.state = { phase: 'pending', attemptId, prompt };
  await actions.check();
  assert.match(actions.notices.pop(), /still needs to finish/);
  assert.deepEqual(f.mutations().map(r => r.action), ['yes']);
});

test('the menu requires a focused Deck window and checks it again after opening', async () => {
  const f = fixture();
  let focused;
  const actions = menu(f, () => focused);
  await actions.off();
  focused = f.win;
  const opening = actions.check();
  focused = undefined;
  await opening;
  assert.deepEqual([f.calls, actions.notices], [[], []]);
});

test('a menu Off supersedes a pending biometric decision across clicks and windows', async () => {
  for (const switchWindow of [false, true]) {
    const f = fixture();
    const other = fixture();
    let current = f, finish;
    const notices = [];
    const [, { submenu: [check, off] }] = enrollmentMenu({
      focused: () => current.win, open: () => current.open(),
      dialog: { showMessageBox: async (_parent, options) => notices.push(options.message) },
    });
    f.touch = () => new Promise(resolve => { finish = resolve; });
    const checking = check.click();
    await flush();
    assert.ok(finish);
    if (switchWindow) current = other;
    await check.click();
    await off.click();
    finish();
    await checking;
    assert.deepEqual([...f.mutations(), ...other.mutations()].map(r => r.op), ['alfred_off']);
    assert.equal(notices.length, 1);
    assert.match(notices[0], /Sharing is off here/);
  }
});

test('a menu failure never displays raw broker errors or reports successful removal', async () => {
  const f = fixture();
  f.native.issue = async () => { throw new Error('private diagnostic'); };
  const actions = menu(f);
  await actions.off();
  assert.match(actions.notices[0], /^Could not confirm/);
  assert.doesNotMatch(actions.notices[0], /private diagnostic/);
});

test('only the packaged main process can open the live adapter', async () => {
  await assert.rejects(createAlfredEnrollment({}, '/synthetic'), /installed/);
  const linux = fixture('linux');
  linux.native.linuxIdentity = async () => ({ role: null, dataDir: '/installed' });
  await assert.rejects(linux.open());
  assert.deepEqual(linux.calls, []);
  await assert.rejects(fixture('unknown').open(), /unavailable/);
});

test('native approval binds the displayed phone and number through Touch ID and the signed receipt', async () => {
  const f = fixture();
  const adapter = await f.open();
  assert.equal(await adapter.check(), 'queued');
  const [question] = f.sheets;
  assert.equal(question.message, 'Was that you?');
  assert.deepEqual(question.buttons, ['No', 'Yes, that was me']);
  assert.equal(f.reasons.length, 1);
  for (const text of [question.detail, f.reasons[0]]) {
    assert.ok(text.includes(prompt.code) && text.includes(prompt.phone));
    assert.match(text, /share your chat and let Alfred work on this Mac/);
  }
  assert.deepEqual(f.calls.map(r => r.op), ['alfred_state', 'alfred_state', 'alfred_state', 'alfred_answer']);
  const last = f.calls.at(-1);
  assert.deepEqual(last, { op: 'alfred_answer', dataDir: '/installed', nonce: last.nonce, prompt, action: 'yes' });
  for (const source of [f.win, f.native.app, f.native.powerMonitor]) assert.deepEqual(source.eventNames(), []);
});

test('Yes needs one sheet-begin and 500 ms after presentation, excluding time queued behind another modal', async () => {
  for (const begins of [0, 1, 2]) {
    const f = fixture();
    f.begin = () => {
      f.time += 5000;
      for (let i = 0; i < begins; i++) f.win.emit('sheet-begin');
    };
    f.elapsed = begins === 1 ? 499 : 500;
    await assert.rejects((await f.open()).check());
    assert.deepEqual(f.reasons, []);
    assert.deepEqual(f.mutations(), []);
    assert.deepEqual(f.win.eventNames(), []);
  }
});

test('a hidden, inactive or locked Mac cannot arm a newly presented sheet', async () => {
  for (const [source, method, value] of [
    ['win', 'isVisible', false], ['win', 'isMinimized', true], ['app', 'isActive', false],
    ['powerMonitor', 'getSystemIdleState', 'locked'], ['powerMonitor', 'getSystemIdleState', 'unknown'],
  ]) {
    const f = fixture();
    f.begin = () => {
      const target = source === 'win' ? f.win : f.native[source];
      const original = target[method];
      target[method] = () => value;
      f.win.emit('sheet-begin');
      target[method] = original;
    };
    await assert.rejects((await f.open()).check(), /changed/);
    assert.deepEqual(f.reasons, []);
    assert.deepEqual(f.mutations(), []);
  }
});

test('a transient interruption disarms the sheet even if focus has returned by the click', async () => {
  for (const [source, event, restore] of [
    ['win', 'blur', 'focus'], ['win', 'hide', 'show'], ['win', 'minimize', 'restore'],
    ['app', 'did-resign-active', 'did-become-active'], ['powerMonitor', 'suspend', 'resume'],
    ['powerMonitor', 'lock-screen', 'unlock-screen'],
    ['powerMonitor', 'user-did-resign-active', 'user-did-become-active'],
  ]) {
    const f = fixture();
    const emitter = source === 'win' ? f.win : f.native[source];
    f.click = () => {
      emitter.emit(event);
      emitter.emit(restore);
      return { response: 1 };
    };
    await assert.rejects((await f.open()).check(), /changed/, event);
    assert.deepEqual(f.reasons, [], event);
    assert.deepEqual(f.mutations(), [], event);
    assert.deepEqual(emitter.eventNames(), [], event);
  }
});

test('Touch ID can temporarily take focus, but lock, suspend, session change or a hidden window invalidates a late result', async () => {
  for (const event of ['lock-screen', 'suspend', 'user-did-resign-active', 'hide', 'minimize', null]) {
    const f = fixture();
    const touch = Promise.withResolvers();
    f.touch = () => touch.promise;
    const checking = (await f.open()).check();
    await flush();
    assert.equal(f.reasons.length, 1);
    f.win.emit('blur');
    f.native.app.emit('did-resign-active');
    if (event) (['hide', 'minimize'].includes(event) ? f.win : f.native.powerMonitor).emit(event);
    f.native.app.emit('did-become-active');
    f.win.emit('focus');
    touch.resolve();
    if (!event) {
      assert.equal(await checking, 'queued');
      assert.equal(f.mutations()[0].action, 'yes');
    } else {
      await assert.rejects(checking, /changed/, event);
      assert.deepEqual(f.mutations(), [], event);
    }
    for (const source of [f.win, f.native.app, f.native.powerMonitor]) assert.deepEqual(source.eventNames(), []);
  }
});

test('No and Later never require biometrics or the positive decision delay', async () => {
  for (const platform of ['darwin', 'win32', 'linux']) {
    for (const [display, label, action] of [[shown, 'Later', 'later'], [prompt, 'No', 'no']]) {
      const f = fixture(platform);
      f.native.systemPreferences.canPromptTouchID = () => { throw new Error('Unavailable'); };
      f.state.prompt = display;
      f.response = 0;
      f.elapsed = 0;
      assert.equal(await (await f.open()).check(), 'queued');
      assert.deepEqual(f.sheets[0].buttons, [label]);
      assert.equal(f.mutations()[0].action, action);
      assert.deepEqual(f.reasons, []);
    }
  }
});

test('fast clicks, unsupported platforms, a lost window and failed Touch ID never authorize Yes', async () => {
  for (const scenario of ['early', 'unsupported', 'locked', 'denied', 'closed', 'wrong-step', 'win32', 'linux']) {
    const f = fixture(['win32', 'linux'].includes(scenario) ? scenario : 'darwin');
    if (scenario === 'early') f.elapsed = 499;
    if (scenario === 'unsupported') f.native.systemPreferences.canPromptTouchID = () => false;
    if (scenario === 'locked') f.win.isFocused = () => false;
    if (scenario === 'wrong-step') f.state.prompt = shown;
    if (scenario === 'denied') f.touch = () => { throw new Error('Cancelled'); };
    if (scenario === 'closed') f.touch = () => f.win.emit('closed');
    await assert.rejects((await f.open()).check());
    assert.deepEqual(f.mutations(), [], scenario);
    assert.equal(f.reasons.length, ['closed', 'denied'].includes(scenario) ? 1 : 0);
  }
});

test('invalid signatures, scope, state or display fields stop before showing a question', async () => {
  for (const change of [
    { uid: 0 }, { domain: 'different' }, { dataDir: '/other' }, { nonce: '0'.repeat(32) }, { kind: 'wrong' },
    { extra: true }, { state: { phase: 'matched', attemptId, prompt } },
    ...[{ attemptId: 'b'.repeat(32) }, { code: 123456 }, { code: '12345' }, { audience: 'phone' },
      { step: 'choose' }, { token: 'x' }, { phone: 'AB'.repeat(32) }, { buttons: ['Approve'] }]
      .map(fields => ({ state: { phase: 'pending', attemptId, prompt: { ...prompt, ...fields } } })),
  ]) {
    const f = fixture();
    f.beforeSign = body => Object.assign(body, change);
    await assert.rejects((await f.open()).check());
    assert.deepEqual(f.sheets, []);
  }
  const f = fixture();
  const send = f.native.issue;
  f.native.issue = async (...args) => ({ ...await send(...args), signature: 'invalid' });
  await assert.rejects((await f.open()).check(), /signature/);
  assert.deepEqual(f.sheets, []);
});

test('the same attempt with a changed phone, number, step or token does not inherit Touch ID', async () => {
  for (const change of [{ phone: 'e'.repeat(64) }, { code: '654321' }, { step: 'show-number' },
    { token: shown.token }, null]) {
    const f = fixture();
    f.touch = () => { f.state.prompt = change && { ...prompt, ...change }; };
    await assert.rejects((await f.open()).check(), /changed/);
    assert.deepEqual(f.mutations(), []);
  }
});

test('dismiss the old native sheet when the prompt vanishes, or advance only to its matching confirmation', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  for (const next of [null, { ...prompt, code: '654321' }, { ...prompt, token: shown.token }, prompt]) {
    const f = fixture();
    f.state.prompt = shown;
    f.click = ({ signal }) => {
      if (f.sheets.length > 1) return { response: 1 };
      return new Promise(resolve => signal.addEventListener('abort', () => resolve({ response: 0 })));
    };
    const pending = (await f.open()).check();
    await flush();
    assert.equal(f.sheets[0].signal.aborted, false);
    f.state.prompt = next;
    t.mock.timers.tick(300);
    if (next === prompt) {
      assert.equal(await pending, 'queued');
      assert.equal(f.sheets.length, 2);
      assert.deepEqual(f.mutations().map(r => r.action), ['yes']);
    } else {
      await assert.rejects(pending, /changed/);
      assert.deepEqual(f.mutations(), []);
    }
    assert.equal(f.sheets[0].signal.aborted, true);
  }
});

// Exercise the broker transport with synthetic streams, including the Windows
// authentication challenge. No installed socket or system service is involved.
function broker(t, f, respond, writeError) {
  const sent = [];
  t.mock.method(net, 'createConnection', () => {
    const socket = new EventEmitter();
    socket.destroy = () => {};
    socket.setTimeout = (_, timeout) => { socket.timeout = timeout; };
    socket.write = (line, flushed) => {
      const request = JSON.parse(line);
      sent.push(request);
      queueMicrotask(() => {
        flushed(writeError);
        if (writeError) return socket.emit('error', writeError);
        const send = value => socket.emit('data', Buffer.from(JSON.stringify(f.sign(value)) + '\n'));
        if (respond(socket, request, send)) return;
        const { op, ...fields } = request;
        if (op === 'hello') send({ domain: channel.DOMAIN, kind: 'hello', nonce: request.nonce });
        else send({ domain: channel.DOMAIN, kind: kinds[op], uid: f.native.uid, ...fields });
      });
    };
    queueMicrotask(() => socket.emit('connect'));
    return socket;
  });
  const original = f.native.issue;
  f.native.issue = (request, options) => request.op === 'alfred_state' ? original(request, options) : issue(request, options);
  return sent;
}

test('offline Off confirms separately, retries the same ID once and reports removal pending', async t => {
  for (const platform of ['darwin', 'win32', 'linux']) {
    const f = fixture(platform);
    f.state = { phase: 'matched', attemptId, prompt: null };
    const sent = broker(t, f, (socket, { op }) => {
      if (op === 'alfred_off' && f.state.phase === 'matched') {
        f.state.phase = 'removalPending';
        return socket.emit('close');
      }
    });
    const adapter = await f.open();
    assert.equal(await adapter.turnOff(), 'localOff');
    assert.equal(await adapter.status(), 'removalPending');
    assert.deepEqual(f.sheets.map(q => q.buttons), [['Cancel', 'Turn off']]);
    const bytes = [...Buffer.from(attemptId, 'hex')];
    const requests = sent.filter(r => r.op === 'alfred_off');
    assert.deepEqual(requests.map(r => r.attemptId), [bytes, bytes]);
    assert.notEqual(requests[0].nonce, requests[1].nonce);
    if (platform === 'win32') assert.deepEqual(sent.map(r => r.op), ['hello', 'alfred_off', 'hello', 'alfred_off']);
    assert.deepEqual(f.reasons, []);
    t.mock.restoreAll();
  }
});

test('Off never retries a missing or rejected Windows hello, malformed response, or broker refusal', async t => {
  for (const [stage, fail] of [
    ['hello', socket => socket.emit('close')],
    ['hello', (_, request, send) => send({ domain: channel.DOMAIN, kind: 'hello', nonce: 'wrong' })],
    ['alfred_off', socket => socket.emit('data', Buffer.from('invalid\n'))],
    ['alfred_off', socket => {
      socket.emit('data', Buffer.from('partial'));
      return socket.emit('close');
    }],
    ['alfred_off', socket => socket.emit('data', Buffer.from('{"error":"Protected provenance service closed without a receipt."}\n'))],
  ]) {
    const f = fixture('win32');
    const sent = broker(t, f, (socket, request, send) => request.op === stage && fail(socket, request, send));
    await assert.rejects((await f.open()).turnOff());
    assert.deepEqual(sent.map(r => r.op), stage === 'hello' ? ['hello'] : ['hello', 'alfred_off']);
    t.mock.restoreAll();
  }
});

test('Off fails once on a write error, and a lost approval receipt never resubmits the answer', async t => {
  for (const [operation, op, writeError] of [
    ['turnOff', 'alfred_off', new Error('Write failed')],
    ['check', 'alfred_answer', undefined],
  ]) {
    const f = fixture();
    const sent = broker(t, f, socket => socket.emit('close'), writeError);
    await assert.rejects((await f.open())[operation](), writeError ? /not sent/ : /without a receipt/);
    assert.deepEqual(sent.map(r => r.op), [op]);
    t.mock.restoreAll();
  }
});

test('Off handles cancellation, stale discovery, no attempt, and an interrupted tombstone retry', async t => {
  const f = fixture();
  const adapter = await f.open();
  f.response = 0;
  assert.equal(await adapter.turnOff(), 'cancelled');
  f.click = () => { f.state = { phase: 'matched', prompt: null, attemptId: 'd'.repeat(32) }; return { response: 1 }; };
  await assert.rejects(adapter.turnOff(), /changed/);
  f.state = { phase: 'off', prompt: null, attemptId: null };
  assert.equal(await adapter.turnOff(), 'idle');
  assert.deepEqual(f.mutations(), []);
  f.state.attemptId = attemptId;
  f.click = undefined;
  f.response = 1;
  const sent = broker(t, f, socket => { socket.timeout(); return true; });
  await assert.rejects(adapter.turnOff(), /timed out/);
  assert.deepEqual(sent.map(r => r.op), ['alfred_off', 'alfred_off']);
});

test('local Off can finish while Touch ID is open and makes a late result inert', async () => {
  const f = fixture();
  const adapter = await f.open();
  const touch = Promise.withResolvers();
  f.touch = () => touch.promise;
  const checking = adapter.check();
  await flush();
  assert.equal(f.reasons.length, 1);
  f.win.isFocused = () => false;
  await assert.rejects(adapter.check(), /already open/);
  assert.equal(await adapter.turnOff(), 'localOff');
  const count = f.calls.length;
  touch.resolve();
  await assert.rejects(checking, /changed/);
  assert.equal(f.calls.length, count);
  assert.deepEqual(f.mutations().map(r => r.op), ['alfred_off']);
});

test('a changed signed receipt never counts as an acknowledgement or triggers a retry', async () => {
  for (const operation of ['check', 'turnOff']) {
    const f = fixture();
    f.beforeSign = (reply, op) => {
      if (op === 'alfred_answer') reply.action = 'no';
      if (op === 'alfred_off') reply.attemptId = Array(16).fill(2);
    };
    await assert.rejects((await f.open())[operation](), /changed/);
    assert.equal(f.mutations().length, 1);
  }
});
