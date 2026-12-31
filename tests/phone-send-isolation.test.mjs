import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

const agent = { id: 'claude', display_name: 'Claude', persona: '', backend: { kind: 'agent', tool: 'claude', model: 'opus' }, appearance: { seed: 'claude', color: '#80ceca' }, access: 'full' };
const panes = ['Alpha', 'Bravo'].map(title => ({ id: title.toLowerCase(), workspaceId: 'w', kind: 'chat', title }));
const machine = {
  session: { version: 1, workspaces: [{ id: 'w', name: 'Sample', path: '/sample' }], panes, profiles: [agent], profileRevision: 0 },
  rooms: Object.fromEntries(panes.map(({ id }) => [id, {
    participants: [agent], options: { policy: 'mention', max_bot_hops: 2 },
    transcript: [{ seq: 0, speaker: { kind: 'human' }, text: 'Earlier message', at: 1 }], pins: [], compaction: null, usage: {},
  }])),
};

function commands(host) {
  host.pending = {};
  return {
    room_post_to: ({ id, text }) => {
      host.calls.push([id, text]);
      return new Promise((resolve, reject) => {
        host.pending[id] = {
          succeed() { host.say(id, { kind: 'human' }, text); resolve(); },
          fail() { reject(new Error('Message refused')); },
        };
      });
    },
  };
}

test('phone: two threads can send concurrently and each owns its pending button and draft', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-send-isolation', machine, commands, String.raw`
    const back = async () => {
      await run('document.querySelector(".ph-nav-back").click()');
      await until('!' + box);
    };
    const enabled = '!!document.querySelector(".ph-send:not(:disabled)")';
    const sending = '!!document.querySelector(".ph-send:disabled[aria-label^=Sending]")';
    const submit = async (id, text) => {
      await type(text);
      await until(enabled, id + ' can send');
      // Submit again immediately, before the disabled button can guard against a second send.
      await run('document.querySelector(".ph-send").click(); document.querySelector(".ph-composer").requestSubmit()');
      await until('!!host.pending.' + id);
      await until(sending);
    };

    await open('Alpha');
    await submit('alpha', 'First message');
    await back();
    await open('Bravo');
    await submit('bravo', 'Second message');
    await back();
    await open('Alpha');
    await until(sending, 'Alpha is still waiting');
    assert.equal(await run(box + '.value'), 'First message');

    await back();
    await open('Bravo');
    await run('host.pending.alpha.fail()');
    await until(sending);
    await back();
    await open('Alpha');
    await until('document.body.innerText.includes("Message refused")', 'Alpha sees its own failure on return');
    await until(enabled, 'Alpha can retry');
    assert.equal(await run(box + '.value'), 'First message');
    await back();
    await open('Bravo');
    await until(sending, 'Alpha failing did not unlock Bravo');
    assert.equal(await run(box + '.value'), 'Second message');

    await run('host.pending.bravo.succeed()');
    await until(box + '.value === ""', 'Bravo cleared its sent draft');
    await back();
    await open('Alpha');
    await until(enabled);
    assert.equal(await run(box + '.value'), 'First message', 'Bravo succeeding kept the failed Alpha draft');
    // A slow paste belongs to Alpha even after navigating away.
    await run('(()=>{const data=new DataTransfer();data.items.add(new File(["x"],"note.txt"));File.prototype.arrayBuffer=()=>new Promise(resolve=>{host.finishRead=()=>resolve(new ArrayBuffer(1))});'+box+'.dispatchEvent(new ClipboardEvent("paste",{clipboardData:data,bubbles:true}));})()');
    await until('!!document.querySelector(".ph-send:disabled[aria-label^=Attaching]")');
    await back();
    await open('Bravo');
    await type('Another message');
    await until(enabled, 'Bravo can send while Alpha reads a file');
    await run('host.finishRead()');
    await until(enabled);
    assert.deepEqual(await calls(), [['alpha', 'First message'], ['bravo', 'Second message']]);
  `);
});
