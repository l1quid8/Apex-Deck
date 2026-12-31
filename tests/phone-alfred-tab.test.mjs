import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const fixture = `<meta name="viewport" content="width=device-width,initial-scale=1">
<div id="root"></div><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { machinesKey } from '/src/phoneRules.ts';
  import '/src/styles.css';
  import '/src/glass-theme.css';
  import '/src/clay-theme.css';
  import '/src/appearance-settings.css';
  import '/src/bot-chip-styles.css';
  import { AlfredOutbox } from '/src/alfred/delivery.ts';
  import { PhoneApp } from '/src/phone/PhoneApp.tsx';
  import '/src/phone/phone.css';
  import '/src/phone/composer-panel.css';
  import '/src/phone/work-location.css';
  import '/src/phone/phone-themes.css';
  const assistant = {
    id: 'alfred', name: 'Alfred', hostId: 'fixture-host', revision: 1,
    allowedFolders: ['/Users/test/apex-assistant', '/Users/test/Downloads/apex-deck'],
    machines: [{ hostId: 'linked-work-mac', name: 'Work Mac', folder: '/Users/test/work' }],
    projects: [], tasks: [], messages: [
      { id: 'first', role: 'assistant', kind: 'message', at: 1, text: 'Good morning.', eventId: 'first-event', stepCount: 1 },
    ],
  };
  assistant.facts = [{ id: 'note', text: 'Review the release notes first.', kind: 'preference', explicit: true, confidence: 100, source: { messageId: 'first' }, createdAt: 1 }];
  assistant.rules = [{ id: 'rule', text: 'Ask before sharing files.', class: 'send', mode: 'ask', createdAt: 1 }];
  const teammate = { ...assistant, id: 'maya', name: 'Maya', messages: [] };
  const pushListeners = new Map();
  window.Capacitor.Plugins.PushNotifications = {
    async addListener(name, listener) {
      pushListeners.set(name, listener);
      return { remove: async () => pushListeners.delete(name) };
    },
    requestPermissions: async () => ({ receive: 'denied' }),
  };
  window.speechStops = 0;
  window.Capacitor.Plugins.SpeechRecognition = {
    requestPermissions: async () => ({ speechRecognition: 'granted' }),
    available: async () => ({ available: true }),
    addListener: async (_name, callback) => {
      window.speechPartial = text => callback({ matches: [text] });
      return { remove: async () => {} };
    },
    start: () => new Promise(resolve => { window.speechResolve = resolve; }),
    stop: async () => { window.speechStops++; window.speechResolve?.({ matches: [] }); },
  };
  window.openAssistantNotification = (assistantId, question, actionId, choiceLabels) => pushListeners.get('pushNotificationActionPerformed')({
    actionId, notification: { data: { hostId: 'fixture-host', assistantId, question, choiceLabels } },
  });
  const session = { version: 1, workspaces: [], panes: [], profiles: [], section: 'threads' };
  const machine = { id: 'local', name: 'Test Mac', kind: 'mac', url: 'ws://fixture', token: 'fixture' };
  const backup = { ...machine, id: 'backup', kind: 'server', name: 'Backup Server', url: 'ws://unreachable' };
  const replies = {
    hello: { protocol: 1, host_id: 'fixture-host', boot_id: 'boot', last_seq: 0, resumed: false, capabilities: ['assistant_permissions_v1','assistant_delegation','assistant_workspace_v4'] },
    room_targets: [], session_load: session, personal_list: [assistant, teammate], agents_detect: [], chat_list: [], personal_configure: { assistant }, monitor_list: [],
    personal_browser_session: { session: 'fixture-browser' },
    personal_browser_view: { title: 'Live browser fixture', url: 'https://example.test', width: 100, height: 100 },
  };
  const q = (request, who, text) => ({ request, id: who, questions: [{ header: 'Database', question: text, options: [{ label: 'SQLite', description: '' }], multi_select: false }] });
  replies.room_state = { assistantTaskId: 'task', assistantOwner: { hostId: 'fixture-host', assistantId: 'alfred' }, runId: 'run-2', questions: [
    q('request-1', 'sam', 'Wrong question?'),
    q('changed', 'maya', 'Choose the updated option'),
    q('request-2', 'maya', 'Which database?'),
  ], snapshot: { participants: [{ id: 'maya', display_name: 'Maya', backend: {kind:'agent',tool:'codex'} }] } };
  window.changeWorkerOption = () => {
    replies.room_state.questions.find(row => row.request === 'changed').questions[0].options[0].label = 'Postgres';
  };
  if (new URLSearchParams(location.search).has('worker')) {
    const workspace = { id: 'project', name: 'Installer QA', path: '/project', hostId: 'local' };
    const owner = { hostId: 'local', cwd: workspace.path, workspaceId: workspace.id, conversationId: 'conversation' };
    const project = { ...owner, hostId: 'fixture-host' };
    session.workspaces.push(workspace);
    replies.monitor_get = owner;
    replies.assistant_tasks_list = { workspaceId: workspace.id, revision: 1, tasks: [{
      id: 'task', owner, workspaceId: workspace.id, status: 'needs_you', revision: 1, originalRequest: 'Check database', updatedAtMs: 1,
      executionThreadId: 'room', attempts: [{ runId: 'run-2' }], lineage: { assistant: { hostId: 'fixture-host', assistantId: 'alfred' }, project },
    }], executions: [{
      taskId: 'task', workspaceId: workspace.id, threadId: 'room',
      pane: { id: 'room', kind: 'chat', workspaceId: workspace.id, hostId: 'local', title: 'Worker thread', executionPath: workspace.path,
        assistantTaskId: 'task', started: true, participants: [], options: {} },
    }] };
    Object.assign(replies.room_state, { approvals: [], active: [], votes: [], pins: [], cut: {}, room: "room" });
    Object.assign(replies.room_state.snapshot, { options: { policy: 'everyone' }, transcript: [] });
  }
  const params = new URLSearchParams(location.search);
  const second = { ...backup, id: 'studio', name: 'Studio Mac', url: 'ws://studio' };
  if (params.has('offlineQueue')) {
    if (params.has('asleep')) machine.url = 'ws://unreachable';
    else new AlfredOutbox(localStorage).add('studio', { expectedHostId: 'studio-host', assistantId: 'alfred',
      requestId: 'phone:saved', afterEvent: 5, text: 'Keep private until review' });
    const lock = { enabled: true, locked: true, available: true };
    window.Capacitor.PluginHeaders = [{ name: 'ApexLock', methods: [{ name: 'status', rtype: 'promise' },
      { name: 'addListener', rtype: 'callback' }, { name: 'removeListener', rtype: 'callback' }] }];
    window.Capacitor.nativePromise = async () => lock;
    window.Capacitor.nativeCallback = async (_, method, options, callback) => {
      if (method === 'addListener') window.changeLock = locked => { lock.locked = locked; callback(lock); };
      return 1;
    };
  }
  if (params.has('sameName')) {
    machine.name = 'Downstairs Development Computer';
    second.name = machine.name + ' 2';
  }
  if (params.has('setup')) replies.personal_list = [];
  if (params.has('shared')) {
    replies.hello.capabilities.push('alfred_home_v1');
    if (params.has('readOnly')) replies.hello.access = { tier: 'read_only' };
    if (params.has('delivery')) {
      replies.hello.capabilities.push('alfred_delivery_v1');
      assistant.counters={event:5,message:1};
    }
    if (params.has('away')) second.url = 'ws://unreachable';
  }
  window.WebSocket = class extends EventTarget {
    constructor(url) {
      super();
      this.studio = url.includes('studio');
      if (!url.includes('unreachable')) window.disconnectWorker = () => { window.workerDisconnected = true; this.close(); };
      queueMicrotask(() => this.dispatchEvent(new Event(window.workerDisconnected || url.includes('unreachable') ? 'close' : 'open')));
    }
    close() { this.dispatchEvent(new Event('close')); }
    send(line) {
      const { id, cmd, args } = JSON.parse(line);
      if (cmd === 'room_answer' && window.failWorkerReply) {
        window.refuseReply = () => {
          window.failWorkerReply = false;
          this.dispatchEvent(new MessageEvent('message', { data:JSON.stringify({id, err:'The worker paused before receiving your reply.'}) }));
        };
        return;
      }
      if (cmd === 'room_answer') {
        (window.workerAnswers ??= []).push(args);
        window.workerAnswer = args;
        replies.room_state.questions = replies.room_state.questions.filter(item => item.request !== args.request);
      }
      if (cmd === 'personal_pause') {
        assistant.paused = args.paused;
        assistant.revision++;
        window.pauseRequest = args;
      }
      if (cmd === 'room_state' && window.workerDeleted) {
        queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({id, err: 'no group chat with id ' + args.id}) })));
        return;
      }
      if (cmd === 'personal_steps') {
        window.stepReads = (window.stepReads || 0) + 1;
        replies.personal_steps = {by:'alfred',seq:1,todo:[],dropped:0,steps:[{key:'assistant-model-request',kind:'other',label:'Generate reply',detail:'',status:'done',parent:null,folder:null,output:null,exit_code:null,duration_ms:null}]};
      }
      const respond = () => this.dispatchEvent(new MessageEvent('message', {
        data: JSON.stringify({ id, ok: cmd === 'hello' && this.studio ? { ...replies.hello, host_id: 'studio-host' }
          : cmd === 'personal_list' && this.studio && params.has('shared')
            ? [{ ...assistant, hostId: 'studio-host', messages: [{ ...assistant.messages[0], text: 'Studio only.' }] }]
          : cmd === 'personal_pause' ? { assistant } : replies[cmd] ?? null }),
      }));
      if (cmd === "room_state" && window.deferSnapshot) {
        window.releaseSnapshot = () => { window.deferSnapshot = false; respond(); };
        window.workerIdle = () => {
          window.deferSnapshot = false;
          this.dispatchEvent(new MessageEvent('message', {data:JSON.stringify({ seq:this.seq = (this.seq ?? 0) + 1, event:'room-event',
            payload:{room:'room',event:{type:'participant_idle',id:'maya'}} })}));
        };
      }
      else if (cmd === "room_answer" && window.deferAnswer) window.releaseAnswer = () => { window.deferAnswer = false; respond(); };
      else queueMicrotask(respond);
    }
  };
  localStorage.setItem(machinesKey(), new URLSearchParams(location.search).has('unpaired') ? '[]' : JSON.stringify(params.has("multi") ? [machine, second, backup] : [machine, backup]));
  createRoot(document.querySelector('#root')).render(React.createElement(PhoneApp));
</script>`;

async function scenario(url) {
  const { app, BrowserWindow } = require('electron');
  const assert = require('node:assert/strict');
  await app.whenReady();
  const win = new BrowserWindow({ show: false, width: 402, height: 874, useContentSize: true, webPreferences: { backgroundThrottling: false } });
  const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
  async function wait(fn) {
    for (let i = 0; i < 400; i++) {
      if (await run(fn)) return;
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    throw Error('Timed out on ' + fn + '\n' + await run(() => document.body.innerText));
  }
  async function openFromMore(name) {
    await run(() => document.querySelector('.ph-tabs [aria-label^="More"]').click());
    await wait(() => document.querySelector('.ph-more-tile'));
    await win.webContents.executeJavaScript(`[...document.querySelectorAll('.ph-more-tile')].find(tile => tile.querySelector('strong').textContent === ${JSON.stringify(name)}).click()`);
  }
  async function checkFloatingTabs(selected) {
    await wait(() => [...document.querySelectorAll('.ph-tabs button')].every(button => button.getAnimations().length === 0));
    const layout = await run(() => {
      const nav = document.querySelector('.ph-tabs');
      const style = getComputedStyle(nav);
      const buttons = [...nav.querySelectorAll('button')];
      const frames = buttons.map(button => button.getBoundingClientRect());
      return {
        viewport: innerWidth,
        centered: frames[0].left === innerWidth - frames.at(-1).right,
        sizes: frames.map(frame => [frame.width, frame.height]),
        gaps: frames.slice(1).map((frame, i) => frame.left - frames[i].right),
        bottomInsets: frames.map(frame => innerHeight - frame.bottom),
        barBackground: [style.backgroundColor, style.backgroundImage],
        barBorders: [style.borderTopWidth, style.borderRightWidth, style.borderBottomWidth, style.borderLeftWidth],
        buttons: buttons.map(button => {
          const css = getComputedStyle(button);
          const icon = button.querySelector('svg, img, .identicon')?.getBoundingClientRect();
          return {
            name: button.ariaLabel,
            current: button.getAttribute('aria-current') === 'page',
            iconOnly: !!icon?.width && !!icon.height && button.innerText.trim() === '',
            painted: css.backgroundColor !== 'rgba(0, 0, 0, 0)' || css.backgroundImage !== 'none',
            edge: css.borderTopColor,
            radius: parseFloat(css.borderTopLeftRadius),
          };
        }),
      };
    });
    assert.equal(layout.viewport, 402);
    assert.ok(layout.centered, 'tab targets are centered in the viewport');
    assert.deepEqual(layout.sizes, [[66, 44], [66, 44], [66, 44]]);
    assert.deepEqual(layout.gaps, [20, 20]);
    assert.deepEqual(layout.bottomInsets, [22, 22, 22], 'desktop emulation has zero safe-area inset');
    assert.deepEqual(layout.barBackground, ['rgba(0, 0, 0, 0)', 'none']);
    assert.deepEqual(layout.barBorders, ['0px', '0px', '0px', '0px']);
    for (const button of layout.buttons) {
      assert.ok(button.iconOnly, button.name + ' shows only its icon');
      assert.equal(button.current, button.name === selected);
      assert.equal(button.painted, button.current, 'only the selected tab has a background');
      assert.equal(button.edge !== 'rgba(0, 0, 0, 0)', button.current, 'only the selected tab has a visible edge');
      if (button.current) assert.ok(button.radius >= 22, 'the highlight has fully rounded ends');
    }
  }
  try {
    await win.loadURL(url);
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Threads');
    const debug = win.webContents.debugger;
    debug.attach();
    try {
      const { root } = await debug.sendCommand('DOM.getDocument');
      const { nodeId } = await debug.sendCommand('DOM.querySelector', { nodeId: root.nodeId, selector: '.ph-tabs' });
      const { nodes } = await debug.sendCommand('Accessibility.queryAXTree', { nodeId, role: 'button' });
      assert.deepEqual(nodes.map(node => node.name.value), ['Alfred', 'Threads', 'More'], 'the three icon buttons expose their names to screen readers');
      await checkFloatingTabs('Threads');

      // iOS can preserve the previous tab's hover after programmatic navigation.
      await debug.sendCommand('DOM.enable');
      await debug.sendCommand('CSS.enable');
      const threads = await debug.sendCommand('DOM.querySelector', { nodeId, selector: '[aria-label="Threads"]' });
      await debug.sendCommand('CSS.forcePseudoState', { nodeId: threads.nodeId, forcedPseudoClasses: ['hover'] });
      await run(() => document.querySelector('.ph-tabs [aria-label^="More"]').click());
      await wait(() => document.querySelector('.ph-more-tile'));
      const moreGeom = await run(() => {
        const search = document.querySelector('.ph-more-search').getBoundingClientRect();
        const grid = document.querySelector('.ph-more-grid').getBoundingClientRect();
        return { searchBottom: search.bottom, gridTop: grid.top, leftDelta: Math.abs(search.left - grid.left), rightDelta: Math.abs(search.right - grid.right) };
      });
      assert.ok(moreGeom.searchBottom <= moreGeom.gridTop, 'More search bar sits above the tiles');
      assert.ok(moreGeom.leftDelta <= 1 && moreGeom.rightDelta <= 1, 'More search bar aligns with tile edges');
      const { nodeId: html } = await debug.sendCommand('DOM.querySelector', { nodeId: root.nodeId, selector: 'html' });
      const originalTheme = await run(() => document.documentElement.getAttribute('data-deck-theme'));
      for (const theme of ['clay', 'flat', 'glass']) {
        await debug.sendCommand('DOM.setAttributeValue', { nodeId: html, name: 'data-deck-theme', value: theme });
        await checkFloatingTabs('More');
      }
      if (originalTheme === null) await debug.sendCommand('DOM.removeAttribute', { nodeId: html, name: 'data-deck-theme' });
      else await debug.sendCommand('DOM.setAttributeValue', { nodeId: html, name: 'data-deck-theme', value: originalTheme });
    } finally {
      debug.detach();
    }

    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.ph-alfred [aria-label="Message Alfred"]'));
    await checkFloatingTabs('Alfred');
    assert.equal(await run(() => window.stepReads ?? 0), 0);
    assert.equal(await run(() => !!document.querySelector('.work-steps-toggle')), false);
    assert.equal(await run(() => getComputedStyle(document.querySelector('.ph-alfred .apex-agent-all-composer')).paddingBottom), '2px', 'Alfred composer skips extra bottom safe-area padding above visible floating tabs');
    win.setContentSize(320, 700);
    await wait(() => innerWidth === 320);
    assert.equal(await run(() => document.querySelector('.ph-tabs [aria-current="page"]').ariaLabel), 'Alfred');
    assert.equal(await run(() => Boolean(document.querySelector('.ph-alfred')?.closest('.apex-agent-backdrop'))), false);
    assert.equal(await run(() => Boolean(document.querySelector('.ph-tabs').closest('[inert]'))), false);

    // Header owns hands-free Call; composer mic dictates into the draft without shifting controls.
    assert.ok(await run(() => document.querySelector('.alfred-dot-call[aria-label="Call Alfred"]')));
    assert.ok(await run(() => document.querySelector('.ph-dictate-mic[aria-label="Dictate message"]')));
    const micStartX = await run(() => document.querySelector('.ph-dictate-mic').getBoundingClientRect().x);
    await run(() => document.querySelector('[aria-label="Dictate message"]').click());
    await wait(() => document.querySelector('[aria-label="Stop dictation"]')?.getAttribute('aria-pressed') === 'true' && typeof window.speechPartial === 'function');
    assert.ok(await run(() => Boolean(document.querySelector('.ph-dictate-live'))), 'recording indicator shows while dictating');
    assert.equal(await run(() => getComputedStyle(document.querySelector('.ph-input > .tldr-pill')).display), 'none', 'TL;DR pill hides while dictating');
    const stopXBeforeSpeech = await run(() => document.querySelector('[aria-label="Stop dictation"]').getBoundingClientRect().x);
    await run(() => window.speechPartial('Dictated draft for Alfred'));
    await wait(() => document.querySelector('[aria-label="Message Alfred"]').value === 'Dictated draft for Alfred');
    assert.equal(await run(() => Boolean(document.querySelector('.ph-send'))), false, 'Send stays hidden while dictating');
    const stopXAfterSpeech = await run(() => document.querySelector('[aria-label="Stop dictation"]').getBoundingClientRect().x);
    assert.equal(stopXAfterSpeech, stopXBeforeSpeech, 'Stop button never shifts horizontally when speech arrives');
    assert.equal(stopXAfterSpeech, micStartX, 'Stop button stays in the exact same right-edge slot as Dictate');
    await run(() => document.querySelector('[aria-label="Stop dictation"]').click());
    await wait(() => document.querySelector('[aria-label="Dictate message"]')?.getAttribute('aria-pressed') === 'false' && window.speechStops === 1);
    assert.ok(await run(() => Boolean(document.querySelector('.ph-send'))), 'Send appears after stopping dictation');
    assert.equal(await run(() => document.querySelector('[aria-label="Message Alfred"]').value), 'Dictated draft for Alfred', 'dictated draft stays editable without sending');
    assert.ok(await run(() => {
      const tldr = document.querySelector('.ph-input > .tldr-pill').getBoundingClientRect();
      const mic = document.querySelector('.ph-dictate-mic').getBoundingClientRect();
      return tldr.right <= mic.left;
    }), 'TL;DR pill and dictation mic never overlap');

    await run(() => {
      const input = document.querySelector('[aria-label="Message Alfred"]');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, 'Keep this draft');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.documentElement.toggleAttribute('data-keyboard', true);
      document.documentElement.style.setProperty('--ph-height', '390px');
    });
    assert.equal(await run(() => getComputedStyle(document.querySelector('.ph-tabs')).display), 'none');
    assert.equal(await run(() => getComputedStyle(document.querySelector('.ph-alfred .apex-agent-all-composer')).paddingBottom), '8px', 'Alfred composer restores bottom padding when keyboard is up');
    assert.ok(await run(() => document.querySelector('.ph-alfred form').getBoundingClientRect().bottom <= 391), 'Alfred composer fits above the keyboard');

    await run(() => {
      document.documentElement.removeAttribute('data-keyboard');
      document.documentElement.style.removeProperty('--ph-height');
    });
    assert.equal(await run(() => Boolean(document.querySelector('.alfred-dot-header .apex-agent-more, .ph-tasks, .workspace-tasks, .alfred-dot-actions'))), false);
    await run(() => document.querySelector('.alfred-avatar-trigger').click());
    await wait(() => document.querySelector('.alfred-avatar-menu:not([hidden])'));
    await run(() => [...document.querySelectorAll('.alfred-avatar-menu button')].find(button => button.textContent.endsWith('memory')).click());
    await wait(() => document.querySelector('dialog[open] [aria-label="Search notes"]'));
    assert.equal(await run(() => document.querySelector('dialog .assistant-memory-text').textContent), 'Review the release notes first.');
    assert.equal(await run(() => document.querySelector('dialog [aria-selected="true"]').textContent), 'What he remembers');
    await run(() => [...document.querySelectorAll('dialog [role="tab"]')].find(button => button.textContent === 'How he handles work').click());
    await wait(() => document.querySelector('dialog [role=tabpanel]').textContent.includes('Ask before sharing files.'));
    assert.equal(await run(() => document.querySelector('.alfred-memory-permissions').open), false);
    await run(() => document.querySelector('.alfred-memory-permissions > summary').click());
    await wait(() => Boolean(document.querySelector('.alfred-memory-permissions[open] [aria-label="Read conversations permission"]')));
    await run(() => document.querySelector('dialog [aria-label="Back to Alfred"]').click());
    await wait(() => !document.querySelector('dialog[open]'));
    assert.equal(await run(() => document.querySelector('[aria-label="Message Alfred"]').value), 'Keep this draft');

    await run(() => document.querySelector('.ph-tabs [aria-label^="More"]').click());
    await wait(() => document.querySelector('.ph-more-tile'));
    assert.equal(await run(() => [...document.querySelectorAll('.ph-more-tile strong')].some(title => title.textContent === 'Tasks')), false);
    assert.equal(await run(() => !!document.querySelector('[aria-label*="Tasks are waiting"]')), false);
    await openFromMore('Agents');
    await wait(() => document.querySelector('.ph-assistant-row .ph-srow:not(:disabled)'));
    await run(() => document.querySelector('.ph-assistant-row .ph-srow').click());
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Alfred');
    assert.equal(await run(() => document.querySelector('[aria-label="Message Alfred"]').value), 'Keep this draft');
    await run(() => document.querySelector('[aria-label="Message Alfred"]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    await wait(() => document.querySelector('.ph-head h1')?.textContent === 'Agents');
    assert.equal(await run(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel), 'More', 'More stays lit on screens it opens');

    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Alfred');
    await openFromMore('Library');
    await wait(() => document.querySelector('.ph-head h1')?.textContent === 'Library');
    await run(() => window.openAssistantNotification('maya'));
    await wait(() => document.querySelector('.ph-alfred [aria-label="Message Maya"]'));
    assert.equal(await run(() => document.querySelector('[aria-label="Message Maya"]').value), '', 'a notification selects the exact assistant with its own draft');

    await run(() => window.openAssistantNotification('alfred'));
    await wait(() => document.querySelector('[aria-label="Alfred options"]'));
    await run(() => window.openAssistantNotification('alfred', { hostId: 'fixture-host', roomId: 'room', taskId: 'task', runId: 'run-2', request: 'request-2' }));
    await wait(() => document.querySelector('.ph-worker-reply')?.textContent.includes('Which database?'));
    assert.equal(await run(() => document.querySelector('.ph-worker-reply').textContent.includes('Wrong question?')), false);
    assert.equal(await run(() => !!document.querySelector('.qform-ask,dialog[open]')), false);
    assert.equal(await run(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel), 'Alfred');
    assert.ok(await run(() => document.querySelector('[aria-label="Message Alfred"]').closest('form').hidden));
    assert.equal(await run(() => document.querySelector('.ph-worker-reply').textContent.includes('/1')), false);
    const replyToMaya = async () => {
      await run(() => {
        const input = document.querySelector('.ph-worker-reply [aria-label="Reply to Maya"]');
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, 'sqlite');
        input.dispatchEvent(new Event('input', { bubbles: true }));
      });
      await wait(() => document.querySelector('.ph-worker-reply .ph-send:enabled'));
      await run(() => document.querySelector('.ph-worker-reply .ph-send').click());
    };
    await replyToMaya();
    await wait(() => window.workerAnswer?.request === 'request-2');
    assert.deepEqual(await run(() => window.workerAnswer.answers), [['SQLite']]);
    await wait(() => !document.querySelector('.ph-worker-reply') && document.body.innerText.includes('Sent your reply to Maya.'));
    await wait(() => document.querySelector('[aria-label="Message Alfred"]')?.value === 'Keep this draft');

    await run(() => { window.deferSnapshot = true; window.deferAnswer = true; });
    await run(() => window.openAssistantNotification('alfred', { hostId: 'fixture-host', roomId: 'room', taskId: 'task', runId: 'run-2', request: 'request-1' }, 'apex.question.choice.0', ['SQLite']));
    await wait(() => !!window.releaseSnapshot);
    assert.equal(await run(() => !!document.querySelector('.ph-worker-reply,.qform-ask,dialog[open]')), false, 'no manual form while the notification answer is pending');
    await run(() => window.releaseSnapshot());
    await wait(() => !!window.releaseAnswer);
    await run(() => window.openAssistantNotification('alfred', { hostId: 'fixture-host', roomId: 'room', taskId: 'task', runId: 'run-2', request: 'request-1' }, 'apex.question.choice.0', ['SQLite']));
    assert.equal(await run(() => !!document.querySelector('.ph-worker-reply,.qform-ask,dialog[open]')), false, 'a duplicate tap cannot race the pending acknowledgement');
    await run(() => window.releaseAnswer());
    await wait(() => !document.querySelector('dialog[open]'));
    assert.equal(await run(() => document.body.innerText.includes('Answer sent.')), false);
    await wait(() => window.workerAnswers.length === 2);
    assert.deepEqual(await run(() => window.workerAnswer.answers), [['SQLite']]);
    await run(() => window.openAssistantNotification('alfred', { hostId: 'fixture-host', roomId: 'room', taskId: 'task', runId: 'run-2', request: 'request-1' }, 'apex.question.choice.0', ['SQLite']));
    await wait(() => document.body.innerText.includes('This question is no longer waiting for an answer.') && !document.querySelector('dialog[open]'));
    assert.equal(await run(() => window.workerAnswers.length), 2, 'a second notification action cannot submit a resolved question');
    await run(() => window.openAssistantNotification('alfred'));
    await wait(() => document.querySelector('[aria-label="Message Alfred"]')?.value === 'Keep this draft');

    await run(() => window.openAssistantNotification('alfred', { hostId: 'fixture-host', roomId: 'room', taskId: 'task', runId: 'run-2', request: 'changed' }, 'apex.question.choice.0', ['Older label']));
    await wait(() => document.querySelector('.ph-worker-reply')?.textContent.includes('Choose the updated option'));
    assert.equal(await run(() => window.workerAnswers.length), 2, 'changed choices require a fresh answer');
    await run(() => window.changeWorkerOption());
    await replyToMaya();
    await wait(() => document.querySelector('.ph-worker-reply')?.textContent.includes('Postgres'));
    assert.equal(await run(() => document.querySelector('.ph-worker-reply textarea').value), '');
    assert.equal(await run(() => window.workerAnswers.length), 2, 'the earlier selection cannot authorize the new choice');
    await run(() => { window.releaseSnapshot = null; window.deferSnapshot = true; });
    await replyToMaya();
    await wait(() => !!window.releaseSnapshot);
    await run(() => window.workerIdle());
    await run(() => new Promise(resolve => requestAnimationFrame(() => resolve(true))));
    await run(() => window.releaseSnapshot());
    await wait(() => document.querySelector('.ph-worker-reply .ph-send:enabled'));
    assert.equal(await run(() => document.querySelector('.ph-worker-reply textarea').value), 'sqlite');
    assert.ok(await run(() => document.body.innerText.includes('Check the question before sending again.')));
    await run(() => { window.failWorkerReply = true; });
    await replyToMaya();
    await wait(() => !!window.refuseReply);
    await run(() => window.workerIdle());
    await run(() => new Promise(resolve => requestAnimationFrame(() => resolve(true))));
    await run(() => window.refuseReply());
    await wait(() => document.querySelector('.ph-worker-reply .ph-send:enabled'));
    assert.ok(await run(() => document.body.innerText.includes('The worker paused before receiving your reply.')));
    const workerStatusAboveChat = () => document.querySelector('.ph-question-route').getBoundingClientRect().bottom <=
      document.querySelector('.alfred-dot-header').getBoundingClientRect().top + 1;
    assert.ok(await run(workerStatusAboveChat), 'failed replies leave the warning above the chat');
    assert.equal(await run(() => document.querySelector('.ph-worker-reply textarea').value), 'sqlite');
    assert.equal(await run(() => window.workerAnswers.length), 2);
    await run(() => { window.releaseSnapshot = null; window.deferSnapshot = true; });
    await replyToMaya();
    await wait(() => !!window.releaseSnapshot);
    await run(() => window.openAssistantNotification('alfred'));
    await wait(() => !document.querySelector('.ph-worker-reply'));
    await run(() => window.releaseSnapshot());
    await run(() => new Promise(resolve => requestAnimationFrame(() => resolve(true))));
    assert.equal(await run(() => window.workerAnswers.length), 2, 'leaving the worker conversation discards an in-flight read');

    await run(() => { window.workerDeleted = true; });
    for (const action of [undefined, 'apex.question.choice.0']) {
      await win.webContents.executeJavaScript(`window.openAssistantNotification('alfred', {hostId:'fixture-host', roomId:'room', taskId:'task', runId:'run-2', request:'request-1'}, ${JSON.stringify(action)}, ['SQLite'])`);
      await wait(() => document.querySelector('.ph-question-route [role="alert"]')?.textContent === 'This thread is no longer available.');
      assert.ok(await run(workerStatusAboveChat), 'unavailable question status stays above the chat');
      await run(() => [...document.querySelectorAll('.ph-question-route button')].find(button => button.textContent === 'Back to Alfred').click());
      await wait(() => !document.querySelector('.ph-question-route'));
      assert.equal(await run(() => window.workerAnswers.length), 2);
    }
    await run(() => { window.workerDeleted = false; });

    const openAvatar = () => run(() => document.querySelector('[aria-label="Alfred options"]').click());
    const selectOption = label => win.webContents.executeJavaScript(`[...document.querySelectorAll('.alfred-avatar-menu button')].find(button => button.textContent.trim() === ${JSON.stringify(label)}).click()`);
    assert.ok(await run(() => {
      const avatar = document.querySelector('.alfred-dot-header .alfred-dot-avatar').getBoundingClientRect();
      const name = document.querySelector('.alfred-dot-header .alfred-dot-name').getBoundingClientRect();
      return name.top >= avatar.bottom + 4;
    }), 'Alfred header avatar and name pill stay cleanly separated');
    assert.deepEqual(await run(() => {
      const trigger = document.querySelector('.alfred-avatar-trigger');
      const machine = document.getElementById(trigger.getAttribute('aria-describedby'));
      const label = machine?.getBoundingClientRect();
      const header = document.querySelector('.alfred-dot-header').getBoundingClientRect();
      const call = document.querySelector('.alfred-dot-call').getBoundingClientRect();
      return { machine: machine?.textContent, visible: !!label && label.width > 0 && machine.scrollWidth <= machine.clientWidth,
        fits: trigger.getBoundingClientRect().left >= header.left && trigger.getBoundingClientRect().right <= call.left };
    }), { machine:'Test Mac', visible:true, fits:true }, 'multi-machine chats name the selected host before sending');
    await openAvatar();
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').innerText.includes('Backup Server')), false);
    assert.ok(await run(() => {
      const name = document.querySelector('.alfred-dot-header .alfred-dot-name').getBoundingClientRect();
      const bounds = document.querySelector('.alfred-avatar-menu').getBoundingClientRect();
      return bounds.width >= 230 && bounds.left >= 0 && bounds.right <= innerWidth && bounds.top >= name.bottom + 4;
    }), 'the glass dropdown fits a narrow phone below the name pill');
    // On its side a phone is too short for six rows in one column: Pause, the last, was cut off.
    const upright = win.getContentSize();
    win.setContentSize(852, 393);
    await wait(() => innerWidth === 852 && innerHeight === 393);
    assert.deepEqual(await run(() => {
      const menu = document.querySelector('.alfred-avatar-menu'), box = menu.getBoundingClientRect();
      return { scrolls: menu.scrollHeight > menu.clientHeight, onScreen: box.left >= 0 && box.right <= innerWidth && box.bottom <= innerHeight,
        cut: [...menu.children].filter(row => row.tagName === 'BUTTON' && row.getBoundingClientRect().bottom > box.bottom).map(row => row.textContent.trim()) };
    }), { scrolls: false, onScreen: true, cut: [] }, 'every row of the menu shows on a phone on its side');
    win.setContentSize(...upright);
    while (await run(() => innerWidth) !== upright[0]) await new Promise(resolve => setTimeout(resolve, 20));
    await selectOption('Computers');
    const computersView = await run(() => {
      const menu = document.querySelector('.alfred-avatar-menu');
      return { text: menu.textContent, overflows: menu.scrollWidth > menu.clientWidth };
    });
    assert.equal(computersView.overflows, false, 'Computers cards fit the narrow popover without horizontal overflow');
    assert.match(computersView.text, /Test Mac\s*Host\s*Online/);
    assert.match(computersView.text, /Work Mac\s*Linked/);
    assert.equal(computersView.text.includes('Backup Server'), false, 'unlinked paired computers stay out of Alfred Computers');
    assert.equal(computersView.text.includes('apex-assistant'), false, 'host folders stay out of Alfred Computers');
    assert.equal(computersView.text.includes('apex-deck'), false, 'host folders stay out of Alfred Computers');
    assert.equal(computersView.text.includes('/Users/test/work'), false, 'linked machine folders stay out of Alfred Computers');
    assert.equal(computersView.text.includes('Edit project access'), false, 'duplicate Edit project access button stays out of Alfred Computers');
    assert.equal(computersView.text.includes('Delete'), false);
    await run(() => document.querySelector('[aria-label="Alfred options"]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').hidden === false), false);

    await openAvatar();
    await run(() => document.querySelector('.apex-agent-tabpanel').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })));
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').hidden), true);

    await openAvatar();
    await selectOption("Alfred's memory");
    await wait(() => document.querySelector('dialog[open][aria-label="Alfred’s memory"]'));
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').hidden), true);
    await run(() => document.querySelector('dialog [aria-label="Back to Alfred"]').click());

    await openAvatar();
    await selectOption("Alfred's browser");
    await wait(() => document.querySelector('.personal-browser')?.textContent.includes('Live browser fixture'));
    assert.match(await run(() => document.querySelector('.personal-browser-page').textContent), /No page preview is available/);
    await run(() => document.querySelector('.personal-browser-close').click());
    await openAvatar();
    await selectOption('Edit Alfred');
    await wait(() => document.querySelector('dialog.assistant-creation[open] [aria-label="Assistant name"]'));
    await run(() => document.querySelector('[aria-label="Close assistant settings"]').click());
    await openAvatar();
    await selectOption('Pause');
    await wait(() => window.pauseRequest?.paused === true && window.pauseRequest?.assistantId === 'alfred');
    await openAvatar();
    await wait(() => document.querySelector('.alfred-avatar-menu')?.textContent.includes('Resume'));
    await selectOption('Resume');
    await wait(() => window.pauseRequest?.paused === false);
    await openAvatar();
    await selectOption('Set as start screen');
    await win.reload();
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Alfred');
    await wait(() => document.querySelector('[aria-label="Alfred options"]'));
    await openAvatar();
    await selectOption('Remove as start screen');
    await win.reload();
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Threads');

    await win.loadURL(url + '?worker');
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Threads');
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('[aria-label="Message Alfred"]'));
    await run(() => window.openAssistantNotification('alfred', { hostId: 'fixture-host', roomId: 'room', taskId: 'task', runId: 'run-2', request: 'request-2' }));
    await wait(() => document.querySelector('.ph-alfred .ph-worker-reply')?.textContent.includes('Which database?'));
    assert.equal(await run(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel), 'Alfred');
    assert.equal(await run(() => !!document.querySelector('dialog[open],.qform-ask,.qform-options button')), false);
    await run(() => window.disconnectWorker());
    await wait(() => document.querySelector('.ph-question-route')?.textContent.includes('Connecting to the worker thread'));
    assert.equal(await run(() => !!document.querySelector('.ph-worker-reply,.qform-options button')), false, 'offline keeps unrelated questions out of this route');
    await run(() => document.querySelector('.ph-question-route button').click());
    await wait(() => !document.querySelector('.ph-question-route'));
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Alfred');

    for (const multi of [true, false]) {
      await win.loadURL(url + (multi ? '?setup&multi' : '?setup'));
      await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Threads');
      await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
      await wait(() => [...document.querySelectorAll('.ph-alfred button')].some(button => button.textContent === 'Set up Alfred'));
      await run(() => [...document.querySelectorAll('.ph-alfred button')].find(button => button.textContent === 'Set up Alfred').click());
      if (multi) {
        await wait(() => document.querySelectorAll('[aria-label="Choose a machine"] button').length === 2);
        assert.deepEqual(await run(() => [...document.querySelectorAll('[aria-label="Choose a machine"] button')].map(button => button.textContent).sort()), ['Studio Mac', 'Test Mac']);
        await run(() => [...document.querySelectorAll('[aria-label="Choose a machine"] button')].find(button => button.textContent === 'Studio Mac').click());
      }
      await wait(() => document.querySelector('dialog.assistant-creation[open] [aria-label="Assistant name"]'));
      assert.equal(await run(() => document.querySelector('.ph-tabs [aria-current="page"]').ariaLabel), 'Alfred');
    }

    await win.loadURL(url + '?unpaired');
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.ariaLabel === 'Threads');
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => [...document.querySelectorAll('button')].some(button => button.textContent === 'Pair a machine'));
    await run(() => [...document.querySelectorAll('button')].find(button => button.textContent === 'Pair a machine').click());
    await wait(() => document.querySelector('[aria-label="Back to Alfred"]'));
    await win.loadURL(url + '?shared&multi&away&delivery&offlineQueue');
    await wait(() => document.querySelector('.ph-tabs [aria-label="Alfred"]'));
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.ph-offline-queue > button') && document.querySelector('[aria-label="Message Alfred"]'));
    const toggleQueue = () => run(() => document.querySelector('.ph-offline-queue > button').click());
    assert.equal(await run(() => document.querySelector('.ph-offline-queue').innerText), 'Review outgoing messages (1)');
    await toggleQueue();
    await wait(() => document.querySelector('.ph-offline-queue [role="status"]')?.innerText.includes('Unlock'));
    assert.equal(await run(() => document.body.textContent.includes('Keep private until review')), false);
    await run(() => window.changeLock(false));
    await toggleQueue();
    await wait(() => document.querySelector('.ph-offline-queue .al-delivery p')?.innerText === 'Keep private until review');
    assert.deepEqual(await run(() => [...document.querySelectorAll('.ph-offline-queue code')].map(el => el.innerText)), ['studio-host','alfred']);
    assert.equal(await run(() => document.querySelector('.ph-offline-queue').innerText.includes('Retry')), false);
    assert.equal(await run(() => {
      const queue = document.querySelector('.ph-offline-queue').getBoundingClientRect();
      const composer = document.querySelector('[aria-label="Message Alfred"]').getBoundingClientRect();
      const tabs = document.querySelector('.ph-tabs').getBoundingClientRect();
      return innerWidth === 320 && composer.height > 0 && queue.top >= composer.bottom && queue.bottom <= tabs.top + 1;
    }), true);
    assert.ok(await run(() => {
      document.documentElement.setAttribute('data-keyboard', '');
      const hidden = !document.querySelector('.ph-offline-queue').getClientRects().length;
      document.documentElement.removeAttribute('data-keyboard');
      return hidden && document.querySelector('.ph-alfred').innerText.includes('Good morning.');
    }));
    await run(() => window.changeLock(true));
    await wait(() => !document.body.textContent.includes('Keep private until review'));
    await run(() => window.changeLock(false));
    await toggleQueue();
    await wait(() => document.querySelector('.ph-offline-queue .al-delivery'));
    await run(() => document.dispatchEvent(new Event('visibilitychange')));
    await wait(() => !document.querySelector('.ph-offline-queue .al-delivery'));
    await win.loadURL(url + '?shared&multi&away&delivery&offlineQueue&asleep');
    await wait(() => document.querySelector('.ph-tabs [aria-label="Alfred"]'));
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.ph-offline-queue > button') && !!window.changeLock);
    assert.equal(await run(() => !!document.querySelector('[aria-label="Message Alfred"]')), false);
    await run(() => window.changeLock(false));
    await toggleQueue();
    await wait(() => document.querySelector('.ph-offline-queue .al-delivery'));
    await run(() => [...document.querySelectorAll('.ph-offline-queue button')].find(button => button.innerText === 'Remove…').click());
    await run(() => [...document.querySelectorAll('.ph-offline-queue button')].find(button => button.innerText === 'Remove from queue').click());
    await wait(() => !document.querySelector('.ph-offline-queue'));
    assert.equal(await run(() => Object.keys(localStorage).some(key => key.startsWith('apex.alfred.outbox.'))), false);
    assert.equal(await run(() => !!document.querySelector('[aria-label="Message Alfred"]')), false);

    async function sharedSettings(query) {
      await win.loadURL(url + '?shared&multi' + query);
      await wait(() => document.querySelector('.ph-tabs [aria-label="Alfred"]'));
      await openFromMore('Agents');
      await wait(() => document.querySelector('[aria-label="Alfred settings on Studio Mac"]'));
      await run(() => document.querySelector('[aria-label="Alfred settings on Studio Mac"]').click());
      await wait(() => document.querySelector('.al-shared-choice'));
    }
    await sharedSettings('&readOnly');
    assert.match(await run(() => document.querySelector('.al-shared-choice').innerText), /read-only access/);
    assert.equal(await run(() => !!document.querySelector('.al-shared-choice button')), false);
    await sharedSettings('');
    assert.match(await run(() => document.querySelector('.al-shared-choice').innerText), /queue messages offline/);
    assert.deepEqual(await run(() => [...document.querySelectorAll('.al-shared-choice code')].map(el => el.textContent)), ['studio-host','alfred']);
    await sharedSettings('&delivery');
    await run(() => document.querySelector('.al-shared-choice button').click());
    await wait(() => document.querySelector('.al-shared-choice button')?.textContent === 'Stop using as default');
    await win.loadURL(url + '?shared&multi&away');
    await wait(() => document.querySelector('.ph-tabs [aria-label="Alfred"]'));
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.al-shared-unavailable')?.innerText.includes('Open Alfred on Test Mac'));
    assert.match(await run(() => document.querySelector('.al-shared-unavailable').innerText), /Alfred · Studio Mac/);
    assert.equal(await run(() => !!document.querySelector('[aria-label="Message Alfred"]')), false);
    await wait(() => document.querySelector('[aria-label="Draft for Alfred"]'));
    await run(() => {
      const original=Storage.prototype.setItem;
      Storage.prototype.setItem=function(key,value) {
        if (key.startsWith('apex.alfred.outbox.')) throw new Error('Full');
        original.call(this,key,value);
      };
      window.restoreStorage=()=>{ Storage.prototype.setItem=original; };
      const field=document.querySelector('[aria-label="Draft for Alfred"]');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(field,'Keep for Studio');
      field.dispatchEvent(new Event('input',{bubbles:true}));
    });
    await run(() => [...document.querySelectorAll('.al-shared-unavailable button')].find(b => b.innerText === 'Queue on this device').click());
    await wait(() => document.querySelector('.al-shared-unavailable [role=alert]')?.innerText.includes('storage'));
    assert.equal(await run(() => document.querySelector('[aria-label="Draft for Alfred"]').value),'Keep for Studio');
    await run(() => window.restoreStorage());
    await run(() => [...document.querySelectorAll('.al-shared-unavailable button')].find(b => b.innerText === 'Queue on this device').click());
    await wait(() => document.querySelector('.al-delivery')?.innerText.includes('Queued on this device'));
    assert.equal(await run(() => document.querySelector('[aria-label="Draft for Alfred"]').value),'');
    assert.equal(await run(() => document.querySelector('.al-delivery p').innerText),'Keep for Studio');
    assert.equal(await run(() => !!document.querySelector('.ph-offline-queue')), false);
    await run(() => [...document.querySelectorAll('.al-delivery button')].find(b => b.innerText === 'Remove…').click());
    await run(() => [...document.querySelectorAll('.al-delivery button')].find(b => b.innerText === 'Remove from queue').click());
    await wait(() => !document.querySelector('.al-delivery'));
    await run(() => {
      const field=document.querySelector('[aria-label="Draft for Alfred"]');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(field,'Unsent for Studio');
      field.dispatchEvent(new Event('input',{bubbles:true}));
    });
    await run(() => [...document.querySelectorAll('.al-shared-unavailable button')].find(b => b.innerText === 'Open Alfred on Test Mac').click());
    await wait(() => document.querySelector('.ph-alfred')?.innerText.includes('Good morning.'));
    assert.notEqual(await run(() => document.querySelector('[aria-label="Message Alfred"]').value),'Unsent for Studio');
    await win.loadURL(url + '?shared&multi');
    await wait(() => document.querySelector('.ph-tabs [aria-label="Alfred"]'));
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.ph-alfred')?.innerText.includes('Studio only.'));
    assert.equal(await run(() => document.querySelector('.ph-alfred').innerText.includes('Good morning.')), false);
    assert.equal(await run(() => document.querySelector('[aria-label="Message Alfred"]').value),'Unsent for Studio');
    await win.loadURL(url + '?shared&multi&sameName');
    await wait(() => document.querySelector('.ph-tabs [aria-label="Alfred"]'));
    await run(() => document.querySelector('.ph-tabs [aria-label="Alfred"]').click());
    await wait(() => document.querySelector('.ph-alfred')?.innerText.includes('Studio only.'));
    assert.deepEqual(await run(() => {
      const host = document.querySelector('.alfred-dot-host');
      const label = document.querySelector('.alfred-dot-assistant');
      const range = document.createRange();
      const text = host.querySelector('bdi').firstChild;
      range.setStart(text, text.length - 1);
      range.setEnd(text, text.length);
      const end = range.getBoundingClientRect(), box = host.getBoundingClientRect();
      return { width: innerWidth, machine: host.textContent, clipped: host.scrollWidth > host.clientWidth,
        suffix: end.left >= box.left && end.right <= box.right + 1, name: label.scrollWidth <= label.clientWidth };
    }), { width:320, machine:'Downstairs Development Computer 2', clipped:true, suffix:true, name:true });
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
}

test('the phone Alfred tab opens from Agents, keeps drafts and leaves work in the conversation', { timeout: 120000 }, async () => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'phone-alfred-tab-'));
  const server = await createServer({
    cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error',
    plugins: [{ name: 'phone-alfred-tab-fixture', configureServer(vite) {
      vite.middlewares.use('/__phone_alfred', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await vite.transformIndexHtml('/__phone_alfred', fixture));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    await writeFile(main, '(' + scenario.toString() + ')(' + JSON.stringify('http://localhost:' + server.httpServer.address().port + '/__phone_alfred') + ')');
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await rm(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
