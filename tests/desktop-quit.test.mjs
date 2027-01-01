import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { QuitGate, ANSWER_TIME, editsElsewhere, unsavedFile } from '../desktop/quit.mjs';

test('the direct exit path awaits voice shutdown without relying on will-quit', async () => {
  // Execute the production quit function without starting Electron or a window.
  const source = readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8');
  const quit = source.match(/async function finishQuit\(\) \{[\s\S]*?\n\}/)?.[0];
  assert.ok(quit);
  let viewerStopped = false, foldersStopped = false, projectsStopped = false, voiceStopped = false, daemonStopped = false;
  const context = {
    finishing: false,
    viewer: { stop() { viewerStopped = true; } },
    folders: { shutdown() { foldersStopped = true; } },
    projects: { shutdown() { projectsStopped = true; } },
    gate: { confirm() {} },
    localVoice: { async shutdown() { assert.ok(viewerStopped); await Promise.resolve(); voiceStopped = true; } },
    flushProfile: async () => {},
    local: { owned: true, async stop() { daemonStopped = true; } },
    app: { exit(code) { assert.equal(code, 0); assert.ok(voiceStopped, 'voice helper stopped before app.exit'); assert.ok(daemonStopped); } },
  };
  await runInNewContext(`${quit}\nfinishQuit()`, context);
  assert.ok(foldersStopped);
  assert.ok(projectsStopped);
  assert.ok(voiceStopped);
});

test('system shutdown stops the viewer and both services before allowing logout', async () => {
  const source = readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8');
  const shutdown = source.match(/let systemQuitting = false;[\s\S]*?\n\}\)\);/)?.[0];
  assert.ok(shutdown);
  const stopped = new Set();
  await runInNewContext(shutdown, {
    app: { whenReady: async () => {} },
    powerMonitor: { on(event, run) { assert.equal(event, 'shutdown'); run(); } },
    viewer: { stop() { stopped.add('viewer'); } },
    folders: { shutdown() { stopped.add('folders'); } },
    projects: { shutdown() { stopped.add('projects'); } },
    gate: { confirm() { assert.deepEqual(stopped, new Set(['viewer', 'folders', 'projects'])); stopped.add('confirmed'); } },
  });
  assert.ok(stopped.has('confirmed'));
});

function fakeTimers() {
  let now = 0; const pending = [];
  return {
    setTimeout: (fn, ms) => { const t = { fn, at: now + ms, live: true }; pending.push(t); return t; },
    clearTimeout: (t) => { t.live = false; },
    advance: (ms) => { now += ms; for (const t of pending) if (t.live && t.at <= now) { t.live = false; t.fn(); } },
  };
}

function gate() {
  const timers = fakeTimers(); const through = [];
  return { timers, through, gate: new QuitGate({ timers, letThrough: () => through.push('quit') }) };
}

test('a close or quit asks the window first, with its own number', () => {
  const { gate: g } = gate();
  assert.equal(ANSWER_TIME, 2000);
  assert.equal(g.request(), 1);
  assert.equal(g.request(), 2);
});

test('an answered request is held for the person', () => {
  const { gate: g, timers, through } = gate();
  const n = g.request();
  g.heard(n);
  timers.advance(10_000);
  assert.deepEqual(through, []);
  assert.equal(g.confirmed, false);
});

test('a window that never answers does not keep the app open', () => {
  const { gate: g, timers, through } = gate();
  g.request();
  timers.advance(1999);
  assert.deepEqual(through, []);
  timers.advance(1);
  assert.deepEqual(through, ['quit']);
  assert.equal(g.confirmed, true);
});

test('hearing an older request does not answer a newer one', () => {
  const { gate: g, timers, through } = gate();
  const first = g.request();
  g.request();
  g.heard(first);
  timers.advance(2000);
  assert.deepEqual(through, ['quit']);
});

/** The quitting and updates sections of main.mjs, run against fake windows; `tail` runs after them. */
function quitting({ windows, popoutWindows, tail = '', ...rest }) {
  const source = readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8');
  const start = source.indexOf('// ------------------------------------------------------------ quitting');
  const end = source.indexOf('// ------------------------------------------------------------ the docked browser');
  assert.ok(start > 0 && end > start);
  const handlers = new Map();
  const exits = [];
  runInNewContext(`${source.slice(start, end)}\n${tail}`, {
    QuitGate,
    editsElsewhere,
    unsavedFile,
    LOCAL: 'local',
    BrowserWindow: { getFocusedWindow: () => null },
    windows,
    popoutWindows,
    handle: (channel, run) => handlers.set(channel, run),
    viewer: { stop() {} },
    folders: { shutdown() {}, background() { return false; } },
    localVoice: { async shutdown() {} },
    flushProfile: async () => {},
    local: null,
    app: { exit: (code) => exits.push(code) },
    ...rest,
  });
  return { handlers, exits };
}

test('unsaved edits in another Deck window or a pop-out stop Quit; the asking window’s own were already asked about', async () => {
  const deck = { win: { id: 1 } };
  const other = { win: { id: 2 } };
  const popout = { win: { id: 3 }, role: 'popout' };
  const { handlers, exits } = quitting({ windows: new Map([[1, deck], [2, other]]), popoutWindows: new Map([[3, popout]]) });
  const edit = handlers.get('updates:unsavedEdit');
  const quit = handlers.get('shell:quitApp');
  await edit(popout, 'plan.md');
  await assert.rejects(quit(deck), /^Error: plan\.md has unsaved changes in another Deck window\. Save or discard them there first\.$/);
  await edit(popout, null);
  await edit(other, 'todo.md');
  await assert.rejects(quit(deck), /^Error: todo\.md has unsaved changes in another Deck window/);
  assert.deepEqual(exits, [], 'Deck stays open');
  await edit(other, null);
  await edit(deck, 'notes.md');
  await quit(deck);
  assert.deepEqual(exits, [0]);
});

test('only another open window’s unsaved edits stop quitting; the asking window’s own were already asked about', () => {
  const open = new Set([1, 2]);
  const isOpen = (id) => open.has(id);
  assert.equal(editsElsewhere(new Map(), 1, isOpen), null);
  assert.equal(editsElsewhere(new Map([[1, 'notes.md']]), 1, isOpen), null);
  assert.match(editsElsewhere(new Map([[1, 'notes.md'], [2, 'plan.md']]), 1, isOpen), /^plan\.md has unsaved changes in another Deck window\. Save or discard them there first\.$/);
  open.delete(2);
  assert.equal(editsElsewhere(new Map([[2, 'plan.md']]), 1, isOpen), null, 'a closed window holds nothing');
});

test('a popped-out Files tab’s unsaved edits stop Restart to update from the Deck window', async () => {
  let restarts = 0;
  const deck = { win: { id: 1 } };
  const popout = { win: { id: 2 }, role: 'popout' };
  const { handlers } = quitting({
    windows: new Map([[1, deck]]),
    popoutWindows: new Map([[2, popout]]),
    fakeUpdater: { restart: async () => { restarts += 1; } },
    tail: 'updater = fakeUpdater;',
  });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  await assert.rejects(handlers.get('updates:restart')(deck), /^Error: plan\.md has unsaved changes in another Deck window/);
  assert.equal(restarts, 0);
  await handlers.get('updates:unsavedEdit')(popout, null);
  await handlers.get('updates:restart')(deck);
  assert.equal(restarts, 1);
});

test('once confirmed nothing is held or asked again', () => {
  const { gate: g, timers, through } = gate();
  g.confirm();
  assert.equal(g.request(), null);
  timers.advance(5000);
  assert.deepEqual(through, []);
});

/** A Deck window that records the quit requests it is sent. */
function deckWindow(id, sent = []) {
  return { host: 'local', win: { id, isDestroyed: () => false, webContents: { send: (...args) => sent.push([id, ...args]) } } };
}

test('Quit asks the window holding unsaved edits, so it can ask about them itself', async () => {
  const sent = [];
  const first = deckWindow(1, sent), editing = deckWindow(2, sent);
  const exposed = {};
  const { handlers } = quitting({ windows: new Map([[1, first], [2, editing]]), popoutWindows: new Map(), exposed, tail: 'exposed.askToQuit = askToQuit;' });
  await handlers.get('updates:unsavedEdit')(editing, 'notes.md');
  assert.equal(exposed.askToQuit(), true);
  assert.deepEqual(sent, [[2, 'quit-requested', 1]]);
  await handlers.get('shell:quitHeard')(editing, 1);
});

test('edits the asked window can’t ask about stop Quit before any question', async () => {
  const sent = [], warned = [];
  const deck = deckWindow(1, sent);
  const popout = { win: { id: 2 }, role: 'popout' };
  const exposed = {};
  const { handlers } = quitting({
    windows: new Map([[1, deck]]), popoutWindows: new Map([[2, popout]]), exposed,
    dialog: { showMessageBox: async (win, options) => { warned.push([win.id, options.detail]); } },
    tail: 'exposed.askToQuit = askToQuit; exposed.gate = gate;',
  });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  assert.equal(exposed.askToQuit(), true, 'Deck stays open');
  assert.deepEqual(sent, [], 'no window is asked about agents first');
  assert.deepEqual(warned, [[1, 'plan.md has unsaved changes in another Deck window. Save or discard them there first.']]);
  assert.equal(exposed.gate.asked, 0, 'nothing is waiting for an answer');
});

test('a window that never answers doesn’t lose unsaved edits without asking', async () => {
  const answers = [1, 0], asked = [];
  const deck = deckWindow(1);
  const popout = { win: { id: 2 }, role: 'popout' };
  const exposed = {};
  const { handlers, exits } = quitting({
    windows: new Map([[1, deck]]), popoutWindows: new Map([[2, popout]]), exposed,
    dialog: { showMessageBoxSync: (options) => { asked.push(options.detail); return answers.shift(); } },
    tail: 'exposed.gate = gate;',
  });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  assert.equal(exposed.gate.letThrough(), false, 'Cancel keeps Deck open');
  assert.equal(exposed.gate.confirmed, false, 'the next quit asks again');
  exposed.gate.letThrough();
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(asked, ["plan.md has changes that haven't been saved.", "plan.md has changes that haven't been saved."]);
  assert.deepEqual(exits, [0], 'Quit goes ahead');
});

test('the never-answered fallback quits at once when nothing is unsaved', async () => {
  const { exits } = quitting({
    windows: new Map([[1, deckWindow(1)]]), popoutWindows: new Map(), exposed: {},
    dialog: { showMessageBoxSync: () => assert.fail('nothing to ask about') },
    tail: 'gate.letThrough();',
  });
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(exits, [0]);
});

test('a never-answered quit the fallback keeps open isn’t confirmed', () => {
  const timers = fakeTimers();
  const g = new QuitGate({ timers, letThrough: () => false });
  g.request();
  timers.advance(2000);
  assert.equal(g.confirmed, false);
  assert.equal(g.request(), 2, 'the next quit is held and asked again');
});

test('the first open window’s unsaved file, or null', () => {
  assert.equal(unsavedFile(new Map([[1, 'a.md'], [2, 'b.md']]), (id) => id === 2), 'b.md');
  assert.equal(unsavedFile(new Map([[1, 'a.md']]), () => false), null);
});

/** The real last-window close handler and tray `onIdle` from main.mjs, with background mode as `background` says. */
function backgroundQuitting({ popoutWindows, background }) {
  const source = readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8');
  const close = source.match(/win\.on\('close', \(event\) => \{\s*if \(folders\?\.background\(\)[\s\S]*?\n  \}\);/)?.[0];
  const onIdle = source.match(/onIdle: \(\) => \{[\s\S]*?\n  \},/)?.[0];
  assert.ok(close && onIdle);
  const sent = [], warned = [], exposed = {};
  const windows = new Map([[1, deckWindow(1, sent)]]);
  const { handlers, exits } = quitting({
    windows, popoutWindows, exposed,
    systemQuitting: false,
    folders: { shutdown() {}, background: () => background },
    dialog: { showMessageBox: async (_win, options) => { warned.push(options.detail); } },
    tail: `const entry = windows.get(1);
      const win = { on: (_name, run) => { exposed.close = run; } };
      ${close}
      exposed.onIdle = ({ ${onIdle} }).onIdle;`,
  });
  const closeWindow = () => {
    let prevented = false;
    exposed.close({ preventDefault: () => { prevented = true; } });
    return prevented;
  };
  return { handlers, exits, windows, sent, warned, closeWindow, onIdle: exposed.onIdle };
}

test('edits discarded with a closed pop-out don’t turn closing the last window into Quit', async () => {
  const popout = { win: { id: 2 }, role: 'popout' };
  const popoutWindows = new Map([[2, popout]]);
  const { handlers, sent, warned, closeWindow } = backgroundQuitting({ popoutWindows, background: true });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  popoutWindows.delete(2); // Leave: the page is gone without clearing its edit.
  assert.equal(closeWindow(), false, 'the window just closes');
  assert.deepEqual(sent, [], 'no quit question');
  assert.deepEqual(warned, []);
});

test('edits discarded with a closed pop-out don’t keep Deck running once background mode ends', async () => {
  const popout = { win: { id: 2 }, role: 'popout' };
  const popoutWindows = new Map([[2, popout]]);
  const { handlers, exits, windows, onIdle } = backgroundQuitting({ popoutWindows, background: false });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  popoutWindows.delete(2);
  windows.clear();
  onIdle();
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(exits, [0]);
});

test('an open pop-out’s unsaved edits still stop the last window closing in background mode', async () => {
  const popout = { win: { id: 2 }, role: 'popout' };
  const { handlers, warned, closeWindow } = backgroundQuitting({ popoutWindows: new Map([[2, popout]]), background: true });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  assert.equal(closeWindow(), true, 'Deck stays open');
  assert.deepEqual(warned, ['plan.md has unsaved changes in another Deck window. Save or discard them there first.']);
});

test('an open pop-out’s unsaved edits keep Deck running once background mode ends', async () => {
  const popout = { win: { id: 2 }, role: 'popout' };
  const { handlers, exits, windows, onIdle } = backgroundQuitting({ popoutWindows: new Map([[2, popout]]), background: false });
  await handlers.get('updates:unsavedEdit')(popout, 'plan.md');
  windows.clear();
  onIdle();
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(exits, []);
});
