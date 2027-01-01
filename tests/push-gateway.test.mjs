import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { transform } = require('sucrase');

import {
  DEFAULT_PUSH_GATEWAY_URL,
  PUSH_GATEWAY_CAPABILITY,
  RECEIPT_REFRESH_WINDOW_SECS,
  allowedPushGatewayUrl,
  needsPushRegistration,
  requestPushGatewayReceipt,
} from '../src/phone/pushGateway.ts';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';

function loadInverse() {
  const source = fs
    .readFileSync(new URL('../src/alfred/useAlfred.tsx', import.meta.url), 'utf8')
    .replace(/^import[\s\S]*?;\n/gm, '');
  const code = transform(source, {
    transforms: ['typescript', 'jsx', 'imports'],
    jsxRuntime: 'automatic',
    production: true,
  }).code;
  const exports = {};
  const noop = () => {};
  new Function(
    'require',
    'exports',
    'createContext',
    'useCallback',
    'useContext',
    'useLayoutEffect',
    'useMemo',
    'useRef',
    'useState',
    code,
  )(require, exports, () => ({ Provider: 'provider' }), noop, noop, noop, noop, noop, noop);
  return exports.inverse;
}

const inverse = loadInverse();

function loadPart(file, scope) {
  const source = fs.readFileSync(new URL(`../src/alfred/parts/${file}`, import.meta.url), 'utf8');
  const code = transform(source.replace(/^import .*;\n/gm, ''), {
    transforms: ['typescript', 'jsx', 'imports'],
    jsxRuntime: 'automatic',
    production: true,
  }).code;
  const exports = {};
  new Function('require', 'exports', ...Object.keys(scope), code)(
    require,
    exports,
    ...Object.values(scope),
  );
  return exports;
}

const walkNodes = (tree) => {
  const out = [];
  const walk = (node) => {
    if (Array.isArray(node)) return node.forEach(walk);
    if (!node || typeof node !== 'object') return;
    out.push(node);
    walk(node.props?.children);
    walk(node.props?.actions);
  };
  walk(tree);
  return out;
};

test('allowedPushGatewayUrl accepts only official https gateway or loopback http test servers', () => {
  assert.equal(allowedPushGatewayUrl(undefined), DEFAULT_PUSH_GATEWAY_URL);
  assert.equal(allowedPushGatewayUrl('https://push.apexdeck.ai/'), DEFAULT_PUSH_GATEWAY_URL);
  assert.equal(allowedPushGatewayUrl('http://127.0.0.1:8787'), 'http://127.0.0.1:8787');
  assert.equal(allowedPushGatewayUrl('http://[::1]:8787/'), 'http://[::1]:8787');
  assert.equal(allowedPushGatewayUrl('http://localhost:8787'), 'http://localhost:8787');
  for (const bad of [
    'http://push.apexdeck.ai',
    'https://evil.example',
    'https://push.apexdeck.ai/v1/register',
    'https://user:pass@push.apexdeck.ai',
    'http://127.0.0.1:8787/path',
    'http://127.0.0.1:8787?x=1',
    'http://127.0.0.1',
    'http://192.168.1.9:8787',
  ]) {
    assert.equal(allowedPushGatewayUrl(bad), null, bad);
  }
});

test('needsPushRegistration detects missing devices, topic changes, missing receipts, and 7-day refresh window', () => {
  const token = 'a'.repeat(64);
  const nowSecs = 1_800_000_000;
  assert.equal(needsPushRegistration([], token, 'dev.apexdeck.phone.nightly', true, nowSecs), true);
  assert.equal(
    needsPushRegistration([{ token, addedAt: 1, topic: 'dev.apexdeck.phone' }], token, 'dev.apexdeck.phone.nightly', false, nowSecs),
    true,
  );
  assert.equal(
    needsPushRegistration([{ token, addedAt: 1, topic: 'dev.apexdeck.phone.nightly' }], token, 'dev.apexdeck.phone.nightly', false, nowSecs),
    false,
  );
  assert.equal(
    needsPushRegistration([{ token, addedAt: 1, topic: 'dev.apexdeck.phone.nightly' }], token, 'dev.apexdeck.phone.nightly', true, nowSecs),
    true,
  );
  assert.equal(
    needsPushRegistration(
      [{ token, addedAt: 1, topic: 'dev.apexdeck.phone.nightly', receiptExpiresAt: nowSecs + RECEIPT_REFRESH_WINDOW_SECS - 1 }],
      token,
      'dev.apexdeck.phone.nightly',
      true,
      nowSecs,
    ),
    true,
  );
  assert.equal(
    needsPushRegistration(
      [{ token, addedAt: 1, topic: 'dev.apexdeck.phone.nightly', receiptExpiresAt: nowSecs + RECEIPT_REFRESH_WINDOW_SECS + 60 }],
      token,
      'dev.apexdeck.phone.nightly',
      true,
      nowSecs,
    ),
    false,
  );
});

test('requestPushGatewayReceipt prefers native ApexPushGateway.registerPushGateway for production URL', async () => {
  const hostKey = '1'.repeat(64);
  const deviceToken = 'a'.repeat(64);
  let nativeCalls = 0;
  let fetchCalls = 0;
  const grant = await requestPushGatewayReceipt({
    hostKey,
    deviceToken,
    topic: 'dev.apexdeck.phone.nightly',
    gatewayUrl: DEFAULT_PUSH_GATEWAY_URL,
    nativePlugin: {
      registerPushGateway: async (args) => {
        nativeCalls += 1;
        assert.deepEqual(args, { hostKey, deviceToken, gatewayUrl: DEFAULT_PUSH_GATEWAY_URL });
        return { receipt: 'v1.payload.sig', expiresAt: 1_900_000_000, topic: 'dev.apexdeck.phone.nightly' };
      },
    },
    fetchImpl: async () => {
      fetchCalls += 1;
      throw new Error('fetch should not be called when native plugin is present');
    },
  });
  assert.equal(nativeCalls, 1);
  assert.equal(fetchCalls, 0);
  assert.deepEqual(grant, {
    receipt: 'v1.payload.sig',
    expiresAt: 1_900_000_000,
    topic: 'dev.apexdeck.phone.nightly',
  });
});

test('PersonalAssistantsCollection deduplicates gateway registration per host, skips fresh receipts, and refreshes cleared receipts including hostKey rotation', async () => {
  let currentHostKey = '2'.repeat(64);
  const rotatedHostKey = '5'.repeat(64);
  const token = 'b'.repeat(64);
  const nowSecs = Math.floor(Date.now() / 1000);
  const freshExp = nowSecs + 30 * 86_400;

  let nativeRegisterCalls = 0;
  const seenHostKeys = [];
  globalThis.Capacitor = {
    Plugins: {
      ApexAppInfo: {
        getInfo: async () => ({
          bundleId: 'dev.apexdeck.phone.nightly',
          pushTopic: 'dev.apexdeck.phone.nightly',
          channel: 'nightly',
        }),
      },
      ApexPushGateway: {
        registerPushGateway: async ({ hostKey: hk, deviceToken }) => {
          nativeRegisterCalls += 1;
          seenHostKeys.push(hk);
          assert.equal(hk, currentHostKey);
          assert.equal(deviceToken, token);
          return {
            receipt: `v1.receipt-${nativeRegisterCalls}.sig`,
            expiresAt: freshExp,
            topic: 'dev.apexdeck.phone.nightly',
          };
        },
      },
    },
  };

  let assistants = [
    { id: 'asst-1', name: 'One', hostId: 'mac', revision: 1, messages: [], tasks: [], timezone: 'UTC', pushDevices: [] },
    { id: 'asst-2', name: 'Two', hostId: 'mac', revision: 1, messages: [], tasks: [], timezone: 'UTC', pushDevices: [] },
  ];
  const calls = [];
  const backend = {
    supports: (cap) => cap === PUSH_GATEWAY_CAPABILITY,
    host: { connection: { get: () => ({ status: { kind: 'connected', hostId: 'mac' } }) } },
    call: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'personal_list') return assistants.map((a) => ({ ...a, pushDevices: [...a.pushDevices] }));
      if (cmd === 'personal_push_info') {
        return { hostKey: currentHostKey, gatewayUrl: DEFAULT_PUSH_GATEWAY_URL, localApns: false };
      }
      if (cmd === 'personal_push_register') {
        const target = assistants.find((a) => a.id === args.assistantId);
        target.revision += 1;
        target.pushDevices = [
          {
            token: args.token,
            addedAt: Date.now(),
            topic: args.topic,
            ...(args.receipt ? { receiptExpiresAt: freshExp } : {}),
          },
        ];
        return { assistant: { ...target, pushDevices: [...target.pushDevices] } };
      }
      throw new Error(`unexpected ${cmd}`);
    },
  };

  try {
    const collection = new PersonalAssistantsCollection({
      hosts: [{ id: 'mac', name: 'Mac', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      device: 'phone',
    });
    await collection.refresh();
    await collection.registerPushToken(token);

    assert.equal(calls.filter(([cmd]) => cmd === 'personal_push_info').length, 1, 'personal_push_info fetched once per host');
    assert.equal(nativeRegisterCalls, 1, 'one gateway receipt minted for both assistants on the same host');
    const firstBatch = calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, a]) => a);
    assert.equal(firstBatch.length, 2);
    assert.equal(firstBatch[0].receipt, 'v1.receipt-1.sig');
    assert.equal(firstBatch[1].receipt, 'v1.receipt-1.sig');

    // Re-running with fresh receipts saved on the host does zero redundant work.
    await collection.registerPushToken(token);
    await collection.refresh();
    assert.equal(nativeRegisterCalls, 1);
    assert.equal(calls.filter(([cmd]) => cmd === 'personal_push_register').length, 2);

    // Simulate host rotating <data>/push-host-key and clearing the 403-rejected receipt on asst-1.
    currentHostKey = rotatedHostKey;
    assistants[0].revision += 1;
    assistants[0].pushDevices = [{ token, addedAt: Date.now(), topic: 'dev.apexdeck.phone.nightly' }];
    await collection.refresh();

    assert.equal(calls.filter(([cmd]) => cmd === 'personal_push_info').length, 2, 'forceRefresh evicts cached hostPushInfo');
    assert.equal(nativeRegisterCalls, 2, 'cleared receipt forces a fresh /v1/register instead of reusing rejected receipt');
    assert.deepEqual(seenHostKeys, ['2'.repeat(64), rotatedHostKey]);
    const allRegs = calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, a]) => a);
    assert.equal(allRegs.length, 3);
    assert.equal(allRegs[2].assistantId, 'asst-1');
    assert.equal(allRegs[2].receipt, 'v1.receipt-2.sig');
  } finally {
    delete globalThis.Capacitor;
  }
});

test('PersonalAssistantsCollection skips push gateway when host uses local apns.json', async () => {
  const hostKey = '3'.repeat(64);
  const token = 'c'.repeat(64);
  let nativeRegisterCalls = 0;
  globalThis.Capacitor = {
    Plugins: {
      ApexAppInfo: {
        getInfo: async () => ({ bundleId: 'dev.apexdeck.phone', pushTopic: 'dev.apexdeck.phone', channel: 'stable' }),
      },
      ApexPushGateway: {
        registerPushGateway: async () => {
          nativeRegisterCalls += 1;
          throw new Error('should not call push gateway when host has local apns.json');
        },
      },
    },
  };
  const calls = [];
  const backend = {
    supports: (cap) => cap === PUSH_GATEWAY_CAPABILITY,
    host: { connection: { get: () => ({ status: { kind: 'connected', hostId: 'mac' } }) } },
    call: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'personal_list') {
        return [{ id: 'asst-1', name: 'One', hostId: 'mac', revision: 1, messages: [], tasks: [], timezone: 'UTC', pushDevices: [] }];
      }
      if (cmd === 'personal_push_info') {
        return { hostKey, gatewayUrl: DEFAULT_PUSH_GATEWAY_URL, localApns: true };
      }
      if (cmd === 'personal_push_register') return {};
      throw new Error(`unexpected ${cmd}`);
    },
  };
  try {
    const collection = new PersonalAssistantsCollection({
      hosts: [{ id: 'mac', name: 'Mac', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      device: 'phone',
    });
    await collection.refresh();
    await collection.registerPushToken(token);
    assert.equal(nativeRegisterCalls, 0);
    assert.deepEqual(
      calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, a]) => a),
      [{ assistantId: 'asst-1', token, topic: 'dev.apexdeck.phone' }],
    );
  } finally {
    delete globalThis.Capacitor;
  }
});

test('Interruptions Notification previews switch saves privacy.pushPreviews, respects localOnly, and supports Undo', () => {
  const saves = [];
  const baseRecord = {
    privacy: { localOnly: false, allowedEndpoints: ['api.anthropic.com'], pushPreviews: false },
    timezone: 'UTC',
    quietHours: undefined,
  };
  const alfred = {
    backend: { supports: (cap) => cap === PUSH_GATEWAY_CAPABILITY },
    record: baseRecord,
    policy: { brief: { on: false, at: '08:00' }, urgentThroughQuiet: false },
    modern: true,
    machineName: 'Mac',
    save: async (change, text) => saves.push({ change, text }),
  };
  const kit = Object.fromEntries(['Button', 'Group', 'Note', 'Row', 'Switch', 'Quiet', 'TimeBox'].map((n) => [n, n]));
  const Interruptions = loadPart('Interruptions.tsx', {
    ...kit,
    useAlfred: () => alfred,
  }).default;

  const previewSwitch = walkNodes(Interruptions()).find(
    (n) => n.type === 'Switch' && n.props?.label === 'Notification previews',
  );
  assert.ok(previewSwitch);
  assert.equal(previewSwitch.props.on, false);
  assert.equal(previewSwitch.props.disabled, false);

  previewSwitch.props.onChange(true);
  assert.deepEqual(saves, [
    {
      change: {
        settings: {
          privacy: { localOnly: false, allowedEndpoints: ['api.anthropic.com'], pushPreviews: true },
        },
      },
      text: 'Notification previews are on',
    },
  ]);

  // Verify Undo produces explicit pushPreviews: false even if record omitted it.
  const undo = inverse(
    { privacy: { localOnly: false, allowedEndpoints: ['api.anthropic.com'] } },
    saves[0].change,
  );
  assert.deepEqual(undo, {
    settings: {
      privacy: { localOnly: false, allowedEndpoints: ['api.anthropic.com'], pushPreviews: false },
    },
  });

  // Local only forces preview switch off and disabled.
  alfred.record = {
    ...baseRecord,
    privacy: { localOnly: true, allowedEndpoints: [], pushPreviews: true },
  };
  const lockedSwitch = walkNodes(Interruptions()).find(
    (n) => n.type === 'Switch' && n.props?.label === 'Notification previews',
  );
  assert.equal(lockedSwitch.props.on, false);
  assert.equal(lockedSwitch.props.disabled, true);

  // Older host without push_gateway_v1 disables the switch.
  alfred.record = baseRecord;
  alfred.backend = { supports: () => false };
  const legacySwitch = walkNodes(Interruptions()).find(
    (n) => n.type === 'Switch' && n.props?.label === 'Notification previews',
  );
  assert.equal(legacySwitch.props.disabled, true);
});

test('PersonalAssistantsCollection refreshes receipts inside the 7-day window and backs off on transient gateway failure', async () => {
  const hostKey = '4'.repeat(64);
  const token = 'd'.repeat(64);
  const nowSecs = Math.floor(Date.now() / 1000);
  const expiringSoon = nowSecs + RECEIPT_REFRESH_WINDOW_SECS - 300;
  const renewedExp = nowSecs + 30 * 86_400;

  let gatewayAttempts = 0;
  let shouldFail = true;
  globalThis.Capacitor = {
    Plugins: {
      ApexAppInfo: {
        getInfo: async () => ({
          bundleId: 'dev.apexdeck.phone.nightly',
          pushTopic: 'dev.apexdeck.phone.nightly',
          channel: 'nightly',
        }),
      },
      ApexPushGateway: {
        registerPushGateway: async () => {
          gatewayAttempts += 1;
          if (shouldFail) throw new Error('gateway unavailable');
          return {
            receipt: 'v1.renewed.sig',
            expiresAt: renewedExp,
            topic: 'dev.apexdeck.phone.nightly',
          };
        },
      },
    },
  };

  let assistant = {
    id: 'asst-1',
    name: 'One',
    hostId: 'mac',
    revision: 1,
    messages: [],
    tasks: [],
    timezone: 'UTC',
    pushDevices: [],
  };
  const calls = [];
  const backend = {
    supports: (cap) => cap === PUSH_GATEWAY_CAPABILITY,
    host: { connection: { get: () => ({ status: { kind: 'connected', hostId: 'mac' } }) } },
    call: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === 'personal_list') return [{ ...assistant, pushDevices: [...assistant.pushDevices] }];
      if (cmd === 'personal_push_info') {
        return { hostKey, gatewayUrl: DEFAULT_PUSH_GATEWAY_URL, localApns: false };
      }
      if (cmd === 'personal_push_register') {
        assistant = {
          ...assistant,
          revision: assistant.revision + 1,
          pushDevices: [
            {
              token: args.token,
              addedAt: Date.now(),
              topic: args.topic,
              ...(args.receipt ? { receiptExpiresAt: renewedExp } : {}),
            },
          ],
        };
        return { assistant };
      }
      throw new Error(`unexpected ${cmd}`);
    },
  };

  try {
    const collection = new PersonalAssistantsCollection({
      hosts: [{ id: 'mac', name: 'Mac', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      device: 'phone',
    });
    await collection.refresh();
    await collection.registerPushToken(token);

    // Gateway failed once: still saved token+topic once, and backoff prevents retry storm on immediate refresh.
    assert.equal(gatewayAttempts, 1);
    assert.deepEqual(
      calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, a]) => a),
      [{ assistantId: 'asst-1', token, topic: 'dev.apexdeck.phone.nightly' }],
    );
    await collection.refresh();
    assert.equal(gatewayAttempts, 1, 'backoff prevents hammering /v1/register on back-to-back refresh');
    assert.equal(calls.filter(([cmd]) => cmd === 'personal_push_register').length, 1);

    // Fresh collection with an expiring-soon receipt automatically renews it.
    shouldFail = false;
    assistant = {
      ...assistant,
      revision: assistant.revision + 1,
      pushDevices: [{ token, addedAt: Date.now(), topic: 'dev.apexdeck.phone.nightly', receiptExpiresAt: expiringSoon }],
    };
    const collection2 = new PersonalAssistantsCollection({
      hosts: [{ id: 'mac', name: 'Mac', remote: true }],
      hostBackend: () => backend,
      offlineHost: () => false,
      device: 'phone',
    });
    await collection2.refresh();
    await collection2.registerPushToken(token);
    assert.equal(gatewayAttempts, 2);
    const regs = calls.filter(([cmd]) => cmd === 'personal_push_register').map(([, a]) => a);
    assert.equal(regs.length, 2);
    assert.equal(regs[1].receipt, 'v1.renewed.sig');
  } finally {
    delete globalThis.Capacitor;
  }
});

test('requestPushGatewayReceipt preserves optional appAttestVerified boolean from native plugin and HTTP responses', async () => {
  const hostKey = '3'.repeat(64);
  const deviceToken = 'c'.repeat(64);

  const nativeGrant = await requestPushGatewayReceipt({
    hostKey,
    deviceToken,
    topic: 'dev.apexdeck.phone',
    gatewayUrl: DEFAULT_PUSH_GATEWAY_URL,
    nativePlugin: {
      registerPushGateway: async () => ({
        receipt: 'v1.attested.sig',
        expiresAt: 1_900_000_000,
        topic: 'dev.apexdeck.phone',
        appAttestVerified: true,
      }),
    },
  });
  assert.deepEqual(nativeGrant, {
    receipt: 'v1.attested.sig',
    expiresAt: 1_900_000_000,
    topic: 'dev.apexdeck.phone',
    appAttestVerified: true,
  });

  const httpGrant = await requestPushGatewayReceipt({
    hostKey,
    deviceToken,
    topic: 'dev.apexdeck.phone',
    gatewayUrl: 'http://127.0.0.1:8787',
    fetchImpl: async () =>
      new Response(
        JSON.stringify({
          ok: true,
          receipt: 'v1.http.sig',
          expiresAt: 1_900_000_123,
          topic: 'dev.apexdeck.phone',
          appAttestVerified: false,
        }),
        { status: 200, headers: { 'content-type': 'application/json' } },
      ),
  });
  assert.deepEqual(httpGrant, {
    receipt: 'v1.http.sig',
    expiresAt: 1_900_000_123,
    topic: 'dev.apexdeck.phone',
    appAttestVerified: false,
  });
});
