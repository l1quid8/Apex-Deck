import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { LOGIN_NAMES, loginSummary, signsIn } from '../src/useProviderLogins.ts';

const login = (tool, store, state) => ({ tool, store, state, kind: 'device_code' });

test('a tool reads as signed in only when every login its agents use is', () => {
  const list = [login('codex', 'person', 'signed_in'), login('codex', 'deck', 'signed_out'), login('gemini', 'person', 'unknown'), login('grok', 'person', 'signed_in')];
  assert.deepEqual(loginSummary(list, 'codex'), { state: 'signed_out', missing: ['deck'], stores: ['person', 'deck'] });
  assert.equal(loginSummary(list, 'gemini').state, 'unknown');
  assert.equal(loginSummary(list, 'grok').state, 'signed_in');
  assert.equal(loginSummary(list, 'muse'), null, 'a tool that is not installed offers no sign-in');
  assert.equal(Object.keys(LOGIN_NAMES).length, 5);
});

test('an older machine offers no sign-in', () => {
  const backend = { providerLoginList: async () => [] };
  assert.equal(signsIn(backend), true);
  assert.equal(signsIn({ ...backend, supports: () => false }), false);
  assert.equal(signsIn({}), false);
});

test('leaving the sign-in stops it, and the code is cleared before it is sent', () => {
  const hook = fs.readFileSync(new URL('../src/useProviderLogins.ts', import.meta.url), 'utf8');
  const dialog = fs.readFileSync(new URL('../src/SignInDialog.tsx', import.meta.url), 'utf8');
  assert.match(hook, /return \(\) => \{ live = false; clearTimeout\(timer\); if \(id\) void backend\.providerLoginCancel!\(id\)/);
  assert.match(hook, /if \(!live\) return void backend\.providerLoginCancel!\(id\)/);
  assert.match(dialog, /const typed = code\.trim\(\); setCode\(""\); void submit\(typed\);/);
  assert.match(dialog, /name="sign-in-code" type="password"/);
});
