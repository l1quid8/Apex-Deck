import assert from 'node:assert/strict';
import test from 'node:test';
import { botMeters, botGroups, reasoningLevels } from '../src/phoneRules.ts';
import { compactAgentMeters, compactAgentSpeed, toggleAgentSpeed } from '../src/phone/agentMenu.ts';

const agent = (tool, model) => ({ id:'null', display_name:'Null', access:'ask', backend:{kind:'agent',tool,model} });
const now = new Date('2026-12-25T12:00:00Z');
const at = now.getTime()/1000;

test('compact usage uses arbitrary live provider windows, and never fabricates 5h or 7d', () => {
  const windows = [
    {name:'seven_day', used_percent:24, window_minutes:10080, resets_at:at+604800},
    {name:'two_hour', used_percent:15, window_minutes:120, resets_at:at+7200},
    {name:'daily', used_percent:12, window_minutes:1440},
    {name:'expired', used_percent:99, window_minutes:300, resets_at:at-1}
  ];
  const meters = botMeters('codex',{used:64_000,window:200_000},windows,now);
  assert.deepEqual(compactAgentMeters(meters,at).map(r=>[r.compactLabel??r.label,r.resetsAt]), [['Context',undefined],['2h',at+7200],['1d',undefined],['7d',at+604800]]);
  assert.equal(compactAgentMeters(meters,at+7200).some(r=>r.key==='two_hour'),false);
  assert.deepEqual(compactAgentMeters(botMeters(null,undefined,undefined,now,2.34),at).map(r=>r.label),['Context','Balance']);
  assert.deepEqual(compactAgentMeters(botMeters('gemini',undefined,undefined,now),at).map(r=>r.label),['Context']);
});

test('reasoning follows reported model levels including mode-only and no-reasoning models', () => {
  const claude = agent('claude_code','opus');
  const reported = [{id:'opus',efforts:['low','high','xhigh','max']},{id:'haiku',efforts:[]}];
  const groups = botGroups(claude,reported);
  assert.deepEqual(reasoningLevels(claude,groups,'opus'),['low','high','xhigh','max']);
  assert.deepEqual(reasoningLevels(claude,groups,'haiku'),[]);
  const codex = agent('codex','model');
  assert.deepEqual(reasoningLevels(codex,botGroups(codex,[{id:'model',efforts:['low','medium','high','ultra']}]),'model'),['low','medium','high','ultra']);
  const api = {id:'api',display_name:'API',access:'read',backend:{kind:'open_ai_compatible',base_url:'https://example.test/v1',model:'mode'}};
  const apiModels = [{id:'mode',efforts:['disabled','adaptive','enabled']},{id:'plain',efforts:[]}];
  assert.deepEqual(reasoningLevels(api,botGroups(api,[],apiModels),'mode'),['disabled','adaptive','enabled']);
  assert.deepEqual(reasoningLevels(api,botGroups(api,[],apiModels),'plain'),[]);
});

test('fast control appears only where supported and picks explicit speed without changing inherited speed on render', () => {
  assert.equal(compactAgentSpeed(agent('claude_code','opus'),'opus'),true);
  assert.equal(compactAgentSpeed(agent('claude_code','sonnet'),'sonnet'),false);
  assert.equal(compactAgentSpeed(agent('codex','gpt'),'gpt'),true);
  assert.equal(compactAgentSpeed(agent('gemini','pro'),'pro'),false);
  const api = base_url => ({backend:{kind:'open_ai_compatible',base_url}});
  assert.equal(compactAgentSpeed(api('https://api.openai.com/v1'),'gpt'),true);
  assert.equal(compactAgentSpeed(api('http://localhost:11434/v1'),'local'),false);
  assert.equal(toggleAgentSpeed(''),'fast');
  assert.equal(toggleAgentSpeed('standard'),'fast');
  assert.equal(toggleAgentSpeed('fast'),'standard');
});
