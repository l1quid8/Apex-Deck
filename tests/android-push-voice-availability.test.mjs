import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { transform } = require('sucrase');

import {
  isPushAvailable,
  isSpeechRecognitionNativeOnly,
  isVoiceCallAvailable,
  phonePlatform,
} from '../src/phone/capabilities.ts';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
import { getSpeech } from '../src/personalSpeech.ts';
import { createPhoneVoice } from '../src/phone/phoneVoice.ts';
import { subscribeToImports } from '../src/legacyImportRefresh.ts';

const hookSource = fs
  .readFileSync(new URL('../src/usePersonalAssistants.ts', import.meta.url), 'utf8')
  .split('export function usePersonalAssistants')[1];
const compiledHook = transform('function usePersonalAssistants' + hookSource, {
  transforms: ['typescript'],
}).code;
const settle = () => new Promise((resolve) => setImmediate(resolve));

function hookHarness(args) {
  const states = [];
  const effects = [];
  let cursor = 0;
  const useState = (initial) => {
    const i = cursor++;
    if (!(i in states)) states[i] = typeof initial === 'function' ? initial() : initial;
    return [states[i], (value) => { states[i] = typeof value === 'function' ? value(states[i]) : value; }];
  };
  const useRef = (initial) => {
    const i = cursor++;
    if (!(i in states)) states[i] = { current: initial };
    return states[i];
  };
  const useCallback = (fn) => { cursor++; return fn; };
  const useEffect = (effect, deps) => {
    const i = cursor++;
    const prev = effects[i];
    const changed = !prev || !deps || deps.some((dep, k) => !Object.is(dep, prev.deps[k]));
    if (changed) { prev?.cleanup?.(); effects[i] = { deps, cleanup: effect() }; }
  };
  const hook = new Function(
    'useState', 'useRef', 'useCallback', 'useEffect',
    'PersonalAssistantsCollection', 'subscribeToImports', 'isPushAvailable',
    `${compiledHook}\nreturn usePersonalAssistants;`,
  )(useState, useRef, useCallback, useEffect, PersonalAssistantsCollection, subscribeToImports, isPushAvailable);
  return {
    render() { cursor = 0; return hook(args); },
    unmount() { for (const effect of effects) effect?.cleanup?.(); },
  };
}

test('capabilities report Android guards without breaking iOS or web', () => {
  const pushPlugin = { requestPermissions: async () => ({ receive: 'granted' }) };
  const androidEnv = { Capacitor: { getPlatform: () => 'android', Plugins: { PushNotifications: pushPlugin } } };
  const iosEnv = { Capacitor: { getPlatform: () => 'ios', Plugins: { PushNotifications: pushPlugin } } };
  const legacyEnv = { Capacitor: { Plugins: { PushNotifications: pushPlugin } } };
  const webEnv = {};

  assert.equal(phonePlatform(androidEnv), 'android');
  assert.equal(phonePlatform(iosEnv), 'ios');
  assert.equal(phonePlatform(legacyEnv), 'web');
  assert.equal(phonePlatform(webEnv), 'web');

  assert.equal(isPushAvailable(androidEnv), false);
  assert.equal(isPushAvailable(iosEnv), true);
  assert.equal(isPushAvailable(legacyEnv), true);
  assert.equal(isPushAvailable(webEnv), false);

  assert.equal(isSpeechRecognitionNativeOnly(androidEnv), true);
  assert.equal(isSpeechRecognitionNativeOnly(iosEnv), false);
  assert.equal(isSpeechRecognitionNativeOnly(webEnv), false);

  assert.equal(isVoiceCallAvailable(androidEnv), false);
  assert.equal(isVoiceCallAvailable(iosEnv), true);
  assert.equal(isVoiceCallAvailable(webEnv), true);
});

test('Android skips push listeners, permission requests, registration, and token upload', async () => {
  const savedInterval = globalThis.setInterval;
  const savedCapacitor = globalThis.Capacitor;
  globalThis.setInterval = () => 0;

  let listenersAdded = 0;
  let requested = 0;
  let registered = 0;
  const push = {
    requestPermissions: async () => { requested += 1; return { receive: 'granted' }; },
    register: async () => { registered += 1; },
    addListener: async () => { listenersAdded += 1; return { remove() {} }; },
  };
  globalThis.Capacitor = {
    getPlatform: () => 'android',
    Plugins: { PushNotifications: push },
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
    const h = hookHarness({
      hosts: [{ id: 'vps', name: 'VPS', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      open: true,
      device: 'phone',
    });
    h.render(); await settle();
    h.render(); await settle();

    assert.equal(listenersAdded, 0);
    assert.equal(requested, 0);
    assert.equal(registered, 0);

    const direct = new PersonalAssistantsCollection({
      hosts: [{ id: 'vps', name: 'VPS', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      device: 'phone',
    });
    await direct.refresh();
    await direct.registerPushToken('android-token');
    await direct.refresh();

    assert.equal(calls.filter(([cmd]) => cmd === 'personal_push_register').length, 0);
    h.unmount();
  } finally {
    globalThis.setInterval = savedInterval;
    if (savedCapacitor === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = savedCapacitor;
  }
});

test('iOS APNs continues to register when getPlatform reports ios', async () => {
  const savedInterval = globalThis.setInterval;
  const savedCapacitor = globalThis.Capacitor;
  globalThis.setInterval = () => 0;

  const listeners = {};
  let requested = 0;
  let registered = 0;
  const push = {
    requestPermissions: async () => { requested += 1; return { receive: 'granted' }; },
    register: async () => { registered += 1; },
    addListener: async (event, callback) => {
      (listeners[event] ??= []).push(callback);
      return { remove() {} };
    },
  };
  globalThis.Capacitor = {
    getPlatform: () => 'ios',
    Plugins: {
      PushNotifications: push,
      ApexAppInfo: { getInfo: async () => ({ bundleId: 'dev.apexdeck.phone', pushTopic: 'dev.apexdeck.phone', channel: 'stable' }) },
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
    const h = hookHarness({
      hosts: [{ id: 'vps', name: 'VPS', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      open: true,
      device: 'phone',
    });
    h.render(); await settle();
    h.render(); await settle();
    listeners.registration.forEach((cb) => cb({ value: 'ios-token' }));
    await settle();
    await settle();

    assert.equal(requested, 1);
    assert.equal(registered, 1);
    assert.deepEqual(
      calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, args]) => args),
      [{ assistantId: 'asst-1', token: 'ios-token', topic: 'dev.apexdeck.phone' }],
    );
    h.unmount();
  } finally {
    globalThis.setInterval = savedInterval;
    if (savedCapacitor === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = savedCapacitor;
  }
});

test('getSpeech disables Web Speech fallback on Android while preserving native plugin and browser', async () => {
  const savedCapacitor = globalThis.Capacitor;
  const savedWebkit = globalThis.webkitSpeechRecognition;
  class FakeWebRecognizer {
    start() { this.onend?.(); }
    stop() {}
  }

  try {
    globalThis.webkitSpeechRecognition = FakeWebRecognizer;

    // Android without native plugin: cannot listen and rejects cleanly.
    globalThis.Capacitor = { getPlatform: () => 'android', Plugins: {} };
    const androidSpeech = getSpeech();
    assert.equal(androidSpeech.canListen, false);
    await assert.rejects(() => androidSpeech.listen(() => {}), /not available/i);

    // Android WITH native plugin: uses native plugin.
    globalThis.Capacitor = {
      getPlatform: () => 'android',
      Plugins: {
        SpeechRecognition: {
          available: async () => ({ available: true }),
          requestPermissions: async () => ({ speechRecognition: 'granted' }),
          start: async () => ({ matches: ['hello'] }),
          addListener: async () => ({ remove() {} }),
          stop: async () => {},
        },
      },
    };
    const androidNative = getSpeech();
    assert.equal(androidNative.canListen, true);
    assert.equal(await androidNative.listen(() => {}), 'hello');

    // Browser / web fallback remains intact.
    delete globalThis.Capacitor;
    const browserSpeech = getSpeech();
    assert.equal(browserSpeech.canListen, true);
  } finally {
    if (savedCapacitor === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = savedCapacitor;
    if (savedWebkit === undefined) delete globalThis.webkitSpeechRecognition;
    else globalThis.webkitSpeechRecognition = savedWebkit;
  }
});

test('createPhoneVoice hides live voice calls on Android while preserving readAloud and iOS/web canCall', () => {
  const savedCapacitor = globalThis.Capacitor;
  const storage = { map: new Map(), getItem(k) { return this.map.get(k) ?? null; }, setItem(k, v) { this.map.set(k, v); } };
  const host = {
    name: 'Mac',
    backend: { call: async () => ({}) },
    voice: { warm: async () => {}, readAloud: async () => {} },
    canCall: () => true,
    whenConnected: async () => {},
  };
  const voice = createPhoneVoice({
    host: (id) => (id === 'h' ? host : null),
    queue: () => ({ enqueue() {}, drain() {}, get: () => [] }),
    participants: () => [],
    onScreen: () => true,
    storage,
    keepAwake: () => {},
    playSample: async () => {},
  });

  try {
    globalThis.Capacitor = { getPlatform: () => 'android' };
    assert.equal(voice.canCall('h'), false);
    const readHandle = voice.readAloud('h', 'r', 'Hello');
    assert.ok(readHandle, 'readAloud playback stays available on Android');
    readHandle.stop();

    globalThis.Capacitor = { getPlatform: () => 'ios' };
    assert.equal(voice.canCall('h'), true);

    delete globalThis.Capacitor;
    assert.equal(voice.canCall('h'), true);
  } finally {
    if (savedCapacitor === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = savedCapacitor;
  }
});

test('iPhone action and call bridges require both iOS and the registered native plugin', async () => {
  const calls = [];
  const device = { platform: 'android', available: true };
  const capacitor = {
    Capacitor: { getPlatform: () => device.platform, isPluginAvailable: () => device.available },
    registerPlugin: name => ({
      keepAwake: async options => calls.push([name, options]),
      available: async () => ({ available: false }),
      restoreCapture: async () => ({ restored: false }),
      addListener: async event => { calls.push([name, event]); },
    }),
  };
  const load = file => {
    const source = fs.readFileSync(new URL('../src/phone/' + file, import.meta.url), 'utf8');
    const { code } = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'classic' });
    const exports = {};
    new Function('require', 'exports', 'document', code)(id => id === '@capacitor/core' ? capacitor : {}, exports, { hidden: false });
    return exports;
  };
  const actions = load('PhoneActions.tsx');
  const screen = load('callScreen.ts');
  for (const [platform, available] of [['android', true], ['web', true], ['ios', false]]) {
    Object.assign(device, { platform, available });
    assert.equal(actions.hasPhoneActions(), false);
    assert.equal(actions.observeShortcuts(assert.fail), undefined);
    screen.keepAwake(true);
    assert.deepEqual(calls, []);
  }
  device.available = true;
  assert.equal(actions.hasPhoneActions(), true);
  screen.keepAwake(true);
  assert.deepEqual(calls, [['CallScreen', { on: true, calling: true }]]);
  assert.equal(await screen.callAvailable(), false);
  assert.equal(await screen.restoreCapture(), false);
});
