import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

// The optional roles on a saved agent: how they are cleaned, and that the phone and Save to Agents
// keep the ones already saved.
const at = (path) => new URL(path, import.meta.url);
const { AGENT_ROLES, cleanRoles, sameRoles, withRoles } = await import(at('../src/agentRoles.ts').href);
const { agentDraft, agentStart, agentTemplateDraft, mergeAgentDraft, saveAgentDraft } = await import(at('../src/phone/agentEdit.ts').href);
const { savedToAgents } = await import(at('../src/agentRenames.ts').href);

const agent = (over = {}) => ({
  id: 'claude', display_name: 'Claude', backend: { kind: 'agent', tool: 'claude_code', model: 'opus' },
  persona: 'Writes the code.', access: 'ask', effort: null, ...over,
});

test('unknown, repeated and malformed roles are dropped, and none leaves the field out', () => {
  assert.deepEqual(AGENT_ROLES.map((role) => role.id), ['orchestrator', 'designer', 'worker', 'auditor']);
  assert.deepEqual(cleanRoles(['auditor', 'boss', 7, 'orchestrator', 'auditor']), ['orchestrator', 'auditor']);
  for (const bad of [undefined, null, 'worker', { worker: true }, ['master']]) assert.deepEqual(cleanRoles(bad), []);
  assert.equal('roles' in withRoles(agent({ roles: ['worker'] }), []), false);
  assert.equal(sameRoles(['worker', 'auditor'], ['auditor', 'worker']), true);
  assert.equal(sameRoles(['worker'], ['auditor']), false);
});

test('Save to Agents keeps the saved agent’s roles, since a thread’s bot has none', () => {
  const saved = agent({ roles: ['worker'] });
  const copy = agent({ persona: 'from the chat' });
  assert.deepEqual(savedToAgents([saved], copy), { profiles: [{ ...copy, roles: ['worker'] }] });
  assert.deepEqual(savedToAgents([agent()], agent({ roles: ['auditor'] })), { profiles: [agent()] });
});

const save = (fresh, opened, draft, initial = agentDraft(opened)) =>
  saveAgentDraft(fresh, { id: opened.id, template: opened, initial, draft, appearance: null });

test('the phone saves ticked roles, clears them, and never changes access', () => {
  const saved = agent();
  const [ticked] = save([saved], saved, { ...agentDraft(saved), roles: ['worker', 'auditor'] });
  assert.deepEqual(ticked.roles, ['worker', 'auditor']);
  assert.equal(ticked.access, 'ask');
  assert.deepEqual(agentDraft(ticked).roles, ['worker', 'auditor']);
  const [cleared] = save([ticked], ticked, { ...agentDraft(ticked), roles: [] });
  assert.equal('roles' in cleared, false);
});

test('roles set on the Mac survive a phone save that did not touch them', () => {
  const opened = agent({ roles: ['worker'] });
  const onMac = agent({ roles: ['designer'] });
  const renamed = { ...agentDraft(opened), name: 'Scout' };
  assert.deepEqual(save([onMac], opened, renamed)[0].roles, ['designer']);
  // The same roles in another list are still untouched.
  assert.deepEqual(save([onMac], opened, { ...renamed, roles: ['worker'] })[0].roles, ['designer']);
  // A draft from before roles existed, as an older phone would hold it, keeps them too.
  const { roles: _, ...older } = agentDraft(opened);
  assert.deepEqual(save([onMac], opened, { ...older, name: 'Scout' }, older)[0].roles, ['designer']);
});

test('a new agent started from one with roles has none unless ticked', () => {
  const source = agent({ roles: ['orchestrator'] });
  const { template, initial, draft } = agentStart(source, [source]);
  assert.equal(draft.roles, undefined);
  const make = (changes) => mergeAgentDraft(template, { ...draft, name: 'Scout', ...changes }, { editing: null, others: [], initial, appearance: null });
  assert.equal('roles' in make({}), false);
  assert.deepEqual(make({ roles: ['designer'] }).roles, ['designer']);
  assert.equal('roles' in mergeAgentDraft(template, { ...agentTemplateDraft(template), name: 'Scout' }, { editing: null, others: [] }), false);
});

test('only the Agents page form offers roles', () => {
  const chatPane = fs.readFileSync(at('../src/ChatPane.tsx'), 'utf8');
  assert.equal(chatPane.split('<AgentRolesField').length - 1, 1);
  assert.match(chatPane, /\{profileMode && <AgentRolesField /);
});
