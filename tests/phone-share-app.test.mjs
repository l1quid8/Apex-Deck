// The whole phone app against a fake share inbox and a fake machine. Every `restart()` is what iOS does when
// it closes the app: the page and sessionStorage are gone, localStorage and the App Group inbox are not.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

const html = `<div id="root"></div><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { Capacitor } from '@capacitor/core';
  const load = (key, empty) => JSON.parse(localStorage.getItem(key) ?? 'null') ?? empty;
  const inbox = () => load('fixture.inbox', []);
  const saveInbox = list => localStorage.setItem('fixture.inbox', JSON.stringify(list));
  const f = window.fixture = { calls: [], native: [], flags: load('fixture.flags', {}), hold: null };
  const native = {
    list: () => ({ batches: f.flags.locked ? [] : inbox() }),
    readFile: ({ batchId, storedName }) => {
      if (f.flags.readFails) throw Object.assign(new Error('Could not read'), { code: '' });
      return { base64: btoa(batchId + storedName) };
    },
    assign: ({ batchId, destination }) => { saveInbox(inbox().map(b => b.id === batchId ? { ...b, assigned: destination } : b)); return { ok: true }; },
    unassign: ({ batchId }) => { saveInbox(inbox().map(b => b.id === batchId ? { ...b, assigned: undefined } : b)); return { ok: true }; },
    consume: ({ batchId }) => {
      if (f.flags.consumeFails) throw new Error('App is locked.');
      saveInbox(inbox().filter(b => b.id !== batchId));
      return { ok: true };
    },
    addListener: () => ({}), removeListener: () => ({}),
  };
  Capacitor.PluginHeaders = [{ name: 'ApexShareInbox', methods: Object.keys(native).map(name => ({ name, rtype: name.endsWith('Listener') ? 'callback' : 'promise' })) }];
  Capacitor.nativePromise = async (_plugin, method, options) => { f.native.push([method, options]); return native[method](options); };
  Capacitor.nativeCallback = async (_plugin, method, options, callback) => { if (options?.eventName === 'inboxChanged') f.changed = () => callback({}); return 1; };
  Capacitor.isNativePlatform = () => true;
  (window.Capacitor ??= {}).Plugins = { ...window.Capacitor.Plugins, ApexAppInfo: { getInfo: async () => ({ channel: 'stable', bundleId: 'dev.apexdeck.phone' }) } };

  // Capacitor looks for a plugin's native half when the app's code first loads, so that comes after it.
  const { PhoneApp } = await import('/src/phone/PhoneApp.tsx');
  const { machinesKey } = await import('/src/phoneRules.ts');
  await import('/src/phone/phone.css');
  const bot = { id: 'bot', display_name: 'Bot', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['[pass]'] } };
  const session = load('fixture.session', { version: 1, workspaces: [{ id: 'w', name: 'Project', path: '/tmp/project' }, { id: 'x', name: 'Other', path: '/tmp/other' }],
    panes: [{ id: 'r', workspaceId: 'w', kind: 'chat', title: 'First thread', activeAt: Date.now() }, { id: 's', workspaceId: 'w', kind: 'chat', title: 'Second thread', activeAt: Date.now() - 1000 }],
    profiles: [bot], activeWorkspace: 'w', focusedPane: 'r', section: 'threads', gridLayout: null });
  const alfred = { id: 'alfred', name: 'Alfred', hostId: 'h', revision: 1, allowedFolders: [], projects: [], tasks: [], messages: [{ id: 'first', role: 'assistant', kind: 'message', at: 1, text: 'Good morning.' }] };
  const capabilities = ['assistant_workspace_v4'];
  if (f.flags.handoff) capabilities.push('assistant_permissions_v1', 'assistant_delegation', 'assistant_conversation_handoff_v1');
  if (f.flags.delivery) {
    capabilities.push('alfred_delivery_v1');
    alfred.counters = {event:0,message:1};
    if (f.flags.holdDelivery) f.hold = 'personal_send_checked';
  }
  const owner = { hostId: 'local', cwd: '/tmp/project', workspaceId: 'w', conversationId: 'conversation' };
  const participants = [bot];
  window.WebSocket = class {
    listeners = {};
    constructor() { setTimeout(() => this.emit('open', {}), 0); }
    addEventListener(name, fn) { (this.listeners[name] ??= []).push(fn); }
    emit(name, event) { for (const fn of this.listeners[name] ?? []) fn(event); }
    close() { this.emit('close', {}); }
    send(line) {
      const frame = JSON.parse(line);
      f.calls.push(frame);
      let ok = null;
      switch (frame.cmd) {
        case 'hello': ok = { protocol: 1, host_id: 'h', boot_id: 'b', last_seq: 0, resumed: false, max_frame_bytes: 8 * 1024 * 1024, capabilities }; break;
        case 'session_load':
          f.updateProjects = (seq, hiddenId) => this.emit('message', { data: JSON.stringify({
            seq, event: 'session-changed',
            payload: { ...session, workspaces: session.workspaces.map(workspace => ({ ...workspace, hidden: workspace.id === hiddenId })) },
          }) });
          ok = session;
          break;
        case 'session_save': Object.assign(session, frame.args.session ?? {}); localStorage.setItem('fixture.session', JSON.stringify(session)); break;
        case 'room_state': ok = { snapshot: { participants, options: { policy: 'mention', max_bot_hops: 0 }, transcript: [], pins: [], usage: {}, changes: [] }, active: [], approvals: [], questions: [] }; break;
        case 'room_targets': ok = ['bot']; break;
        case 'save_attachment': ok = '/tmp/' + frame.args.name; break;
        case 'monitor_get': ok = f.flags.handoff && frame.args.workspaceId === owner.workspaceId ? owner : null; break;
        case 'assistant_tasks_list': ok = { workspaceId: owner.workspaceId, revision: 1, executions: [], tasks: [{
          id: 'task', owner, workspaceId: owner.workspaceId, status: 'needs_you', revision: 1, originalRequest: 'Check project', updatedAtMs: 1,
          lineage: { assistant: { hostId: alfred.hostId, assistantId: alfred.id }, project: { ...owner, hostId: alfred.hostId } },
        }] }; break;
        case 'personal_handoff_question': ok = { canContinue: true, workerName: 'Worker', text: 'Continue?', questionId: 'question', questionRevision: 1 }; break;
        case 'personal_list': ok = [alfred]; break;
        case 'personal_send': ok = { assistant: alfred }; break;
        case 'personal_send_checked': ok = { eventId: 'pe-1', assistant: alfred }; break;
        case 'library_list': case 'monitor_list': case 'agents_detect': case 'agent_models': case 'room_bot_models': case 'chat_list': ok = []; break;
      }
      const answer = () => this.emit('message', { data: JSON.stringify({ id: frame.id, ok }) });
      if (f.hold === frame.cmd) f.release = () => { f.hold = null; answer(); };
      else setTimeout(answer, 0);
    }
  };
  localStorage.setItem(machinesKey(), JSON.stringify([{ id: 'local', name: 'Test Mac', kind: 'mac', url: 'ws://fixture', token: 'token' }]));
  localStorage.setItem('apex-deck.phone.session.v1', JSON.stringify(session));
  createRoot(document.getElementById('root')).render(React.createElement(PhoneApp));
</script>`;

const scenario = `
  const { app, BrowserWindow } = require('electron');
  const assert = require('node:assert/strict');
  const url = process.env.SHARE_APP_URL;
  app.whenReady().then(async () => {
    const win = new BrowserWindow({ show: false, width: 430, height: 900, webPreferences: { backgroundThrottling: false } });
    win.webContents.on('console-message', (_e, ...args) => console.log(...args));
    const js = code => win.webContents.executeJavaScript(code);
    const run = (fn, ...args) => js('(' + fn.toString() + ')(...' + JSON.stringify(args) + ')');
    const wait = async (fn, ...args) => {
      for (let i = 0; i < 500; i++) { if (await run(fn, ...args)) return; await new Promise(r => setTimeout(r, 20)); }
      throw Error('Timed out on ' + fn + JSON.stringify(args) + ' ' + await run(() => document.body.innerText.slice(0, 1500)));
    };
    const settle = () => new Promise(r => setTimeout(r, 400));
    const restart = async () => {
      await settle();
      await run(() => sessionStorage.clear());
      await win.loadURL(url + '?' + Math.random());
      await wait(() => !!window.fixture && !!document.querySelector('.ph-tabs, .ph-composer, .ph-share-note'));
      await wait(() => window.fixture.calls.some(c => c.cmd === 'session_load'));
      await settle();
    };
    /** A fresh phone holding these shares. */
    const start = async (shares, flags = {}) => {
      await run((list, on) => {
        localStorage.clear();
        localStorage.setItem('fixture.flags', JSON.stringify(on));
        localStorage.setItem('fixture.inbox', JSON.stringify(list.map((share, at) => ({
          id: '170000000000' + at + '-' + share.name, createdAt: at, text: share.text ?? '', warnings: [],
          files: (share.files ?? []).map((name, n) => ({ id: 'f' + n, storedName: '0' + n + '-' + name, name, type: name.endsWith('.png') ? 'image/png' : 'text/plain', size: 4 })),
        }))));
      }, shares, flags);
      await restart();
    };
    const flag = (name, on) => run((key, value) => {
      window.fixture.flags[key] = value;
      localStorage.setItem('fixture.flags', JSON.stringify(window.fixture.flags));
    }, name, on);
    const inbox = () => run(() => JSON.parse(localStorage.getItem('fixture.inbox')).map(b => b.id.split('-')[1]));
    const asked = () => run(() => document.querySelector('.ph-share-note p')?.textContent ?? null);
    const pick = async title => {
      await wait(() => !!document.querySelector('.ph-share-fold'));
      await run(() => { const fold = document.querySelector('.ph-share-fold'); if (fold.getAttribute('aria-expanded') !== 'true') fold.click(); });
      await wait(() => !!document.querySelector('.ph-share-threads'));
      await run(() => { const more = document.querySelector('.ph-share-threads .ph-tl-section'); if (more && more.getAttribute('aria-expanded') !== 'true') more.click(); });
      await wait(name => [...document.querySelectorAll('.ph-share-threads .ph-tl-thread')].some(row => row.textContent.includes(name)), title);
      await run(name => [...document.querySelectorAll('.ph-share-threads .ph-tl-thread')].find(row => row.textContent.includes(name)).click(), title);
      await wait(() => !!document.querySelector('.ph-composer textarea'));
      await settle();
    };
    const pickRow = async at => {
      await wait(n => { const row = document.querySelectorAll('.ph-share > .ph-srow')[n]; return !!row && !row.disabled; }, at);
      await run(n => document.querySelectorAll('.ph-share > .ph-srow')[n].click(), at);
      await settle();
    };
    const open = async title => {
      await wait(name => [...document.querySelectorAll('.ph-tl-thread')].some(row => row.textContent.includes(name)), title);
      await run(name => [...document.querySelectorAll('.ph-tl-thread')].find(row => row.textContent.includes(name)).click(), title);
      await wait(() => !!document.querySelector('.ph-composer textarea'));
      await settle();
    };
    const box = () => run(() => ({
      text: document.querySelector('.ph-composer textarea, .apex-agent-all-input').value,
      files: document.querySelectorAll('.ph-draft-files .attachment, .apex-agent-all .attachments .attachment').length,
    }));
    const type = async text => {
      await run(value => {
        const input = document.querySelector('.ph-composer textarea, .apex-agent-all-input');
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }, text);
      await settle();
    };
    const removeFile = async () => { await run(() => document.querySelector('.ph-draft-files .attachment-remove, .apex-agent-all .attachments .attachment-remove').click()); await settle(); };
    const send = async () => {
      await wait(() => { const button = document.querySelector('.ph-send, .assistant-phone-send'); return !!button && !button.disabled; });
      await run(() => document.querySelector('.ph-send, .assistant-phone-send').click());
    };
    const sent = cmd => run(name => window.fixture.calls.filter(c => c.cmd === name).map(c => c.args), cmd);
    const steps = {
      async 'what was taken out or rewritten in a thread stays that way after a restart'() {
        await start([{ name: 'bug', text: 'Default is cramped', files: ['a.png', 'b.txt'] }]);
        assert.equal(await asked(), 'Default is cramped');
        await pick('First thread');
        assert.deepEqual(await box(), { text: 'Default is cramped', files: 2 });
        await removeFile();
        await type('Default looks cramped');
        await restart(); await open('First thread');
        assert.deepEqual(await box(), { text: 'Default looks cramped', files: 1 });
        await type('');
        await restart(); await open('First thread');
        assert.deepEqual(await box(), { text: '', files: 1 }, 'words cleared from the box do not come back');
        await removeFile();
        assert.deepEqual(await inbox(), [], 'nothing left of the share, so its copy goes');
      },
      async 'a sent share never comes back, even when deleting its copy fails'() {
        await start([{ name: 'note', text: 'Ship it', files: ['a.txt'] }], { consumeFails: true });
        await pick('First thread');
        await send();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'room_post_to' || c.cmd === 'room_post'));
        await wait(() => document.querySelector('.ph-composer textarea').value === '');
        assert.deepEqual(await inbox(), ['note']);
        await restart();
        assert.equal(await asked(), null);
        await open('Ship it');
        assert.deepEqual(await box(), { text: '', files: 0 });
        await flag('consumeFails', false);
        await run(() => window.fixture.changed());
        await settle();
        assert.deepEqual(await inbox(), [], 'the copy is deleted once that works again');
      },
      async 'sending one share leaves another that is waiting alone'() {
        await start([{ name: 'one', text: 'First share' }, { name: 'two', text: 'Second share' }]);
        await pick('First thread');
        assert.equal(await asked(), 'Second share');
        await pick('Second thread');
        await send();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'room_post_to' || c.cmd === 'room_post'));
        await settle();
        assert.deepEqual(await inbox(), ['one']);
        await restart(); await open('First thread');
        assert.equal((await box()).text, 'First share');
      },
      async 'a dismissed share can be brought back while another one waits'() {
        await start([{ name: 'one', text: 'First share' }, { name: 'two', text: 'Second share' }]);
        assert.equal(await asked(), 'First share');
        const close = () => run(() => [...document.querySelectorAll('.ph-sheet-title button')].at(-1).click());
        await close();
        await wait(() => document.querySelector('.ph-share-note p')?.textContent === 'Second share');
        const undoIsVisible = () => {
          const undo = document.querySelector('.ph-share-undo button');
          if (!undo) return false;
          const at = undo.getBoundingClientRect();
          return document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2) === undo && document.querySelectorAll('.ph-undo').length === 0;
        };
        assert.equal(await run(undoIsVisible), true, 'Undo is on Send to');
        await pickRow(1);
        assert.equal(await run(undoIsVisible), true, 'Undo stays reachable while choosing a project');
        await run(() => document.querySelector('.ph-share-undo button').click());
        await wait(() => document.querySelector('.ph-share-note p')?.textContent === 'First share');
        assert.deepEqual(await inbox(), ['one', 'two']);
      },
      async 'words too long for Alfred go to a thread instead, and a box that got too long says so'() {
        await start([{ name: 'long', text: 'a'.repeat(20481) }, { name: 'half', text: 'b'.repeat(12000) }, { name: 'rest', text: 'c'.repeat(12000) }]);
        await wait(() => document.querySelector('.ph-share > .ph-srow small')?.textContent.startsWith('Too long for Alfred'));
        assert.equal(await run(() => document.querySelector('.ph-share > .ph-srow').disabled), true);
        await pick('First thread');
        for (const said of [false, true]) {
          await pickRow(0);
          assert.equal(await run(() => document.querySelector('.ph-feedback')?.textContent.includes('too long to send to Alfred') ?? false), said);
        }
        for (const width of [320, 390]) {
          assert.equal(await run(size => {
            const frame = document.querySelector('.phone-frame');
            frame.style.width = size + 'px';
            const feedback = document.querySelector('.ph-feedback');
            const input = document.querySelector('.apex-agent-all-input').getBoundingClientRect();
            const row = feedback.getBoundingClientRect();
            const dismiss = feedback.querySelector('button').getBoundingClientRect();
            return getComputedStyle(feedback).position === 'static' && row.top >= input.bottom &&
              row.bottom <= frame.getBoundingClientRect().bottom && feedback.scrollWidth <= feedback.clientWidth &&
              dismiss.width >= 44 && dismiss.height >= 44;
          }, width), true, 'feedback stays clear of the input at ' + width);
        }
        await run(() => document.querySelector('.ph-feedback button').click());
        await wait(() => !document.querySelector('.ph-feedback'));
        assert.equal((await box()).text.length, 24002, 'nothing was cut');
      },
      async 'a shared command is sent as words and never run'() {
        await start([{ name: 'clear', text: '/clear' }]);
        await pick('First thread');
        await send();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'room_post_to' || c.cmd === 'room_post'));
        assert.equal((await sent('room_clear')).length, 0);
        assert.match(JSON.stringify([...await sent('room_post_to'), ...await sent('room_post')]), /"\\/clear"/);
      },
      async 'a read that fails keeps the share until it can be read'() {
        await start([{ name: 'photo', files: ['a.png'] }], { readFails: true });
        assert.equal(await asked(), null);
        assert.deepEqual(await inbox(), ['photo']);
        await flag('readFails', false);
        await run(() => window.fixture.changed());
        await wait(() => !!document.querySelector('.ph-share-note'));
      },
      async 'a new thread starts in the chosen project and keeps its share when moved'() {
        await start([{ name: 'idea', text: 'Try this', files: ['idea.png'] }]);
        const projectRows = () => [...document.querySelectorAll('.ph-sheet .ph-srow strong')].map(row => row.textContent);
        await pickRow(1);
        assert.deepEqual(await run(projectRows), ['Project', 'Other']);
        assert.deepEqual(await inbox(), ['idea']);
        assert.equal(await run(() => window.fixture.native.some(([method]) => method === 'assign')), false);
        await run(() => document.querySelector('.ph-sheet-title button[aria-label="Close"]').click());
        assert.equal(await asked(), 'Try this');

        await pickRow(1);
        await run(() => {
          const search = document.querySelector('input[aria-label="Search projects"]');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(search, 'other');
          search.dispatchEvent(new Event('input', { bubbles: true }));
        });
        assert.deepEqual(await run(projectRows), ['Other']);
        await run(() => document.querySelector('.ph-sheet .ph-srow').click());
        await wait(() => !!document.querySelector('.ph-composer textarea'));
        const title = () => run(() => document.querySelector('.ph-nav-title').getAttribute('aria-label'));
        assert.match(await title(), /Other on Test Mac/);
        assert.deepEqual(await box(), { text: 'Try this', files: 1 });
        assert.equal((await sent('save_attachment')).length, 0, 'files stay on the phone until Send');
        assert.equal(await run(() => window.fixture.native.find(([method]) => method === 'assign')?.[1].destination.workspaceId), 'x');

        await run(() => document.querySelector('.ph-nav-title').click());
        const row = name => [...document.querySelectorAll('.ph-sheet button')].find(button => button.textContent.includes(name));
        for (const name of ['Change project', 'Project']) {
          await wait(new Function('name', 'return !!(' + row + ')(name)'), name);
          await run(new Function('name', '(' + row + ')(name).click()'), name);
        }
        await settle();
        assert.match(await title(), /Project on Test Mac/);
        await restart();
        assert.equal(await asked(), null, 'it is back in its draft, not asked about again');
        assert.match(await run(() => localStorage.getItem('apex-deck.phone.share-drafts.v1')), /"workspaceId":"w"/);
        await wait(() => document.body.innerText.includes('Draft'));
        await run(() => [...document.querySelectorAll('button')].find(button => button.textContent.includes('Try this') || button.textContent.includes('Draft')).click());
        await wait(() => !!document.querySelector('.ph-composer textarea'));
        assert.match(await title(), /Project on Test Mac/);
        assert.deepEqual(await box(), { text: 'Try this', files: 1 });
      },
      async 'another share can join the unsent draft in its project'() {
        await start([{ name: 'one', text: 'First idea' }, { name: 'two', text: 'Second idea' }]);
        const chooseOther = () => run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find(button => button.querySelector('strong').textContent === 'Other').click());
        await pickRow(1);
        await chooseOther();
        await wait(() => document.querySelector('.ph-share-note p')?.textContent === 'Second idea');
        await pickRow(1);
        assert.deepEqual(await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].map(row => [row.querySelector('strong').textContent, row.disabled])), [['Project', true], ['Other', false]]);
        await run(() => window.fixture.updateProjects(20, 'x'));
        await wait(() => document.querySelector('.ph-sheet-text')?.textContent.includes('project is unavailable'));
        await run(() => document.querySelector('.ph-sheet-title button[aria-label="Close"]').click());
        assert.equal(await asked(), 'Second idea');
        assert.deepEqual(await inbox(), ['one', 'two']);

        await run(() => window.fixture.updateProjects(21, null));
        await pickRow(1);
        await chooseOther();
        await wait(() => !document.querySelector('.ph-sheet[aria-label="New thread in…"]'));
        assert.equal((await box()).text, 'First idea\\n\\nSecond idea');
      },
      async 'a share whose thread is gone is asked about again'() {
        await start([{ name: 'lost', text: 'Keep me' }]);
        await pick('Second thread');
        await run(() => {
          for (const key of ['fixture.session', 'apex-deck.phone.session.v1']) {
            const saved = JSON.parse(localStorage.getItem(key) ?? localStorage.getItem('apex-deck.phone.session.v1'));
            saved.panes = saved.panes.filter(pane => pane.id !== 's');
            localStorage.setItem(key, JSON.stringify(saved));
          }
        });
        await restart();
        assert.equal(await asked(), 'Keep me');
      },
      async 'a photo shared to Alfred stays on the phone until Send, and its copy stays until it is sent'() {
        await start([{ name: 'photo', files: ['a.png'] }, { name: 'later', text: 'Another one' }]);
        await pickRow(0);
        assert.equal((await box()).files, 1);
        assert.deepEqual(await inbox(), ['photo', 'later']);
        assert.equal((await sent('save_attachment')).length, 0, 'nothing leaves the phone before Send');
        await restart();
        assert.equal(await asked(), 'Another one');
        await pickRow(0);
        assert.deepEqual(await box(), { text: 'Another one', files: 1 }, 'the photo came back and the second share joined it');
        await run(() => { window.fixture.hold = 'personal_send'; });
        await send();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'personal_send'));
        assert.equal((await sent('save_attachment')).length, 1);
        assert.match((await sent('personal_send'))[0].text, /a\\.png/);
        assert.deepEqual(await inbox(), ['photo', 'later'], 'kept until the message is accepted');
        await run(() => window.fixture.release());
        await settle();
        assert.deepEqual(await inbox(), []);
        await restart();
        assert.equal(await asked(), null);
      },
      async 'a handoff Ask during upload leaves the shared photo for the Alfred draft'() {
        await start([{ name: 'photo', files: ['draft.png'], text: 'Inspect this photo' }], { delivery: true, handoff: true });
        await pickRow(0);
        await wait(() => !!document.querySelector('.assistant-handoff-composer input'));
        await run(() => { window.fixture.hold = 'save_attachment'; });
        await send();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'save_attachment'));
        await run(() => {
          const input = document.querySelector('.assistant-handoff-composer input');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Explain the question');
          input.dispatchEvent(new Event('input', { bubbles: true }));
        });
        await run(() => document.querySelector('.assistant-handoff-composer button').click());
        await wait(() => window.fixture.calls.some(c => c.cmd === 'personal_send_checked') &&
          !Object.keys(localStorage).some(key => key.startsWith('apex.alfred.outbox.')));
        assert.deepEqual((await sent('personal_send_checked')).map(c => c.text), ['Explain the question']);
        assert.deepEqual(await inbox(), ['photo']);
        await run(() => { window.fixture.release(); window.fixture.hold = 'personal_send_checked'; });
        await wait(() => window.fixture.calls.filter(c => c.cmd === 'personal_send_checked').length === 2);
        const [, draft] = await sent('personal_send_checked');
        assert.ok(draft.text.includes('Inspect this photo') && draft.text.includes('draft.png'));
        assert.deepEqual(await inbox(), ['photo']);
        await run(() => window.fixture.release());
        await wait(() => JSON.parse(localStorage.getItem('fixture.inbox')).length === 0);
        assert.equal(await run(() => window.fixture.native.filter(([method]) => method === 'consume').length), 1);
      },
      async 'an unconfirmed Alfred share stays in the inbox through restart and retries once with the same uploaded file'() {
        await start([{ name: 'photo', files: ['first.png'], text:'Please inspect' }], {delivery:true, holdDelivery:true});
        await pickRow(0);
        await send();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'personal_send_checked'));
        const [original] = await sent('personal_send_checked');
        assert.ok(original.text.includes('first.png'));
        assert.deepEqual(await inbox(),['photo']);
        assert.equal((await sent('save_attachment')).length,1);
        await restart();
        await wait(() => window.fixture.calls.some(c => c.cmd === 'personal_send_checked'));
        assert.equal(await asked(), null);
        assert.deepEqual(await inbox(),['photo']);
        assert.deepEqual(await sent('personal_send_checked'),[original]);
        assert.equal((await sent('save_attachment')).length,0);
        await run(() => window.fixture.release());
        await wait(() => JSON.parse(localStorage.getItem('fixture.inbox')).length === 0);
        await restart();
        assert.deepEqual(await inbox(),[]);
        assert.deepEqual(await sent('personal_send_checked'),[]);
      },
      async 'words and files taken out of Alfred stay out after a restart'() {
        await start([{ name: 'mix', text: 'Look at this', files: ['a.png', 'b.txt'] }]);
        await pickRow(0);
        assert.deepEqual(await box(), { text: 'Look at this', files: 2 });
        await removeFile();
        await type('');
        await restart();
        await wait(() => !!document.querySelector('.ph-tabs [aria-label^="Alfred"], .apex-agent-all-input'));
        await run(() => document.querySelector('.apex-agent-all-input') ?? document.querySelector('.ph-tabs [aria-label^="Alfred"]').click());
        await wait(() => document.querySelectorAll('.apex-agent-all .attachments .attachment').length === 1);
        assert.deepEqual(await box(), { text: '', files: 1 });
      },
    };
    try {
      await win.loadURL(url);
      const only = process.env.SHARE_APP_ONLY;
      let failed = 0;
      for (const [name, step] of Object.entries(steps)) {
        if (only && !name.includes(only)) continue;
        try { await step(); console.log('ok: ' + name); } catch (error) { failed++; console.error('FAILED: ' + name + '\\n' + error.stack); }
      }
      app.exit(failed ? 1 : 0);
    } catch (error) { console.error(error.stack); app.exit(1); }
  });
`;

test("shared notes survive restarts, failed deletes and sends in the phone app", { timeout: 300_000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "phone-share-app-"));
  const server = await createServer({
    cacheDir: path.join(temp, "cache"), logLevel: "error", server: { port: 0 },
    plugins: [{ name: "phone-share-app", configureServer(vite) {
      vite.middlewares.use("/phone-share-app", async (_req, res) => {
        res.setHeader("Content-Type", "text/html");
        res.end(await vite.transformIndexHtml("/phone-share-app", html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(main, scenario);
    const url = new URL("/phone-share-app", server.resolvedUrls.local[0]).href;
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 120_000, env: { ...process.env, SHARE_APP_URL: url } });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
