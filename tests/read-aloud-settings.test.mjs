import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import * as settings from '../src/voice/settings.ts';

const { transform } = createRequire(import.meta.url)('sucrase');

// coordinator.ts now builds a GPT-Live-1.2 controller at load time. These tests
// only exercise read-aloud, so hand it an inert engine and pass-through helpers.
const liveStubs = {
  createLiveVoiceController: () => ({
    getState: () => ({ status: 'off', muted: false, voices: [] }),
    subscribe: () => () => {},
    start: async () => {},
    end: async () => {},
    switchAgent: async () => {},
    mute() {},
    startScreenShare: async () => false,
    stopScreenShare: async () => {},
    setScreenStream: async () => {},
    preview() {},
    sample: async () => {},
    stopSample: async () => {},
  }),
  exchangeLiveForScope: async () => ({ sdp: 'v=0\r\n', model: 'gpt-live-1.2', voice: 'verse', delegation: { type: 'client' } }),
  hasMatchingVerificationReceipt: () => true,
};

test('Read aloud reads the current Settings voice on every click, with Adam as default', async () => {
  // Keep registration and selection real; replace the audio engines at their boundary.
  const voices = [];
  const engine = { getState: () => ({ status: 'off' }), stopSample() {}, readAloud: async (_text, voice) => voices.push(voice) };
  const dependencies = {
    ...settings,
    createVoiceController: () => engine,
    createRealtimeVoiceController: () => engine,
    createMetaVoiceController: () => engine,
    joinVoiceEngines: () => ({ controller: engine }),
    ...liveStubs,
    openVoiceAudio() {}, playVoiceSample() {}, connectLocalVoice() {},
    publishPlaybackLevel() {}, mintForScope() {}, mintMetaForScope() {},
    getSpeech() { throw Error('desktop must not use the device voice'); },
    window: { apexDeck: { voice: { onSuspend() {} } }, addEventListener() {} },
  };
  const source = readFileSync(new URL('../src/voice/coordinator.ts', import.meta.url), 'utf8')
    .replace(/^import[\s\S]*?;\n/gm, '').replace(/^export /gm, '');
  const compiled = transform(source, { transforms: ['typescript'] }).code;
  const { registerVoiceThread, unregisterVoiceThread, readResponseAloud, voiceRegistration } = new Function(
    ...Object.keys(dependencies),
    `${compiled}\nreturn { registerVoiceThread, unregisterVoiceThread, readResponseAloud, voiceRegistration };`,
  )(...Object.values(dependencies));
  await readResponseAloud('No selection yet.').done;
  const scope = { hostId: 'h', roomId: 'r' };
  const key = JSON.stringify(['h', 'r']);
  const entry = { candidates: [], settings: settings.readVoiceSettings({ defaultVoice: 'af_heart' }), save() {}, focus() {}, bridge() {} };
  registerVoiceThread(key, entry);
  await readResponseAloud('First selection.').done;
  voiceRegistration(scope).save(settings.readVoiceSettings({ defaultVoice: 'bm_george' }));
  await readResponseAloud('Changed selection.').done;
  // Settings updates also arrive by re-registering the rendered thread.
  registerVoiceThread(key, { ...entry, settings: settings.readVoiceSettings({ defaultVoice: 'am_michael' }) });
  await readResponseAloud('Saved selection.').done;
  unregisterVoiceThread(key);
  assert.deepEqual(voices, ['am_adam', 'af_heart', 'bm_george', 'am_michael']);
});

test('Read aloud on the phone uses the device voice instead of the desktop-only Kokoro runtime', async () => {
  const spoken = [];
  let cancelled = 0;
  const engine = { getState: () => ({ status: 'off' }), stopSample() {}, readAloud: async () => { throw Error('Open the desktop app to use local calls'); } };
  const dependencies = {
    ...settings,
    createVoiceController: () => engine,
    createRealtimeVoiceController: () => engine,
    createMetaVoiceController: () => engine,
    joinVoiceEngines: () => ({ controller: engine }),
    ...liveStubs,
    openVoiceAudio() {}, playVoiceSample() {}, connectLocalVoice() {},
    publishPlaybackLevel() {}, mintForScope() {}, mintMetaForScope() {},
    getSpeech: () => ({ speak: async (text) => { spoken.push(text); }, cancelSpeak: () => { cancelled++; } }),
    // The phone app has no window.apexDeck.voice.
    window: { addEventListener() {} },
  };
  const source = readFileSync(new URL('../src/voice/coordinator.ts', import.meta.url), 'utf8')
    .replace(/^import[\s\S]*?;\n/gm, '').replace(/^export /gm, '');
  const compiled = transform(source, { transforms: ['typescript'] }).code;
  const { readResponseAloud } = new Function(...Object.keys(dependencies), `${compiled}\nreturn { readResponseAloud };`)(...Object.values(dependencies));
  const handle = readResponseAloud('Hello from the phone.');
  await handle.done;
  handle.stop();
  assert.deepEqual(spoken, ['Hello from the phone.']);
  assert.equal(cancelled, 0, 'Stop after the reading finished must not cut off a later reader');
});

test('Read aloud on the phone: a newer reply replaces the older one, and only its own Stop works', async () => {
  const spoken = [];
  const pending = [];
  let created = 0;
  let cancelled = 0;
  const engine = { getState: () => ({ status: 'off' }), stopSample() {}, readAloud: async () => {} };
  const dependencies = {
    ...settings,
    createVoiceController: () => engine,
    createRealtimeVoiceController: () => engine,
    createMetaVoiceController: () => engine,
    joinVoiceEngines: () => ({ controller: engine }),
    ...liveStubs,
    openVoiceAudio() {}, playVoiceSample() {}, connectLocalVoice() {},
    publishPlaybackLevel() {}, mintForScope() {}, mintMetaForScope() {},
    getSpeech: () => {
      created++;
      return {
        speak: (text) => new Promise((resolve) => { spoken.push(text); pending.push(resolve); }),
        cancelSpeak: () => { cancelled++; pending.splice(0).forEach(resolve => resolve()); },
      };
    },
    window: { addEventListener() {} },
  };
  const source = readFileSync(new URL('../src/voice/coordinator.ts', import.meta.url), 'utf8')
    .replace(/^import[\s\S]*?;\n/gm, '').replace(/^export /gm, '');
  const compiled = transform(source, { transforms: ['typescript'] }).code;
  const { readResponseAloud } = new Function(...Object.keys(dependencies), `${compiled}\nreturn { readResponseAloud };`)(...Object.values(dependencies));
  const first = readResponseAloud('First reply.');
  const second = readResponseAloud('Second reply.');
  await first.done;
  assert.equal(cancelled, 1, 'starting the second reader cuts off the first');
  first.stop();
  assert.equal(cancelled, 1, "the first button's Stop must not stop the second reader");
  second.stop();
  assert.equal(cancelled, 2, 'Stop while speaking cuts the reader off');
  await second.done;
  assert.deepEqual(spoken, ['First reply.', 'Second reply.']);
  assert.equal(created, 1, 'one device voice is shared so Stop reaches the voice that is speaking');
});

function phoneCoordinator() {
  const spoken = [];
  const pending = [];
  const counts = { cancelled: 0 };
  const engine = { getState: () => ({ status: 'off' }), stopSample() {}, readAloud: async () => { throw Error('desktop runtime must not be used'); } };
  const dependencies = {
    ...settings,
    createVoiceController: () => engine,
    createRealtimeVoiceController: () => engine,
    createMetaVoiceController: () => engine,
    joinVoiceEngines: () => ({ controller: engine }),
    ...liveStubs,
    openVoiceAudio() {}, playVoiceSample() {}, connectLocalVoice() {},
    publishPlaybackLevel() {}, mintForScope() {}, mintMetaForScope() {},
    getSpeech: () => ({
      speak: (text) => new Promise((resolve) => { spoken.push(text); pending.push(resolve); }),
      cancelSpeak: () => { counts.cancelled++; pending.splice(0).forEach(resolve => resolve()); },
    }),
    window: { addEventListener() {} },
  };
  const source = readFileSync(new URL('../src/voice/coordinator.ts', import.meta.url), 'utf8')
    .replace(/^import[\s\S]*?;\n/gm, '').replace(/^export /gm, '');
  const compiled = transform(source, { transforms: ['typescript'] }).code;
  const api = new Function(...Object.keys(dependencies), `${compiled}\nreturn { readResponseAloud, setMachineReader };`)(...Object.values(dependencies));
  return { ...api, spoken, counts, finishDevice: () => pending.splice(0).forEach(resolve => resolve()) };
}
// A fake machine voice: resolve/reject the reading by hand, and count stops.
function fakeMachine() {
  const reads = [];
  const reader = (text, onPlay) => {
    let settle;
    const done = new Promise((resolve, reject) => { settle = { resolve, reject }; });
    const read = { text, onPlay, stops: 0, ...settle };
    reads.push(read);
    return { done, stop() { read.stops++; read.resolve(); } };
  };
  return { reads, reader };
}

test('Read aloud on the phone uses the machine voice first and never the iPhone voice when it works', async () => {
  const c = phoneCoordinator();
  const m = fakeMachine();
  c.setMachineReader(m.reader);
  const handle = c.readResponseAloud('Machine reply.');
  assert.equal(m.reads[0].text, 'Machine reply.');
  m.reads[0].onPlay();
  m.reads[0].resolve();
  await handle.done;
  assert.deepEqual(c.spoken, []);
});

test('Read aloud on the phone falls back to the iPhone voice, with no error, when the machine fails before speaking', async () => {
  const c = phoneCoordinator();
  const m = fakeMachine();
  c.setMachineReader(m.reader);
  const handle = c.readResponseAloud('Sleeping Mac.');
  m.reads[0].reject(Error("Can't reach Mac right now."));
  await new Promise(setImmediate);
  assert.deepEqual(c.spoken, ['Sleeping Mac.']);
  c.finishDevice();
  await handle.done;
});

test('Read aloud on the phone shows a machine failure after it started speaking, and does not repeat the reply', async () => {
  const c = phoneCoordinator();
  const m = fakeMachine();
  c.setMachineReader(m.reader);
  const handle = c.readResponseAloud('Long reply.');
  m.reads[0].onPlay();
  m.reads[0].reject(Error('Local voice failed'));
  await assert.rejects(handle.done, /Local voice failed/);
  assert.deepEqual(c.spoken, []);
});

test('Read aloud on the phone: Stop cuts the machine voice, and a newer reply cuts the older one', async () => {
  const c = phoneCoordinator();
  const m = fakeMachine();
  c.setMachineReader(m.reader);
  const first = c.readResponseAloud('First.');
  const second = c.readResponseAloud('Second.');
  assert.equal(m.reads[0].stops, 1, 'the newer reply stops the older one');
  await first.done;
  first.stop();
  assert.equal(m.reads[1].stops, 0, "the older button's Stop leaves the newer reply alone");
  second.stop();
  assert.equal(m.reads[1].stops, 1);
  await second.done;
  assert.deepEqual(c.spoken, [], 'a stopped machine reading never falls back to the iPhone voice');
});

test('Read aloud on the phone uses the iPhone voice when no machine can read, and shows a running call as an error', async () => {
  const c = phoneCoordinator();
  c.setMachineReader(() => null);
  const handle = c.readResponseAloud('No machine.');
  c.finishDevice();
  await handle.done;
  assert.deepEqual(c.spoken, ['No machine.']);
  c.setMachineReader(() => { throw Error('End the voice call before reading aloud.'); });
  await assert.rejects(c.readResponseAloud('During a call.').done, /End the voice call/);
  assert.deepEqual(c.spoken, ['No machine.']);
});
