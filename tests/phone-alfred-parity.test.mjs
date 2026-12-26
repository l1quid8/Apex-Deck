import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('phone Alfred shows live and saved steps and sends suggestions in the current Host mode', { timeout: 120_000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-alfred-parity-'));
  const html = `<div id="root"></div><script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import { ApexAgentAll } from '/src/ApexAgentAll.tsx';
    import '/src/phone/phone.css';
    import { hostConnectionStore } from '/src/hostConnections.ts';
    const root = createRoot(document.getElementById('root'));
    const f = window.fixture = { sent: [], listeners: new Set(), settingsListeners: new Set(), stepsReads: [] };
    f.connection = hostConnectionStore('local', 'Mac');
    f.connection.setStatus({kind:'connected',hostId:'mac'});
    const backend = {
      host: {connection: f.connection},
      call: (command, args) => {
        if (command === 'settings_load') return new Promise(resolve => { f.resolveSettings = resolve; });
        if (command !== 'personal_steps') throw new Error(command);
        f.stepsReads.push(args);
        if (args.eventId === 'missing') return Promise.reject(new Error('Steps are no longer available.'));
        return Promise.resolve({
          by: 'alfred', seq: 0, todo: [], dropped: 0,
          steps: ['Opening the project', 'Checking the results', 'Summarizing'].map((label, index) => ({
            key: String(index), parent: null, kind: 'command', label, folder: null,
            detail: '', output: null, status: 'done', exit_code: null, duration_ms: null,
          })),
        });
      },
      onSettingsChanged: async callback => {
        f.settingsListeners.add(callback);
        return () => f.settingsListeners.delete(callback);
      },
    };
    f.changeMode = replySuggestions => {
      for (const cb of f.settingsListeners) cb({ replySuggestions });
    };
    const subscribe = async callback => {
      f.listeners.add(callback);
      return () => f.listeners.delete(callback);
    };
    backend.onAssistantStream = subscribe;
    const working = { id: 'active', requestId: 'one', source: { kind: 'human' }, state: 'processing' };
    const queued = { id: 'queued', requestId: 'two', source: { kind: 'human' }, state: 'received' };
    f.render = (events, offline = false, phoneTab = true, taskContext, messages = []) => root.render(React.createElement(ApexAgentAll, {
      key: f.mount, draftKey: f.draftKey,
      phone: phoneTab, phoneTab, subscribeToAssistantSteps: offline ? undefined : subscribe,
      phoneAssistantBackend: offline ? undefined : backend,
      voiceBackend: phoneTab ? undefined : backend,
      workspaces: [], monitors: [], taskContext,
      personal: {
        name: 'Alfred', hostName: 'Mac', offline, routeHostId: f.routeHostId,
        assistant: { id: 'alfred', hostId: f.owner ?? 'mac', tasks: f.tasks ?? [], messages, events },
        send: async text => { f.sent.push(text); await f.sendPending; },
        readSteps: eventId => backend.call('personal_steps', { assistantId: 'alfred', eventId }),
      },
      onReply: async () => {}, onMutate: async () => {}, onSetUp() {}, onClose() {},
    }));
    f.working = working;
    f.queued = queued;
    f.activeMessage = { id: 'human', eventId: 'active', at: 1, role: 'human', kind: 'chat', text: 'Check the results' };
    f.messages = [
      { id: 'previous', eventId: 'missing', at: 1, role: 'assistant', kind: 'chat', text: 'Previous reply', stepCount: 2, nextSteps: ['Old suggestion'] },
      { id: 'latest', eventId: 'done', at: 2, role: 'assistant', kind: 'chat', text: 'Test report', stepCount: 3, nextSteps: ['Run checks', 'Explain the output', 'Summarize'] },
    ];
    f.update = (assistantId, eventId, text, kind = 'work') => {
      for (const cb of f.listeners) cb({ assistantId, eventId, text, kind });
    };
    f.type = value => {
      const input = document.querySelector('textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, value);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    f.render([]);
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), logLevel: 'error', server: { port: 0 },
    plugins: [{ name: 'alfred-parity', configureServer(server) {
      server.middlewares.use('/alfred-parity', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await server.transformIndexHtml('/alfred-parity', html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => { try {
        const win = new BrowserWindow({ show: false, width: 393, height: 852, webPreferences: { backgroundThrottling: false } });
        const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
        const wait = async fn => {
          for (let i = 0; i < 400; i++) {
            if (await run(fn)) return;
            await new Promise(r => setTimeout(r, 25));
          }
          const details = await run(() => {
            const el=document.querySelector('.apex-agent-tabpanel');
            return [document.body.innerText.slice(0,240),el?.clientHeight,el?.scrollHeight,el?.scrollTop,window.fixture.mount];
          });
          throw Error('Timed out ' + fn + JSON.stringify(details));
        };
        await win.loadURL(${JSON.stringify(new URL('/alfred-parity', server.resolvedUrls.local[0]).href)});
        await wait(() => !!document.querySelector('textarea'));
        await wait(() => window.fixture.listeners.size === 1);
        assert.equal(await run(() => !!document.querySelector('.ph-working-toggle')), false);
        await run(() => {
          const f = window.fixture;
          f.update('alfred', 'active', 'Starting the reply');
          f.render([f.working, f.queued]);
        });
        await wait(() => document.querySelector('textarea').placeholder === 'Queue for Alfred…');
        await run(() => document.querySelector('.ph-working-toggle').click());
        await wait(() => document.querySelector('.ph-steps li')?.textContent === 'Starting the reply');
        await run(() => window.fixture.type('/plan'));
        await wait(() => document.querySelector('.assistant-phone-send')?.getAttribute('aria-label') === 'Send');
        await run(() => window.fixture.type('Check the tests next'));
        await wait(() => document.querySelector('.assistant-phone-send')?.disabled === false);
        assert.equal(await run(() => document.querySelector('.assistant-phone-send').getAttribute('aria-label')), 'Queue for Alfred. It goes when Alfred finishes');
        await run(() => document.querySelector('.assistant-phone-send').click());
        await wait(() => window.fixture.sent.length === 1);
        assert.deepEqual(await run(() => window.fixture.sent), ['Check the tests next']);
        await wait(() => window.fixture.listeners.size === 1);
        await run(() => {
          const f = window.fixture;
          f.update('other', 'active', 'Wrong assistant');
          f.update('alfred', 'queued', 'Wrong turn');
          f.update('alfred', 'active', 'Partial reply', 'text');
          f.update('alfred', 'active', 'Opening the project');
          f.update('alfred', 'active', 'Opening the project');
          f.update('alfred', 'active', 'Checking the results');
        });
        await wait(() => document.querySelectorAll('.ph-steps li').length === 3);
        assert.deepEqual(await run(() => [...document.querySelectorAll('.ph-steps li')].map(el => el.textContent)), ['Starting the reply', 'Opening the project', 'Checking the results']);
        await run(() => {
          const f = window.fixture;
          f.routeHostId = 'new-route';
          f.render([f.working, f.queued]);
        });
        await wait(() => !document.querySelector('.ph-steps'));
        await run(() => window.fixture.render([window.fixture.queued]));
        await wait(() => document.querySelector('textarea').placeholder === 'Message Alfred…' && !document.querySelector('.ph-steps'));
        await run(() => window.fixture.render([window.fixture.working], true));
        await wait(() => document.querySelector('.ph-live').textContent.includes('Waiting for connection'));
        assert.equal(await run(() => document.querySelector('textarea').placeholder), 'Message Alfred…');
        await wait(() => window.fixture.listeners.size === 0);
        await run(() => window.fixture.render([window.fixture.working], false, true, { id: 'x', project: 'Project', label: 'Task', send: async () => {} }));
        await wait(() => document.querySelector('textarea').placeholder === 'Reply to this task…');
        await run(() => window.fixture.render([window.fixture.working], false, false));
        await wait(() => !document.querySelector('.alfred-dot-header'));
        assert.equal(await run(() => document.querySelector('textarea').placeholder), 'Message Alfred…');

        await run(() => {
          const f = window.fixture;
          f.render([], false, true, undefined, f.messages);
        });
        await wait(() => document.querySelectorAll('.work-steps-toggle').length === 2);
        assert.equal(await run(() => document.querySelectorAll('.reply-next-step').length), 0);
        assert.deepEqual(await run(() => window.fixture.stepsReads), []);
        await run(() => document.querySelector('[data-message-id="latest"] .work-steps-toggle').click());
        await wait(() => document.querySelectorAll('[data-message-id="latest"] .work-steps-step').length === 3);
        assert.deepEqual(await run(() => window.fixture.stepsReads), [{ assistantId: 'alfred', eventId: 'done' }]);
        await run(() => document.querySelector('[data-message-id="previous"] .work-steps-toggle').click());
        await wait(() => document.querySelector('[data-message-id="previous"] .work-steps-note')?.textContent === 'Steps are no longer available.');
        await wait(() => window.fixture.settingsListeners.size === 1 && !!window.fixture.resolveSettings);
        await run(() => {
          const f = window.fixture;
          f.changeMode('off');
          f.resolveSettings({ replySuggestions: 'next_steps' });
        });
        assert.equal(await run(() => document.querySelectorAll('.reply-next-step').length), 0);
        await run(() => window.fixture.changeMode('decision_card'));
        assert.equal(await run(() => document.querySelectorAll('.reply-next-step').length), 0);
        await run(() => window.fixture.changeMode('next_steps'));
        await wait(() => document.querySelectorAll('[data-message-id="latest"] .reply-next-step').length === 3);
        assert.equal(await run(() => document.querySelectorAll('[data-message-id="previous"] .reply-next-step').length), 0);
        await run(() => {
          const f = window.fixture;
          f.tasks = [
            { id: 'task', goal: 'Check build', status: 'done', createdAt: 1, updatedAt: 4,
              receipts: [{ phase: 'verified', outputExcerpt: 'Build completed' }] },
          ];
          const result = { id: 'result', taskId: 'task', at: 1, role: 'assistant', kind: 'result', text: 'Build completed' };
          f.render([], false, true, undefined, [...f.messages, result]);
        });
        await wait(() => document.querySelector('[data-message-id="result"]')?.textContent.includes('Build completed'));
        assert.equal(await run(() => document.querySelectorAll('[data-message-id="latest"] .reply-next-step').length), 3);
        await run(() => {
          const f = window.fixture;
          f.tasks = [];
          f.render([], false, true, undefined, f.messages);
        });
        await run(() => window.fixture.changeMode('unknown'));
        await wait(() => !document.querySelector('.reply-next-step'));
        await run(() => window.fixture.changeMode('next_steps'));
        await wait(() => document.querySelectorAll('.reply-next-step').length === 3);
        await run(() => {
          const f = window.fixture;
          f.render([f.working], false, true, undefined, f.messages);
        });
        await wait(() => !!document.querySelector('.ph-working-toggle'));
        await run(() => window.fixture.changeMode('off'));
        await wait(() => !document.querySelector('.reply-next-step'));
        await run(() => {
          const f = window.fixture;
          f.messages = [...f.messages, { id: 'finished', at: 3, role: 'assistant', kind: 'chat', text: 'Finished', nextSteps: ['Run checks', 'Open the report', 'Summarize'] }];
          f.render([], false, true, undefined, f.messages);
        });
        await wait(() => !!document.querySelector('[data-message-id="finished"]'));
        assert.equal(await run(() => document.querySelectorAll('.reply-next-step').length), 0);
        await run(() => window.fixture.changeMode('next_steps'));
        await wait(() => document.querySelectorAll('[data-message-id="finished"] .reply-next-step').length === 3);
        assert.equal(await run(() => document.querySelectorAll('[data-message-id="latest"] .reply-next-step').length), 0);
        await run(() => window.fixture.type('Keep my draft'));
        // v39: a Next step goes into the box after what you typed, to edit before sending.
        await run(() => document.querySelector('.reply-next-step').click());
        await wait(() => document.querySelector('textarea').value === 'Keep my draft Run checks');
        await wait(() => document.activeElement === document.querySelector('textarea'));
        assert.deepEqual(await run(() => window.fixture.sent), ['Check the tests next'], 'tapping a Next step sends nothing');
        await run(() => {
          const f = window.fixture;
          const oldHostReply = { id: 'old', at: 4, role: 'assistant', kind: 'chat', text: 'No feed on this host' };
          f.render([], false, true, undefined, [...f.messages, oldHostReply]);
        });
        await wait(() => !!document.querySelector('[data-message-id="old"]'));
        assert.equal(await run(() => document.querySelectorAll('.reply-next-step').length), 0);
        await run(() => {
          const f = window.fixture;
          f.render([], false, true, undefined, [{ id: 'old-only', at: 4, role: 'assistant', kind: 'chat', text: 'Old Host' }]);
        });
        await wait(() => !!document.querySelector('[data-message-id="old-only"]'));
        assert.equal(await run(() => document.querySelectorAll('.work-steps-toggle, .reply-next-step').length), 0);

        await run(() => {
          const f = window.fixture;
          f.render([f.working], false, false, undefined, [f.activeMessage]);
        });
        await wait(() => !document.querySelector('.alfred-dot-header') && window.fixture.listeners.size === 1);
        await run(() => window.fixture.update('alfred', 'active', 'Running the checks'));
        await wait(() => document.querySelector('small[role="status"]')?.textContent === 'Running the checks');
        await run(() => window.fixture.connection.setStatus({ kind: 'resync' }));
        await wait(() => !document.body.innerText.includes('Running the checks') && !window.fixture.listeners.size);
        await run(() => window.fixture.connection.setStatus({kind:'connected',hostId:'mac'}));
        await wait(() => window.fixture.listeners.size === 1);
        await run(() => window.fixture.update('alfred', 'active', 'Back on the same host'));
        await wait(() => document.body.innerText.includes('Back on the same host'));
        await run(() => {
          const f = window.fixture;
          const failed = { id: 'failure', at: 2, role: 'system', kind: 'update', text: 'Reply stopped by you.' };
          f.render([{ ...f.working, state: 'failed' }], false, false, undefined, [f.activeMessage, failed]);
        });
        await wait(() => document.body.textContent.includes('Reply stopped by you.'));
        assert.equal(await run(() => document.querySelector('small[role="status"]')?.textContent ?? null), null);

        await run(() => {
          const f = window.fixture;
          f.render([f.working], true, false, undefined, [f.activeMessage]);
        });
        await wait(() => !document.body.textContent.includes('Reply stopped by you.'));
        await run(() => window.fixture.update('alfred', 'active', 'Offline or stale progress'));
        assert.equal(await run(() => document.querySelector('small[role="status"]')?.textContent ?? null), null);
        await run(() => {
          const f = window.fixture;
          f.owner = 'server';
          f.render([f.working], false, false, undefined, [f.activeMessage]);
        });
        await wait(() => window.fixture.listeners.size === 1);
        assert.equal(await run(() => document.body.innerText.includes('Running the checks')), false);
        await run(() => {
          const f = window.fixture;
          document.getElementById('root').className = 'ph-app';
          f.mount=1;
          f.draftKey='server-alfred';
          f.history = n => Array.from({length:n}, (_, i) => ({id:'reply-'+i,role:'assistant',kind:'chat',at:i+1,text:'Saved message '+i}));
          f.show=n=>f.render([],false,true,undefined,f.history(n));
          f.show(0);
        });
        const atEnd = () => {
          const el=document.querySelector('.apex-agent-tabpanel');
          return el && el.scrollHeight > el.clientHeight && el.scrollHeight - el.scrollTop - el.clientHeight < 2;
        };
        await wait(() => document.querySelector('.alfred-dot-header') && !document.querySelector('[data-message-id]'));
        await run(() => window.fixture.show(30));
        await wait(() => document.querySelector('[data-message-id="reply-29"]'));
        await wait(atEnd);
        await run(() => {const f=window.fixture;f.mount++;f.show(45)});
        await wait(() => document.querySelector('[data-message-id="reply-44"]'));
        await wait(atEnd);
        await run(() => {
          const el=document.querySelector('.apex-agent-tabpanel');
          el.dispatchEvent(new WheelEvent('wheel',{bubbles:true,deltaY:-100}));
          el.scrollTop=104;
          el.dispatchEvent(new Event('scroll'));
        });
        await run(() => {const f=window.fixture;f.mount++;f.show(60)});
        await wait(() => document.querySelector('[data-message-id="reply-59"]'));
        await wait(() => Math.abs(document.querySelector('.apex-agent-tabpanel').scrollTop - 104) < 2);
        app.exit(0);
      } catch (error) { console.error(error); app.exit(1); } });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    try { await server.close(); } finally { fs.rmSync(temp, { recursive: true, force: true }); }
  }
});
