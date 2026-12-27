import test from 'node:test';
import assert from 'node:assert/strict';
import { CATALOG_ENTRIES, CATALOG_SECTIONS, entryPlace, searchSettings, CATALOG_PAGES, resolvePlace, groupSections, STUDIO_ANCHORS} from '../src/settingsCatalog.ts';

test('catalog preserves every existing feature from README coverage', () => {
  // Representative coverage from mockup README
  const required = [
    'mode','skin','accent','chips','effort','usage',
    'engine','voice','call-controls','provider-list','api-key',
    'connections','paired','ucu-enable','cursor','gateway-endpoint','extension-list','shortcut-list','updates'
  ];
  // We check that for each required substring there is at least one entry whose anchor or id contains it
  for (const id of required) {
    const found = CATALOG_ENTRIES.some(e=>e.anchorId.includes(id) || e.id.includes(id) || e.label.toLowerCase().includes(id.replace('-',' ')));
    assert.ok(found, `catalog must include ${id}`);
  }
});

test('the sidebar has nine sections in three groups', () => {
  assert.deepEqual(groupSections().map(group => group.map(s => s.label)), [
    ['General', 'Appearance', 'Voice'],
    ['Providers', 'Agents', 'Skills & extensions', 'Code'],
    ['Machines', 'About'],
  ]);
  assert.equal(groupSections().flat().length, CATALOG_SECTIONS.length);
});

test('names from older versions still lead to where their settings are now', () => {
  const at = (name) => { const place = resolvePlace(name); return place && (place.page ? `${place.section}/${place.page}` : place.section); };
  assert.deepEqual(Object.fromEntries(['hosts','computers','models','mods','extensions','calls','threads','git','terminal','data','phones','computer','gateway','worktrees','shortcuts','providers','appearance'].map(name => [name, at(name)])), {
    hosts: 'machines', computers: 'machines', models: 'providers', mods: 'skills', extensions: 'skills', calls: 'voice', threads: 'agents', git: 'agents', terminal: 'code', data: 'about',
    phones: 'machines/phones', computer: 'machines/computer', gateway: 'providers/gateway', worktrees: 'code/worktrees', shortcuts: 'code/shortcuts', providers: 'providers', appearance: 'appearance',
  });
  assert.equal(resolvePlace('unknown'), null);
});

test('every result on a page names the section that page belongs to', () => {
  for (const entry of CATALOG_ENTRIES.filter(e => e.page)) assert.equal(CATALOG_PAGES.find(p => p.id === entry.page).section, entry.section, entry.id);
});

test('a page this machine cannot show stays out of the results', () => {
  const all = new Set([...CATALOG_SECTIONS, ...CATALOG_PAGES].map(s => s.id));
  assert.ok(searchSettings('paired', CATALOG_ENTRIES, all).some(e => e.id === 'paired'));
  all.delete('phones');
  assert.ok(!searchSettings('paired', CATALOG_ENTRIES, all).some(e => e.page === 'phones'));
});

test('searchSettings ranks exact label before keyword and respects visible filter', () => {
  const results = searchSettings('dark', CATALOG_ENTRIES);
  assert.ok(results.length>0);
  assert.ok(results[0].id==='mode' || results[0].label.toLowerCase().includes('dark'));

  const results2 = searchSettings('SSH', CATALOG_ENTRIES);
  assert.ok(results2.some(r=>r.section==='machines'));

  // Visibility filtering: hide Machines
  const visible = new Set(['general','appearance']);
  const filtered = searchSettings('SSH', CATALOG_ENTRIES, visible);
  assert.equal(filtered.length, 0, 'should not return hidden section results');
});

test('searchSettings returns empty for empty query and handles case-insensitive', () => {
  assert.deepEqual(searchSettings('', CATALOG_ENTRIES), []);
  const a = searchSettings('VOICE', CATALOG_ENTRIES);
  const b = searchSettings('voice', CATALOG_ENTRIES);
  assert.deepEqual(a.map(x=>x.id).sort(), b.map(x=>x.id).sort());
});

test('every entry has required fields and scope label', () => {
  for (const e of CATALOG_ENTRIES) {
    assert.ok(e.id);
    assert.ok(e.section);
    assert.ok(e.label);
    assert.ok(Array.isArray(e.keywords));
    assert.ok(e.scopeLabel);
    assert.ok(e.anchorId);
  }
});

test('every Appearance catalog entry maps to a real control', () => {
  for (const item of CATALOG_ENTRIES.filter(i => i.section === 'appearance')) assert.ok(STUDIO_ANCHORS[item.anchorId], item.id);
});
test('labels use the new words', () => {
  for (const item of CATALOG_ENTRIES) assert.doesNotMatch(item.label, /\bskins?\b/i);
});
test('Mac-only entries drop out of Windows search results', () => {
  const mac = searchSettings('permissions', CATALOG_ENTRIES, undefined, 'mac');
  assert.ok(mac.some(r => r.id === 'ucu-status'), 'Mac search finds Mac permissions');
  const win = searchSettings('permissions', CATALOG_ENTRIES, undefined, 'windows');
  assert.ok(!win.some(r => r.id === 'ucu-status'), 'Windows search hides Mac permissions');
});

test('entries point at the section that really holds them', () => {
  const homes = { storage: 'machines', remembered: 'about', import: 'about', version: 'about', 'theme-shortcut': 'appearance' };
  for (const [id, section] of Object.entries(homes)) {
    const entry = CATALOG_ENTRIES.find(e => e.id === id);
    assert.equal(entry.section, section, `${id} should live in ${section}`);
  }
  assert.equal(CATALOG_ENTRIES.find(e => e.id === 'import').anchorId, 'older-records');
  assert.equal(CATALOG_ENTRIES.find(e => e.id === 'version').anchorId, 'updates');
});

test('new Studio words can be searched, and skin still finds it', () => {
  const visible = new Set(['appearance']);
  for (const word of ['preset', 'reply', 'panel edges', 'skin']) assert.ok(searchSettings(word, CATALOG_ENTRIES, visible).some(r => r.section === 'appearance'), word);
});

test('status emojis is searchable under Agents', () => {
  const visible = new Set(['agents']);
  for (const word of ['emoji', 'status', 'formatting', 'prettier']) {
    const result = searchSettings(word, CATALOG_ENTRIES, visible).find(r => r.id === 'status-emojis');
    assert.ok(result, word);
    assert.equal(result.section, 'agents');
    assert.equal(result.scope, 'new-thread');
    assert.equal(result.anchorId, 'status-emojis');
  }
});

test('words from the old pages still find their settings, and old recents still open', () => {
  const finds = (word) => searchSettings(word, CATALOG_ENTRIES).map((entry) => entry.id);
  for (const [word, id] of [['suggestions', 'reply-suggestions'], ['unified', 'ucu-enable'], ['model-to-model', 'rounds'], ['threads', 'answers'], ['threads', 'steer'], ['extensions', 'extension-mcp'], ['calls', 'pause'], ['computers', 'computer-add'], ['phones', 'phone-tier'], ['data', 'import'], ['terminal', 'print-grants'], ['keys', 'plaid-keys']]) {
    assert.ok(finds(word).includes(id), `${word} finds ${id}`);
  }
  assert.deepEqual(entryPlace('storage-location'), { id: 'storage', place: 'machines' });
  assert.deepEqual(entryPlace('cursor-size'), { id: 'cursor-size', place: 'computer' });
  assert.equal(entryPlace('nothing'), null);
});
