import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  CREDENTIAL_LOADING,
  canOfferAddKey,
  credentialError,
  credentialMissing,
  credentialNote,
  credentialSaved,
  errorText,
  statusesFromLookup,
} from '../src/credentialStatus.ts';

// A key check can fail in a way that is not the same as "no key saved". The
// helper is the single place that tells them apart, so the settings page never
// invites you to save over a key it simply could not look up.
const source = readFileSync(new URL('../src/SettingsPage.tsx', import.meta.url), 'utf8');
const keyRow = source.slice(source.indexOf('function KeyRow('), source.indexOf('const EXTRAS = ['));

const has = (text, needle, label) => assert.ok(text.includes(needle), `${label}: expected ${needle}`);
const hasNot = (text, needle, label) => assert.ok(!text.includes(needle), `${label}: unexpected ${needle}`);

const ready = (state) => ({ phase: 'ready', state });

 test('a loading check says it is checking, not that the key is missing', () => {
  assert.equal(credentialNote(CREDENTIAL_LOADING, () => 'never'), 'Checking…');
  assert.equal(credentialNote(CREDENTIAL_LOADING, () => 'never', 'Looking…'), 'Looking…');
  assert.equal(credentialSaved(CREDENTIAL_LOADING), false);
  assert.equal(credentialMissing(CREDENTIAL_LOADING), false);
  assert.equal(canOfferAddKey(CREDENTIAL_LOADING), false);
});

test('a failed check carries its reason and never counts as missing', () => {
  const status = credentialError(new Error('daemon is down'));
  assert.equal(status.phase, 'error');
  assert.match(credentialNote(status, () => 'never'), /Couldn't check for a saved key: daemon is down/);
  assert.equal(credentialSaved(status), false);
  assert.equal(credentialMissing(status), false);
  assert.equal(canOfferAddKey(status), false);
});

test('a rejection that is not an Error still yields a readable reason', () => {
  assert.equal(errorText(new Error('boom')), 'boom');
  assert.equal(errorText('plain string'), 'plain string');
  assert.equal(errorText(null), 'Deck could not reach the daemon to check this.');
  assert.equal(errorText(new Error('')), 'Error', 'an empty message falls back to String(error), never blank');
  assert.equal(credentialError('nope').message, 'nope');
});

test('only a known saved or environment key counts as saved', () => {
  assert.equal(credentialSaved(ready('saved')), true);
  assert.equal(credentialSaved(ready('environment')), true);
  assert.equal(credentialSaved(ready('missing')), false);
  assert.equal(credentialMissing(ready('missing')), true);
  assert.equal(credentialMissing(ready('saved')), false);
});

test('the Add key action only appears once the check answered', () => {
  assert.equal(canOfferAddKey(ready('missing')), true);
  assert.equal(canOfferAddKey(ready('saved')), true);
  assert.equal(canOfferAddKey(CREDENTIAL_LOADING), false);
  assert.equal(canOfferAddKey(credentialError('x')), false);
});

test('a ready status shows the caller sentence, not a generic one', () => {
  assert.equal(credentialNote(ready('missing'), () => 'Used by 2 agents.'), 'Used by 2 agents.');
});

test('a batch lookup keeps one status per name and turns a failure into error rows', async () => {
  const ok = await statusesFromLookup(['A', 'B'], () => Promise.resolve(['saved', 'missing']));
  assert.deepEqual(ok, { A: { phase: 'ready', state: 'saved' }, B: { phase: 'ready', state: 'missing' } });

  const short = await statusesFromLookup(['A', 'B'], () => Promise.resolve(['saved']));
  assert.equal(short.B.state, 'missing', 'a short answer is treated as missing, not undefined');

  const failed = await statusesFromLookup(['A', 'B'], () => Promise.reject(new Error('offline')));
  assert.equal(failed.A.phase, 'error');
  assert.equal(failed.B.phase, 'error');
  assert.equal(failed.A.message, 'offline');
});

test('KeyRow reads the status helper and offers Retry instead of Add key on failure', () => {
  has(keyRow, 'status: CredentialStatus', 'the row takes a status, not a bare state');
  has(keyRow, 'credentialNote(status, () => note)', 'the note comes from the helper');
  has(keyRow, "status.phase === \"ready\"", 'the state chip waits for a ready answer');
  has(keyRow, 'canOfferAddKey(status)', 'Add key is gated on a known answer');
  has(keyRow, 'status.phase === "error"', 'a failed check gets its own branch');
  has(keyRow, 'onClick={onRetry}', 'the failure branch offers Retry');
  hasNot(keyRow, 'state && <span', 'the old truthiness check no longer hides a missing key');
});

test('the providers section loads statuses through the batch helper and can retry', () => {
  has(source, 'statusesFromLookup(names, ()=>backend.apiKeyStatus(names))', 'the lookup goes through the helper');
  has(source, 'status={statuses[name] ?? CREDENTIAL_LOADING}', 'a not-yet-read name reads as loading');
  has(source, 'onRetry={refresh}', 'Retry re-runs the lookup');
  has(source, 'setStatuses(Object.fromEntries(names.map(n=>[n,CREDENTIAL_LOADING])))', 'a refresh shows loading again');
});

test('the credential copy names the key store of the platform it runs on', () => {
  has(source, 'const KEY_STORE_NAME = isWindows ? "Credential Manager" : "Keychain"', 'both stores are named');
  has(source, 'Saved in your {KEY_STORE_NAME}', 'the copy uses the platform name');
  hasNot(source, "Saved in this Mac's Keychain", 'the Mac-only wording is gone');
});
