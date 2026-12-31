import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createRequire} from 'node:module';
import * as runtime from '../src/assistantRuntime.ts';
const require = createRequire(import.meta.url);
const {transform} = require('sucrase');
const source = fs.readFileSync(new URL('../src/alfred/parts/Model.tsx', import.meta.url), 'utf8').replace(/^import .*;\n/gm, '').replace(/^export (default )?/gm, '');
const code = transform(source, {transforms: ['typescript', 'jsx'], disableESTransforms: true, jsxRuntime: 'automatic', production: true}).code.replace(/^import .*;?$/gm, '');
const jsx = (type, props) => ({type, props}), Row = 'row', Select = 'select';
const nodes = tree => { const out = []; const walk = n => { if (Array.isArray(n)) return n.forEach(walk); if (!n || typeof n !== 'object') return; out.push(n); walk(n.props?.children); }; walk(tree); return out; };

test('a provider with nothing to pick stays in the list and says why', async () => {
  const saved = {id: 'a', display_name: 'A', access: 'ask', effort: null, backend: {kind: 'agent', tool: 'codex', model: 'gpt'}};
  const backend = {
    supports: () => true,
    sessionLoad: async () => ({profiles: [{id: 'v', display_name: 'V', backend: {kind: 'open_ai_compatible', base_url: 'https://api.venice.ai/api/v1', api_key_env: 'GONE', model: 'x'}}]}),
    detectAgents: async () => [{key: 'codex', found: true}, {key: 'gemini', program: 'agy', found: true}, {key: 'grok', found: false}],
    agentModels: async tool => { if (tool === 'gemini') throw Error('timed out'); return [{id: 'gpt'}]; },
    apiModels: async () => { throw Error('refused'); },
    apiKeyStatus: async names => names.map(() => 'missing'),
  };
  const alfred = {backend, record: {profile: saved}, name: 'A', lane: {}, machineName: 'Mac', offline: false};
  const deps = {...runtime, Row, Select, useAlfred: () => alfred, useState: v => [v, () => {}], useEffect: () => {}, _jsx: jsx, _jsxs: jsx, _Fragment: 'fragment'};
  const {Model, loadLists} = new Function(...Object.keys(deps), `${code};return {Model, loadLists};`)(...Object.values(deps));
  await loadLists(backend, saved);
  const groups = nodes(Model({})).filter(n => n.type === 'optgroup').map(n => [n.props.label, nodes(n.props.children).map(o => [o.props.children, !!o.props.disabled])]);
  assert.deepEqual(Object.fromEntries(groups), {
    Codex: [['gpt', false]],
    Venice: [['API key missing on this machine', true]],
    Gemini: [["Couldn't load its models", true]],
    Grok: [['Not installed on this machine', true]],
  });
});

test('Windows host marks Antigravity unsupported instead of offering selectable models', async () => {
  const saved = {id: 'a', display_name: 'A', access: 'ask', effort: null, backend: {kind: 'agent', tool: 'codex', model: 'gpt'}};
  let askedGeminiModels = false;
  const backend = {
    supports: () => true,
    sessionLoad: async () => ({profiles: []}),
    detectAgents: async () => [
      {key: 'codex', label: 'Codex', program: 'codex', found: true},
      {key: 'gemini', label: 'Antigravity / Gemini', program: 'agy', found: true, assistantUnsupported: "Antigravity can't answer as an assistant on Windows yet. Choose another provider."},
    ],
    agentModels: async tool => {
      if (tool === 'gemini') { askedGeminiModels = true; return [{id: 'gemini-helium'}]; }
      return [{id: 'gpt'}];
    },
    apiModels: async () => { throw Error('refused'); },
    apiKeyStatus: async names => names.map(() => 'missing'),
  };
  const alfred = {backend, record: {profile: saved}, name: 'A', lane: {}, machineName: 'Windows PC', offline: false};
  const deps = {...runtime, Row, Select, useAlfred: () => alfred, useState: v => [v, () => {}], useEffect: () => {}, _jsx: jsx, _jsxs: jsx, _Fragment: 'fragment'};
  const {Model, loadLists} = new Function(...Object.keys(deps), `${code};return {Model, loadLists};`)(...Object.values(deps));
  await loadLists(backend, saved);
  assert.equal(askedGeminiModels, false);
  const groups = nodes(Model({})).filter(n => n.type === 'optgroup').map(n => [n.props.label, nodes(n.props.children).map(o => [o.props.children, !!o.props.disabled])]);
  assert.deepEqual(Object.fromEntries(groups), {
    Codex: [['gpt', false]],
    Gemini: [['Not supported on Windows yet', true]],
  });
});
