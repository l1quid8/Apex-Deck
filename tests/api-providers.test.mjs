import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { KNOWN_PROVIDERS, knownAt, lacksKey, namedElsewhere, providerLogoFor, providerOf, tidyAddress } from '../src/providerList.ts';
import { savedAgentOn } from '../src/providers.ts';
import { personaWriters } from '../src/personaDraft.ts';

const read = (file) => fs.readFileSync(new URL(`../src/${file}`, import.meta.url), 'utf8');
const router = { id: 'p1', name: 'OpenRouter', baseUrl: 'https://openrouter.ai/api/v1', keyName: 'OPENROUTER_API_KEY', key: 'saved', agents: [] };
const other = { ...router, id: 'p2', name: 'Work', keyName: 'WORK_API_KEY' };
const local = { id: 'p3', name: 'Ollama', baseUrl: 'http://localhost:11434/v1', keyName: null, key: null, agents: [] };
const agent = (base_url, api_key_env) => ({ kind: 'open_ai_compatible', base_url, model: 'm', api_key_env });

test('an agent belongs to the provider with its address and its key', () => {
  const list = [router, other, local];
  assert.equal(providerOf(list, agent('https://openrouter.ai/api/v1/', 'OPENROUTER_API_KEY')), router);
  assert.equal(providerOf(list, agent('https://openrouter.ai/api/v1', 'WORK_API_KEY')), other, 'two accounts at one address stay apart');
  assert.equal(providerOf(list, agent('https://openrouter.ai/api/v1', null)), undefined);
  assert.equal(providerOf(list, agent('http://localhost:11434/v1', null)), local);
  assert.equal(providerOf(list, { kind: 'agent', tool: 'codex', model: null }), undefined);
});

test('a provider without its key says so, and one that needs none does not', () => {
  assert.equal(lacksKey({ ...router, key: 'missing' }), true);
  assert.equal(lacksKey(router), false);
  assert.equal(lacksKey(local), false);
  assert.equal(lacksKey({ ...router, key: null }), false, 'a key this device is not told about is not called missing');
});

test('known providers are found by address, never by a look-alike', () => {
  for (const known of KNOWN_PROVIDERS) assert.equal(knownAt(known.baseUrl), known, known.name);
  assert.equal(providerLogoFor('https://api.openai.com/v1'), 'codex');
  assert.equal(knownAt('https://api.openai.com.example.net/v1'), undefined);
  assert.equal(knownAt(''), undefined);
  assert.equal(tidyAddress(' HTTPS://API.OpenAI.com/v1// '), 'https://api.openai.com/v1');
});

test('a machine that keeps providers never shows an address or key field on an agent', () => {
  const source = read('ChatPane.tsx');
  for (const field of ['name="base-url"', 'name="quick-base-url"']) {
    const before = source.slice(0, source.indexOf(field));
    assert.ok(before.lastIndexOf('{!byProvider && preset.api && (') > before.lastIndexOf('{byProvider && preset.api'), `${field} is only for older machines`);
  }
  assert.match(source, /if \(byProvider \|\| !takesKey\(draft\.preset\)\) return draft;/, 'saving an agent never saves a key');
});

test('a typed key leaves the form before it is sent and never reaches a message', () => {
  const source = read('ProviderDialog.tsx');
  assert.match(source, /name="provider-key" type="password" autoComplete="off"/);
  const save = source.slice(source.indexOf('const save = async'), source.indexOf('const removeKey = async'));
  assert.ok(save.indexOf('setKey("")') < save.indexOf('await backend.providerSave'));
  assert.doesNotMatch(save, /setProblem\([^)]*typed|console\./);
});

test('only a name made for one address is a provider\'s alone', () => {
  assert.equal(namedElsewhere({ ...router, keyName: 'PROVIDER_ONE_0123456789ABCDEF_API_KEY_2' }), false);
  assert.equal(namedElsewhere({ ...router, keyName: 'TOGETHER_API_KEY' }), true);
  assert.equal(namedElsewhere(local), false);
});

test('an API provider turned off before its switch went away hides no saved agent', () => {
  const saved = { id: 'o', display_name: 'Local', persona: '', access: 'read', effort: null, backend: agent('http://localhost:11434/v1', null) };
  const codex = { ...saved, id: 'c', backend: { kind: 'agent', tool: 'codex', model: null } };
  assert.equal(savedAgentOn(saved, ['ollama']), false, 'an older machine still has the switch');
  assert.equal(savedAgentOn(saved, ['ollama'], true), true);
  assert.equal(savedAgentOn(codex, ['codex'], true), false, 'a coding tool keeps its switch');
  assert.deepEqual(personaWriters([], [saved, codex], ['ollama', 'codex'], true).map((w) => w.key), ['saved:o']);
});
