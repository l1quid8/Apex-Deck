import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

// Alfred is chat only: the brief names threads and opens them, and never asks for an answer with buttons.
const now = Date.now(), min = 60_000;
const claude = { id: 'claude', display_name: 'Claude', persona: '', backend: { kind: 'agent', tool: 'claude', model: 'opus' }, appearance: { seed: 'claude', color: '#80ceca' }, access: 'full' };
const threads = { pricing: 'Pricing page', audit: 'Checkout audit', signup: 'Signup form', nightly: 'Nightly tests', copy: 'Homepage copy', invoices: 'Invoice export', search: 'Search index' };
const work = (threadId, ago, extra) => ({ threadId, title: threads[threadId], who: ['Claude'], projectName: 'Website', at: now - ago * min, progress: null, now: null, failed: false, ...extra });
const action = (id, text, ago, extra) => ({ id, text, place: 'Website', at: now - ago * min, undo: null, undone: false, fixed: null, ...extra });
const machine = {
  hostId: 'studio-host', paired: true,
  capabilities: ['assistant_workspace_v4', 'alfred_home_v1', 'alfred_chat_work_v1'],
  session: { version: 1, workspaces: [{ id: 'web', name: 'Website', path: '/web' }], panes: Object.entries(threads).map(([id, title]) => ({ id, workspaceId: 'web', kind: 'chat', title })), profiles: [claude], profileRevision: 0 },
  rooms: Object.fromEntries(Object.keys(threads).map((id) => [id, { participants: [claude], options: { policy: 'mention', max_bot_hops: 2 }, transcript: [], pins: [], compaction: null, usage: {} }])),
  assistant: {
    id: 'alfred', hostId: 'studio-host', name: 'Alfred', revision: 1, adminTrust: 'fullAdmin', counters: { event: 1, message: 3 }, allowedFolders: [], machines: [], projects: [], tasks: [], facts: [], rules: [],
    messages: [
      { id: 'old', role: 'assistant', kind: 'chat', at: now - 90 * min, text: 'Nothing needs you right now. 1 finished.', card: { kind: 'brief' } },
      { id: 'ask', role: 'human', kind: 'chat', at: now - 2 * min, text: 'Catch me up', eventId: 'e1' },
      { id: 'new', role: 'assistant', kind: 'chat', at: now - min, text: 'Three things need you: Claude needs your OK. 5 finished. 1 running.', eventId: 'e1', card: { kind: 'brief' } },
    ],
  },
  home: {
    at: now, watches: [], activity: { needsYou: 0, text: '1 task waiting for a Mac to wake.' },
    needs: [
      { id: 'pricing:req-1', threadId: 'pricing', threadTitle: threads.pricing, projectName: 'Website', why: 'This thread asks before Claude does something risky.', since: now - 6 * min, from: 'thread', need: { kind: 'approval', request: 'req-1', participant: 'claude', who: 'Claude', title: 'Publish the new prices', detail: 'npm run publish', risky: true } },
      { id: 'pd-1', threadId: null, threadTitle: '', projectName: 'web', why: 'Access is Ask first.', since: now - 8 * min, from: 'alfred', decisionId: 'pd-1', decisionKind: 'approve', paramsHash: 'h1', title: 'Email the invoice to Sam', detail: 'To: sam', risky: true },
    ],
    jobs: [
      { id: 'job-1', workspace: 'web', thread: 'audit', title: 'Audit the checkout flow', status: 'Ready for review', needsYou: true, listedInNeeds: false, at: now - 9 * min },
      { id: 'job-2', workspace: 'web', thread: 'search', title: 'Rebuild the search index', status: 'Running', needsYou: false, listedInNeeds: false, at: now - 2 * min },
    ],
    finished: [work('audit', 9), work('signup', 12), work('nightly', 20, { failed: true }), work('copy', 45), work('invoices', 70)],
    running: [work('search', 2, { progress: [2, 5], now: 'Rebuilding the index' })],
    actions: [
      action('ar-1', 'Archived “Old launch plan”', 3, { undo: 'ar-1' }),
      action('approved-1', 'Approved a request in “Pricing page”', 30, { fixed: 'Already ran' }),
    ],
  },
};

const commands = (host) => {
  // What is going on now arrives only once the test calls host.wake(), however fast the computer running it is.
  const awake = new Promise((resolve) => { host.wake = resolve; });
  return {
    personal_list: () => [host.assistant],
    personal_get: () => host.assistant,
    personal_home: () => awake.then(() => host.home),
    personal_admin_undo: ({ assistantId, receiptId }) => {
      host.calls.push(['undo', assistantId, receiptId]);
      Object.assign(host.home.actions.find((item) => item.undo === receiptId), { undo: null, undone: true });
      return { id: receiptId };
    },
  };
};

const alfred = String.raw`
    const text=selector=>run('document.querySelector('+JSON.stringify(selector)+')?.innerText.replace(/\\s+/g," ").trim()??null');
    const tap=async selector=>{ await until('!!document.querySelector('+JSON.stringify(selector)+')',selector); await run('document.querySelector('+JSON.stringify(selector)+').click()'); };
    await tap('.ph-tabs [aria-label^="Alfred"]');
`;

test('phone: the newest brief names each thread, and a tap opens it', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-alfred-brief', machine, commands, alfred + String.raw`
    await until('!!document.querySelector(".al-brief")','the brief');
    assert.equal(await text('.al-brief'),'Three things need you: Claude needs your OK. 5 finished. 1 running.','until the machine answers, it keeps the words it was sent with');
    await run('window.host.wake()');
    await until('!!document.querySelector(".al-brief h3")','the threads to load');
    assert.match(await text('.al-brief h3'),/Three things need you\.$/);
    await sleep(800); // It brings itself into view for the first 600 ms, and never again.
    const view=await run('(()=>{const box=s=>document.querySelector(s).getBoundingClientRect();return {header:box(".alfred-dot-header").bottom,top:box(".al-brief h3").top,bottom:box(".al-brief h3").bottom,screen:innerHeight};})()');
    assert.ok(view.top>=view.header&&view.bottom<view.screen/2,'it opens on its headline: '+JSON.stringify(view));
    // Every button there is. A thread's name is its button; nothing here approves, declines or answers.
    const buttons=()=>run('[...document.querySelectorAll(".al-brief button")].map(b=>b.innerText.trim().split("\\n")[0])');
    assert.deepEqual(await buttons(),['Publish the new prices','Audit the checkout flow','Signup form','Nightly tests','Homepage copy','Show 1 more','Search index']);
    const words=await text('.al-brief');
    for(const part of ['Needs you','Claude in Pricing page','Ready for review','Finished','Did not finish','Running now','2 of 5 done','1 task waiting for a Mac to wake.']) assert.ok(words.includes(part),part+' in '+words);
    assert.match(words,/Email the invoice to Sam.*What needs approval\?/,'what Alfred asked for says how to answer it');
    assert.equal(await run('document.querySelectorAll(".al-brief").length'),1);
    assert.ok(await run('document.body.innerText.includes("Nothing needs you right now. 1 finished.")'),'an older brief keeps its own words');

    for(const width of [393,320]) {
      win.setContentSize(width,width===320?700:852);
      await until('innerWidth==='+width);
      const layout=await run('(()=>{const b=document.querySelector(".al-brief"),box=b.getBoundingClientRect();return {overflow:document.documentElement.scrollWidth-innerWidth,left:box.left,right:innerWidth-box.right,short:[...b.querySelectorAll("button")].filter(x=>x.getBoundingClientRect().height<44).map(x=>x.innerText)};})()');
      assert.ok(layout.overflow<=0&&layout.left>=0&&layout.right>=0,JSON.stringify(layout));
      assert.deepEqual(layout.short,[],'every row is big enough to tap');
      await shot('alfred-brief-'+width);
    }
    await press('.al-brief','Show 1 more');
    await until('document.querySelector(".al-brief").innerText.includes("Invoice export")','the rest of the finished threads');

    await run('[...document.querySelectorAll(".al-brief button")].find(b=>b.innerText.includes("Nightly tests")).click()');
    await until('document.querySelector(".ph-nav-title")?.textContent.includes("Nightly tests")','the thread to open');
    await tap('[aria-label="Back to Alfred"]');
    await until('!document.querySelector(".ph-nav-title")?.textContent.includes("Nightly tests")&&(document.querySelector(".al-brief")?.getBoundingClientRect().height??0)>0','Back to return to Alfred');
  `);
});

test('phone: Recent actions in Settings undoes what Alfred did', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-alfred-undo', machine, commands, alfred + String.raw`
    await tap('.alfred-avatar-trigger');
    await press('.alfred-avatar-menu','Settings');
    await until('document.querySelector(".al-screen h1")?.textContent==="Settings"','Settings');
    await press('.al-screen','Recent actions');
    await run('window.host.wake()');
    await until('document.querySelector(".al-screen h1").textContent==="Recent actions"&&document.querySelector(".al-screen").innerText.includes("Old launch plan")','the list');
    const row=words=>'[...document.querySelectorAll(".al-screen .al-row")].find(r=>r.innerText.includes('+JSON.stringify(words)+'))';
    assert.match(await run(row('Approved a request')+'.innerText'),/Already ran/);
    assert.equal(await run(row('Approved a request')+'.querySelector("button")'),null,'only what can be undone offers it');
    await shot('alfred-recent-actions');
    await calls();
    await press('.al-screen','Undo');
    await until(row('Old launch plan')+'.innerText.includes("Undone")','the row to say it was undone');
    assert.deepEqual(await calls(),[['undo','alfred','ar-1']]);
    assert.equal(await run(row('Old launch plan')+'.querySelector("button")'),null);
    await shot('alfred-recent-actions-undone');

    await tap('.al-screen [aria-label="Back"]');
    await until('document.querySelector(".al-screen h1").textContent==="Settings"','Back to Settings');
    assert.match(await run('document.activeElement.textContent'),/^Recent actions/,'back on the row it came from');
  `);
});
