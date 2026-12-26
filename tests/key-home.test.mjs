import test from 'node:test';
import assert from 'node:assert/strict';
import { atAddress, keyHomes, keyNameOf, providerAt, withKeyHome } from '../src/keyHome.ts';

const venice = withKeyHome({ name: 'Painter', baseUrl: 'https://api.venice.ai/api/v1', keyEnv: 'VENICE_API_KEY' });

test('a key name stays with its provider when the address moves', () => {
  const moved = atAddress(venice, 'https://api.example.com/v1');
  assert.equal(moved.keyEnv, '');
  assert.equal(keyNameOf(moved), 'EXAMPLE_API_KEY');
  // Every address passed through while typing drops it too, and coming back brings it back.
  assert.equal(atAddress(venice, 'https://api.venice.a').keyEnv, '');
  assert.equal(atAddress(venice, '').keyEnv, '');
  assert.equal(atAddress(moved, 'https://api.venice.ai/v2').keyEnv, 'VENICE_API_KEY');
});

test('another path at the same provider keeps the key', () => {
  assert.equal(atAddress(venice, 'https://api.venice.ai/api/v1/').keyEnv, 'VENICE_API_KEY');
  assert.equal(atAddress(venice, 'https://api.venice.ai/v2').keyEnv, 'VENICE_API_KEY');
});

test('two providers never share a key by coming out as one name', () => {
  const local = withKeyHome({ name: 'Mine', baseUrl: 'http://10.0.0.1:8000/v1', keyEnv: 'MINE_API_KEY' });
  for (const at of ['http://10.0.0.2:8000/v1', 'http://10.0.0.1:9000/v1']) assert.notEqual(keyNameOf(atAddress(local, at)), 'MINE_API_KEY', at);
  const other = keyNameOf(atAddress(venice, 'https://api.venice.dev/v1'));
  assert.notEqual(other, 'VENICE_API_KEY');
  assert.match(other, /^[A-Z_][A-Z0-9_]*$/);
});

test('a new agent is not given a key another agent uses at another provider', () => {
  const homes = keyHomes([
    { id: 'a', backend: { kind: 'open_ai_compatible', base_url: 'http://10.0.0.1:8000/v1', model: 'm', api_key_env: 'BOT_API_KEY' } },
    { id: 'b', backend: { kind: 'open_ai_compatible', base_url: 'https://api.foo.com/v1', model: 'm', api_key_env: 'FOO_API_KEY' } },
    { id: 'c', backend: { kind: 'agent', tool: 'codex', model: null } },
  ]);
  const form = (baseUrl) => ({ name: 'Bot', baseUrl, keyEnv: '' });
  assert.equal(keyNameOf(form('http://10.0.0.1:8000/v1'), homes), 'BOT_API_KEY', 'the same provider shares its key');
  assert.notEqual(keyNameOf(form('http://10.0.0.2:8000/v1'), homes), 'BOT_API_KEY');
  assert.equal(keyNameOf(form('https://api.foo.com/v2'), homes), 'FOO_API_KEY');
  assert.notEqual(keyNameOf(form('https://api.foo.io/v1'), homes), 'FOO_API_KEY');
  assert.equal(keyNameOf(form('https://api.bar.com/v1'), homes), 'BAR_API_KEY');
});

test('a key name typed for the new address is kept', () => {
  const chosen = { ...atAddress(venice, 'https://api.example.com/v1'), keyEnv: 'MY_KEY' };
  assert.equal(atAddress(chosen, 'https://api.example.com/v2').keyEnv, 'MY_KEY');
  assert.equal(keyNameOf(chosen), 'MY_KEY');
  // A new agent's form, where the name can be typed before the address.
  let form = { name: 'New', baseUrl: '', keyEnv: 'MY_KEY' };
  for (const typed of ['h', 'https://a', 'https://api.example.com', 'https://api.example.com/v1']) form = atAddress(form, typed);
  assert.equal(form.keyEnv, 'MY_KEY');
});

test('providerAt reads the scheme, host and port', () => {
  assert.equal(providerAt(' https://API.example.com:8443/v1 '), 'https://api.example.com:8443');
  for (const bad of ['', 'api.example.com', 'localhost:8080/v1']) assert.equal(providerAt(bad), '');
});
