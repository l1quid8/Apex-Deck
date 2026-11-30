// Loaded by the isolated desktop smoke shell.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

export async function runSmoke(win) {
  const temp = path.dirname(process.env.APEX_DECK_DATA_DIR);
  const project = path.join(temp, 'project');
  const log = path.join(project, 'deliveries.jsonl');
  const provider = path.join(project, 'provider.mjs');
  const start = '@Sam Begin installer verification';
  const held = '@Sam Check the installer signature';
  const parallel = '@Maya Check the release notes';
  fs.writeFileSync(log, '');
  fs.writeFileSync(provider, `
    import fs from 'node:fs';
    const prompt = fs.readFileSync(0, 'utf8');
    const recipient = process.argv[2];
    const text = [...prompt.matchAll(/^\\[User\\]: (.*)$/gm)].at(-1)?.[1];
    fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify({ recipient, text }) + '\\n');
    if (text === ${JSON.stringify(start)}) await new Promise(resolve => setTimeout(resolve, 60000));
    console.log(recipient + ' fixture reply');
  `);
  const profiles = ['Sam', 'Maya'].map(name => ({
    id: name.toLowerCase(), display_name: name,
    backend: { kind: 'cli', program: process.env.INSTALLER_QA_NODE, args: [provider, name] },
  }));
  const deliveries = () => fs.readFileSync(log, 'utf8').split('\n').filter(Boolean).map(line => JSON.parse(line));
  const page = code => win.webContents.executeJavaScript(`(async()=>{${code}})()`, true);
  async function until(label, check) {
    const deadline = Date.now() + 15000;
    do {
      if (await check()) return;
      await sleep(60);
    } while (Date.now() < deadline);
    throw Error(`Timed out waiting for ${label}. Deliveries ${JSON.stringify(deliveries())}. UI ${await page('return document.body.innerText.slice(-2500)')}`);
  }
  async function send(text) {
    await page(`document.querySelector('.composer textarea').focus(); return true;`);
    await win.webContents.insertText(text);
    assert.equal(await page("return document.querySelector('.composer textarea').value"), text);
    win.webContents.sendInputEvent({ type: 'keyDown', keyCode: 'Return' });
    win.webContents.sendInputEvent({ type: 'keyUp', keyCode: 'Return' });
    await until('submitted composer', () => page("return document.querySelector('.composer textarea').value === ''"));
  }
  await until('desktop Host', () => page("return Boolean(window.__deck && !__deck.backend.demo && !document.querySelector('.loading'))"));
  await until('project Host connection', () => page("return __deck.backend.machines.connection('qa-host').get().status.kind === 'connected'"));
  await page(`
    await __deck.backend.machines.get('qa-host').roomCreate('installer-qa', ${JSON.stringify(profiles)}, {policy:'mention',max_bot_hops:0}, ${JSON.stringify(project)});
    await __deck.backend.machines.get('qa-host').call('chat_update_meta', {id:'installer-qa',title:'Installer QA'});
    return true;`);
  const sidebarRow = "document.querySelector('[data-pane-row=installer-qa]')";
  await until('Installer QA in sidebar', () => page(`return ${sidebarRow}?.textContent.includes('Installer QA')`));
  await page(`${sidebarRow}.click(); return true;`);
  await until('Installer QA composer', () => page("return document.body.innerText.includes('Installer QA') && Boolean(document.querySelector('.composer textarea')) && !document.querySelector('.thread-chat .loading')"));
  await send(start);
  const initial = { recipient: 'Sam', text: start };
  const mayaDelivery = { recipient: 'Maya', text: parallel };
  const samDelivery = { recipient: 'Sam', text: held };
  const hostMessages = () => page(`return (await __deck.backend.machines.get('qa-host').roomState('installer-qa')).snapshot.transcript.map(m => m.text)`);
  await until('Sam provider invocation', () => deliveries().length > 0);
  await until('Stop Sam button', () => page(`return !!document.querySelector('button[aria-label="Stop Sam"]')`));
  await page(`document.querySelector('button[aria-label="Stop Sam"]').click(); return true;`);
  await until('Sam alone visibly paused', () => page(`return !!document.querySelector('.chip-pause [aria-label="Resume Sam"]') && !document.querySelector('.chip-pause [aria-label="Resume Maya"]')`));
  await send(held);
  const heldRow = "document.querySelector('.queued-inline .q-for')?.textContent";
  await until('paused Sam row', () => page(`return /Paused for.*Sam/.test(${heldRow})`));
  assert.deepEqual(deliveries(), [initial]);
  assert.ok(!(await hostMessages()).includes(held));
  await send(parallel);
  await until('Maya provider reply', () => page("return document.querySelector('.transcript')?.innerText.includes('Maya fixture reply')"));
  assert.deepEqual(deliveries(), [initial, mayaDelivery]);
  assert.match(await page(`return ${heldRow}`), /Paused for.*Sam/);
  console.log('PASS Sam held with zero follow-up deliveries while Maya received exactly one');
  await page(`const resume = [...document.querySelectorAll('.queued-inline button')].find(b => b.textContent === 'Resume');
    resume.click(); resume.click(); return true;`);
  await until('Sam provider reply', () => page("return document.querySelector('.transcript')?.innerText.includes('Sam fixture reply')"));
  await until('empty queue and idle Host', () => page("return !document.querySelector('.queued-inline') && (await __deck.backend.machines.get('qa-host').roomState('installer-qa')).active.length === 0"));
  assert.deepEqual(deliveries(), [initial, mayaDelivery, samDelivery]);
  assert.equal((await hostMessages()).filter(text => text === held).length, 1);
  console.log('PASS double Resume, provider deliveries', JSON.stringify(deliveries()));
  fs.writeFileSync(path.join(temp, 'passed'), 'ok');
  return 0;
}
