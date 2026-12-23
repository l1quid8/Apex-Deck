import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { transform } = require('sucrase');
import { subscribeToImports, announceImport } from '../src/legacyImportRefresh.ts';
import { isPushAvailable } from '../src/phone/capabilities.ts';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
const source = fs.readFileSync(new URL('../src/usePersonalAssistants.ts', import.meta.url), 'utf8').split('export function usePersonalAssistants')[1];
const compiled = transform('function usePersonalAssistants' + source, { transforms: ['typescript'] }).code;
const settle = () => new Promise(resolve => setImmediate(resolve));

/** Runs the real hook: state persists between renders, and effects re-run only when their dependencies change, as in React. */
function harness(args) {
  const states = [];
  const effects = [];
  let cursor = 0;
  const useState = (initial) => {
    const i = cursor++;
    if (!(i in states)) states[i] = typeof initial === 'function' ? initial() : initial;
    return [states[i], value => { states[i] = typeof value === 'function' ? value(states[i]) : value; }];
  };
  const useRef = (initial) => { const i = cursor++; if (!(i in states)) states[i] = { current: initial }; return states[i]; };
  const useCallback = (fn) => { cursor++; return fn; };
  const useEffect = (effect, deps) => {
    const i = cursor++;
    const prev = effects[i];
    const changed = !prev || !deps || deps.some((dep, k) => !Object.is(dep, prev.deps[k]));
    if (changed) { prev?.cleanup?.(); effects[i] = { deps, cleanup: effect() }; }
  };
  const hook = new Function('useState', 'useRef', 'useCallback', 'useEffect', 'PersonalAssistantsCollection', 'subscribeToImports', 'isPushAvailable', `${compiled}\nreturn usePersonalAssistants;`)(useState, useRef, useCallback, useEffect, PersonalAssistantsCollection, subscribeToImports, isPushAvailable);
  return { render() { cursor = 0; return hook(args); }, unmount() { for (const effect of effects) effect?.cleanup?.(); } };
}

test('the phone asks for notifications once, sends its token to the assistant host, and a tap opens the assistant', async () => {
  const savedInterval = globalThis.setInterval;
  globalThis.setInterval = () => 0; // the conversation poll is not under test
  const listeners = {};
  const push = {
    requested: 0, registered: 0,
    requestPermissions: async () => { push.requested += 1; return { receive: 'granted' }; },
    register: async () => { push.registered += 1; },
    addListener: async (event, callback) => { (listeners[event] ??= []).push(callback); return { remove() { listeners[event] = listeners[event].filter((item) => item !== callback); } }; },
  };
  globalThis.Capacitor = { Plugins: { PushNotifications: push } };
  const assistant = { id: 'asst-1', name: 'Assistant', hostId: 'vps', revision: 1, messages: [], tasks: [], timezone: 'UTC' };
  const calls = [];
  const backend = {
    host: { connection: { get: () => ({ status: { kind: 'connected', hostId: 'vps' } }) } },
    call: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'personal_list') return [assistant];
      if (cmd === 'personal_push_register') return {};
      throw new Error(`unexpected ${cmd}`);
    },
  };
  let opened = 0;
  try {
    const h = harness({ hosts: [{ id: 'vps', name: 'VPS', remote: true }], hostBackend: () => backend, offlineHost: () => false, open: true, device: 'phone', onOpen: () => { opened += 1; } });
    for (let i = 0; i < 3; i += 1) { h.render(); await settle(); }
    assert.equal(push.requested, 1, 'permission is asked once, however many renders');
    assert.equal(push.registered, 1);
    listeners.registration.forEach((callback) => callback({ value: 'token-123' }));
    await settle();
    const registered = calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, args]) => args);
    assert.deepEqual(registered, [{ assistantId: 'asst-1', token: 'token-123' }]);
    listeners.pushNotificationActionPerformed.forEach((callback) => callback({}));
    assert.equal(opened, 1, 'tapping a notification opens the assistant');
  } finally {
    globalThis.setInterval = savedInterval;
    delete globalThis.Capacitor;
  }
});

test('the phone sends its bundle APNs topic when ApexAppInfo reports Nightly or Stable', async () => {
  for (const [bundleId, expectedTopic] of [
    ['dev.apexdeck.phone.nightly', 'dev.apexdeck.phone.nightly'],
    ['dev.apexdeck.phone', 'dev.apexdeck.phone'],
    ['dev.apexdeck.phone.vpstest', null],
  ]) {
    const savedInterval = globalThis.setInterval;
    globalThis.setInterval = () => 0;
    const listeners = {};
    const push = {
      requestPermissions: async () => ({ receive: 'granted' }),
      register: async () => {},
      addListener: async (event, callback) => { (listeners[event] ??= []).push(callback); return { remove() {} }; },
    };
    globalThis.Capacitor = {
      Plugins: {
        PushNotifications: push,
        ApexAppInfo: { getInfo: async () => ({ bundleId, pushTopic: bundleId, channel: bundleId.endsWith('.nightly') ? 'nightly' : 'stable' }) },
      },
    };
    const assistant = { id: 'asst-1', name: 'Assistant', hostId: 'vps', revision: 1, messages: [], tasks: [], timezone: 'UTC' };
    const calls = [];
    const backend = {
      host: { connection: { get: () => ({ status: { kind: 'connected', hostId: 'vps' } }) } },
      call: async (cmd, args) => {
        calls.push([cmd, args]);
        if (cmd === 'personal_list') return [assistant];
        if (cmd === 'personal_push_register') return {};
        throw new Error(`unexpected ${cmd}`);
      },
    };
    try {
      const h = harness({ hosts: [{ id: 'vps', name: 'VPS', remote: true }], hostBackend: () => backend, offlineHost: () => false, open: true, device: 'phone' });
      h.render(); await settle();
      h.render(); await settle();
      listeners.registration.forEach((callback) => callback({ value: 'token-abc' }));
      await settle();
      await settle();
      const registered = calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, args]) => args);
      assert.deepEqual(registered, expectedTopic ? [{ assistantId: 'asst-1', token: 'token-abc', topic: expectedTopic }] : []);
    } finally {
      globalThis.setInterval = savedInterval;
      delete globalThis.Capacitor;
    }
  }
});

test('a completed import refreshes assistant discovery immediately and unsubscribes on unmount', async () => {
 const savedInterval=globalThis.setInterval;globalThis.setInterval=()=>0;
 let reads=0;let imported=false;
 const assistant={id:'old',hostId:'mac',revision:1,name:'Restored',messages:[],tasks:[],timezone:'UTC',utcOffsetMinutes:0};
 const route={supports:()=>false,host:{connection:{get:()=>({status:{kind:'connected',hostId:'mac'}})}},call:async cmd=>{if(cmd==='personal_list'){reads++;return imported?[assistant]:[];}return {};}};
 const h=harness({hosts:[{id:'local',name:'Mac',remote:false}],hostBackend:()=>route,offlineHost:()=>false});
 try {
  h.render();await settle();assert.equal(h.render().assistants.length,0);
  imported=true;announceImport();await settle();
  assert.equal(h.render().assistants[0].name,'Restored');
  h.unmount();const before=reads;announceImport();await settle();assert.equal(reads,before);
 } finally {h.unmount();globalThis.setInterval=savedInterval;}
});
