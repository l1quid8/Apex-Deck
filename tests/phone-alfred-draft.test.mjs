import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('phone Alfred restores text by Host and lane and clears only the acknowledged draft', { timeout: 120000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-alfred-draft-'));
  const route = '/phone-alfred-draft';
  const html = `<div id="root"></div><script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import { ApexAgentAll } from '/src/ApexAgentAll.tsx';
    import { PersonalAssistantsCollection } from '/src/usePersonalAssistants.ts';
    import { assistantIdentityKey } from '/src/assistantIdentity.ts';
    import { prefillAssistantComposer } from '/src/assistantComposerDrafts.ts';
    import { discardAlfredTextDraftsForMachine, moveAlfredDraftMachine, rememberAlfredDraftHost } from '/src/phone/alfredTextDraft.ts';
    import '/src/phone/phone.css';
    const root = createRoot(document.getElementById('root'));
    const params = new URLSearchParams(location.search);
    const hostId = params.get('host') || 'mac';
    const id = params.get('lane') || 'alfred';
    const phone = !params.has('desktop');
    const draftKey = assistantIdentityKey({ hostId, assistantId: id });
    const fixture = window.fixture = { sent: [] };
    const personal = {
      name: 'Alfred', hostName: hostId, offline: false,
      assistant: { id, hostId, name: 'Alfred', revision: 1, allowedFolders: [], tasks: [], messages: [
        { id: 'hint', role: 'assistant', kind: 'chat', text: 'Here are the notes.', at: Date.now() },
      ] },
      send: text => new Promise((resolve, reject) => {
        fixture.sent.push(text);
        fixture.accept = resolve;
        fixture.reject = () => reject(new Error('Host rejected the message'));
      }),
    };
    fixture.show = (key = 'chat') => root.render(React.createElement(ApexAgentAll, {
      key, draftKey, phone, personal, workspaces: [], monitors: [],
      onReply: async () => {}, onMutate: async () => {}, onSetUp() {}, onClose() {},
      saveAttachment: async (_lane, name) => '/attachments/' + name,
    }));
    fixture.unpair = (machineId, liveHostId) => discardAlfredTextDraftsForMachine(machineId, liveHostId);
    fixture.connected = (machineId, hostId) => rememberAlfredDraftHost(machineId, hostId);
    fixture.renamed = (from, to) => moveAlfredDraftMachine(from, to);
    fixture.type = text => {
      const input = document.querySelector('textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, text);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    if (params.has('move')) {
      const source = {hostId:'old-laptop', assistantId:'source'}, target = {hostId, assistantId:id};
      const attempt = params.get('move') === 'different' ? 'other-move' : 'tested-move';
      const rows = {
        laptop:{...personal.assistant,id:source.assistantId,hostId:source.hostId,archivedAt:100,
          ownerTransfer:{phase:'frozen',attempt:'tested-move',peer:target}},
        server:{...personal.assistant,ownerTransfer:{phase:'active',attempt,peer:source}},
      };
      const routes = Object.fromEntries(Object.entries(rows).map(([route, row]) => [route, {
        host:{connection:{get:()=>({status:{kind:'connected',hostId:row.hostId}})}},
        call:async cmd => {
          if (cmd !== 'personal_list') { fixture.sent.push(cmd); throw new Error(cmd); }
          return [row];
        },
      }]));
      const collection = new PersonalAssistantsCollection({
        device:'phone',hosts:Object.keys(routes).map(id=>({id,name:id,remote:true,transport:'paired'})),
        hostBackend:id => routes[id], offlineHost:id => id === 'laptop' && !params.has('both'),
      });
      await collection.refresh();
      Object.assign(personal, collection.lane(target));
      fixture.forget = () => collection.forgetRoute('server',[hostId]);
    }
    if (params.has('brief')) prefillAssistantComposer(draftKey, 'Prepare the first brief');
    fixture.show();
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), logLevel: 'error', server: { port: 0 },
    plugins: [{ name: 'phone-alfred-draft', configureServer(server) {
      server.middlewares.use(route, async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await server.transformIndexHtml(route, html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        try {
          const win = new BrowserWindow({ show: false, webPreferences: { backgroundThrottling: false } });
          const base = 'http://localhost:${server.httpServer.address().port}${route}';
          const run = fn => win.webContents.executeJavaScript('(' + fn + ')()');
          const wait = async fn => {
            for (let i = 0; i < 300; i++) {
              if (await run(fn)) return;
              await new Promise(resolve => setTimeout(resolve, 20));
            }
            throw Error('Timed out ' + fn);
          };
          const open = async (params = '') => {
            await win.loadURL(base + params);
            await wait(() => !!document.querySelector('textarea'));
          };
          const value = () => run(() => document.querySelector('textarea').value);
          const type = text => win.webContents.executeJavaScript('window.fixture.type(' + JSON.stringify(text) + ')');
          const send = () => run(() => document.querySelector('.assistant-phone-send').click());
          const stored = async text => {
            const encoded = JSON.stringify(text);
            await wait(new Function('return Object.values(localStorage).some(value => value.includes(' + encoded + '))'));
          };
          const draft = '  //review these notes  ';
          await open();
          await run(() => document.querySelector('[aria-label="TL;DR mode"]').click());
          await run(() => document.querySelector('.action-disclosure').click());
          await wait(() => !!document.querySelector('.message-menu:not([hidden]) .quote'));
          await run(() => document.querySelector('.message-menu:not([hidden]) .quote').click());
          await wait(() => !!document.querySelector('.apex-agent-reply-quote'));
          await run(() => {
            const input = document.querySelector('input[type=file]');
            const files = new DataTransfer();
            files.items.add(new File(['notes'], 'notes.txt', { type: 'text/plain' }));
            input.files = files.files;
            input.dispatchEvent(new Event('change', { bubbles: true }));
          });
          await wait(() => !!document.querySelector('.attachment'));
          await type(draft);
          await stored(draft);
          await open('?host=other');
          assert.equal(await value(), '', 'another Host has a separate draft');
          await open('?lane=other');
          assert.equal(await value(), '', 'another assistant lane has a separate draft');
          await open('?desktop');
          assert.equal(await value(), '', 'desktop does not load the phone draft');
          await type('desktop text');
          await open();
          assert.equal(await value(), draft, 'relaunch restores the exact text');
          assert.equal(await run(() => document.querySelector('[aria-label="TL;DR mode"]').getAttribute('aria-pressed')), 'false');
          assert.equal(await run(() => !!document.querySelector('.apex-agent-reply-quote')), false);
          assert.equal(await run(() => !!document.querySelector('.attachment')), false);

          await send();
          await wait(() => window.fixture.sent.length === 1);
          await open();
          assert.equal(await value(), draft, 'relaunch during an unacknowledged send keeps the draft');
          await send();
          await wait(() => window.fixture.sent.length === 1);
          await run(() => window.fixture.reject());
          await wait(() => document.body.textContent.includes('Host rejected the message'));
          assert.equal(await value(), draft, 'failed send restores even escaped slash text exactly');
          await open();
          assert.equal(await value(), draft, 'rejected draft survives relaunch');

          await send();
          await wait(() => window.fixture.sent.length === 1);
          await run(() => window.fixture.show('remounted-chat'));
          await wait(() => document.querySelector('textarea').value === '');
          await type(draft);
          await run(() => window.fixture.accept());
          await wait(() => !document.querySelector('.assistant-phone-send').disabled);
          await open();
          assert.equal(await value(), draft, 'an older acknowledgement leaves a new draft with identical words');

          await send();
          await wait(() => window.fixture.sent.length === 1);
          await run(() => window.fixture.accept());
          await wait(() => !!document.querySelector('.ph-call-mic') && !document.querySelector('.ph-call-mic').disabled);
          await open();
          assert.equal(await value(), '', 'Host acknowledgement clears the sent draft on relaunch');

          await type(draft);
          await send();
          await wait(() => window.fixture.sent.length === 1);
          await type('x');
          await type('');
          await run(() => window.fixture.reject());
          await wait(() => document.body.textContent.includes('Host rejected the message'));
          assert.equal(await value(), draft, 'a box emptied again during a failed send gets the message back');
          await open();
          assert.equal(await value(), draft, 'the restored message survives relaunch');
          await send();
          await wait(() => window.fixture.sent.length === 1);
          await type('newer words');
          await run(() => window.fixture.reject());
          await wait(() => document.body.textContent.includes('Host rejected the message'));
          assert.equal(await value(), 'newer words', 'a failed send never overwrites newer text');
          await open('?host=other');
          await type('other machine draft');
          await stored('other machine draft');
          await open();
          await run(() => window.fixture.unpair('mac', 'mac'));
          await open();
          assert.equal(await value(), '', 'unpairing a connected machine removes its saved draft');
          assert.equal(await run(() => Object.keys(localStorage).filter(key => key.includes('"mac"')).length), 0);
          await open('?host=other');
          assert.equal(await value(), 'other machine draft', 'unpairing one machine keeps the draft for another machine');

          // The phone's machine id differs from the Host id the drafts are filed under,
          // and the machine is offline when it is unpaired.
          await open('?host=host-abc');
          await type('offline machine draft');
          await stored('offline machine draft');
          await run(() => window.fixture.connected('phone-qr-1', 'host-abc'));
          await run(() => window.fixture.renamed('phone-qr-1', 'studio'));
          await open('?host=other');
          await run(() => window.fixture.unpair('studio'));
          assert.equal(await run(() => Object.keys(localStorage).filter(key => key.includes('host-abc')).length), 0, 'offline unpair removes drafts under the remembered Host id');
          assert.equal(await run(() => localStorage.getItem('apex-deck.phone.alfred-text-hosts.v1')), null, 'unpair forgets the remembered Host ids');
          await open('?host=host-abc');
          assert.equal(await value(), '', 'the offline machine draft does not come back');
          await open('?host=other');
          assert.equal(await value(), 'other machine draft', 'offline unpair keeps the draft for another machine');

          await open('?lane=created&brief');
          assert.equal(await value(), 'Prepare the first brief');
          await stored('Prepare the first brief');
          await open('?lane=created');
          assert.equal(await value(), 'Prepare the first brief', 'the roster prefill also survives relaunch');

          const destination = '?host=new-server&lane=target';
          const previous = () => run(() => document.querySelector('.assistant-prior-draft')?.textContent);
          await open('?host=old-laptop&lane=source');
          await type('Prior notes\\n\\nAttached file: /local-only/file.txt');
          await stored('Prior notes');
          await open(destination);
          await type('Keep this draft');
          await stored('Keep this draft');
          await open(destination + '&move=unverified');
          assert.equal(await previous(), undefined);
          await open(destination + '&move=tested&both');
          assert.match(await previous(), /Prior notes/);
          await open(destination + '&move=tested');
          assert.equal(await value(), 'Keep this draft');
          assert.match(await previous(), /Prior notes/);
          assert.doesNotMatch(await previous(), /local-only|file.txt/);
          assert.equal(await run(() => Object.values(localStorage).filter(v => v.includes('Prior notes')).length), 1);
          await type('Newer edit');
          await run(() => document.querySelector('.assistant-prior-draft button').click());
          assert.equal(await value(), 'Newer edit\\n\\nPrior notes');
          assert.deepEqual(await run(() => window.fixture.sent), []);
          await open(destination + '&move=different');
          assert.equal(await previous(), undefined);
          await open(destination + '&move=tested');
          assert.equal(await value(), 'Newer edit\\n\\nPrior notes');
          assert.equal(await run(() => window.fixture.forget()), true);
          await open(destination + '&move=tested');
          assert.equal(await previous(), undefined);
          win.destroy();
          app.exit(0);
        } catch (error) {
          console.error(error.stack);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
});
