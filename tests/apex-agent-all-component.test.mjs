import { cancellationPending, operationArguments } from '../src/alfred/taskControls.ts';
import { DEFAULT_THINKING_INDICATOR } from '../src/thinkingMotion.ts';
import { observeDesignContext, captureDesignContext, publishDesignContext } from '../src/designContext.ts';
import { historyHookFor } from './helpers/composer-history-hook.mjs';
import { assistantHistoryTexts } from '../src/composerHistory.ts';
import { setAssistantComposerField } from '../src/assistantComposerDrafts.ts';
import { sharedComposerSurface } from './helpers/shared-composer-surface.mjs';
import { retainedConversationMessages } from '../src/assistantConversation.ts';
import { composerButton } from '../src/voice/callView.ts';
import { readVoiceSettings } from '../src/voice/settings.ts';
import { withTldr, TLDR_LINE } from '../src/tldr.ts';
import { assistantComposerDraftFor, draftHookFor } from './helpers/assistant-draft-hook.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import { laneMentions, mentionedLane, mentionsAll, mergeProjectConversations, replyTarget, withoutLaneMentions } from '../src/apexAgentModel.ts';
import { TaskViewContext, personalTaskGroup, personalTaskKey, projectTaskKey } from '../src/apexAgentTaskView.ts';
import { messageStateKey, retryMessageText } from '../src/apexAgentMessageControls.ts';
import { formatApexAgentQuote } from '../src/apexAgentQuote.ts';
import { assistantDisplayName } from '../src/assistantName.ts';
import { findTrigger, menuItems } from '../src/composerMenu.ts';
import { mentionFor } from '../src/slug.ts';
import { parseComposer } from '../src/commands.ts';
import { getSpeech, mergeDictatedDraft } from '../src/personalSpeech.ts';
import { parseInline } from '../src/markdownText.ts';

const require = createRequire(import.meta.url);
const { transform } = require('sucrase');
const source = ['alfred/useRetainedHistory.ts','ApexAgentAll.tsx'].map(file => fs.readFileSync(new URL(`../src/${file}`, import.meta.url), 'utf8')).join('\n');
const compiled = transform(source.replace(/^import .*;\n/gm, '').replace(/^export /gm, ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const { React, ThreadComposerBox, ComposerModeControls } = sharedComposerSurface();
const readerSource = fs.readFileSync(new URL('../src/alfred/DocumentReader.tsx', import.meta.url), 'utf8');
const readerCompiled = transform(readerSource.replace(/^import .*;\n/gm, '').replace(/^export /gm, ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const documentReader = useState => new Function('React', 'useState', readerCompiled + '\nreturn DocumentReader;')(React, useState);
const textOf = node => node?.type === LegacyBadgeStub ? 'Imported · unverified' : typeof node === 'string' || typeof node === 'number' ? String(node) : node?.type === MarkdownStub ? node.props.text : node?.children?.map(textOf).join('') ?? '';
const find = (node, predicate) => !node || typeof node !== 'object' ? null : predicate(node) ? node : (node.type === ApexAgentComposerToolsStub && node.props?.render && !node.props.phone ? [node.props.render(null, null)] : (node.children ?? [])).map(child => find(child, predicate)).find(Boolean) ?? null;
const evidence = { sourceId: 'file:test-report.md', label: 'test-report.md', observedAt: 1, excerpt: 'Login tests failed.' };
const message = (id, role, at) => ({ id, role, at, text: `Message ${id}`, evidence: [evidence] });
const monitor = (workspaceId, messages = [], extras = {}) => ({ workspaceId, messages, findings: [], paused: false, ...extras });
const projects = [{ id: 'mobile', name: 'Mobile launch' }, { id: 'billing', name: 'Billing API' }];

// Stands in for the panels component: the harness only checks which panel was asked for.
const MarkdownStub = () => null;
const LandingTextureStub = (props) => ({ type: LandingTextureStub, props, children: [] });
const LegacyBadgeStub = () => null;
const PersonalPanelsStub = (props) => ({ type: PersonalPanelsStub, props, children: [] });
const PersonalCallStub = (props) => ({ type: PersonalCallStub, props, children: [] });
const ApexAgentMessageActionsStub = (props) => ({ type: ApexAgentMessageActionsStub, props, children: [] });
const ApexAgentReplyQuoteStub = (props) => ({ type: ApexAgentReplyQuoteStub, props, children: [] });
const ApexAgentComposerToolsStub = (props) => ({ type: ApexAgentComposerToolsStub, props, children: [] });
const HandoffPillStub = () => null;
const HandoffDraftStub = () => null;
const HandoffQuestionStub = () => null;
const VoiceCallBarStub = () => null;
const VoiceCallControlsStub = () => null;
const VoiceCallCapsuleStub = () => null;
const VoiceSessionStripStub = () => null;
globalThis.window ??= {};
globalThis.requestAnimationFrame ??= callback => callback();

function harness(props, { effects = false, voice = {} } = {}) {
  const states = [], refs = [], queuedEffects = [], effectDeps = [];
  let cursor = 0;
  const hooks = {
    useState(initial) { const i = cursor++; if (!(i in states)) states[i] = initial; return [states[i], value => { states[i] = typeof value === 'function' ? value(states[i]) : value; }]; },
    useRef(initial) { const i = cursor++; return effects ? refs[i] ??= { current: initial } : { current: initial }; },
    useMemo(fn) { cursor++; return fn(); },
    useEffect(fn, deps) { const i = cursor++; if (effects && (!effectDeps[i] || (!deps || deps.some((v, j) => v !== effectDeps[i][j])))) { queuedEffects.push(fn); effectDeps[i] = deps; } },
    useCallback(fn) { cursor++; return fn; },
  };
  hooks.useLayoutEffect = hooks.useEffect;
  hooks.useHostConnection = backend => backend?.host?.connection.get() ?? { status: {kind:'connected'}, revision: 0 };
  // The voice coordinator has external stores and a native audio transport;
  // this harness exercises its caller boundary without starting either one.
  const useAssistantVoice = input => {
    const settings = readVoiceSettings(input.settings);
    return { settings, candidates: [], slot: { live: false, look: settings.look }, hint: undefined, who: () => undefined, ...voice };
  };
  const bindings = { DocumentReader: documentReader(hooks.useState), cancellationPending, operationArguments, observeDesignContext, captureDesignContext, HandoffPillView: HandoffPillStub, HandoffDraftView: HandoffDraftStub, HandoffTaskQuestion: HandoffQuestionStub, HandoffControlConfirmationView: () => null, useShipOffers: () => ({ offers: [], refresh() {} }), ShipOfferCard: () => null, projectTaskKey, useComposerHistory: historyHookFor(hooks), assistantHistoryTexts, PersonalTaskTiming: () => null, retainedConversationMessages, PersonalAlwaysPermission: () => null, assistantComposerDraftFor, useAssistantComposerDraftState: draftHookFor(hooks), React, Markdown: MarkdownStub, LegacyBadge: LegacyBadgeStub, ...hooks, mergeProjectConversations, replyTarget, laneMentions, mentionedLane, mentionsAll, withoutLaneMentions, PersonalPanels: PersonalPanelsStub, PersonalCall: PersonalCallStub, TaskViewContext, personalTaskGroup, personalTaskKey, ApexAgentMessageActions: ApexAgentMessageActionsStub, ApexAgentReplyQuote: ApexAgentReplyQuoteStub, ApexAgentComposerTools: ApexAgentComposerToolsStub, findTrigger, mentionFor, parseComposer, assistantDisplayName, formatApexAgentQuote, messageStateKey, retryMessageText, LandingTexture: LandingTextureStub, useAssistantVoice, composerButton, withTldr, ThreadComposerBox, ComposerModeControls, VoiceCallBar: VoiceCallBarStub, VoiceCallControls: VoiceCallControlsStub, VoiceCallCapsule: VoiceCallCapsuleStub, VoiceSessionStrip: VoiceSessionStripStub, createPortal: children => children };
  Object.assign(bindings, { PhoneComposerRow: 'phone-composer-row', PhoneHandset: 'phone-handset', CompactMenu: 'compact-menu', ArrowUp: 'arrow-up', Plan: 'plan-icon', Bell: 'bell-icon', Clock: 'clock-icon', Coins: 'coins-icon', useSuggestionsMode: () => ({ mode: null }), getSpeech, mergeDictatedDraft });
  Object.assign(bindings, { AlfredProvider: 'alfred-provider', AssistantWorkspaceAvatar: 'assistant-avatar', workspaceAvatarLook: () => ({look:{color:'#123456'}}), DEFAULT_THINKING_INDICATOR, WorkingReplyActions: 'working-reply-actions', ParticleActivity: 'particle-activity' });
  bindings.MachineWaiting = 'machine-waiting';
  const component = new Function(...Object.keys(bindings), `${compiled}\nreturn ApexAgentAll;`)(...Object.values(bindings));
  const replies = [], mutations = [];
  const callbacks = { onReply: async (...args) => { replies.push(args); }, onMutate: async (...args) => { mutations.push(args); }, onSetUp() {}, onClose() {} };
  return { props, replies, mutations, flushEffects() { queuedEffects.splice(0).forEach(fn => fn()); }, render() { cursor = 0; return component({ ...callbacks, ...props }); } };
}

test('a project name inside an ordinary word does not redirect a reply', () => {
  const projects = [{ id: 'ui', name: 'UI' }, { id: 'billing', name: 'Billing API' }];
  assert.equal(replyTarget('Build the revised plan', projects, 'billing'), 'billing');
});

test('an incoming background check cannot redirect an already drafted follow-up', async () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('human-mobile', 'human', 20)]), monitor('billing', [message('billing-old', 'assistant', 10)])] });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Defer SSO and draft the revised plan' } });
  tree = h.render();
  assert.match(textOf(tree), /About Mobile launch/);
  h.props.monitors = [h.props.monitors[0], monitor('billing', [message('billing-new', 'assistant', 30)])];
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'mobile');
});

test('the combined conversation retains message and finding evidence', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('cited', 'assistant', 20)], { findings: [{ id: 'finding', summary: 'Release blocked', reason: 'The login check is failing', confidence: 'observed', evidence: [evidence], status: 'open' }] })] });
  let tree = h.render();
  assert.match(textOf(tree), /test-report\.md/);
  assert.match(textOf(tree), /Login tests failed\./);
});

test('all paused monitors show a paused state in the conversation', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [], { paused: true }), monitor('billing', [], { paused: true })] });
  let tree = h.render();
  const status = find(tree, node => node.props?.className === 'apex-agent-head-row apex-agent-head-context');
  assert.match(textOf(status), /paused/i);
});

test('the combined conversation surfaces a failed check', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [], { error: 'Provider quota exhausted' })] });
  let tree = h.render();
  assert.doesNotMatch(textOf(tree), /Provider quota exhausted|Last check failed/);
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  assert.match(textOf(h.render()), /Provider quota exhausted|Last check failed/);
});

test('Resolve remains scoped to the project owning its finding', async () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile'), monitor('billing', [], { findings: [{ id: 'b-finding', summary: 'Billing blocked', reason: '', evidence: [], status: 'open' }] })] });
  let tree = h.render();
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  tree = h.render();
  find(tree, node => node.type === 'button' && textOf(node) === 'Resolve').props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(h.mutations, [['billing', 'monitor_resolve', { findingId: 'b-finding', status: 'resolved' }]]);
});


test('after Clear, an incoming check cannot redirect a draft with no visible history', async () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('hidden-mobile', 'human', 20)]), monitor('billing', [message('hidden-billing', 'assistant', 10)])], clearedAt: 100 });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Draft the revised plan' } });
  tree = h.render();
  assert.match(textOf(tree), /About Mobile launch/);
  h.props.monitors = [h.props.monitors[0], monitor('billing', [message('billing-new', 'assistant', 101)])];
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'mobile');
});

test('a reply completing must preserve a new draft typed while waiting', async () => {
  let finish;
  const waiting = new Promise(resolve => { finish = resolve; });
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('human-mobile', 'human', 20)])], onReply: () => waiting });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'First question' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  tree = h.render();
  const input = find(tree, node => node.type === 'textarea');
  assert.ok(!input.props.disabled, 'The composer remains editable while waiting');
  input.props.onChange({ target: { value: 'Next question I do not want erased' } });
  finish();
  await new Promise(resolve => setImmediate(resolve));
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Next question I do not want erased');
});

test('Clear hides chat messages but keeps unresolved findings and evidence in Notifications', () => {
  const h = harness({ workspaces: projects, clearedAt: 100, monitors: [monitor('mobile', [message('old', 'assistant', 20)], { findings: [{ id: 'finding', summary: 'Release blocked', reason: 'The login check is failing', confidence: 'observed', evidence: [evidence], status: 'open' }] })] });
  let tree = h.render();
  assert.doesNotMatch(textOf(tree), /Message old/);
  assert.doesNotMatch(textOf(tree), /Release blocked/);
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  tree = h.render();
  assert.match(textOf(tree), /Release blocked/);
  assert.match(textOf(tree), /Login tests failed/);
  assert.match(textOf(tree), /Dismiss/);
});


test('Enter while a reply is pending must keep the next draft unsent', async () => {
  let finish;
  const waiting = new Promise(resolve => { finish = resolve; });
  const calls = [];
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('human-mobile', 'human', 20)])], onReply: (...args) => { calls.push(args); return waiting; } });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'First question' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Second question' } });
  tree = h.render();
  assert.ok(find(tree, node => node.type === 'button' && textOf(node) === 'Sending…').props.disabled);
  find(tree, node => node.type === 'textarea').props.onKeyDown({ key: 'Enter', shiftKey: false, preventDefault() {}, currentTarget: { form: { requestSubmit() { find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} }); } } } });
  finish();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls.length, 1, 'The disabled Send state must also guard keyboard submission');
  assert.equal(find(h.render(), node => node.type === 'textarea').props.value, 'Second question');
});

test('failed send restores the submitted draft when nothing new was typed', async () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile')], onReply: async () => { throw new Error('Request failed'); } });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'First question' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'First question');
  assert.match(textOf(tree), /Request failed/);
});

test('failed send preserves text typed while waiting', async () => {
  let fail;
  const waiting = new Promise((_, reject) => { fail = reject; });
  const h = harness({ workspaces: projects, monitors: [monitor('mobile')], onReply: () => waiting });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'First question' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Next draft' } });
  fail(new Error('Request failed'));
  await new Promise(resolve => setImmediate(resolve));
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Next draft');
});


test('offline and completed projects are never counted as watching', () => {
  const h = harness({ workspaces: projects, offlineWorkspaceIds: ['mobile'], monitors: [monitor('mobile'), monitor('billing', [], { completed: true })] });
  const status = textOf(find(h.render(), node => node.props?.className === 'apex-agent-head-row apex-agent-head-context'));
  assert.match(status, /offline/i); assert.match(status, /complete/i); assert.doesNotMatch(status, /Watching/);
});

test('evidence opens using its exact owning project and source', async () => {
  const opened = [];
  const h = harness({ workspaces: projects, monitors: [monitor('billing', [message('e', 'assistant', 1)])], onOpenEvidence: async (...args) => opened.push(args) });
  const button = find(h.render(), node => node.type === 'button' && textOf(node).includes('test-report.md'));
  assert.ok(button); button.props.onClick(); await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(opened, [['billing', evidence]]);
});

test('an all-project question reasons globally instead of mutating the last project', async () => {
  const global = [];
  const h = harness({ workspaces: projects, monitors: [monitor('mobile'), monitor('billing')], onOverview: async text => global.push(text) });
  let tree = h.render(); find(tree, node => node.type === 'textarea').props.onChange({ target: { value: "What's blocked everywhere?" } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(global, ["What's blocked everywhere?"]); assert.equal(h.replies.length, 0);
});


test('mentioning two projects uses global reasoning, but overlapping names stay scoped', async () => {
  for (const [text, globalExpected] of [['Compare Mobile launch and Billing API', true], ['How is Mobile launch?', false]]) {
    const global = [];
    const h = harness({ workspaces: [...projects, { id: 'short', name: 'Mobile' }], monitors: [monitor('mobile'), monitor('billing'), monitor('short')], onOverview: async text => global.push(text) });
    let tree = h.render(); find(tree, node => node.type === 'textarea').props.onChange({ target: { value: text } });
    tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(global.length, globalExpected ? 1 : 0); assert.equal(h.replies.length, globalExpected ? 0 : 1);
    if (!globalExpected) assert.equal(h.replies[0][0], 'mobile');
  }
});

test('Check now still checks connected active projects when another is paused or offline', async () => {
  const h = harness({ workspaces: projects, offlineWorkspaceIds: ['short'], monitors: [monitor('mobile'), monitor('billing', [], { paused: true }), monitor('short')] });
  const button = find(h.render(), node => node.type === 'button' && textOf(node) === 'Check now');
  assert.equal(button.props.disabled, false); button.props.onClick(); await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(h.mutations, [['mobile', 'monitor_check_now', {}]]);
});

test('shared task reply locks its assignment while drafting and preserves a failed draft', async () => {
  const sent = [];
  const first = { id: 'task-1', project: 'Mobile launch', label: 'Parser fix', send: async text => { sent.push(text); throw new Error('Offline task host'); } };
  const h = harness({ workspaces: projects, monitors: [monitor('mobile')], taskContext: first });
  let tree = h.render(); find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Keep this task note' } });
  h.props.taskContext = { id: 'task-2', project: 'Billing API', label: 'Other task', send: async () => assert.fail('draft redirected') };
  tree = h.render(); assert.match(textOf(tree), /Parser fix/);
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setTimeout(resolve, 0));
  assert.deepEqual(sent, ['Keep this task note']);
  assert.equal(find(h.render(), node => node.type === 'textarea').props.value, 'Keep this task note');
});

test('new message explicitly resets shared task routing without erasing its text', async () => {
  let cleared = 0;
  const h = harness({ workspaces: projects, monitors: [monitor('mobile')], taskContext: { id: 'task-1', project: 'Mobile launch', label: 'Task note', send: async () => assert.fail('task context was reset') }, onClearTaskContext: () => { cleared++; h.props.taskContext = null; } });
  let tree = h.render(); find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Separate message' } }); tree = h.render();
  find(tree, node => node.type === 'button' && textOf(node) === 'New message').props.onClick(); tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Separate message'); assert.equal(cleared, 1);
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} }); await new Promise(resolve => setTimeout(resolve, 0));
  assert.deepEqual(h.replies, [['mobile', 'Separate message']]);
});

// The personal assistant: one more lane in the same conversation, owned by its host.
const operation = { tool: 'host.command', host: 'vps', cwd: '/root/apex-assistant-slice', argv: ['df', '-h', '/'] };
const personalTask = (status, decisionStatus = 'open', kind = 'approve') => ({ id: 'pt-1', goal: 'Report free disk space', completionCriteria: [], targetHost: 'vps', status, operation, decision: { id: 'pd-1', kind, paramsHash: 'sha256:abc', prompt: 'Run `df -h /`?', status: decisionStatus, openedAt: 2 }, receipts: [], updatedAt: 2 });
const personalLane = (tasks = [], messages = [], extras = {}) => {
  const calls = [];
  return { calls, lane: { name: 'Assistant', hostName: 'apex-terminal', offline: false, assistant: { id: 'asst-1', name: 'Assistant', hostId: 'vps', allowedFolders: [operation.cwd], revision: 1, messages, tasks },
    send: async (text) => { calls.push(['send', text]); }, decide: async (...args) => { calls.push(['decide', ...args]); }, cancel: async (id) => { calls.push(['cancel', id]); }, ...extras } };
};
const pm = (id, role, kind, at, text, taskId) => ({ id, role, kind, at, text, ...(taskId ? { taskId } : {}) });
test('only the eligible embedded desktop conversation lets a viewer navigate between chat and tasks', () => {
  const { lane, calls } = personalLane([personalTask('needs_you')]);
  const h = harness({ embedded: true, workspaces: [], monitors: [], personal: lane }, { effects: true });
  const panel = () => find(h.render(), node => node.props?.className === 'apex-agent-tabpanel').props;
  const dom = Object.assign(new EventTarget(), { scrollTop: 0 });
  panel().ref.current = dom;
  h.flushEffects();
  assert.equal(panel()['data-deck-view'], 'chat');
  dom.dispatchEvent(new Event('deck-viewer-tasks'));
  assert.equal(panel()['data-deck-view'], 'tasks');
  assert.ok(find(h.render(), node => node.props?.className === 'assistant-chat-transcript'));
  assert.equal(find(h.render(), node => node.type === 'form' && node.props.className.includes('assistant-thread-composer')).props.hidden, false);
  dom.dispatchEvent(new Event('deck-viewer-chat'));
  assert.equal(panel()['data-deck-view'], 'chat');
  assert.deepEqual(calls, []);
  const owner = panel()['data-deck-viewer'];
  lane.assistant.conversationFrom = 100;
  assert.notEqual(panel()['data-deck-viewer'], owner);
  lane.offline = true;
  assert.equal(panel()['data-deck-viewer'], undefined);
  lane.offline = false;
  h.props.phone = true;
  assert.equal(panel()['data-deck-viewer'], undefined);
  h.props.phone = false;
  lane.assistant.privacy = { localOnly: true };
  assert.equal(panel()['data-deck-viewer'], undefined);
});
// Routine execution details remain reachable through Tasks after leaving chat.
const openFirstTaskLink = (h) => {
  const link = find(h.render(), node => node.props?.className === 'apex-agent-task-link');
  if (link) link.props.onClick();
  else {
    find(h.render(), node => node.type === 'button' && node.props.role === 'tab' && /^Tasks/.test(textOf(node))).props.onClick();
    find(h.render(), node => node.props?.className === 'apex-agent-task-row').props.onClick();
  }
  return h.render();
};
const collectAll = (tree, predicate) => { const found = []; const walk = (node) => { if (node && typeof node === 'object') { if (predicate(node)) found.push(node); node.children?.forEach(walk); } }; walk(tree); return found; };

test('with no watched project, a message goes to the personal assistant', async () => {
  const { calls, lane } = personalLane();
  const h = harness({ workspaces: projects, monitors: [], personal: lane });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'How much disk is free on the server?' } });
  tree = h.render();
  assert.match(textOf(tree), /To Assistant · apex-terminal/);
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(calls, [['send', 'How much disk is free on the server?']]);
  assert.equal(h.replies.length, 0);
});

test('naming a project still sends to that project when the assistant is present', async () => {
  const { calls, lane } = personalLane([], [pm('pm-1', 'assistant', 'chat', 50, 'Hi')]);
  const h = harness({ workspaces: projects, monitors: [monitor('mobile'), monitor('billing')], personal: lane });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Is Billing API ready?' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'billing');
  assert.equal(calls.length, 0);
});

test('composer @mentions route by selected lane id, and @all uses overview routing', async () => {
  const { calls, lane } = personalLane();
  const overviews = [];
  const h = harness({ workspaces: projects, monitors: [monitor('mobile'), monitor('billing')], personal: lane, onOverview: async text => overviews.push(text) });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@personal check this' } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls[0][0], 'send');
  assert.equal(calls[0][1], '@personal check this');

  tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@all summarize both projects' } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(overviews, ['@all summarize both projects']);
});

test('naming a project called "All Hands" sends to it, not to every project', async () => {
  // Null's repro: "@all-hands" matched /@all\b/ and took the all-project route.
  const named = [{ id: 'ws-1', name: 'All Hands' }, { id: 'ws-2', name: 'Billing API' }];
  const overviews = [];
  const h = harness({ workspaces: named, monitors: [monitor('ws-1'), monitor('ws-2')], onOverview: async text => overviews.push(text) });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@all-hands status?' } });
  tree = h.render();
  assert.match(textOf(tree), /About All Hands/, 'the composer says which project it goes to');
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(overviews, [], 'a project handle is not @all');
  assert.equal(h.replies[0][0], 'ws-1');
});

test('@all still asks every project when a project is named beside it', async () => {
  // A project handle only beats the no-context default, never an explicit @all.
  const named = [{ id: 'ws-1', name: 'All Hands' }, { id: 'ws-2', name: 'Billing API' }];
  const overviews = [];
  const h = harness({ workspaces: named, monitors: [monitor('ws-1'), monitor('ws-2')], onOverview: async text => overviews.push(text) });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@all compare with @billing-api' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(overviews, ['@all compare with @billing-api']);
  assert.equal(h.replies.length, 0, 'not sent to Billing alone');
});

test('a lane @name is read whole, so its words never name other projects or mean every project', async () => {
  // Null's repros: beside projects called "All" and "Hands", "@all-hands" read as naming those two,
  // and "@overall" read as the word "overall"; both went to every project.
  const named = [{ id: 'ws-1', name: 'All Hands' }, { id: 'ws-2', name: 'All' }, { id: 'ws-3', name: 'Hands' }, { id: 'ws-4', name: 'Overall' }, { id: 'ws-5', name: 'Billing API' }];
  const { calls, lane } = personalLane();
  const overviews = [];
  const h = harness({ workspaces: named, monitors: named.map(p => monitor(p.id)), personal: lane, onOverview: async text => overviews.push(text) });
  const send = async (value) => {
    let tree = h.render();
    find(tree, node => node.type === 'textarea').props.onChange({ target: { value } });
    tree = h.render();
    const destination = textOf(find(tree, node => node.props?.className === 'apex-agent-muted apex-agent-all-destination'));
    find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
    await new Promise(resolve => setImmediate(resolve));
    return destination;
  };
  assert.match(await send('@all-hands status?'), /About All Hands/);
  assert.match(await send('@overall status?'), /About Overall/);
  // The @ menu writes @assistant for the assistant; that is no project named in passing.
  assert.match(await send('@assistant remind me to check Billing API'), /To Assistant/);
  assert.deepEqual(h.replies.map(reply => reply[0]), ['ws-1', 'ws-4']);
  assert.deepEqual(calls, [['send', '@assistant remind me to check Billing API']]);
  assert.deepEqual(overviews, []);
  // Written as plain words, they still mean every project.
  assert.match(await send('how is it going overall?'), /About all projects/);
  assert.match(await send('compare All and Hands'), /About all projects/);
  assert.deepEqual(overviews, ['how is it going overall?', 'compare All and Hands']);
});

test('a project picked from the @ menu is reached by the mention the menu wrote', async () => {
  // Real project ids look like ws-…, never the start of the project's name.
  const named = [{ id: 'ws-1', name: 'Mobile launch' }, { id: 'ws-2', name: 'Billing API' }];
  const h = harness({ workspaces: named, monitors: [monitor('ws-1'), monitor('ws-2')] });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@billing-api check the totals' } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'ws-2');
});

test('an @mention picks the project it names in full, not one whose name starts the same way', async () => {
  const named = [{ id: 'ws-1', name: 'Mobile' }, { id: 'ws-2', name: 'Mobile launch' }];
  const h = harness({ workspaces: named, monitors: [monitor('ws-1'), monitor('ws-2')] });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@mobile-launch check the totals' } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'ws-2');
});

test('two projects with one name are offered by their ids, so picking either one reaches it', async () => {
  const twins = [{ id: 'ws-1', name: 'Mobile' }, { id: 'ws-2', name: 'Mobile' }, { id: 'ws-3', name: 'Billing API' }];
  const h = harness({ workspaces: twins, monitors: twins.map(p => monitor(p.id)) });
  let tree = h.render();
  const people = find(tree, node => node.type === ApexAgentComposerToolsStub).props.participants;
  assert.deepEqual(menuItems(findTrigger('@', 1), people, [], [], false, false).map(item => [item.id, item.label]), [['ws-1', '@ws-1'], ['ws-2', '@ws-2'], ['ws-3', '@billing-api']]);
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: '@ws-2 check the totals' } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'ws-2');
});

test('reply quote freezes its lane, clears task context, and survives a failed send', async () => {
  let cleared = 0;
  const attempted = [];
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('quote-mobile', 'assistant', 2)]), monitor('billing', [message('billing-chat', 'assistant', 1)])], taskContext: { id: 'task-1', project: 'Mobile launch', label: 'Task note', send: async () => assert.fail('reply quote should clear task routing') }, onClearTaskContext: () => { cleared++; h.props.taskContext = null; }, onReply: async (id, text) => { attempted.push([id, text]); throw new Error('offline'); } });
  let tree = h.render();
  const mobileArticle = find(tree, node => node.type === 'article' && textOf(node).includes('Mobile launch'));
  find(mobileArticle, node => node.type === ApexAgentMessageActionsStub).props.onReply();
  tree = h.render();
  assert.equal(cleared, 1);
  assert.match(find(tree, node => node.type === ApexAgentReplyQuoteStub).props.quotes[0].text, /Message quote-mobile/);
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Please follow up, Billing API' } });
  tree = h.render(); find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(attempted[0][0], 'mobile');
  tree = h.render();
  assert.ok(find(tree, node => node.type === ApexAgentReplyQuoteStub).props.quotes.length, 'failed sends keep the quote attached');
  assert.match(textOf(tree), /offline/);
});

test('a second Reply stacks instead of replacing, and sending carries both quotes to the first lane', async () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('m-first', 'assistant', 2)]), monitor('billing', [message('m-second', 'assistant', 3)])] });
  let tree = h.render();
  const actions = () => collectAll(tree, node => node.type === ApexAgentMessageActionsStub).filter(node => typeof node.props.onReply === 'function');
  assert.equal(actions().length, 2);
  actions()[0].props.onReply();
  tree = h.render();
  actions()[1].props.onReply();
  tree = h.render();
  actions()[0].props.onReply();
  tree = h.render();
  const quotes = find(tree, node => node.type === ApexAgentReplyQuoteStub).props.quotes;
  assert.equal(quotes.length, 2, 'repeating Reply on the same message is ignored');
  assert.deepEqual(quotes.map(quote => quote.laneId), ['mobile', 'billing']);
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Follow up on both' } });
  tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'mobile');
  assert.ok(h.replies[0][1].indexOf('Message m-first') < h.replies[0][1].indexOf('Message m-second'), 'quotes keep stack order');
  tree = h.render();
  assert.equal(find(tree, node => node.type === ApexAgentReplyQuoteStub).props.quotes.length, 0, 'a sent reply clears its quotes');
});

test('an open approval is one link in the conversation; its detail shows the exact command, folder and machine, and Approve sends its hash', async () => {
  const messages = [pm('pm-1', 'human', 'chat', 1, 'Disk?'), pm('pm-2', 'system', 'approval', 2, 'Approval needed: Run `df -h /`?', 'pt-1')];
  const { calls, lane } = personalLane([personalTask('needsYou')], messages);
  const h = harness({ workspaces: projects, monitors: [], personal: lane });
  const chat = h.render();
  assert.equal(find(chat, node => node.type === 'button' && textOf(node) === 'Allow once'), null, 'no approval buttons in the conversation');
  assert.match(textOf(chat), /Task · Waiting for you · Report free disk space ›/);
  const tree = openFirstTaskLink(h);
  const text = textOf(tree);
  assert.match(text, /df -h \//);
  assert.match(text, /\/root\/apex-assistant-slice/);
  assert.match(text, /apex-terminal/);
  assert.match(text, /Waiting for you/);
  find(tree, node => node.type === 'button' && textOf(node) === 'Allow once').props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(calls, [['decide', 'pd-1', 'sha256:abc', true]]);
});

test('a settled or superseded approval has no buttons, and only the newest line asks', () => {
  const messages = [pm('pm-2', 'system', 'approval', 2, 'Approval needed: old', 'pt-1'), pm('pm-3', 'system', 'approval', 3, 'Approval needed: new', 'pt-1')];
  const asking = openFirstTaskLink(harness({ workspaces: projects, monitors: [], personal: personalLane([personalTask('needsYou')], messages).lane }));
  assert.equal(collectAll(asking, node => node.type === 'button' && textOf(node) === 'Allow once').length, 1);
  for (const task of [personalTask('done', 'approved'), personalTask('needsYou', 'superseded'), personalTask('cancelled', 'denied')]) {
    const tree = openFirstTaskLink(harness({ workspaces: projects, monitors: [], personal: personalLane([task], messages).lane }));
    assert.equal(find(tree, node => node.type === 'button' && textOf(node) === 'Allow once'), null, task.status);
  }
});

test('a result shows its status and output, and app notes are labelled App, not the assistant', () => {
  const messages = [pm('pm-4', 'assistant', 'result', 4, '`df -h /` exited with 0.\n```\n/dev/sda1 75G 20G 55G\n```', 'pt-1'), pm('pm-5', 'system', 'update', 5, 'Approved.', 'pt-1')];
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([personalTask('done', 'approved')], messages).lane });
  assert.equal(find(h.render(), node => node.type === 'pre'), null, 'the conversation shows no output');
  const tree = openFirstTaskLink(h);
  assert.match(textOf(find(tree, node => node.type === 'pre')), /\/dev\/sda1/);
  assert.match(textOf(tree), /Done/);
  assert.match(textOf(tree), /App · /);
});

test('the menu pauses and resumes the personal assistant, and the header says when it is paused', async () => {
  const { calls, lane } = personalLane([], [pm('pm-1', 'assistant', 'chat', 1, 'Hi')], { pause: async (paused) => { calls.push(['pause', paused]); } });
  let tree = harness({ workspaces: projects, monitors: [], personal: lane }).render();
  assert.doesNotMatch(textOf(tree), /Paused/);
  find(tree, node => node.type === 'button' && textOf(node).startsWith('Pause assistant')).props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  const paused = personalLane([], [pm('pm-1', 'assistant', 'chat', 1, 'Hi')], { pause: async (value) => { calls.push(['pause', value]); } }).lane;
  paused.assistant.paused = true;
  tree = harness({ workspaces: projects, monitors: [], personal: paused }).render();
  assert.match(textOf(find(tree, node => node.type === 'header')), /Paused/);
  find(tree, node => node.type === 'button' && textOf(node).startsWith('Resume assistant')).props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(calls, [['pause', true], ['pause', false]]);
});

test('an approved or running task has one Stop task button on its newest line, and a finished one has none', async () => {
  const messages = [pm('pm-2', 'system', 'approval', 2, 'Approval needed: Run `df -h /`?', 'pt-1'), pm('pm-3', 'system', 'update', 3, 'Approved.', 'pt-1')];
  for (const status of ['queued', 'running']) {
    const { calls, lane } = personalLane([personalTask(status, 'approved')], messages);
    const tree = openFirstTaskLink(harness({ workspaces: projects, monitors: [], personal: lane }));
    const stops = [];
    const collect = (node) => { if (node && typeof node === 'object') { if (node.type === 'button' && textOf(node) === 'Stop task') stops.push(node); node.children?.forEach(collect); } };
    collect(tree);
    assert.equal(stops.length, 1, status);
    stops[0].props.onClick();
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(calls, [['cancel', 'pt-1']], status);
  }
  for (const status of ['done', 'failed', 'cancelled']) {
    const tree = openFirstTaskLink(harness({ workspaces: projects, monitors: [], personal: personalLane([personalTask(status, 'approved')], messages).lane }));
    assert.equal(find(tree, node => node.type === 'button' && textOf(node) === 'Stop task'), null, status);
  }
});

test('a hand-off card says it is your turn, and "I did it" approves its hash', async () => {
  const task = { id: 'ho-1', goal: 'Export the report', completionCriteria: [], targetHost: 'vps', status: 'needsYou', class: 'write', kind: 'command', operation, decision: { id: 'hd-1', kind: 'handOff', paramsHash: 'sha256:ho', prompt: '', status: 'open', openedAt: 2 }, receipts: [], updatedAt: 2 };
  const { calls, lane } = personalLane([task], [pm('ho-m1', 'system', 'approval', 2, 'Hand-off: export the report', 'ho-1')]);
  const tree = openFirstTaskLink(harness({ workspaces: projects, monitors: [], personal: lane }));
  assert.match(textOf(tree), /Your turn: run this yourself, then tell me\./);
  find(tree, node => node.type === 'button' && textOf(node) === 'I did it').props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(calls, [['decide', 'hd-1', 'sha256:ho', true]]);
});

test('a proposed schedule shows a confirmation card that decides with its hash', async () => {
  const { calls, lane } = personalLane();
  lane.assistant.schedules = [{ id: 'sc-1', goal: 'Check disk every morning', argv: ['df', '-h', '/'], dailyAt: '08:00', status: 'proposed', createdAt: 1, runs: 0, paramsHash: 'sha256:sc', decision: { id: 'sd-1', kind: 'schedule', paramsHash: 'sha256:sc', prompt: '', status: 'open', openedAt: 2 } }];
  const h = harness({ workspaces: projects, monitors: [], personal: lane });
  let tree = h.render();
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  tree = h.render();
  assert.match(textOf(tree), /Daily at 08:00/);
  find(tree, node => node.type === 'button' && textOf(node) === 'Confirm schedule').props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(calls, [['decide', 'sd-1', 'sha256:sc', true]]);
});

test('Notifications owns approvals, proposed schedules and delivered notices; opening it marks personal notices seen', async () => {
  const seen = [];
  const { lane } = personalLane([personalTask('needsYou')], [pm('pm-1', 'assistant', 'chat', 5, 'What do you need?')], { seeNotices: async () => seen.push('seen') });
  lane.assistant.notices = [{ id: 'notice-1', text: 'Disk check completed.', urgent: false, at: 7, deliverAt: 7, deliveredAt: 7, fingerprint: 'disk' }];
  lane.assistant.schedules = [{ id: 'schedule-1', goal: 'Check disk every morning', argv: ['df', '-h', '/'], dailyAt: '08:00', status: 'proposed', createdAt: 1, runs: 0, paramsHash: 'sha256:schedule', decision: { id: 'schedule-decision', kind: 'schedule', paramsHash: 'sha256:schedule', prompt: '', status: 'open', openedAt: 2 } }];
  const h = harness({ workspaces: projects, monitors: [], personal: lane });
  let tree = h.render();
  assert.doesNotMatch(textOf(tree), /Confirm schedule|Allow once|Disk check completed/);
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  tree = h.render();
  assert.deepEqual(seen, ['seen']);
  assert.match(textOf(tree), /Confirm schedule/);
  assert.match(textOf(tree), /Allow once/);
  assert.match(textOf(tree), /Disk check completed/);
  assert.match(textOf(tree), /Notifications · 2/);
  assert.match(find(tree, node => node.type === 'article' && /Disk check completed/.test(textOf(node))).props.className, /is-seen/);
});

test('an approval with a repeat plan lists how often it runs and when it stops', () => {
  const task = { ...personalTask('needsYou'), operation: { ...operation, plan: { everyMs: 600000, maxRuns: 4, until: { outputContains: 'OK' } } } };
  const { lane } = personalLane([task], [pm('pl-1', 'system', 'approval', 2, 'Approval needed', 'pt-1')]);
  const tree = openFirstTaskLink(harness({ workspaces: projects, monitors: [], personal: lane }));
  assert.match(textOf(tree), /every 10 min, up to 4 runs/);
  assert.match(textOf(tree), /output contains “OK”/);
});

test('the menu opens the Memory panel over the transcript', () => {
  const { lane } = personalLane([], [pm('pm-1', 'assistant', 'chat', 1, 'Hi')]);
  const h = harness({ workspaces: projects, monitors: [], personal: lane });
  let tree = h.render();
  assert.equal(find(tree, node => node.type === PersonalPanelsStub), null);
  find(tree, node => node.type === 'button' && node.props.role === 'menuitem' && textOf(node) === 'Memory').props.onClick();
  tree = h.render();
  const panel = find(tree, node => node.type === PersonalPanelsStub);
  assert.equal(panel.props.initial, 'memory');
  assert.equal(panel.props.lane, lane);
});

test('a finished action returns one conversational result at completion and keeps its original history in Tasks', () => {
  const messages = [pm('pm-1', 'human', 'chat', 1, 'Disk?'), pm('pm-2', 'system', 'approval', 2, 'Approval needed', 'pt-1'), pm('pm-3', 'system', 'update', 3, 'Approved.', 'pt-1'), pm('pm-4', 'human', 'chat', 4, 'Thanks'), pm('pm-5', 'assistant', 'result', 5, '`df -h /` exited with 0.\n```\n55G free\n```', 'pt-1')];
  const task = {...personalTask('done', 'approved'), receipts:[{opId:'op',phase:'verified',exitCode:0,outputExcerpt:'55G free',rerunAfterRestart:false,startedAt:3,finishedAt:5}]};
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([task], messages).lane });
  const chat = h.render();
  const links = collectAll(chat, node => node.props?.className === 'apex-agent-task-link');
  assert.equal(links.length, 0);
  assert.equal(collectAll(chat, node => node.type === 'article' && /apex-agent-task-card/.test(node.props.className ?? '')).length, 0, 'no card in the conversation');
  const text = textOf(chat);
  assert.ok(text.indexOf('Thanks') < text.indexOf('55G free'), 'the result follows the messages sent before completion');
  assert.match(text, /Thanks/);
  assert.match(text, /55G free/);
  assert.doesNotMatch(text, /Approved\.|exited with|Open details|Allowed once/);
  const detail = openFirstTaskLink(h);
  const cards = collectAll(detail, node => node.type === 'article' && /apex-agent-task-card/.test(node.props.className ?? ''));
  assert.equal(cards.length, 1);
  assert.equal(collectAll(detail, node => node.type === 'span' && /apex-agent-task-chip/.test(node.props.className ?? '')).length, 1);
  assert.match(textOf(find(cards[0], node => node.type === 'h3')), /Report free disk space/);
  assert.match(textOf(find(cards[0], node => node.type === 'div' && /apex-agent-task-history/.test(node.props.className ?? ''))), /Approved\.[\s\S]*55G free/);
});

test('a personal task renders as one short link in chat; clicking it switches to Tasks with that task open', () => {
  const messages = [pm('pm-2', 'system', 'approval', 2, 'Approval needed', 'pt-1')];
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([personalTask('needsYou')], messages).lane });
  const chat = h.render();
  const link = find(chat, node => node.props?.className === 'apex-agent-task-link');
  assert.equal(link.type, 'button');
  assert.equal(link.props.role, undefined);
  assert.equal(find(chat, node => node.type === 'article' && /apex-agent-task-card/.test(node.props.className ?? '')), null);
  link.props.onClick();
  const tasks = h.render();
  assert.equal(find(tasks, node => node.type === 'button' && node.props['aria-selected'] === true && /Tasks/.test(textOf(node)))?.type, 'button');
  assert.match(textOf(find(tasks, node => node.type === 'button' && node.props.className === 'apex-agent-back')), /Tasks/);
  assert.match(textOf(find(tasks, node => node.type === 'article')), /Report free disk space/);
});

test('Tasks groups rows into Waiting for you, Active and Finished; the hidden composer keeps its draft', () => {
  const messages = [pm('pm-1', 'human', 'chat', 1, 'Disk?')];
  const tasks = [personalTask('needsYou'), { ...personalTask('running', 'approved'), id: 'pt-2', goal: 'Watch the queue' }, { ...personalTask('done', 'approved'), id: 'pt-3', goal: 'Check uptime' }];
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane(tasks, messages).lane });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Keep this draft' } });
  tree = h.render();
  assert.match(textOf(tree), /To Assistant · apex-terminal/);
  find(tree, node => node.type === 'button' && node.props['aria-selected'] === false && /Tasks/.test(textOf(node))).props.onClick();
  tree = h.render();
  const headings = collectAll(tree, node => node.type === 'h2').map(textOf);
  assert.deepEqual(headings, ['Waiting for you', 'Active', 'Finished']);
  assert.equal(find(tree, node => node.type === 'form')?.props.hidden, true, 'no composer shown in Tasks');
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Keep this draft', 'the hidden composer retains its draft');
  assert.match(textOf(tree), /Tasks · 1/);
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /^Chat/.test(textOf(node))).props.onClick();
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Keep this draft');
  assert.match(textOf(tree), /To Assistant · apex-terminal/);
});

test('Tasks home lists personal rows with place, worker and result; an empty filter says so', () => {
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([{ ...personalTask('done', 'approved'), kind: 'helper' }], [pm('pm-1', 'assistant', 'result', 2, 'Found it.', 'pt-1')]).lane });
  h.render();
  const tabs = () => find(h.render(), node => node.type === 'button' && node.props.role === 'tab' && /Tasks/.test(textOf(node)));
  tabs().props.onClick();
  const row = find(h.render(), node => node.props?.className === 'apex-agent-task-row');
  assert.match(textOf(row), /Report free disk space/);
  assert.match(textOf(row), /apex-terminal · Helper/);
  assert.match(textOf(row), /Found it\./);
  assert.match(textOf(row), /Result ready/);
  assert.doesNotMatch(textOf(h.render()), /No tasks yet/);
});

test('a project task component reports rows by store; the same id on two hosts gives two rows', () => {
  const h = harness({ workspaces: projects, monitors: [] });
  const provider = () => find(h.render(), node => node.type === TaskViewContext.Provider);
  const row = (hostId, id) => ({ key: `project:${hostId}:mobile:${id}`, source: 'project', hostId, workspaceId: 'mobile', id, title: `Task ${id} on ${hostId}`, place: 'apex-deck', worker: 'Null', status: 'running', statusLabel: 'Running', group: 'active', result: '', updatedAt: 5 });
  // A fake project task component: it reports its rows through the context, as ApexAgentTasks does.
  provider().props.value.report('project:mac:mobile', [row('mac', 'same')]);
  provider().props.value.report('project:vps:mobile', [row('vps', 'same')]);
  assert.equal(provider().props.value.display, 'links');
  find(h.render(), node => node.type === 'button' && node.props.role === 'tab' && /Tasks/.test(textOf(node))).props.onClick();
  const rows = collectAll(h.render(), node => node.props?.className === 'apex-agent-task-row');
  assert.equal(rows.length, 2);
  const texts = rows.map(textOf);
  assert.ok(texts.some(text => /on mac/.test(text)) && texts.some(text => /on vps/.test(text)), 'one row per host');
  // Reporting the same rows again must not change anything, so a store reporting every render cannot loop.
  provider().props.value.report('project:mac:mobile', [row('mac', 'same')]);
  assert.equal(collectAll(h.render(), node => node.props?.className === 'apex-agent-task-row').length, 2);
});

test('project approvals appear in Notifications and open their exact row in Tasks', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile')] });
  const row = { key: 'project:mac:mobile:approval', source: 'project', hostId: 'mac', workspaceId: 'mobile', id: 'approval', title: 'Review database migration', place: 'apex-deck', worker: 'Null', status: 'needsYou', statusLabel: 'Waiting for you', group: 'needsYou', result: '', updatedAt: 5 };
  const provider = find(h.render(), node => node.type === TaskViewContext.Provider);
  provider.props.value.report('project:mac:mobile', [row]);
  let tree = h.render();
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  tree = h.render();
  assert.match(textOf(tree), /Review database migration/);
  find(tree, node => node.type === 'button' && textOf(node) === 'Review in Tasks ›').props.onClick();
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Tasks · 1/.test(textOf(node))).props['aria-selected'], true);
  assert.match(textOf(find(tree, node => node.props?.className === 'apex-agent-task-bar')), /Review database migration/);
});

test('the place filter only changes the list, never the composer destination', () => {
  const messages = [pm('pm-1', 'human', 'chat', 1, 'Disk?')];
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([personalTask('needsYou')], messages).lane });
  let tree = h.render();
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Tasks/.test(textOf(node))).props.onClick();
  tree = h.render();
  find(tree, node => node.type === 'button' && node.props.className === 'apex-agent-chip-filter' && textOf(node) === 'apex-terminal').props.onClick();
  tree = h.render();
  assert.equal(collectAll(tree, node => node.props?.className === 'apex-agent-task-row').length, 1);
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /^Chat/.test(textOf(node))).props.onClick();
  tree = h.render();
  assert.match(textOf(tree), /To Assistant · apex-terminal/);
});

test('the place filter shows an honest empty state for a place with no tasks', () => {
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([], [pm('pm-1', 'assistant', 'chat', 1, 'Hi')]).lane });
  let tree = h.render();
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Tasks/.test(textOf(node))).props.onClick();
  assert.match(textOf(h.render()), /No tasks yet\. Ask Assistant/);
});

test('Escape closes a detail to the list, then the list to the conversation, and stops there', () => {
  const messages = [pm('pm-2', 'system', 'approval', 2, 'Approval needed', 'pt-1')];
  const h = harness({ workspaces: projects, monitors: [], personal: personalLane([personalTask('needsYou')], messages).lane });
  const escape = (tree) => { const event = { key: 'Escape', stopped: false, stopPropagation() { this.stopped = true; } }; find(tree, node => node.props?.role === 'region').props.onKeyDown(event); return event; };
  openFirstTaskLink(h);
  let event = escape(h.render());
  assert.equal(event.stopped, true);
  let tree = h.render();
  assert.equal(find(tree, node => node.props?.className === 'apex-agent-task-bar'), null, 'back to the list');
  assert.ok(find(tree, node => node.props?.className === 'apex-agent-task-row'));
  event = escape(tree);
  assert.equal(event.stopped, true);
  tree = h.render();
  assert.equal(find(tree, node => node.props?.className === 'apex-agent-task-row'), null, 'back to the conversation');
  assert.ok(find(tree, node => node.type === 'textarea'));
  const window = escape(tree);
  assert.equal(window.stopped, false, 'Escape in the conversation is left to close the window');
});

test('a task that is in no reported store says it is no longer available', () => {
  const h = harness({ workspaces: projects, monitors: [] });
  const tree = h.render();
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Tasks/.test(textOf(node))).props.onClick();
  h.render();
  const provider = find(h.render(), node => node.type === TaskViewContext.Provider);
  provider.props.value.openTask('project:gone:mobile:x');
  assert.match(textOf(h.render()), /This task is no longer available\./);
});


test('filtering to one project shows only its messages, findings and task cards, and Show all clears it', () => {
  let cleared = 0;
  const monitors = [
    monitor('mobile', [message('m1', 'assistant', 10)], { findings: [{ id: 'mf', summary: 'Mobile finding', reason: '', evidence: [], status: 'open' }] }),
    monitor('billing', [message('b1', 'assistant', 20)], { findings: [{ id: 'bf', summary: 'Billing finding', reason: '', evidence: [], status: 'open' }] }),
  ];
  const taskNodes = [{ workspaceId: 'mobile', node: 'Mobile task card' }, { workspaceId: 'billing', node: 'Billing task card' }];
  const all = harness({ workspaces: projects, monitors, taskNodes });
  let everythingTree = all.render();
  const everything = textOf(everythingTree);
  assert.match(everything, /Message m1/); assert.match(everything, /Message b1/); assert.match(everything, /Mobile task card/); assert.match(everything, /Billing task card/);
  assert.doesNotMatch(everything, /Mobile finding|Billing finding/);
  find(everythingTree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  everythingTree = all.render();
  assert.match(textOf(everythingTree), /Mobile finding/); assert.match(textOf(everythingTree), /Billing finding/);
  assert.doesNotMatch(everything, /Showing/);

  const h = harness({ workspaces: projects, monitors, taskNodes, filterWorkspaceId: 'billing', onClearFilter: () => { cleared++; } });
  let tree = h.render();
  const text = textOf(tree);
  assert.match(text, /Showing Billing API only/);
  assert.match(text, /Message b1/); assert.doesNotMatch(text, /Message m1/);
  assert.doesNotMatch(text, /Billing finding|Mobile finding/);
  assert.match(text, /Billing task card/); assert.doesNotMatch(text, /Mobile task card/);
  find(tree, node => node.type === 'button' && node.props.role === 'tab' && /Notifications/.test(textOf(node))).props.onClick();
  tree = h.render();
  assert.match(textOf(tree), /Billing finding/); assert.doesNotMatch(textOf(tree), /Mobile finding/);
  find(tree, node => node.type === 'button' && textOf(node) === 'Show all').props.onClick();
  assert.equal(cleared, 1);
});

test('while filtering, the personal assistant lane is hidden and the composer defaults to the filtered project', async () => {
  const { lane } = personalLane([], [pm('pm-1', 'assistant', 'chat', 50, 'Personal hello')]);
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('m1', 'assistant', 10)]), monitor('billing', [message('b1', 'assistant', 20)])], personal: lane, filterWorkspaceId: 'billing' });
  let tree = h.render();
  assert.doesNotMatch(textOf(tree), /Personal hello/);
  assert.match(textOf(tree), /About Billing API/);
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Any blockers?' } }); tree = h.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(h.replies[0][0], 'billing');
});

test('a project tag inside a filtered view changes the reply focus but not the filter', () => {
  let cleared = 0;
  const h = harness({ workspaces: projects, monitors: [monitor('billing', [message('b1', 'assistant', 20)])], filterWorkspaceId: 'billing', onClearFilter: () => { cleared++; } });
  const tree = h.render();
  find(tree, node => node.type === 'button' && node.props.className === 'apex-agent-project-tag').props.onClick();
  assert.equal(cleared, 0);
  assert.match(textOf(h.render()), /Showing Billing API only/);
});

test('the ⋯ menu names a watched project as Sources · name and offers Watch for the rest', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile')], onSetUp: () => {} });
  const text = textOf(h.render());
  assert.match(text, /Sources · Mobile launch/);
  assert.match(text, /Watch Billing API…/);
  assert.doesNotMatch(text, /Sources for/);
});

test('Revert rejects a different project while attachments lock the draft destination', async () => {
  for (const attachmentState of [
    { paths: ['/billing/report.md'], pending: false, hasErrors: false },
    { paths: [], pending: true, hasErrors: false },
    { paths: [], pending: false, hasErrors: true },
  ]) {
    const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('mobile-human', 'human', 10)]), monitor('billing', [message('billing-human', 'human', 20)])] });
    let tree = h.render();
    find(tree, node => node.type === ApexAgentComposerToolsStub).props.onAttachmentState(attachmentState);
    tree = h.render();
    find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.text === 'Message mobile-human').props.onRevert();
    tree = h.render();
    assert.equal(find(tree, node => node.type === 'textarea').props.value, '', 'The conflicting message must not enter the Billing draft');
    assert.match(textOf(find(tree, node => node.props?.role === 'alert')), /Remove.*attachments.*reverting/i);
    assert.match(textOf(tree), /About Billing API.*fixed for this reply/);
    find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(h.replies.length, 0);

    find(tree, node => node.type === ApexAgentComposerToolsStub).props.onAttachmentState({ paths: [], pending: false, hasErrors: false });
    tree = h.render();
    find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.text === 'Message mobile-human').props.onRevert();
    tree = h.render();
    assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Message mobile-human');
    find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(h.replies[0][0], 'mobile');
  }
});

test('a rejected Revert preserves the current draft and same-project Revert keeps attachments', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('mobile-human', 'human', 10)]), monitor('billing', [message('billing-human', 'human', 20)])] });
  let tree = h.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Message billing-human' } });
  tree = h.render();
  find(tree, node => node.type === ApexAgentComposerToolsStub).props.onAttachmentState({ paths: ['/billing/report.md'], pending: false, hasErrors: false });
  tree = h.render();
  find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.text === 'Message mobile-human').props.onRevert();
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Message billing-human');
  find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.text === 'Message billing-human').props.onRevert();
  tree = h.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Message billing-human');
  assert.match(textOf(tree), /About Billing API.*fixed for this reply.*1 attachment/);
  assert.equal(find(tree, node => node.props?.role === 'alert'), null);
});

test('personal Retry uses personal host lane and Revert restores its draft', async () => {
  const { lane, calls } = personalLane([], [pm('h1', 'human', 'chat', 10, 'Personal question'), pm('a1', 'assistant', 'chat', 11, 'Personal answer')]);
  const h = harness({ workspaces: projects, monitors: [], personal: lane });
  let tree = h.render();
  await find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.onRetry).props.onRetry();
  assert.equal(calls[0][0], 'send'); assert.ok(calls[0][1].includes('Personal answer'));
  find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.onRevert).props.onRevert();
  tree = h.render(); assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Personal question');
});

test('Retry on a cross-project answer uses the overview route', async () => {
  const calls = [];
  const h = harness({ workspaces: projects, monitors: [], onOverview: async text => calls.push(text), overviewEntries: [{ workspaceId: '*', project: 'All projects', message: message('overview', 'assistant', 10) }] });
  await find(h.render(), node => node.type === ApexAgentMessageActionsStub && node.props.onRetry).props.onRetry();
  assert.equal(calls.length, 1); assert.equal(h.replies.length, 0);
});


test('durable assistant drafts retain text, quote and task destination across A to B to A remounts', () => {
  const props = { workspaces: projects, monitors: [monitor('mobile', [message('draft-quote', 'assistant', 20)])] };
  const a = harness({ ...props, draftKey: '["draft-host","a"]' });
  let tree = a.render();
  find(tree, node => node.type === ApexAgentMessageActionsStub && node.props.onReply).props.onReply();
  tree = a.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'A work brief' } });
  const b = harness({ ...props, draftKey: '["draft-host","b"]' });
  tree = b.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, '');
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'B work brief' } });
  const returnedA = harness({ ...props, draftKey: '["draft-host","a"]' });
  tree = returnedA.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'A work brief');
  assert.equal(find(tree, node => node.type === ApexAgentReplyQuoteStub).props.quotes[0].messageId, 'draft-quote');
  assert.equal(find(harness({ ...props, draftKey: '["draft-host","b"]' }).render(), node => node.type === 'textarea').props.value, 'B work brief');
});

test('late failed send restores only the original durable draft after a switch', async () => {
  let reject;
  const wait = new Promise((_, fail) => { reject = fail; });
  const props = { workspaces: projects, monitors: [monitor('mobile', [message('send-owner', 'human', 20)])] };
  const a = harness({ ...props, draftKey: '["send-host","a"]', onReply: () => wait });
  let tree = a.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Original A request' } });
  tree = a.render();
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  const b = harness({ ...props, draftKey: '["send-host","b"]' });
  tree = b.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'B stays private' } });
  reject(new Error('A send failed'));
  await new Promise(resolve => setImmediate(resolve));
  tree = harness({ ...props, draftKey: '["send-host","a"]' }).render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'Original A request');
  assert.match(textOf(tree), /A send failed/);
  tree = b.render();
  assert.equal(find(tree, node => node.type === 'textarea').props.value, 'B stays private');
  assert.doesNotMatch(textOf(tree), /A send failed/);
});


test('assistant transcript position restores across remount without scrolling to the bottom', () => {
  const props = { draftKey: '["scroll-host","a"]', workspaces: projects, monitors: [monitor('mobile', [message('scroll', 'assistant', 20)])] };
  const a = harness(props, { effects: true });
  let tree = a.render();
  let panel = find(tree, node => node.props.className === 'apex-agent-tabpanel');
  panel.props.ref.current = { scrollTop: 0 };
  a.flushEffects();
  panel.props.onScroll({ currentTarget: { scrollTop: 234 } });
  const returned = harness(props, { effects: true });
  tree = returned.render();
  panel = find(tree, node => node.props.className === 'apex-agent-tabpanel');
  const dom = { scrollTop: 0 }; panel.props.ref.current = dom;
  let bottomScrolls = 0;
  const bottom = find(tree, node => node.type === 'div' && node.props.ref && node.props.ref !== panel.props.ref);
  bottom.props.ref.current = { scrollIntoView() { bottomScrolls++; } };
  returned.flushEffects();
  assert.equal(dom.scrollTop, 234);
  assert.equal(bottomScrolls, 0);
});

test('a remounted work brief keeps its original captured task destination', async () => {
  const sent = [];
  const props = { draftKey: '["task-host","a"]', workspaces: projects, monitors: [monitor('mobile')], taskContext: { id: 'task-a', project: 'Mobile', label: 'Original task', send: async text => sent.push(text) } };
  const a = harness(props);
  let tree = a.render();
  find(tree, node => node.type === 'textarea').props.onChange({ target: { value: 'Keep this task brief' } });
  tree = harness({ ...props, taskContext: null }).render();
  assert.match(textOf(tree), /Original task/);
  find(tree, node => node.type === 'form').props.onSubmit({ preventDefault() {} });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(sent, ['Keep this task brief']);
});

test('imported personal assistant and old messages carry unverified labels without marking a new reply', () => {
 const legacy={sourceSha256:'a'.repeat(64),importedAtMs:1,verified:false};
 const assistant={id:'a',hostId:'mac',name:'Helper',paused:true,legacy,messages:[{id:'old',role:'assistant',kind:'chat',text:'Saved old text',at:1,legacy},{id:'new',role:'assistant',kind:'chat',text:'Fresh reply',at:2}],tasks:[]};
 const h=harness({workspaces:[],monitors:[],personal:{name:'Helper',hostName:'Mac',assistant,offline:false,send:async()=>{}}});
 const tree=h.render();
 assert.match(textOf(tree), /Imported · unverified/);
 const old=find(tree,n=>n.type==='div' && n.props.className?.includes('apex-agent-personal') && textOf(n).includes('Saved old text'));
 const fresh=find(tree,n=>n.type==='div' && n.props.className?.includes('apex-agent-personal') && textOf(n).includes('Fresh reply'));
 assert.match(textOf(old), /Imported · unverified/);
 assert.doesNotMatch(textOf(fresh), /Imported · unverified/);
});

test('embedded assistant work brief keeps its owner despite newer project activity and uses qualified attachment lane', async () => {
 const {lane,calls}=personalLane([], [pm('owned-human','human','chat',1,'Original human event')]);
 lane.ref={hostId:'mac',assistantId:'owned'};
 const ownerKey='["mac","owned"]';
 const h=harness({embedded:true,personalLaneId:ownerKey,draftKey:ownerKey,personal:lane,workspaces:projects,monitors:[monitor('mobile',[message('newer-project','assistant',99)])]});
 let tree=h.render();assert.match(textOf(tree),/Original human event/);assert.doesNotMatch(textOf(tree),/Message newer-project/);
 assert.equal(find(tree,node=>node.type===ApexAgentComposerToolsStub).props.draftKey,ownerKey);
 find(tree,node=>node.type==='textarea').props.onChange({target:{value:'Please coordinate the release work brief'}});tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await new Promise(resolve=>setImmediate(resolve));
 assert.equal(calls[0][0],'send');assert.match(calls[0][1],/coordinate the release/);assert.equal(h.replies.length,0);assert.equal(lane.assistant.messages[0].id,'owned-human');
});

test('embedded conversation delegates navigation to the workspace shell without duplicate header or tabs', () => {
 const {lane}=personalLane([],[]);const h=harness({embedded:true,personal:lane,workspaces:[],monitors:[]});
 const tree=h.render();
 assert.equal(find(tree,n=>n.type==='header'),null);
 assert.equal(find(tree,n=>n.props?.role==='tablist'),null);
 assert.equal(find(tree,n=>n.type===PersonalPanelsStub),null);
 assert.ok(find(tree,n=>n.type==='textarea'));
});

test('named assistant conversation and composer announce the saved identity',()=>{
 const {lane}=personalLane([],[]);lane.name='Apex Assistant';const h=harness({embedded:true,personal:lane,workspaces:[],monitors:[]});const tree=h.render();
 assert.equal(find(tree,n=>n.props?.role==='region').props['aria-label'],'Apex Assistant');
 assert.equal(find(tree,n=>n.type==='textarea').props['aria-label'],'Message Apex Assistant');
});

test('embedded chat ignores a stored tasks view and keeps its composer', () => {
 const {lane}=personalLane([],[]);const key='stale-view-owner';assistantComposerDraftFor(key).fields.set('view','tasks');
 const h=harness({embedded:true,personal:lane,draftKey:key,personalLaneId:key,workspaces:[],monitors:[]});const tree=h.render();
 assert.equal(find(tree,n=>n.type==='form').props.hidden,false);
 assert.equal(find(tree,n=>n.props?.className==='assistant-chat-back'),null);
});

test('embedded chat renders tasks as plain messages with at most two action buttons and a details disclosure', async () => {
 const messages=[pm('pm-1','human','chat',1,'Disk?'),pm('pm-2','system','approval',2,'Approval needed: Run `df -h /`?','pt-1')];
 const {lane,calls}=personalLane([personalTask('needsYou')],messages);const key='task-detail-owner';
 const h=harness({embedded:true,personal:lane,draftKey:key,personalLaneId:key,workspaces:[],monitors:[]});
 const tree=h.render();
 assert.equal(find(tree,n=>n.props?.className==='apex-agent-task-link'),null,'no boxed task link or pill');
 assert.equal(find(tree,n=>/apex-agent-task-card/.test(n.props?.className??'')),null,'no bulky task card');
 const buttons=collectAll(tree,n=>n.type==='button'&&(textOf(n)==='Allow once'||textOf(n)==='Decline'));
 assert.equal(buttons.length,2,'at most two decision buttons');
 const details=find(tree,n=>n.type==='details'&&n.props?.className==='dot-details');
 assert.ok(details,'details disclosure is present');
 assert.match(textOf(details),/df -h \//);
 buttons[0].props.onClick();
 await new Promise(resolve=>setImmediate(resolve));
 assert.equal(calls.filter(c=>c[0]==='decide').length,1,'decide was called');
});

test('answered decisions hide approval controls and do not invent a user receipt bubble in embedded chat', () => {
 const messages=[pm('pm-1','human','chat',1,'Disk?'),pm('pm-2','system','approval',2,'Approval needed: Run `df -h /`?','pt-1')];
 const task=personalTask('done','approved');
 const {lane}=personalLane([task],messages);
 const tree=harness({embedded:true,personal:lane,workspaces:[],monitors:[]}).render();
 assert.equal(find(tree,n=>n.type==='button'&&textOf(n)==='Allow once'),null,'buttons disappear once answered');
 const userMsgs=collectAll(tree,n=>n.props?.className==='apex-agent-message-row human');
 assert.ok(userMsgs.every(m=>!textOf(m).includes('Allowed once')),'a saved decision is not fabricated as something the user typed');
 assert.match(textOf(tree),/couldn’t verify the outcome/,'done without a verified receipt is not presented as success');
});

const rain={enabled:true,mode:'rainbow',color:'#3def91',rainbowSpeed:1,rippleShape:'diamond'};
test('a new teammate opens on the rain empty state with its name', () => {
 const {lane}=personalLane([],[]);lane.name='Fidelity QA';const key='first-run-owner';
 const tree=harness({embedded:true,personal:lane,draftKey:key,personalLaneId:key,workspaces:[],monitors:[],landingTexture:rain}).render();
 const first=find(tree,n=>n.props?.className==='assistant-first-run');assert.ok(first);
 assert.equal(find(first,n=>n.type===LandingTextureStub).props.settings,rain);
 assert.match(textOf(first),/New teammate/);assert.match(textOf(first),/Fidelity QA is ready\./);
 assert.match(textOf(first),/Tell it what to own\. It plans the work, runs your agents in its projects, and brings results back here\./);
 assert.equal(find(tree,n=>n.type==='textarea').props.placeholder,'Give Fidelity QA its first brief');
});
test('a suggestion fills the composer and never sends', () => {
 const {lane,calls}=personalLane([],[]);const key='first-run-suggest';
 const h=harness({embedded:true,personal:lane,draftKey:key,personalLaneId:key,workspaces:[],monitors:[],landingTexture:rain});
 const suggestions=collectAll(h.render(),n=>n.type==='button'&&n.props?.className==='assistant-first-run-suggestion');
 assert.deepEqual(suggestions.map(textOf),['Review this project and tell me what to fix first.','Run the tests every morning and tell me what broke.','Check each new branch before I merge it.']);
 suggestions[1].props.onClick();const tree=h.render();
 assert.equal(find(tree,n=>n.type==='textarea').props.value,'Run the tests every morning and tell me what broke.');
 assert.equal(calls.length,0);assert.equal(h.replies.length,0);
});
test('the first message replaces the empty state', () => {
 const {lane}=personalLane([],[pm('pm-1','human','chat',1,'Hello')]);const key='first-run-done';
 const tree=harness({embedded:true,personal:lane,draftKey:key,personalLaneId:key,workspaces:[],monitors:[],landingTexture:rain}).render();
 assert.equal(find(tree,n=>n.props?.className==='assistant-first-run'),null);
});
test('LandingTexture listens on the new-teammate surface', () => {
 assert.match(fs.readFileSync(new URL('../src/landing/LandingTexture.tsx', import.meta.url),'utf8'),/\.assistant-first-run/);
});

test('Work can open a personal task in embedded chat, once', () => {
 const messages=[pm('pm-1','human','chat',1,'Disk?'),pm('pm-2','system','approval',2,'Approval needed: Run `df -h /`?','pt-1')];
 const {lane}=personalLane([personalTask('needsYou')],messages);const key='focus-owner';const handled=[];
 const h=harness({embedded:true,personal:lane,draftKey:key,personalLaneId:key,workspaces:[],monitors:[],focusTask:{key:personalTaskKey('vps','pt-1',undefined),nonce:1},onFocusHandled:()=>handled.push(1)},{effects:true});
 h.render();h.flushEffects();const tree=h.render();
 assert.ok(find(tree,n=>n.props?.className==='apex-agent-back'),'task details are open');
 assert.equal(find(tree,n=>n.props?.className==='assistant-chat-back'),null,'no duplicate back control');
 assert.equal(handled.length,1);h.flushEffects();h.render();h.flushEffects();assert.equal(handled.length,1);
});

test('embedded shared composer forwards one voice candidate and switches empty mic to Send while preserving the draft', () => {
 const previous=window.apexDeck;window.apexDeck={voice:{}};
 try {
  const {lane}=personalLane(),candidate={hostId:'vps',roomId:'assistant:asst-1',participantId:'asst-1',profileId:'assistant:asst-1',name:'Assistant'};
  const h=harness({embedded:true,personal:lane,workspaces:[],monitors:[]},{voice:{candidates:[candidate]}});
  let tree=h.render();const box=find(tree,n=>n.props?.className==='composer-box');assert.ok(box);assert.ok(find(box,n=>n.type==='textarea'));
  const control=find(box,n=>n.type===VoiceCallControlsStub);assert.deepEqual(control.props.candidates,[candidate]);assert.equal(control.props.disabled,false);assert.equal(find(box,n=>n.type==='button'&&n.props['aria-label']==='Send'),null);
  find(box,n=>n.type==='textarea').props.onChange({target:{value:'Keep my draft'}});tree=h.render();assert.equal(find(tree,n=>n.type===VoiceCallControlsStub),null);assert.ok(find(tree,n=>n.type==='button'&&n.props['aria-label']==='Send'));assert.equal(find(tree,n=>n.type==='textarea').props.value,'Keep my draft');
 } finally {window.apexDeck=previous;}
});

test('the Alfred handset owns hands-free calls via header and banner without expanding into the composer', () => {
  const previous = globalThis.Capacitor;
  globalThis.Capacitor = {
    Plugins: {
      SpeechRecognition: {
        requestPermissions: async () => ({ speechRecognition: 'granted' }),
        available: async () => ({ available: true }),
        addListener: async () => ({ remove() {} }),
        start: () => new Promise(() => {}),
        stop: () => {},
      },
    },
  };
  try {
    const { lane } = personalLane();
    const starts = [];
    let entry;
    let bannerArg;
    const phoneCall = {
      live: false, hint: 'Listening… or type here',
      onVisibility() {},
      render(button, disabled, header, banner) {
        entry = header;
        bannerArg = banner;
        return React.createElement('phone-call', { button, disabled });
      },
    };
    const h = harness({ phone: true, phoneTab: true, personal: lane, workspaces: [], monitors: [], phoneCall });
    const row = () => {
      const tree = h.render();
      return find(tree, node => node.type === ApexAgentComposerToolsStub).props.render(null, null);
    };
    const initialTree = h.render();
    const headerSlot = find(initialTree, node => node.props?.className === 'alfred-dot-call-slot');
    const bannerSlot = find(initialTree, node => node.props?.className === 'alfred-dot-call-banner-slot');
    assert.ok(bannerSlot, 'banner slot mounts under Alfred header');
    const bannerTarget = { id: 'banner-slot' };
    headerSlot.props.ref({});
    bannerSlot.props.ref(bannerTarget);
    let composer = row();
    assert.equal(find(composer, node => node.type === 'phone-call').props.button, false, 'header Call does not duplicate a call mic in the composer');
    assert.equal(bannerArg, bannerTarget, 'banner slot target is forwarded to phoneCall.render');
    const idleBtn = entry.render(() => starts.push('header'), false, false);
    assert.match(idleBtn.props['aria-label'], /^Call /);
    assert.equal(idleBtn.props['aria-pressed'], undefined);
    const connectingBtn = entry.render(() => {}, false, true);
    assert.match(connectingBtn.props.className, /\bis-connecting\b/);
    assert.match(connectingBtn.props['aria-label'], /^Starting call with /);
    idleBtn.props.onClick();
    assert.deepEqual(starts, ['header']);

    phoneCall.live = true;
    const liveTree = h.render();
    assert.match(find(liveTree, node => node.type === 'section' && node.props.className?.includes('apex-agent-all')).props.className, /\bis-in-call\b/);
    composer = find(liveTree, node => node.type === ApexAgentComposerToolsStub).props.render(null, null);
    const liveBtn = entry.render(() => {}, true, false);
    assert.match(liveBtn.props.className, /\bis-live\b/);
    assert.equal(liveBtn.props['aria-pressed'], true);
    assert.equal(find(composer, node => node.type === 'phone-composer-row').props.inputClassName, undefined, 'phoneTab never expands call pill into composer');
    assert.equal(find(composer, node => node.type === 'phone-call').props.button, false, 'phoneTab keeps button=false even while live');
    const disabledMic = find(composer, node => node.props?.className?.includes('ph-dictate-mic'));
    assert.ok(disabledMic, 'empty composer keeps dictation mic in place while on a call to prevent layout jump');
    assert.equal(disabledMic.props.disabled, true);
    assert.equal(disabledMic.props['aria-label'], 'Dictation unavailable during a call');
    assert.equal(find(composer, node => node.props?.['aria-label'] === 'Send'), null, 'no disabled Send when empty during a call');

    const input = find(composer, node => node.type === 'textarea');
    assert.notEqual(input.props.placeholder, phoneCall.hint, 'phoneTab composer keeps normal message placeholder during a call');
    input.props.onChange({ target: { value: 'Keep my draft' } });
    composer = row();
    assert.equal(find(composer, node => node.type === 'phone-call').props.button, false);
    assert.equal(find(composer, node => node.props?.className?.includes('ph-dictate-mic')), null, 'typing during a live call swaps to Send');
    assert.ok(find(composer, node => node.props?.['aria-label'] === 'Send'));

    phoneCall.live = false;
    composer = row();
    assert.equal(find(composer, node => node.type === 'phone-call').props.button, false);
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Keep my draft');
    assert.ok(find(composer, node => node.props?.['aria-label'] === 'Send'));
  } finally {
    if (previous) globalThis.Capacitor = previous; else delete globalThis.Capacitor;
  }
});

test('mergeDictatedDraft appends spoken text cleanly and never wipes an existing draft on silence', () => {
  assert.equal(mergeDictatedDraft('', 'check the build'), 'check the build');
  assert.equal(mergeDictatedDraft('   ', '  check the build  '), 'check the build');
  assert.equal(mergeDictatedDraft('Hey Alfred,', 'check the build'), 'Hey Alfred, check the build');
  assert.equal(mergeDictatedDraft('Hey Alfred,\n', 'check the build'), 'Hey Alfred,\ncheck the build');
  assert.equal(mergeDictatedDraft('Keep this', ''), 'Keep this');
  assert.equal(mergeDictatedDraft('Keep this', '   '), 'Keep this');
});

test('Alfred composer mic dictates into the draft without shifting controls, commits on tap-to-edit, and keeps errors inline', async () => {
  const previous = globalThis.Capacitor;
  const stops = [];
  let onPartial;
  let resolveListen;
  let rejectListen;
  globalThis.Capacitor = {
    Plugins: {
      SpeechRecognition: {
        requestPermissions: async () => ({ speechRecognition: 'granted' }),
        available: async () => ({ available: true }),
        addListener: async (_event, callback) => { onPartial = text => callback({ matches: [text] }); return { remove() {} }; },
        start: () => new Promise((resolve, reject) => { resolveListen = resolve; rejectListen = reject; }),
        stop: () => { stops.push('stop'); },
      },
    },
  };
  try {
    const { lane, calls } = personalLane();
    let headerEntry;
    const callStarts = [];
    const phoneCall = {
      live: false, hint: 'Listening… or type here',
      onVisibility() {},
      render(button, disabled, header) {
        headerEntry = header;
        return React.createElement('phone-call', { button, disabled });
      },
    };
    const h = harness({ phone: true, phoneTab: true, personal: lane, workspaces: [], monitors: [], phoneCall }, { effects: true });
    let lastTree;
    const row = () => {
      lastTree = h.render();
      h.flushEffects();
      return find(lastTree, node => node.type === ApexAgentComposerToolsStub).props.render(null, null);
    };
    find(h.render(), node => node.props?.className === 'alfred-dot-call-slot').props.ref({});
    let composer = row();
    const dictateBtn = () => find(composer, node => node.props?.className?.includes('ph-dictate-mic'));
    assert.equal(dictateBtn().props['aria-label'], 'Dictate message');
    assert.equal(dictateBtn().props['aria-pressed'], false);
    assert.equal(dictateBtn().props.className.includes('ph-call-mic'), false, 'dictation mic does not inherit ph-call-swap');
    assert.equal(find(composer, node => node.props?.['aria-label'] === 'Send'), null);

    const flush = () => new Promise(resolve => setImmediate(resolve));

    // Start dictation and stream partial words into the draft without mounting Send.
    dictateBtn().props.onClick();
    await flush();
    composer = row();
    assert.equal(dictateBtn().props['aria-label'], 'Stop dictation');
    assert.equal(dictateBtn().props['aria-pressed'], true);
    assert.ok(find(dictateBtn(), node => node.type === 'rect' && node.props?.width === '11'), 'Stop square renders while dictating');
    assert.ok(find(composer, node => node.props?.className === 'ph-dictate-live'), 'recording wave renders while dictating');
    assert.equal(find(composer, node => node.type === 'phone-composer-row').props.inputClassName, 'ph-dictating');
    assert.equal(find(composer, node => node.type === 'textarea').props.placeholder, 'Listening…');

    onPartial('Check @alfred');
    composer = row();
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check @alfred');
    assert.equal(find(lastTree, node => node.type === ApexAgentComposerToolsStub).props.trigger, null, 'composer trigger popup stays suppressed during dictation');
    assert.equal(calls.length, 0, 'dictation never auto-sends');
    assert.equal(find(composer, node => node.props?.['aria-label'] === 'Send'), null, 'Send stays hidden while dictating so Stop never shifts');

    // Empty/whitespace partials do not wipe the active transcript.
    onPartial('   ');
    composer = row();
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check @alfred');

    // Tap Stop dictation and resolve with final text: Send reappears and draft stays editable.
    dictateBtn().props.onClick();
    resolveListen({ matches: ['Check the build status'] });
    await flush();
    composer = row();
    assert.equal(stops.length, 1);
    assert.equal(dictateBtn().props['aria-pressed'], false);
    assert.equal(find(composer, node => node.props?.className === 'ph-dictate-live'), null);
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check the build status');
    assert.ok(find(composer, node => node.props?.['aria-label'] === 'Send'), 'Send appears after stopping dictation with draft text');
    assert.equal(calls.length, 0);

    // Focusing/tapping the textarea while dictating commits dictated text cleanly (stopDictation(false)).
    dictateBtn().props.onClick();
    await flush();
    onPartial('on PR 121');
    composer = row();
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check the build status on PR 121');
    find(composer, node => node.type === 'textarea').props.onPointerDown();
    resolveListen({ matches: ['on PR 121 today'] });
    await flush();
    composer = row();
    assert.equal(dictateBtn().props['aria-pressed'], false);
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check the build status on PR 121 today');

    // Manual edit cancels late results.
    dictateBtn().props.onClick();
    await flush();
    onPartial('extra');
    composer = row();
    find(composer, node => node.type === 'textarea').props.onChange({ target: { value: 'Check PR 121 now' } });
    resolveListen({ matches: ['late stale transcript'] });
    await flush();
    composer = row();
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check PR 121 now', 'late speech after manual edit cannot overwrite user text');

    // Dictation errors render inline in .ph-dictate-error (not .apex-agent-error above the transcript) and can be dismissed.
    dictateBtn().props.onClick();
    await flush();
    rejectListen(new Error('Microphone permission is off.'));
    await flush();
    composer = row();
    assert.equal(find(lastTree, node => node.props?.className === 'apex-agent-error'), null, 'dictation errors do not inject .apex-agent-error under the Dot header');
    const inlineError = find(composer, node => node.props?.className?.includes('ph-dictate-error'));
    assert.ok(inlineError);
    assert.match(textOf(inlineError), /Microphone permission is off\./);
    find(inlineError, node => node.props?.className === 'ph-dictate-error-dismiss').props.onClick();
    composer = row();
    assert.equal(find(composer, node => node.props?.className?.includes('ph-dictate-error')), null);

    // Sending while dictating sends the draft and prevents late speech from refilling the box.
    dictateBtn().props.onClick();
    await flush();
    onPartial('please');
    composer = row();
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Check PR 121 now please');
    find(h.render(), node => node.type === 'form').props.onSubmit({ preventDefault() {} });
    resolveListen({ matches: ['late post-send text'] });
    await flush();
    composer = row();
    assert.deepEqual(calls, [['send', 'Check PR 121 now please']]);
    assert.equal(find(composer, node => node.type === 'textarea').props.value, '', 'late speech after Send does not refill the box');

    // Starting a header Call stops active dictation before calling.
    find(composer, node => node.type === 'textarea').props.onChange({ target: { value: 'Draft before call' } });
    composer = row();
    dictateBtn().props.onClick();
    await flush();
    headerEntry.render(() => callStarts.push('call'), false).props.onClick();
    resolveListen({ matches: ['ignored after call'] });
    await flush();
    composer = row();
    assert.deepEqual(callStarts, ['call']);
    assert.equal(find(composer, node => node.type === 'textarea').props.value, 'Draft before call');

    // Active call elsewhere disables dictation.
    h.props.phoneVoiceBusy = true;
    composer = row();
    assert.equal(dictateBtn().props.disabled, true);
    h.props.phoneVoiceBusy = false;

    // Live call hides the dictation mic when a draft exists, and keeps it disabled in place when empty.
    phoneCall.live = true;
    composer = row();
    assert.equal(dictateBtn(), null);
    find(composer, node => node.type === 'textarea').props.onChange({ target: { value: '' } });
    composer = row();
    assert.equal(dictateBtn().props.disabled, true);
    assert.equal(dictateBtn().props['aria-label'], 'Dictation unavailable during a call');
  } finally {
    if (previous) globalThis.Capacitor = previous; else delete globalThis.Capacitor;
  }
});

test('the real shared TLDR control decorates the exact personal reply without altering its destination',async()=>{
 const {lane,calls}=personalLane();const h=harness({embedded:true,personal:lane,workspaces:[],monitors:[]});let tree=h.render();
 find(tree,n=>n.type==='button'&&n.props['aria-label']==='TL;DR mode').props.onClick();tree=h.render();assert.equal(find(tree,n=>n.props['aria-label']==='TL;DR mode').props['aria-pressed'],true);
 find(tree,n=>n.type==='textarea').props.onChange({target:{value:'Explain this result'}});tree=h.render();find(tree,n=>n.type==='form').props.onSubmit({preventDefault(){}});await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls,[['send',`Explain this result\n\n${TLDR_LINE}`]]);assert.equal(h.replies.length,0);
});

test('desktop assistant uses the saved indicator only for active connected replies', () => {
  const { lane } = personalLane();
  const event = { id: 'turn-1', source: { kind: 'human' }, state: 'received' };
  lane.assistant.events = [event];
  const prefs = { ...DEFAULT_THINKING_INDICATOR, shape: 'cube' };
  const h = harness({ embedded: true, personal: lane, personalLaneId: 'lane', thinkingIndicator: prefs, workspaces: [], monitors: [] });
  const indicator = () => find(h.render(), n => n.type === 'particle-activity');
  assert.equal(indicator(), null);
  event.state = 'processing';
  assert.equal(indicator().props.prefs, prefs);
  assert.equal(indicator().props.runKey, 'assistant:lane:turn-1');
  lane.offline = true;
  assert.equal(indicator(), null);
});

test('Escape with a pending reply on an older host preserves the draft without calling unsupported Stop',async()=>{
 const {lane}=personalLane();lane.assistant.events=[{id:'pending',source:{kind:'human'},state:'processing'}];
 const h=harness({embedded:true,personal:lane,workspaces:[],monitors:[]});let tree=h.render();find(tree,n=>n.type==='textarea').props.onChange({target:{value:'Keep this draft'}});tree=h.render();
 assert.doesNotThrow(()=>find(tree,n=>n.type==='textarea').props.onKeyDown({key:'Escape',preventDefault(){}}));
 await new Promise(resolve=>setImmediate(resolve));assert.equal(find(h.render(),n=>n.type==='textarea').props.value,'Keep this draft');assert.doesNotMatch(textOf(h.render()),/cancelReply|not a function/);
});


test('opening the shared browser closes the tools sheet and preserves the chat draft',()=>{
 const {lane}=personalLane([],[]);let opened=0;
 const h=harness({embedded:true,personal:lane,workspaces:[],monitors:[],onOpenBrowser:()=>opened++});
 let tree=h.render();find(tree,n=>n.type==='textarea').props.onChange({target:{value:'Keep this browser task draft'}});tree=h.render();
 find(tree,n=>n.type===ApexAgentComposerToolsStub).props.onTools();tree=h.render();
 const panel=find(tree,n=>n.type===PersonalPanelsStub);assert.equal(panel.props.initial,'connections');panel.props.onOpenBrowser();tree=h.render();
 assert.equal(opened,1);assert.equal(find(tree,n=>n.type===PersonalPanelsStub),null,'browser opens over chat, with the tools sheet dismissed');
 assert.equal(find(tree,n=>n.type==='textarea').props.value,'Keep this browser task draft');
});

function historyEvent(input, key = 'ArrowUp') {
  return { key, currentTarget: input, nativeEvent: {}, preventDefault() { this.defaultPrevented = true; } };
}
function historyInput(value = '') {
  return { value, selectionStart: 0, selectionEnd: 0, selectionDirection: 'none', setSelectionRange(start, end, direction) { this.selectionStart = start; this.selectionEnd = end; this.selectionDirection = direction; } };
}
test('assistant recall uses explicit project target instead of the fallback project', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('mobile', 'human', 20)]), monitor('billing', [message('billing', 'human', 10)])] }, { effects: true });
  let input = find(h.render(), n => n.type === 'textarea');
  input.props.onChange({ target: { value: '@billing-api next' } });
  input = find(h.render(), n => n.type === 'textarea');
  input.props.onKeyDown(historyEvent(historyInput(input.props.value)));
  input = find(h.render(), n => n.type === 'textarea');
  assert.equal(input.props.value, 'Message billing');
});
test('background project messages preserve active recall and its original empty draft', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('mobile', 'human', 20)]), monitor('billing', [message('billing', 'human', 10)])] }, { effects: true });
  let input = find(h.render(), n => n.type === 'textarea'); h.flushEffects();
  input.props.onKeyDown(historyEvent(historyInput()));
  input = find(h.render(), n => n.type === 'textarea'); h.flushEffects();
  assert.equal(input.props.value, 'Message mobile');
  h.props.monitors = [h.props.monitors[0], monitor('billing', [message('later', 'assistant', 30)])];
  input = find(h.render(), n => n.type === 'textarea'); h.flushEffects();
  const field = historyInput(input.props.value); field.selectionStart = field.selectionEnd = field.value.length;
  input.props.onKeyDown(historyEvent(field, 'ArrowDown'));
  assert.equal(find(h.render(), n => n.type === 'textarea').props.value, '');
});
test('same-value external assistant draft writes end history browsing', () => {
  const h = harness({ draftKey: 'history-external', workspaces: projects, monitors: [monitor('mobile', [message('mobile', 'human', 20)])] }, { effects: true });
  let input = find(h.render(), n => n.type === 'textarea'); h.flushEffects();
  input.props.onChange({ target: { value: 'draft' } });
  input = find(h.render(), n => n.type === 'textarea'); h.flushEffects();
  input.props.onKeyDown(historyEvent(historyInput('draft')));
  input = find(h.render(), n => n.type === 'textarea'); h.flushEffects();
  assert.equal(input.props.value, 'Message mobile');
  setAssistantComposerField('history-external', 'text', 'Message mobile');
  const field = historyInput('Message mobile'); field.selectionStart = field.selectionEnd = field.value.length;
  input.props.onKeyDown(historyEvent(field, 'ArrowDown'));
  assert.equal(find(h.render(), n => n.type === 'textarea').props.value, 'Message mobile');
});

test('desktop composer renders attachment previews above ThreadComposerBox, not inside it', () => {
  const { lane } = personalLane([], []);
  const h = harness({ embedded: true, personal: lane, workspaces: [], monitors: [] });
  const tree = h.render();
  const stub = find(tree, n => n.type === ApexAgentComposerToolsStub);
  const rendered = stub.props.render('TOOLS', 'TRAY');
  const [trayNode, boxNode] = rendered.children;
  assert.equal(trayNode, 'TRAY');
  assert.equal(boxNode.props.className, 'composer-box');
  assert.equal(boxNode.children[0], 'TOOLS');
});
test('attachment ownership takes priority over a different mentioned project during recall', () => {
  const h = harness({ workspaces: projects, monitors: [monitor('mobile', [message('mobile', 'human', 20)]), monitor('billing', [message('billing', 'human', 10)])] }, { effects: true });
  let tree = h.render();
  find(tree, n => n.type === ApexAgentComposerToolsStub).props.onChooseAttachment();
  tree = h.render();
  find(tree, n => n.type === 'textarea').props.onChange({ target: { value: '@billing-api next' } });
  let input = find(h.render(), n => n.type === 'textarea');
  input.props.onKeyDown(historyEvent(historyInput(input.props.value)));
  input = find(h.render(), n => n.type === 'textarea');
  assert.equal(input.props.value, 'Message mobile');
});


test('real conversation handoff Stop and Retry use captured host task revisions', async () => {
 const {lane}=personalLane();const controls=[];lane.handoffControl=async input=>{controls.push(input);return {taskId:input.taskId,outcome:'stopped'}};
 const task={id:'delegated-1',workspaceId:'mobile',owner:{hostId:'vps',workspaceId:'mobile'},lineage:{assistant:{hostId:'vps',assistantId:'asst-1'}},revision:8,status:'running',workers:['worker'],attempts:[],resultData:{},conversationProgress:{taskId:'delegated-1',runId:'run-1',participantId:'worker',latestActivity:'Ran harmless check'}};
 const h=harness({workspaces:projects,monitors:[],personal:lane,embedded:true,delegatedTasks:[task]});
 const pill=find(h.render(),node=>node.type===HandoffPillStub);assert.ok(pill);
 assert.equal(pill.props.progress,task.conversationProgress);
 pill.props.onStop(task.id,task.revision);await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(controls,[{taskId:'delegated-1',expectedTaskRevision:8,action:'stop'}]);
 pill.props.onRetry(task.id,task.revision);await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(controls[1],{taskId:'delegated-1',expectedTaskRevision:8,action:'retry'});
});

test('older personal hosts keep existing conversation without unsupported handoff pills', () => {
 const {lane}=personalLane();const h=harness({workspaces:projects,monitors:[],personal:lane,embedded:true,delegatedTasks:[{id:'old-task',revision:1,status:'running',workers:['worker'],attempts:[],resultData:{},owner:{hostId:'vps',workspaceId:'mobile'}}]});
 assert.equal(find(h.render(),node=>node.type===HandoffPillStub),null);
});

test('real conversation passes lane and project disconnection into its handoff pill',()=>{
 const {lane}=personalLane([],[],{handoffControl:async()=>{throw new Error('offline command must not run')}});
 const task={id:'offline-task',workspaceId:'mobile',owner:{hostId:'vps',workspaceId:'mobile'},lineage:{assistant:{hostId:'vps',assistantId:'asst-1'}},revision:8,status:'running',workers:['worker'],attempts:[],resultData:{}};
 for(const props of [{personal:{...lane,offline:true}},{personal:lane,offlineWorkspaceIds:['mobile']}]){
   const h=harness({workspaces:projects,monitors:[],embedded:true,delegatedTasks:[task],...props});
   const pill=find(h.render(),n=>n.type===HandoffPillStub);
   assert.ok(pill);assert.equal(pill.props.offline,true);
 }
});

test('attaching a design in Alfred freezes one revision for one message', async () => {
  const {lane} = personalLane();
  const sends = [];
  lane.ref = {hostId:'mac', assistantId:'alfred'};
  lane.designRoute = 'local';
  lane.send = async (...args) => sends.push(args);
  const h = harness({embedded:true, personal:lane, workspaces:projects, monitors:[monitor('mobile')]}, {effects:true});
  const design = {host:'local', cwd:'/origin', designPath:'ui/canvas.json', pageId:'home', artboardId:null, selection:null, dirty:true, files:{'ui/canvas.json':'original'}};
  const close = publishDesignContext(design);
  try {
    h.render(); h.flushEffects();
    find(h.render(), node => node.type === 'button' && textOf(node).includes('Attach design')).props.onClick();
    design.files['ui/canvas.json'] = 'edited';
    const send = async message => {
      find(h.render(), node => node.type === 'textarea').props.onChange({target:{value:message}});
      find(h.render(), node => node.type === 'form').props.onSubmit({preventDefault() {}});
      await new Promise(resolve => setImmediate(resolve));
    };
    await send('Implement this in Mobile launch');
    assert.equal(sends[0][1].files['ui/canvas.json'], 'original');
    await send('Other task');
    assert.equal(sends[1][1], undefined);
  } finally { close(); }
});

test('delegation_failed replies show plain prose without an inline Delegate a task button', () => {
  const { lane } = personalLane([], [
    pm('h1', 'human', 'chat', 10, 'Put Negron on Bug #4'),
    pm('a1', 'assistant', 'delegation_failed', 11, "Negron can't work in a separate copy. Use Opussy instead?"),
  ]);
  for (const extra of [{ embedded: true }, { phone: true, phoneTab: true }]) {
    const tree = harness({ workspaces: projects, monitors: [], personal: lane, ...extra }).render();
    assert.match(textOf(tree), /Negron can't work in a separate copy/);
    assert.equal(find(tree, n => n.type === 'button' && textOf(n) === 'Delegate a task'), null);
  }
});

test('HandoffDraftView renders Start and Cancel only for confirm drafts and never fetches picker options', async () => {
  const handoffSource = fs.readFileSync(new URL('../src/AssistantHandoff.tsx', import.meta.url), 'utf8');
  assert.doesNotMatch(handoffSource, /\bAgentClarification\b|\bhandoffOptions\b/);
  const handoffCompiled = transform(
    handoffSource.replace(/^import .*;\n/gm, '').replace(/^export /gm, ''),
    { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' },
  ).code;
  const states = [], queuedEffects = [], effectDeps = [];
  let cursor = 0;
  const hooks = {
    useState(initial) { const i = cursor++; if (!(i in states)) states[i] = initial; return [states[i], v => { states[i] = typeof v === 'function' ? v(states[i]) : v; }]; },
    useRef(initial) { cursor++; return { current: initial }; },
    useEffect(fn, deps) { const i = cursor++; if (!effectDeps[i] || !deps || deps.some((v, j) => v !== effectDeps[i][j])) { queuedEffects.push(fn); effectDeps[i] = deps; } },
    useLayoutEffect() { cursor++; },
    forwardRef(fn) { return fn; },
  };
  const HandoffDraftView = new Function(
    'React', 'createPortal', 'taskQuestionLinks', 'deriveHandoffPill', 'deriveHandoffPopover',
    'classifyPlainHandoffReply', 'handoffQuestionKey', 'preserveTypedAgentOrder',
    ...Object.keys(hooks),
    `${handoffCompiled}\nreturn HandoffDraftView;`,
  )(
    React, children => children, () => [], () => ({}), () => ({ steps: [], currentIndex: 0 }),
    () => 'other', () => '', () => [],
    ...Object.values(hooks),
  );
  const renderDraft = (draft, lane) => {
    cursor = 0;
    const out = HandoffDraftView({ draft, lane });
    queuedEffects.splice(0).forEach(fn => fn());
    return out;
  };
  const baseDraft = {
    id: 'handoff-1', revision: 2, sourceEventId: 'ev-1',
    originalRequest: 'lets get opussy on bug #4', brief: 'lets get opussy on bug #4',
    assistantId: 'asst-1', hostId: 'vps',
    plan: 'Start Bug #4 in apex-deck with Opussy + Methos · can edit files',
  };
  let optionsCalled = 0;
  const selections = [];
  let gate;
  const baseLane = {
    offline: false,
    handoffOptions: async () => { optionsCalled++; throw new Error('must not fetch options'); },
    handoffSelect: async (draft, selection) => {
      selections.push([draft.id, selection]);
      if (gate) await gate;
      return { duplicate: false };
    },
  };

  for (const missing of ['project', 'thread', 'workers']) {
    assert.equal(renderDraft({ ...baseDraft, missing }, baseLane), null, missing);
  }
  assert.equal(optionsCalled, 0);

  const confirmDraft = { ...baseDraft, missing: 'confirm' };
  let tree = renderDraft(confirmDraft, baseLane);
  assert.match(textOf(tree), /Start Bug #4 in apex-deck with Opussy \+ Methos · can edit files/);
  const startBtn = () => find(tree, n => n.type === 'button' && textOf(n) === 'Start');
  const cancelBtn = () => find(tree, n => n.type === 'button' && textOf(n) === 'Cancel');
  assert.equal(startBtn().props.disabled, false);
  assert.equal(cancelBtn().props.disabled, false);

  // Busy disables both buttons until handoffSelect settles.
  let release;
  gate = new Promise(resolve => { release = resolve; });
  startBtn().props.onClick();
  tree = renderDraft(confirmDraft, baseLane);
  assert.equal(startBtn().props.disabled, true);
  assert.equal(cancelBtn().props.disabled, true);
  release();
  gate = null;
  await new Promise(resolve => setImmediate(resolve));
  tree = renderDraft(confirmDraft, baseLane);
  assert.equal(startBtn().props.disabled, false);
  cancelBtn().props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(selections, [['handoff-1', 'confirm'], ['handoff-1', 'cancel']]);

  // Offline disables both buttons.
  tree = renderDraft(confirmDraft, { ...baseLane, offline: true });
  assert.equal(startBtn().props.disabled, true);
  assert.equal(cancelBtn().props.disabled, true);

  // Failures surface in role="alert".
  const failingLane = { ...baseLane, handoffSelect: async () => { throw new Error('Draft revision changed.'); } };
  tree = renderDraft(confirmDraft, failingLane);
  find(tree, n => n.type === 'button' && textOf(n) === 'Start').props.onClick();
  await new Promise(resolve => setImmediate(resolve));
  tree = renderDraft(confirmDraft, failingLane);
  const alert = find(tree, n => n.props?.role === 'alert');
  assert.ok(alert);
  assert.equal(textOf(alert), 'Draft revision changed.');
});

test('handoff start bubble renders markdown bold title instead of literal asterisks on phone and desktop', () => {
  const startText = 'Starting **WDA bug 4** in apex-deck with Opussy + Methos · read-only';
  const spans = parseInline(startText);
  assert.ok(spans.some(span => span.kind === 'bold' && span.children?.[0]?.text === 'WDA bug 4'));
  assert.ok(!spans.some(span => span.kind === 'text' && span.text.includes('**')));

  const { lane } = personalLane(
    [],
    [
      { ...pm('h1', 'human', 'chat', 10, 'create a new thread with opussy and methos about WDA bug 4, no file changes'), eventId: 'ev-4' },
      { ...pm('a1', 'assistant', 'chat', 11, startText), eventId: 'ev-4' },
    ],
    { handoffControl: async () => ({ taskId: 'delegated-4', outcome: 'stopped' }) },
  );
  const task = {
    id: 'delegated-4',
    workspaceId: 'mobile',
    owner: { hostId: 'vps', workspaceId: 'mobile' },
    lineage: { assistant: { hostId: 'vps', assistantId: 'asst-1' }, sourceEventId: 'ev-4' },
    revision: 3,
    status: 'running',
    workers: ['jigga', 'mythos'],
    attempts: [],
    resultData: {},
  };

  for (const [mode, expectedBodyClass] of [
    [{ embedded: true }, 'apex-agent-message-body'],
    [{ phone: true, phoneTab: true }, 'apex-agent-message-body ph-md'],
  ]) {
    const tree = harness({ workspaces: projects, monitors: [], personal: lane, delegatedTasks: [task], ...mode }).render();
    const body = find(tree, n => n.type === 'div' && n.props?.className === expectedBodyClass && find(n, c => c.type === MarkdownStub && c.props?.text === startText));
    assert.ok(body, `expected ${expectedBodyClass} wrapping Markdown`);
    const attached = find(tree, n => n.type === 'div' && n.props?.className === 'assistant-handoff-attached');
    assert.ok(attached, 'expected attached handoff container');
    const pill = find(attached, n => n.type === HandoffPillStub);
    assert.ok(pill, 'expected HandoffPillView');
    assert.equal(pill.props.sentence, '', 'pill must not repeat raw markdown text');
  }
});

test('Mac and phone both answer an exact operation in chat and cancel the separate parent task', async () => {
  for (const surface of [{ embedded: true }, { phone: true, phoneTab: true }]) {
    const parent = { id: 'pt-2', kind: 'goal', fromEvent: 'pe-1', goal: 'Check both reports', completionCriteria: [],
      targetHost: 'vps', status: 'waiting', wait: { kind: 'children', taskIds: ['pt-1', 'pt-3'] }, receipts: [],
      updatedAt: 4, lastUpdate: '1 of 2 steps finished. Waiting for your decision.' };
    const command = { ...personalTask('needsYou'), fromEvent: 'pe-1', parent: parent.id,
      operation: { ...operation, argv: ['cat', 'backup note.txt'], plan: { timeoutMs: 4000 } } };
    const messages = [
      { ...pm('pm-1', 'human', 'chat', 1, 'Check both reports'), eventId: 'pe-1' },
      pm('pm-2', 'system', 'approval', 2, 'Review the file', command.id),
      pm('pm-3', 'system', 'progress', 3, 'Working.', parent.id),
    ];
    const { lane, calls } = personalLane([command, parent], messages, { taskControls: true });
    const render = () => harness({ ...surface, personal: lane, workspaces: [], monitors: [] }).render();
    const tree = render();
    const waiting = find(tree, n => n.type === 'machine-waiting');
    assert.equal(waiting.props.hasCancel(parent.id), true);
    assert.equal(waiting.props.hasCancel(command.id), false);
    const details = find(tree, n => n.type === 'details' && n.props?.className === 'dot-details');
    assert.match(textOf(details), /host\.command/);
    assert.match(textOf(details), /cat "backup note\.txt"/);
    assert.match(textOf(details), /apex-terminal · vps/);
    assert.match(textOf(details), /4 seconds/);
    assert.match(textOf(tree), /1 of 2 steps finished/);
    const button = (tree, label) => find(tree, n => n.type === 'button' && textOf(n) === label);
    button(tree, 'Allow once').props.onClick();
    assert.deepEqual(calls.at(-1), ['decide', 'pd-1', 'sha256:abc', true]);
    command.status = 'running';
    command.decision.status = 'approved';
    const answered = render();
    assert.equal(button(answered, 'Allow once'), null);
    assert.equal(button(answered, 'Decline'), null);
    assert.match(textOf(answered), /Approved\./);
    button(answered, 'Cancel task').props.onClick();
    assert.deepEqual(calls.at(-1), ['cancel', parent.id]);
    command.status = parent.status = 'cancelled';
    command.receipts = [{ phase: 'attempted', opId: 'one', startedAt: 5 }];
    const stopping = render();
    assert.match(textOf(stopping), /Waiting for confirmation/);
    assert.equal(button(stopping, 'Cancel task'), null);
    command.receipts[0] = { phase: 'failed', finishedAt: 7 };
    assert.match(textOf(render()), /Task cancelled/);
  }
});

test('verified document text stays out of Markdown and closing the reader removes its inert frame', () => {
  const excerpt = 'Visit https://example.invalid/offer';
  const result = pm('result', 'assistant', 'result', 5, 'Document ready.', 'pt-1');
  const task = {
    ...personalTask('done', 'approved'), operation: { ...operation, tool: 'document.read', argv: ['https://docs.example.invalid/source'] },
    receipts: [{ opId: 'op', phase: 'verified', exitCode: 0, outputExcerpt: excerpt, startedAt: 3, finishedAt: 5 }],
  };
  for (const phone of [false, true]) {
    const goal = { id: 'pt-2', kind: 'goal', status: 'done', receipts: [] };
    const read = { ...task, parent: goal.id };
    const summary = pm('answer', 'assistant', 'chat', 6, 'Summary of the page.', goal.id);
    const chat = harness({ phone, workspaces: [], monitors: [], personal: personalLane([read, goal], [result, summary]).lane }).render();
    assert.match(textOf(chat), /Summary of the page/);
    assert.ok(!textOf(chat).includes(excerpt));
    assert.match(textOf(chat), /document reader/i);
    assert.equal(collectAll(chat, node => node.type?.name === 'DocumentReader' && node.props.task === read).length, 1);
  }
  let view;
  const reader = documentReader(() => [view, next => { view = next; }]);
  const show = () => reader({ task });
  const frame = () => find(show(), node => node.type === 'iframe');
  const toggle = () => find(show(), node => node.type === 'button').props.onClick();
  assert.equal(frame(), null);
  task.receipts[0].outputExcerpt = '</body><form><script>alert(1)</script><a href="https://example.invalid">Open</a>&amp;';
  toggle();
  const { sandbox, referrerPolicy, srcDoc, src } = frame().props;
  assert.equal(sandbox, '');
  assert.equal(referrerPolicy, 'no-referrer');
  assert.equal(src, undefined);
  assert.match(srcDoc, /default-src 'none'/);
  assert.match(srcDoc, /form-action 'none'/);
  assert.match(srcDoc, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
  assert.doesNotMatch(srcDoc, /<(script|form|a |iframe|img)/i);
  assert.equal(reader({ task: { ...task, deletedAt: 7 } }), null);
  assert.equal(reader({ task: { ...task, status: 'cancelled' } }), null);
  for (const changed of [{ phase: 'failed' }, { exitCode: 1 }, { outputExcerpt: '' }]) {
    const unavailable = reader({ task: { ...task, receipts: [{ ...task.receipts[0], ...changed }] } });
    assert.equal(find(unavailable, node => node.type === 'iframe'), null);
    assert.match(textOf(unavailable), /No verified document text/);
  }
  assert.equal(find(reader({ task: { ...task, id: 'another' } }), node => node.type === 'iframe'), null);
  toggle();
  assert.equal(frame(), null);
});

test('mail review shows the exact text on phone and desktop and only submits its decision hash', async () => {
  const fields = ['fixture@example.invalid', 'Quote', 'Hi Sam,\nUSD  510.\nThank you.'];
  const prompt = 'Send a local sandbox copy?\nTo: ' + fields[0] + '\nSubject: ' + fields[1] + '\n\n' + fields[2];
  const base = personalTask('needsYou');
  const task = { ...base, operation: { ...operation, tool: 'sandbox.send', argv: ['draft', ...fields] }, decision: { ...base.decision, prompt } };
  for (const phone of [false, true]) {
    const { calls, lane } = personalLane([task], [pm('approval', 'system', 'approval', 2, 'Review', task.id)]);
    const chat = harness({ phone, embedded: true, workspaces: [], monitors: [], personal: lane }).render();
    const review = find(chat, node => node.type === 'p' && textOf(node) === prompt);
    assert.equal(review.props.style.whiteSpace, 'pre-wrap');
    find(chat, node => node.type === 'button' && textOf(node) === 'Allow once').props.onClick();
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(calls, [['decide', task.decision.id, task.decision.paramsHash, true]]);
  }
});

test('Mac and iPhone put mixed read approvals in details while leaving parent and waiting step controls distinct', () => {
  for (const surface of [{ embedded: true }, { phone: true, phoneTab: true }]) {
    const parent = { id: 'both', kind: 'goal', goal: 'Compare my invoice and quote', fromEvent: 'pe-1', updatedAt: 5,
      status: 'waiting', wait: { kind: 'children', taskIds: ['file','quote'] }, receipts: [],
      lastUpdate: '1 of 2 steps finished. Waiting for Mac to connect.' };
    const base = { ...personalTask('waiting', 'approved'), parent: parent.id, fromEvent: parent.fromEvent };
    const file = { ...base, id: 'file', goal: parent.goal, wait: { kind: 'machine', hostId: 'mac' },
      operation: { tool: 'machine.read', host: 'mac', argv: ['invoice3.txt'] } };
    const quote = { ...base, id: 'quote', goal: 'Read the VPS quote now', status: 'done', kind: 'parallelRead',
      operation: { ...operation, argv: ['cat', 'quote.txt'] }, receipts: [{ phase: 'verified' }] };
    const messages = [
      { ...pm('m1', 'human', 'chat', 1, parent.goal), eventId: parent.fromEvent },
      pm('m2', 'system', 'approval', 2, file.goal, file.id),
      pm('m3', 'system', 'approval', 3, quote.goal, quote.id),
      pm('m4', 'system', 'progress', 4, 'Working.', parent.id),
    ];
    const { lane, calls } = personalLane([parent, file, quote], messages, { taskControls: true });
    lane.assistant.machines = [{ hostId: 'mac', name: 'Mac', service: { availability: 'stopped' } }];
    const render = () => harness({ ...surface, personal: lane, workspaces: [], monitors: [] }).render();
    const tree = render();
    const updates = collectAll(tree, node => node.props?.className === 'apex-agent-work-update');
    assert.equal(updates.length, 1);
    const [summary] = updates;
    assert.equal(textOf(find(summary, n => n.props?.role === 'status')), '1 of 2 steps finished.');
    const details = find(summary, node => node.type === 'details');
    assert.ok(details && !details.props.open);
    assert.match(textOf(details), /Step approvals \(2\)/);
    assert.match(textOf(details), /invoice3.txt/);
    assert.match(textOf(details), /quote.txt/);
    assert.equal(textOf(details).match(/Approved\./g).length, 2);
    assert.equal(find(summary, node => node.type === 'button' && textOf(node) === 'Allow once'), null);
    const waiting = find(tree, n => n.type === 'machine-waiting');
    assert.equal(waiting.props.hasSummary(file.id), true);
    assert.equal(waiting.props.hasSummary(quote.id), false);
    assert.equal(waiting.props.hasCancel(parent.id), true);
    assert.equal(waiting.props.hasCancel(file.id), false);
    find(summary, n => n.type === 'button' && textOf(n) === 'Cancel task').props.onClick();
    assert.deepEqual(calls.at(-1), ['cancel', parent.id]);
    lane.taskControls = false;
    const legacy = render();
    assert.equal(find(legacy, n => n.type === 'machine-waiting').props.hasSummary(file.id), false);
    assert.match(textOf(legacy), /Waiting for Mac to connect/);
  }
});
