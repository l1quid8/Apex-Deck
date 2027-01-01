import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

const agent = { id: 'claude', display_name: 'Claude', persona: '', backend: { kind: 'agent', tool: 'claude', model: 'opus' }, appearance: { seed: 'claude', color: '#80ceca' }, access: 'full' };
const panes = ['Alpha', 'Bravo'].map((title) => ({ id: title.toLowerCase(), workspaceId: 'w', kind: 'chat', title }));
const machine = {
  capabilities: ['room_runner_v1'],
  session: { version: 1, workspaces: [{ id: 'w', name: 'Sample', path: '/sample' }], panes, profiles: [agent], profileRevision: 0 },
  rooms: Object.fromEntries(panes.map(({ id }) => [id, {
    participants: [agent], options: { policy: 'mention', max_bot_hops: 2 },
    transcript: [{ seq: 0, speaker: { kind: 'human' }, text: 'Earlier message', at: 1 }], pins: [], compaction: null, usage: {},
  }])),
};

/** Runs in the page: each command waits in `host.held` until the test lets it through or refuses it. */
const commands = (host) => {
  host.held = null;
  const hold = (reply) => new Promise((resolve, reject) => {
    host.held = {
      succeed() { host.held = null; resolve(reply); },
      fail() { host.held = null; reject(new Error('Command refused')); },
    };
  });
  navigator.canShare = () => false;
  navigator.share = () => hold();
  return {
    room_clear: () => hold(),
    room_runner_state: () => null,
    room_runners_list: () => ({ runners: {} }),
    // Over as soon as it starts, so the next one can start in the same thread.
    room_runner_start: ({ id, runner }) => hold({ applied: { ...runner, id: 'run', roomId: id, revision: 1, generation: 1, phase: 'ended', dismissed: true, reason: 'none', limitKind: null, checkpoint: null,
      usage: { turns: 0, invocations: 0, costMicros: 0, unknownCostTurns: 0, elapsedMs: 0 }, startedAt: 1, deadlineAt: 2, nextRunAt: null } }),
  };
};

const scenario = (text, button) => String.raw`
  const TEXT = ${JSON.stringify(text)}, BUTTON = ${JSON.stringify(button)};
  const value = () => run(box + '.value');
  const attached = (name) => '!!document.querySelector(' + JSON.stringify('.ph-composer [aria-label="Remove ' + name + '"]') + ')';
  const attach = async (name) => {
    await run('(()=>{const data=new DataTransfer();data.items.add(new File(["x"],' + JSON.stringify(name) + ',{type:"text/plain"}));' + box + '.dispatchEvent(new ClipboardEvent("paste",{clipboardData:data,bubbles:true}));})()');
    await until(attached(name), name + ' attached');
  };
  const detach = async (name) => {
    await run('document.querySelector(' + JSON.stringify('.ph-composer [aria-label="Remove ' + name + '"]') + ').click()');
    await until('!' + attached(name), name + ' removed');
  };
  const row = (label) => '[...document.querySelectorAll(".ph-composer-row")].find(b=>b.textContent.includes(' + JSON.stringify(label) + '))';
  const panel = async (label) => {
    await run('document.querySelector(".ph-add").click()');
    await until('!!' + row(label), label);
    await run(row(label) + '.click()');
  };
  const chips = () => run('document.querySelectorAll(".ph-skill-chips .skill-chip").length');
  const addSkill = async () => {
    await panel('Tools');
    await until('!!document.querySelector("[role=option]")', 'the skills');
    await run('document.querySelector("[role=option]").click()');
    await press('.ph-skills-foot', 'Done');
    await until('document.querySelectorAll(".ph-skill-chips .skill-chip").length===1', 'the skill chip');
  };
  const begin = async () => {
    if (BUTTON) {
      if (!await run('!!document.querySelector(".runner-start")')) await panel('Goal');
      await press('.runner-start', BUTTON);
    } else {
      await until('!!document.querySelector(".ph-send:not(:disabled)")', 'Send');
      await run('document.querySelector(".ph-send").click()');
    }
    await until('!!window.host.held', 'the command to be waiting');
  };
  const settle = async (how) => {
    await run('window.host.held.' + how + '()');
    await until('!document.querySelector(".ph-send[aria-label^=Sending]")', 'the command to finish');
    await sleep(300);
  };
  const back = async () => { await run('document.querySelector(".ph-nav-back").click()'); await until('!' + box); };
  const reset = async () => {
    for (const remove of ['.attachment-remove', '.skill-chip-remove']) {
      while (await run('!!document.querySelector(".ph-composer ' + remove + '")')) { await run('document.querySelector(".ph-composer ' + remove + '").click()'); await sleep(50); }
    }
    await type('');
  };

  await open('Alpha');
`;

const parts = {
  'new words and a new file stay': String.raw`
    await type(TEXT); await begin();
    await type('My next message'); await attach('new.txt');
    await settle('succeed');
    assert.equal(await value(), 'My next message');
    assert.equal(await run(attached('new.txt')), true, 'the new file stays');
  `,
  'the unchanged command clears, and file and skill changes stay': String.raw`
    await type(TEXT); await begin();
    await attach('new.txt'); await addSkill();
    await settle('succeed');
    assert.equal(await value(), '');
    assert.equal(await run(attached('new.txt')), true, 'the added file stays');
    assert.equal(await chips(), 1, 'the added skill stays');

    await type(TEXT); await begin();
    await detach('new.txt');
    await run('document.querySelector(".skill-chip-remove").click()');
    await settle('succeed');
    assert.equal(await value(), '');
    assert.equal(await run(attached('new.txt')), false, 'the removed file does not come back');
    assert.equal(await chips(), 0, 'the removed skill does not come back');
  `,
  'the box empties when nothing changed, and a failure keeps everything': String.raw`
    await type('  ' + TEXT + '  '); await begin();
    await settle('succeed');
    assert.equal(await value(), '', 'spaces around the command clear too');

    await type(TEXT); await attach('kept.txt'); await begin();
    await settle('fail');
    assert.equal(await value(), TEXT);
    assert.equal(await run(attached('kept.txt')), true);
  `,
  'another thread is left alone': String.raw`
    await type(TEXT); await begin();
    await back(); await open('Bravo');
    await type(TEXT + ' in Bravo'); await attach('bravo.txt');
    await settle('succeed');
    assert.equal(await value(), TEXT + ' in Bravo');
    assert.equal(await run(attached('bravo.txt')), true);
    await back(); await open('Alpha');
    await until(box + '.value===""', 'Alpha to have lost only its command');
  `,
};

const ways = [
  ['/goal', '/goal ship the docs'],
  ['/loop', '/loop 10m check the build'],
  ['/clear', '/clear'],
  ['/export', '/export'],
  // The goal drops the trailing space and gains a capital, so the box must be compared with what was typed.
  ['Start goal', 'keep working on the login bug until it is fixed', 'Start goal'],
];

for (const [name, text, button = null] of ways) {
  const steps = Object.entries(parts).map(([what, code]) => `console.log(${JSON.stringify(what)}); await reset(); { ${code} }`).join('\n');
  test(`phone ${name}: what you type, attach or remove while it runs stays`, { timeout: 150000 }, () => withPhoneApp('phone-command-draft', machine, commands, scenario(text, button) + steps));
}
