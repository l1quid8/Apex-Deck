import test from 'node:test';
import assert from 'node:assert/strict';
import { commandBackend } from '../src/commandBackend.ts';

/** A transport that writes down what it's asked. */
function recording() {
  const calls = []; const listens = []; const saved = []; const read = [];
  return {
    calls, listens, saved, read,
    call: async (cmd, args) => { calls.push({ cmd, args }); return `reply to ${cmd}`; },
    listen: async (event, cb) => { listens.push({ event, cb }); return () => {}; },
    saveAttachment: async (room, name, bytes) => { saved.push({ room, name, bytes }); return '/a/b.png'; },
    readAttachment: async (path) => { read.push(path); return new ArrayBuffer(2); },
  };
}

const SHELL_KEYS = ['pickFolder', 'pickPath', 'startupFolders', 'artifactSave', 'artifactOpenExternal', 'exportThread', 'exportPdf', 'openTarget',
  'copyAttachment', 'flagAttention', 'requestCriticalAttention', 'onFileDrop', 'onQuitRequested', 'quitHeard', 'quitApp'];

function stubShell() {
  const shell = { quitStopsWork: true };
  for (const key of SHELL_KEYS) shell[key] = async (...args) => `shell ${key} ${JSON.stringify(args)}`;
  return shell;
}

test('backend capability checks follow the current host without sending probe commands', () => {
  const transport = recording();
  const advertised = new Set();
  transport.supports = capability => advertised.has(capability);
  const backend = commandBackend(transport, stubShell());
  assert.equal(backend.supports('assistant_workspace_v4'), false);
  advertised.add('assistant_workspace_v4');
  assert.equal(backend.supports('assistant_workspace_v4'), true);
  advertised.clear();
  assert.equal(backend.supports('assistant_workspace_v4'), false);
  assert.deepEqual(transport.calls, []);
  assert.equal(commandBackend(recording(), stubShell()).supports('assistant_workspace_v4'), false);
});

test('mixed-version host returns its cached tools and explains an unsupported live refresh', async () => {
  const transport = recording();
  const calls = [];
  const servers = [{ token: 'calendar', label: 'Calendar', aliases: [] }];
  transport.call = async cmd => {
    calls.push(cmd);
    if (cmd === 'list_tool_servers') return servers;
    throw new Error(`unknown variant \`${cmd}\`, expected one of \`session_load\`, \`room_post\``);
  };
  const backend = commandBackend(transport, stubShell());
  assert.deepEqual(await backend.toolInventory('r', 'a'), { servers, checked_at_ms: null, source: 'none' });
  await assert.rejects(backend.refreshToolServers('r', 'a'), {
    message: 'Update the Apex Deck service on this host to refresh tools.'
  });
  assert.deepEqual(calls, ['tool_inventory', 'list_tool_servers', 'refresh_tool_servers']);
  transport.call = async () => { throw new Error('Tool inventory is not loaded yet. Send a message to load tools.'); };
  assert.deepEqual(await commandBackend(transport, stubShell()).listToolServers('r', 'a'), []);
  const failure = new Error('Provider timed out');
  transport.call = async () => { throw failure; };
  const offline = commandBackend(transport, stubShell());
  await assert.rejects(offline.toolInventory('r', 'a'), error => error === failure);
  await assert.rejects(offline.refreshToolServers('r', 'a'), error => error === failure);
});

test('a refused worktree request keeps the wording the host gave', async () => {
  const transport = recording();
  const refusal = new Error('That folder already exists.');
  transport.call = async () => { throw refusal; };
  const backend = commandBackend(transport, stubShell());
  for (const attempt of [
    () => backend.worktreeAdd('/repo', { branch: 'x', newBranch: true, base: 'main', folder: null }),
    () => backend.worktreeRemove('/repo', '/repo-wt', false),
    () => backend.worktreeForget('/repo', '/repo-wt', false),
    () => backend.worktreePrune('/repo'),
  ]) await assert.rejects(attempt(), error => error === refusal);
});

const options = { policy: 'mention', max_bot_hops: 3 };
const participant = { id: 'p', display_name: 'P', backend: { kind: 'scripted', lines: [] } };
const rule = { kind: 'command', command: 'ls' };

test('participant access updates carry the observed level and selected room folder', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  const saved = { ...participant, access: 'read' };
  const next = { ...saved, access: 'full' };
  await backend.roomUpdateParticipant('work', next, saved, '/projects/work');
  assert.deepEqual(transport.calls, [{ cmd: 'room_update_participant', args: {
    id: 'work', participant: next, base: saved, old_level: 'read', folder: '/projects/work',
  } }]);
});

// Every command-backed method: how it's called, and the exact command and
// arguments the host expects for it.
const COMMANDS = [
  ['postCapabilities', [], 'post_capabilities', {}],
  ['roomHoldPause', ['r','sam'], 'room_hold_pause', {id:'r',participant:'sam'}],
  ['roomHoldPost', ['r','sam','draft','hello',false,true], 'room_hold_post', {id:'r',participant:'sam',messageId:'draft',text:'hello',interactiveAnswers:false,keepDefault:true}],
  ['roomHoldPost', ['r','sam','draft','hello',false,true,['ui-101']], 'room_hold_post', {id:'r',participant:'sam',messageId:'draft',text:'hello',interactiveAnswers:false,keepDefault:true,skills:['ui-101']}],
  ['roomHoldResume', ['r','sam','pause'], 'room_hold_resume', {id:'r',participant:'sam',pauseId:'pause'}],
  ['roomHoldEdit', ['r','sam','pause','draft','update'], 'room_hold_edit', {id:'r',participant:'sam',pauseId:'pause',messageId:'draft',text:'update'}],
  ['roomHoldRemove', ['r','sam','pause','draft'], 'room_hold_remove', {id:'r',participant:'sam',pauseId:'pause',messageId:'draft'}],
  ['roomPostTo', ['r','compare',['sam','maya'],undefined,undefined,false,true], 'room_post_to', {id:'r',text:'compare',targets:['sam','maya'],respectParticipantHolds:true}],
  ['roomPostTo', ['r','one send',['p'],undefined,undefined,true], 'room_post_to', {id:'r',text:'one send',targets:['p'],keep_default:true}],
  ['roomPostTo', ['r','regular',['p'],undefined,undefined,false], 'room_post_to', {id:'r',text:'regular',targets:['p']}],
  ['voiceCapabilities', [], 'voice_capabilities', {}],
  ['roomStopRequest', ['r','p','v1'], 'room_stop_request', {id:'r',participant:'p',clientTurnId:'v1'}],
  ['roomPostTo', ['r','hello',['p'],false,{client_turn_id:'v1',max_bot_hops:0}], 'room_post_to', {id:'r',text:'hello',targets:['p'],interactive_answers:false,client_turn_id:'v1',max_bot_hops:0}],
  ['roomPostTo', ['r','hello',['p'],false,{client_turn_id:'v1',max_bot_hops:0},undefined,undefined,['ui-101']], 'room_post_to', {id:'r',text:'hello',targets:['p'],interactive_answers:false,client_turn_id:'v1',max_bot_hops:0,skills:['ui-101']}],
  ['roomState', ['r'], 'room_state', { id: 'r' }],
  ['roomApprovalsList', [], 'room_approvals_list', {}],
  ['listToolServers', ['r', 'a'], 'list_tool_servers', { room: 'r', agent: 'a' }],
  ['toolInventory', ['r', 'a'], 'tool_inventory', { room: 'r', agent: 'a' }],
  ['refreshToolServers', ['r', 'a'], 'refresh_tool_servers', { room: 'r', agent: 'a' }],
  ['detectAgents', [], 'agents_detect', undefined],
  ['sessionLoad', [], 'session_load', undefined],
  ['sessionSave', [{ version: 1 }], 'session_save', { session: { version: 1 } }],
  ['settingsLoad', [], 'settings_load', undefined],
  ['settingsSave', [{ a: 1 }], 'settings_save', { settings: { a: 1 } }],
  ['artifactsLoad', ['r'], 'artifacts_load', { room: 'r' }],
  ['artifactsSave', ['r', [1]], 'artifacts_save', { room: 'r', artifacts: [1] }],
  ['artifactsLoadVersioned', ['r'], 'artifacts_load', { room: 'r', withRevision: true }],
  ['artifactsSaveVersioned', ['r', [1], 'missing'], 'artifacts_save', { room: 'r', artifacts: [1], revision: 'missing' }],
  ['answersLoad', ['r'], 'answers_load', { room: 'r' }],
  ['roomSteps', ['r', 7], 'room_steps', { room: 'r', seq: 7 }],
  ['answerSave', ['r', '1:c', '0a1b2c3d', { budget: 1 }, 0], 'answer_save', { room: 'r', key: '1:c', fingerprint: '0a1b2c3d', inputs: { budget: 1 }, revision: 0 }],
  ['dataFolder', [], 'data_folder', undefined],
  ['envPresent', [['A']], 'env_present', { names: ['A'] }],
  ['apiKeyStatus', [['A']], 'api_key_status', { names: ['A'] }],
  ['apiKeySave', ['A', 'k'], 'api_key_save', { name: 'A', key: 'k' }],
  ['apiKeyRemove', ['A'], 'api_key_remove', { name: 'A' }],
  ['previewProbe', ['localhost:5173'], 'preview_probe', { address: 'localhost:5173' }],
  ['ptySpawn', [{ id: 'p1', cols: 80, rows: 24 }], 'pty_spawn', { id: 'p1', agent: null, cwd: null, name: null, cols: 80, rows: 24 }],
  ['ptySpawn', [{ id: 'p1', agent: 'codex', cwd: '/w', name: 'dev server', cols: 80, rows: 24 }], 'pty_spawn', { id: 'p1', agent: 'codex', cwd: '/w', name: 'dev server', cols: 80, rows: 24 }],
  ['ptyList', [], 'pty_list', { query: null }],
  ['ptyList', ['ok'], 'pty_list', { query: 'ok' }],
  ['ptyRename', ['p1', 'tests'], 'pty_rename', { id: 'p1', name: 'tests' }],
  ['ptyAttach', ['p1'], 'pty_attach', { id: 'p1' }],
  ['ptyWrite', ['p1', 'ls\n'], 'pty_write', { id: 'p1', data: 'ls\n' }],
  ['ptyResize', ['p1', 100, 30], 'pty_resize', { id: 'p1', cols: 100, rows: 30 }],
  ['ptyKill', ['p1'], 'pty_kill', { id: 'p1' }],
  ['codeRunStart', [{ id: 'run:1', command: 'echo hi' }], 'code_run_start', { id: 'run:1', command: 'echo hi', cwd: null }],
  ['codeRunStart', [{ id: 'run:1', command: 'echo hi', cwd: '/w' }], 'code_run_start', { id: 'run:1', command: 'echo hi', cwd: '/w' }],
  ['codeRunStop', ['run:1'], 'code_run_stop', { id: 'run:1' }],
  ['roomCreate', ['t', [participant], options, ''], 'room_create', { id: 't', participants: [participant], options, cwd: null }],
  ['roomCreate', ['t', [], options, '/w'], 'room_create', { id: 't', participants: [], options, cwd: '/w' }],
  ['agentModels', ['codex'], 'agent_models', { tool: 'codex' }],
  ['personaDraft', [participant, 'a reviewer', ['Ada']], 'persona_draft', { writer: participant, idea: 'a reviewer', taken: ['Ada'] }],
  ['workspaceRead', ['a.txt', '/w'], 'workspace_read', { target: 'a.txt', cwd: '/w' }],
  ['pathsExist', [['a'], null], 'paths_exist', { targets: ['a'], cwd: null }],
  ['listFolder', ['/srv'], 'folder_list', { path: '/srv' }],
  ['listFolder', [null], 'folder_list', { path: null }],
  ['createFolder', ['/srv', 'new-app'], 'folder_create', { parent: '/srv', name: 'new-app' }],
  ['createFolder', [null, 'new-app'], 'folder_create', { parent: null, name: 'new-app' }],
  ['fileRead', ['/srv/app', '/srv/app/README.md'], 'file_read', { root: '/srv/app', path: '/srv/app/README.md' }],
  ['fileFind', ['/srv/app', 'readme'], 'file_find', { root: '/srv/app', query: 'readme' }],
  ['fileSearch', ['/srv/app', 'TODO', false, '/srv/app/src'], 'file_search', { root: '/srv/app', query: 'TODO', caseSensitive: false, folder: '/srv/app/src' }],
  ['fileCreate', ['/srv/app', '/srv/app', 'new.txt', false], 'file_create', { root: '/srv/app', parent: '/srv/app', name: 'new.txt', folder: false }],
  ['fileRename', ['/srv/app', '/srv/app/old.txt', 'new.txt'], 'file_rename', { root: '/srv/app', path: '/srv/app/old.txt', name: 'new.txt' }],
  ['fileDuplicate', ['/srv/app', '/srv/app/a.txt'], 'file_duplicate', { root: '/srv/app', path: '/srv/app/a.txt' }],
  ['fileTrash', ['/srv/app', '/srv/app/a.txt'], 'file_trash', { root: '/srv/app', path: '/srv/app/a.txt' }],
  ['designRead', ['canvas.json', '/w'], 'design_read', { path: 'canvas.json', cwd: '/w' }],
  ['designSave', ['canvas.json', '/w', null, '{}'], 'design_save', { path: 'canvas.json', cwd: '/w', expected: null, source: '{}' }],
  ['fileWrite', ['/srv/app', '/srv/app/a.txt', 'hi', 'v1'], 'file_write', { root: '/srv/app', path: '/srv/app/a.txt', text: 'hi', expected: 'v1' }],
  ['botCopiesSetCheck', ['/repo', 'cargo check'], 'bot_copies_set_check', { root: '/repo', cmd: 'cargo check' }],
  ['botCopiesSetCheck', ['/repo', null], 'bot_copies_set_check', { root: '/repo', cmd: null }],
  ['worktreeManaged', [], 'worktree_managed', undefined],
  ['worktreeList', ['/repo'], 'worktree_list', { path: '/repo' }],
  ['worktreeAdd', ['/repo', { branch: 'feature/x', newBranch: true, base: 'main', folder: '/repo-wt' }], 'worktree_add', { path: '/repo', branch: 'feature/x', newBranch: true, base: 'main', folder: '/repo-wt' }],
  ['worktreeRemove', ['/repo', '/repo-wt', true], 'worktree_remove', { path: '/repo', worktree: '/repo-wt', force: true }],
  ['worktreeForget', ['/repo', '/repo-wt', true], 'worktree_forget', { path: '/repo', worktree: '/repo-wt', force: true }],
  ['worktreePrune', ['/repo'], 'worktree_prune', { path: '/repo' }],
  ['roomPost', ['t', 'hi'], 'room_post', { id: 't', text: 'hi' }],
  ['roomPost', ['t', 'hi', true], 'room_post', { id: 't', text: 'hi', interactive_answers: true }],
  // Who answers is asked while you type, so only the names in a draft may leave: never its words.
  ['roomTargets', ['t', 'hi'], 'room_targets', { id: 't', text: '' }],
  ['roomTargets', ['t', 'my secret @Null-2, and me@mail.dev. ask @all!'], 'room_targets', { id: 't', text: '@null-2 @all' }],
  ['roomRefreshPlans', ['t'], 'room_refresh_plans', { id: 't' }],
  ['roomApplyAccess', ['t', 'null'], 'room_apply_access', { id: 't', participant: 'null' }],
  ['roomPostTo', ['t', 'hi', ['p']], 'room_post_to', { id: 't', text: 'hi', targets: ['p'] }],
  ['roomPostTo', ['t', 'hi', ['p'], true], 'room_post_to', { id: 't', text: 'hi', targets: ['p'], interactive_answers: true }],
  ['roomTurn', ['t', ['p'], null], 'room_turn', { id: 't', participants: ['p'], hops: null }],
  ['roomTurn', ['t', ['p'], null, false], 'room_turn', { id: 't', participants: ['p'], hops: null, interactive_answers: false }],
  ['roomStop', ['t', undefined], 'room_stop', { id: 't', participant: null }],
  ['roomStop', ['t', 'p'], 'room_stop', { id: 't', participant: 'p' }],
  ['roomStop', ['t', undefined, 2], 'room_stop', { id: 't', participant: null, steerAttempt: 2 }],
  ['roomDecide', ['t', 'r-1', true], 'room_decide', { id: 't', request: 'r-1', approve: true, always: false }],
  ['roomDecide', ['t', 'r-1', false, true], 'room_decide', { id: 't', request: 'r-1', approve: false, always: true }],
  ['roomAnswer', ['t', 'ask-1', [['blue'], ['apple', 'pear']]], 'room_answer', { id: 't', request: 'ask-1', answers: [['blue'], ['apple', 'pear']] }],
  ['roomAnswer', ['t', 'ask-2', null], 'room_answer', { id: 't', request: 'ask-2', answers: null }],
  ['roomSetPlan', ['t', true], 'room_set_plan', { id: 't', on: true }],
  ['roomSetOptions', ['t', options], 'room_set_options', { id: 't', options }],
  ['roomForgetAllowed', ['t', rule], 'room_forget_allowed', { id: 't', rule }],
  ['roomAddParticipant', ['t', participant], 'room_add_participant', { id: 't', participant }],
  ['roomUpdateParticipant', ['t', participant], 'room_update_participant', { id: 't', participant }],
  ['roomRemoveParticipant', ['t', 'p'], 'room_remove_participant', { id: 't', participant: 'p' }],
  ['roomClear', ['t'], 'room_clear', { id: 't' }],
  ['roomRewind', ['t', 3], 'room_rewind', { id: 't', upto: 3 }],
  ['roomRevertPlan', ['t', 2, null], 'room_revert_plan', { id: 't', at: 2, bot: null }],
  ['roomRevert', ['t', 2, 'p', true, ['a']], 'room_revert', { id: 't', at: 2, bot: 'p', chat: true, files: ['a'] }],
  ['roomDiff', ['t'], 'room_diff', { id: 't' }],
  ['generateImage', ['t', 'grok', 'a cat'], 'generate_image', { room: 't', provider: 'grok', prompt: 'a cat' }],
  ['importReplyImage', ['t', '/x.png', 'Null'], 'import_reply_image', { room: 't', path: '/x.png', by: 'Null' }],
  ['libraryList', [], 'library_list', {}],
  ['libraryRemove', ['a.png'], 'library_remove', { file: 'a.png' }],
  ['libraryRename', ['a.png', 'New name'], 'library_rename', { file: 'a.png', name: 'New name' }],
  ['roomPin', ['t', 'fact'], 'room_pin', { id: 't', fact: 'fact' }],
  ['roomUnpin', ['t', 0], 'room_unpin', { id: 't', index: 0 }],
  ['roomFork', ['t', 'u', null], 'room_fork', { source: 't', target: 'u', upto: null }],
  ['roomImport', ['f', { transcript: [] }, '/srv/x'], 'room_import', { id: 'f', snapshot: { transcript: [] }, cwd: '/srv/x', replace: false }],
  ['roomImport', ['f', { transcript: [] }, '', true], 'room_import', { id: 'f', snapshot: { transcript: [] }, cwd: null, replace: true }],
  ['roomCompact', ['t'], 'room_compact', { id: 't' }],
  ['roomCurate', ['t'], 'room_curate', { id: 't' }],
  ['roomCurateUndo', ['t'], 'room_curate_undo', { id: 't' }],
  ['roomRunnerState', ['t'], 'room_runner_state', {id:'t'}],
  ['roomRunnerStart', ['t','',0,'req',{schemaVersion:1}], 'room_runner_start', {id:'t',requestId:'req',expectedRoomRevision:0,runner:{schemaVersion:1}}],
  ['roomRunnerAction', ['t','runner',3,'req',{action:'pause'}], 'room_runner_action', {id:'t',runnerId:'runner',expectedRevision:3,requestId:'req',action:{action:'pause'}}],
  ['roomClose', ['t'], 'room_close', { id: 't' }],
  ['roomDelete', ['t'], 'room_delete', { id: 't' }],
  ['usageSnapshot', [], 'usage_snapshot', {}],
  ['usagePlanReset', ['claude_code', 'cr-1', 'attempt-1'], 'usage_plan_reset', { tool: 'claude_code', credit: 'cr-1', key: 'attempt-1' }],
  ['usagePlanReset', ['claude_code', 'cr-1', 'attempt-2', 'mark'], 'usage_plan_reset', { tool: 'claude_code', credit: 'cr-1', key: 'attempt-2', account: 'mark' }],
  ['usagePlanReset', ['claude_code', 'cr-1', 'attempt-3', ''], 'usage_plan_reset', { tool: 'claude_code', credit: 'cr-1', key: 'attempt-3', account: '' }],
  ['providerList', [], 'provider_list', {}],
  ['providerSave', [{ name: 'Lab', baseUrl: 'https://lab.example/v1', needsKey: true }], 'provider_save', { name: 'Lab', baseUrl: 'https://lab.example/v1', needsKey: true }],
  ['providerSave', [{ id: 'p-1', name: 'Lab', baseUrl: 'https://lab.example/v1', needsKey: false }], 'provider_save', { id: 'p-1', name: 'Lab', baseUrl: 'https://lab.example/v1', needsKey: false }],
  ['providerRemove', ['p-1'], 'provider_remove', { id: 'p-1', anyway: false }],
  ['providerKeySet', ['p-1', 'https://lab.example/v1', 'k'], 'provider_key_set', { id: 'p-1', baseUrl: 'https://lab.example/v1', key: 'k' }],
  ['providerKeyRemove', ['p-1'], 'provider_key_remove', { id: 'p-1' }],
  ['providerModels', ['p-1'], 'provider_models', { id: 'p-1' }],
  ['providerLoginList', [], 'provider_login_list', {}],
  ['providerLoginStart', ['codex', 'person'], 'provider_login_start', { tool: 'codex', store: 'person' }],
  ['providerLoginStatus', ['l-1'], 'provider_login_status', { id: 'l-1' }],
  ['providerLoginSubmit', ['l-1', 'c'], 'provider_login_submit', { id: 'l-1', code: 'c' }],
  ['providerLoginCancel', ['l-1'], 'provider_login_cancel', { id: 'l-1' }],
  ['autoResetsGet', [], 'auto_resets_get', {}],
  ['autoResetsSet', [false], 'auto_resets_set', { enabled: false }],
  ['autoResetsSeen', [true, ['r1']], 'auto_resets_seen', { notice: true, results: ['r1'] }],
  ['financeSnapshot', [], 'finance_snapshot', {}],
  ['financeKeysSave', ['cid', 'sec'], 'finance_keys_save', { clientId: 'cid', secret: 'sec' }],
  ['financeKeysRemove', [], 'finance_keys_remove', {}],
  ['financeLinkBegin', [true], 'finance_link_begin', { hostBrowser: true }],
  ['financeLinkBegin', [false, { inAppReturn: true }], 'finance_link_begin', { hostBrowser: false, inAppReturn: true }],
  ['financeLinkComplete', ['lt-1'], 'finance_link_complete', { linkToken: 'lt-1' }],
  ['financeLinkExchange', ['pt-1', 'ins_1', 'Example Bank'], 'finance_link_exchange', { publicToken: 'pt-1', institutionId: 'ins_1', institutionName: 'Example Bank' }],
  ['financeSync', ['item-1'], 'finance_sync', { itemId: 'item-1' }],
  ['financeItemUnlink', ['item-1'], 'finance_item_unlink', { itemId: 'item-1' }],
];

for (const [method, args, cmd, expected] of COMMANDS) {
  test(`${method}(${JSON.stringify(args).slice(1, -1)}) sends ${cmd}`, async () => {
    const transport = recording();
    const backend = commandBackend(transport, stubShell());
    assert.equal(await backend[method](...args), `reply to ${cmd}`);
    assert.deepEqual(transport.calls, [{ cmd, args: expected }]);
  });
}

test('events come from the transport with the arguments the UI expects', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  const heard = [];
  await backend.onPtyData((id, data, cursor) => heard.push(['data', id, data, cursor]));
  await backend.onPtyExit((id, code) => heard.push(['exit', id, code]));
  await backend.onPtyRenamed((id, name) => heard.push(['renamed', id, name]));
  await backend.onRoomEvent((room, event) => heard.push(['room', room, event]));
  await backend.onAssistantTasksChanged((snapshot) => heard.push(['tasks', snapshot]));
  assert.deepEqual(transport.listens.map(l => l.event), ['pty-data', 'pty-exit', 'pty-renamed', 'room-event', 'assistant-tasks-changed']);
  transport.listens[0].cb({ id: 'p1', data: 'x', cursor: 2 });
  transport.listens[1].cb({ id: 'p1', code: 0 });
  transport.listens[2].cb({ id: 'p1', name: 'tests' });
  transport.listens[3].cb({ room: 't', event: { type: 'turn_started', id: 'p' } });
  transport.listens[4].cb({ workspaceId: 'w', revision: 12 });
  assert.deepEqual(heard, [['data', 'p1', 'x', 2], ['exit', 'p1', 0], ['renamed', 'p1', 'tests'], ['room', 't', { type: 'turn_started', id: 'p' }], ['tasks', { workspaceId: 'w', revision: 12 }]]);
});

test('attachments go to the transport\'s own methods', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  const bytes = new Uint8Array([1, 2]);
  assert.equal(await backend.saveAttachment('t', 'a.png', bytes), '/a/b.png');
  assert.equal((await backend.readAttachment('/a/b.png')).byteLength, 2);
  assert.deepEqual(transport.saved, [{ room: 't', name: 'a.png', bytes }]);
  assert.deepEqual(transport.read, ['/a/b.png']);
  assert.deepEqual(transport.calls, []);
});

test('shell methods pass through untouched', async () => {
  const shell = stubShell(); shell.quitStopsWork = false;
  const backend = commandBackend(recording(), shell);
  for (const key of SHELL_KEYS) assert.equal(backend[key], shell[key], key);
  assert.equal(backend.quitStopsWork, false);
  assert.equal(backend.demo, false);
});

test('call reaches the transport as it is, for mods', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  assert.equal(await backend.call('mod_env_get', { name: 'HOME' }), 'reply to mod_env_get');
  assert.deepEqual(transport.calls, [{ cmd: 'mod_env_get', args: { name: 'HOME' } }]);
});

test('apiModels normalizes old string and new object replies', async () => {
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return ['llama3', { id: 'glm', context_tokens: 1000000 }, { nope: 1 }]; };
  const backend = commandBackend(transport, stubShell());
  assert.deepEqual(await backend.apiModels('http://x', null), [{ id: 'llama3' }, { id: 'glm', context_tokens: 1000000 }]);
  assert.deepEqual(transport.calls, [{ cmd: 'api_models', args: { baseUrl: 'http://x', apiKeyEnv: null } }]);
});

test('apiBalance returns a finite number or null', async () => {
  for (const [reply, want] of [[12.5, 12.5], [null, null], ['x', null], [Infinity, null]]) {
    const transport = recording();
    transport.call = async () => reply;
    assert.equal(await commandBackend(transport, stubShell()).apiBalance('http://x', 'KEY'), want);
  }
});

test('modelMetrics asks by model and levels and passes the result or null through', async () => {
  const metrics = { name: 'GPT-6.1 Sol', rows: [], current: 'medium', pills: {}, best: {}, eci: 168.37, price: [2, 10], local_note: false, fetched_at: 1, last_error: null };
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return metrics; };
  assert.deepEqual(await commandBackend(transport, stubShell()).modelMetrics('gpt-6.1-sol', ['low', 'medium'], 'medium', false), metrics);
  assert.deepEqual(transport.calls, [{ cmd: 'model_metrics', args: { model: 'gpt-6.1-sol', efforts: ['low', 'medium'], current: 'medium', local: false } }]);
  for (const reply of [null, 'x', 3]) {
    assert.equal(await commandBackend({ ...transport, call: async () => reply }, stubShell()).modelMetrics('x', [], null, true), null);
  }
});

test('a bot\'s models and balance are asked for by thread and bot, never by address', async () => {
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return cmd === 'room_bot_models' ? ['deepseek-flash', { nope: 1 }] : 9.87; };
  const backend = commandBackend(transport, stubShell());
  assert.deepEqual(await backend.roomBotModels('r', 'deep'), [{ id: 'deepseek-flash' }]);
  assert.equal(await backend.roomBotBalance('r', 'deep'), 9.87);
  assert.deepEqual(transport.calls, [
    { cmd: 'room_bot_models', args: { room: 'r', participant: 'deep' } },
    { cmd: 'room_bot_balance', args: { room: 'r', participant: 'deep' } },
  ]);
  assert.equal(await commandBackend({ ...transport, call: async () => 'x' }, stubShell()).roomBotBalance('r', 'deep'), null);
});

test('a saved API agent\'s models are asked for by the agent\'s id, never by address', async () => {
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return ['deepseek-flash', { nope: 1 }]; };
  const backend = commandBackend(transport, stubShell());
  assert.deepEqual(await backend.agentBotModels('deep'), [{ id: 'deepseek-flash' }]);
  assert.deepEqual(transport.calls, [{ cmd: 'agent_bot_models', args: { participant: 'deep' } }]);
});

test('a usage reset is asked for by thread and provider', async () => {
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return 'reset'; };
  const backend = commandBackend(transport, stubShell());
  assert.equal(await backend.roomPlanReset('r', 'codex', 'c1', 'k1'), 'reset');
  await backend.roomPlanReset('r', 'codex', null, 'k2');
  await backend.roomPlanReset('r', 'codex', 'c1', 'k3', 'mark');
  assert.deepEqual(transport.calls, [
    { cmd: 'room_plan_reset', args: { room: 'r', tool: 'codex', credit: 'c1', key: 'k1' } },
    { cmd: 'room_plan_reset', args: { room: 'r', tool: 'codex', credit: null, key: 'k2' } },
    { cmd: 'room_plan_reset', args: { room: 'r', tool: 'codex', credit: 'c1', key: 'k3', account: 'mark' } },
  ]);
});

test('phone methods send the phone commands', async () => {
  const transport = recording();
  const { phone } = commandBackend(transport, stubShell());
  await phone.status(); await phone.start(); await phone.stop(); await phone.view(4);
  await phone.input({ kind: 'tap', x: 1, y: 2 }); await phone.giveBack(); await phone.chatQueued('r');
  assert.deepEqual(transport.calls, [
    { cmd: 'phone_status', args: undefined }, { cmd: 'phone_start', args: undefined }, { cmd: 'phone_stop', args: undefined },
    { cmd: 'phone_view', args: { since: 4 } }, { cmd: 'phone_human', args: { input: { kind: 'tap', x: 1, y: 2 } } },
    { cmd: 'phone_give_back', args: undefined }, { cmd: 'phone_chat_queued', args: { room: 'r' } },
  ]);
});

test('settings changes reach subscribers without altering their payload', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  const heard = [];
  const off = await backend.onSettingsChanged(value => heard.push(value));
  assert.equal(transport.listens[0].event, 'settings-changed');
  transport.listens[0].cb({ apexCodeMode: 'off', unknown: true });
  assert.deepEqual(heard, [{ apexCodeMode: 'off', unknown: true }]);
  assert.equal(typeof off, 'function');
});

test('every method is accounted for in this file', () => {
  const backend = commandBackend(recording(), stubShell());
  const known = new Set([...COMMANDS.map(c => c[0]), ...SHELL_KEYS, 'onPtyData', 'onPtyExit', 'onCodeRunOutput', 'onCodeRunExit', 'onRoomEvent', 'onRoomRunnerChanged', 'onRoomBackgroundCommandsChanged', 'onSessionChanged', 'onSettingsChanged', 'onThreadCatalogChanged', 'onAssistantTasksChanged',
    'onAssistantNavigate', 'onAssistantStream', 'onAssistantChanged', 'onFinanceChanged', 'onSkillsChanged', 'onAutoResetsChanged', 'onProvidersChanged',
    'saveAttachment', 'readAttachment', 'call', 'demo', 'supports', 'quitStopsWork', 'apiModels', 'apiBalance', 'apiQuote', 'modelMetrics', 'roomBotModels', 'agentBotModels', 'roomBotBalance', 'roomPlanReset', 'ptyList', 'ptyAttach', 'ptyRename', 'onPtyRenamed', 'phone', 'roomRunnersList', 'roomBackgroundCommandsList']);
  assert.deepEqual(Object.keys(backend).filter(k => !known.has(k)), []);
});

test('roomBackgroundCommandsList unwraps host response and falls back cleanly on older hosts', async () => {
  const commands = { 'room-1': [{ id: 'cw-1', bot: 'negron', command: 'npm test', startedMs: 1000, status: 'running' }] };
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return { commands, hostNow: 2500 }; };
  assert.deepEqual(await commandBackend(transport, stubShell()).roomBackgroundCommandsList(), { commands, hostNow: 2500 });
  assert.deepEqual(transport.calls, [{ cmd: 'room_background_commands_list', args: {} }]);
  const fallback = await commandBackend({ ...transport, call: async () => { throw new Error('unknown command'); } }, stubShell()).roomBackgroundCommandsList();
  assert.deepEqual(fallback.commands, {});
  assert.equal(typeof fallback.hostNow, 'number');
  const badShape = await commandBackend({ ...transport, call: async () => null }, stubShell()).roomBackgroundCommandsList();
  assert.deepEqual(badShape.commands, {});
});

test('background command events preserve room, commands, and hostNow', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  const heard = [];
  await backend.onRoomBackgroundCommandsChanged((room, commands, hostNow) => heard.push({ room, commands, hostNow }));
  const cmd = { id: 'cw-1', bot: 'negron', command: 'cargo test', startedMs: 500, status: 'running' };
  transport.listens[0].cb({ room: 't', commands: [cmd], hostNow: 900 });
  assert.equal(transport.listens[0].event, 'room-background-commands-changed');
  assert.deepEqual(heard, [{ room: 't', commands: [cmd], hostNow: 900 }]);
});

test('roomRunnersList unwraps host response and falls back to empty object', async () => {
  const runners = { 'room-1': { id: 'r1', revision: 2 } };
  const transport = recording();
  transport.call = async (cmd, args) => { transport.calls.push({ cmd, args }); return { runners, hostNow: 1234 }; };
  assert.deepEqual(await commandBackend(transport, stubShell()).roomRunnersList(), runners);
  assert.deepEqual(transport.calls, [{ cmd: 'room_runners_list', args: {} }]);
  assert.deepEqual(await commandBackend({ ...transport, call: async () => { throw new Error('unknown command'); } }, stubShell()).roomRunnersList(), {});
  assert.deepEqual(await commandBackend({ ...transport, call: async () => runners }, stubShell()).roomRunnersList(), {});
  assert.deepEqual(await commandBackend({ ...transport, call: async () => null }, stubShell()).roomRunnersList(), {});
});

test('Assistant navigation and streamed receipts preserve their conversation target', async () => {
  const transport = recording();
  const backend = commandBackend(transport, stubShell());
  const navigation = { assistantId: 'alfred', target: { kind: 'thread', threadId: 'installer-qa' } };
  const stream = { assistantId: 'alfred', eventId: 'pe-1', kind: 'receipt', receipt: { id: 'ar-1' } };
  const received = [];
  await backend.onAssistantNavigate(event => received.push(event));
  await backend.onAssistantStream(event => received.push(event));
  await backend.onAssistantChanged(event => received.push(event));
  const saved = { assistantId: 'alfred', revision: 34 };
  assert.deepEqual(transport.listens.map(x => x.event), ['ui-navigate', 'personal-stream', 'personal-changed']);
  transport.listens[0].cb(navigation);
  transport.listens[1].cb(stream);
  transport.listens[2].cb(saved);
  assert.deepEqual(received, [navigation, stream, saved]);
});

test('simulator catalog, controls and gesture geometry use the shared phone API', async () => {
  const transport = recording();
  const { phone } = commandBackend(transport, stubShell());
  const geometry = { generation: 2, display: 3, orientation: 1, width: 1000, height: 600 };
  await phone.devices();
  await phone.control({ kind: 'fold', folded: true });
  await phone.input({ kind: 'tap', x: 1, y: 2 }, geometry);
  assert.deepEqual(transport.calls, [
    { cmd: 'phone_devices', args: undefined },
    { cmd: 'phone_control', args: { control: { kind: 'fold', folded: true } } },
    { cmd: 'phone_human', args: { input: { kind: 'tap', x: 1, y: 2 }, geometry } },
  ]);
});

test('runner events preserve room ownership and authoritative snapshots',async()=>{
 const transport=recording();const backend=commandBackend(transport,stubShell());const heard=[];
 await backend.onRoomRunnerChanged((room,snapshot)=>heard.push({room,snapshot}));
 transport.listens[0].cb({room:'t',snapshot:{id:'r',revision:4}});
 assert.equal(transport.listens[0].event,'room-runner-changed');assert.deepEqual(heard,[{room:'t',snapshot:{id:'r',revision:4}}]);
});
