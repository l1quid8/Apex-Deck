import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';
import {
  MASKED_AMOUNT,
  buildAccountAgentPrompt,
  buildTransactionAgentPrompt,
  financeAccountGroup,
  financeMonthKeys,
  financeTileSummary,
  formatFinanceDay,
  formatFinanceMonth,
  formatFinanceMoney,
  formatSharedNames,
  getCachedFinance,
  getCachedUsage,
  isFinanceSpendTransaction,
  isLoanAccount,
  isOwedAccount,
  refreshFinanceIfStale,
  refreshUsageIfStale,
  usageTileSummary,
} from '../src/moreDataStore.ts';

test('finance month, account grouping, and day helpers format and classify cleanly', () => {
  const tx = (date, amount = 1, category = 'Food and drink', reversed = false) => ({
    transactionId: `${date}-${amount}`, itemId: 'i', accountId: 'a', name: 'x', amount, currency: 'USD', date, pending: false, category, reversed,
  });
  assert.deepEqual(financeMonthKeys([tx('2026-10-03'), tx('2026-12-01'), tx('2026-10-20'), tx('bad')]), ['2026-12', '2026-10']);
  assert.equal(formatFinanceMonth('2026-11'), 'November 2026');
  assert.equal(formatFinanceMonth('2026-01'), 'January 2026');
  assert.equal(formatFinanceDay('2026-12-08', '2026-12-08'), 'Today');
  assert.equal(formatFinanceDay('2026-12-07', '2026-12-08'), 'Mon, Dec 7');

  assert.equal(financeAccountGroup({ kind: 'depository', subtype: 'checking' }), 'cash');
  assert.equal(financeAccountGroup({ kind: 'credit', subtype: 'credit card' }), 'credit');
  assert.equal(financeAccountGroup({ kind: 'loan', subtype: 'auto' }), 'loan');
  assert.equal(financeAccountGroup({ kind: 'investment', subtype: 'ira' }), 'investment');
  assert.equal(isLoanAccount({ kind: 'loan', subtype: 'auto' }), true);
  assert.equal(isOwedAccount({ kind: 'loan', subtype: 'auto' }), true);
  assert.equal(isOwedAccount({ kind: 'depository', subtype: 'checking' }), false);

  assert.equal(isFinanceSpendTransaction(tx('2026-12-05', 16.5, 'Food and drink')), true);
  assert.equal(isFinanceSpendTransaction(tx('2026-12-05', -18.61, 'Shopping')), false);
  assert.equal(isFinanceSpendTransaction(tx('2026-11-10', 1234.56, 'Loan payments', true)), false);
  assert.equal(isFinanceSpendTransaction(tx('2026-11-10', 250, 'Loan payments', false)), false);
  assert.equal(isFinanceSpendTransaction(tx('2026-11-10', 250, 'Transfer out', false)), false);

  const loanPrompt = buildAccountAgentPrompt({
    accountId: 'l1', itemId: 'i1', institutionName: 'Credit Union', name: 'Auto Loan', mask: '7731',
    kind: 'loan', subtype: 'auto', currentBalance: 18420.66, currency: 'USD',
  });
  assert.match(loanPrompt, /\$18,420\.66 owed/);
});

test('financeTileSummary stays strictly neutral and never exposes dollar balances', () => {
  assert.equal(financeTileSummary([]), 'Accounts and spending');
  assert.equal(
    financeTileSummary([{
      configured: false, keySource: 'missing', lifetimeSlotsUsed: 0, trialSlotLimit: 10,
      items: [], accounts: [], transactions: [], categories: [],
    }]),
    'Set up Plaid keys',
  );
  assert.equal(
    financeTileSummary([{
      configured: true, keySource: 'saved', clientIdHint: '••••899a', lifetimeSlotsUsed: 1, trialSlotLimit: 10,
      items: [], accounts: [], transactions: [], categories: [],
    }]),
    'No banks linked',
  );
  const twoCards = {
    configured: true,
    keySource: 'saved',
    clientIdHint: '••••899a',
    lifetimeSlotsUsed: 1,
    trialSlotLimit: 10,
    items: [{ itemId: 'i1', institutionName: 'Example Bank', linkedAt: 1 }],
    accounts: [
      { accountId: 'a1', itemId: 'i1', institutionName: 'Example Bank', name: 'Travel Card', mask: '4242', kind: 'credit', subtype: 'credit card', currentBalance: 410.25, currency: 'USD' },
      { accountId: 'a2', itemId: 'i1', institutionName: 'Example Bank', name: 'Dining Card', mask: '8899', kind: 'credit', subtype: 'credit card', currentBalance: 125.50, currency: 'USD' },
    ],
    transactions: [],
    categories: [],
  };
  assert.equal(financeTileSummary([twoCards]), '2 cards linked');
  assert.equal(
    financeTileSummary([{
      ...twoCards,
      accounts: [
        ...twoCards.accounts,
        { accountId: 'a3', itemId: 'i1', institutionName: 'Chase', name: 'Checking', mask: '1111', kind: 'depository', subtype: 'checking', currentBalance: 2400, currency: 'USD' },
      ],
    }]),
    '3 accounts linked',
  );
});

test('usageTileSummary picks lowest live window and formatFinanceMoney masks by default', () => {
  const nowSec = 1_900_000_000;
  const snap = {
    fetchedAt: nowSec * 1000,
    providers: [
      {
        provider: 'claude_code',
        label: 'Claude',
        sharedBy: ['Gayble', 'Negron', 'Opussy'],
        windows: [
          { name: 'five_hour', used_percent: 92, window_minutes: 300, resets_at: nowSec + 3600 },
          { name: 'weekly', used_percent: 46, window_minutes: 10080, resets_at: nowSec + 86400 },
        ],
      },
      {
        provider: 'codex',
        label: 'Codex',
        sharedBy: ['Null'],
        windows: [
          // Expired window should be ignored
          { name: 'five_hour', used_percent: 99, window_minutes: 300, resets_at: nowSec - 10 },
          { name: 'weekly', used_percent: 58, window_minutes: 10080, resets_at: nowSec + 86400 },
        ],
      },
    ],
    apiAccounts: [{ id: 'venice:VENICE_API_KEY', label: 'Venice', sharedBy: ['Painter'], balanceUsd: 18.4 }],
  };

  assert.equal(usageTileSummary([snap], nowSec), 'Claude has 8% left');
  assert.equal(formatSharedNames(['Null']), 'Used by Null.');
  assert.equal(formatSharedNames(['Gayble', 'Negron', 'Opussy']), 'Shared by Gayble, Negron and Opussy.');

  assert.equal(formatFinanceMoney(410.25, 'USD', false), MASKED_AMOUNT);
  assert.equal(formatFinanceMoney(410.25, 'USD', true), '$410.25');
  assert.equal(formatFinanceMoney(-100, 'USD', true, { signedPurchase: true }), '+$100.00');

  const cardPrompt = buildAccountAgentPrompt({
    accountId: 'a1', itemId: 'i1', institutionName: 'Example Bank', name: 'Travel Card', mask: '4242',
    kind: 'credit', subtype: 'credit card', currentBalance: 410.25, limit: 5000, currency: 'USD',
  });
  assert.match(cardPrompt, /Example Bank Travel Card ••4242/);
  assert.match(cardPrompt, /\$410\.25 owed/);

  const txPrompt = buildTransactionAgentPrompt(
    { transactionId: 't1', itemId: 'i1', accountId: 'a1', name: 'Coffee Roasters', merchantName: 'Coffee Roasters', amount: 16.5, currency: 'USD', date: '2026-12-02', pending: false, category: 'Food and drink' },
    { accountId: 'a1', itemId: 'i1', institutionName: 'Example Bank', name: 'Travel Card', mask: '4242', kind: 'credit', subtype: 'credit card', currentBalance: 410.25, currency: 'USD' },
  );
  assert.match(txPrompt, /Coffee Roasters for \$16\.50 on 2026-12-02 on Travel Card ••4242/);
});

test('moreDataStore stale-while-revalidate deduplicates reads and reacts to finance-changed', async () => {
  let usageCalls = 0;
  let financeCalls = 0;
  let emitFinanceChanged;
  const backend = {
    demo: false,
    usageSnapshot: async () => {
      usageCalls += 1;
      await new Promise((r) => setTimeout(r, 10));
      return { providers: [], apiAccounts: [], fetchedAt: Date.now() };
    },
    financeSnapshot: async () => {
      financeCalls += 1;
      return {
        configured: financeCalls > 1,
        keySource: financeCalls > 1 ? 'saved' : 'missing',
        lifetimeSlotsUsed: 0,
        trialSlotLimit: 10,
        items: [],
        accounts: [],
        transactions: [],
        categories: [],
      };
    },
    onFinanceChanged: async (cb) => {
      emitFinanceChanged = cb;
      return () => {};
    },
  };

  await Promise.all([refreshUsageIfStale(backend, 60_000), refreshUsageIfStale(backend, 60_000)]);
  assert.equal(usageCalls, 1, 'concurrent refreshes share one in-flight call');
  assert.equal(refreshUsageIfStale(backend, 60_000), undefined, 'fresh cache skips network call');
  assert.ok(getCachedUsage(backend));

  await refreshFinanceIfStale(backend, 60_000);
  assert.equal(financeCalls, 1);
  assert.equal(getCachedFinance(backend)?.configured, false);

  emitFinanceChanged();
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(financeCalls, 2);
  assert.equal(getCachedFinance(backend)?.configured, true);
});

const uiFixture = `<div id="root"></div><script type="module">
  import React, { useState } from 'react';
  import { createRoot } from 'react-dom/client';
  import { PhoneMore } from '/src/phone/PhoneMore.tsx';
  import { PhoneUsage } from '/src/phone/PhoneUsage.tsx';
  import { PhoneFinance } from '/src/phone/PhoneFinance.tsx';
  import { PlaidSettingsCard } from '/src/SettingsPage.tsx';
  // Same order as src/phone/main.tsx: phone-more.css (via the screens) loads before phone.css.
  import '/src/phone/phone-more.css';
  import '/src/phone/phone.css';

  window.events = [];
  window.agentDrafts = [];
  window.unmountRaceUnsubscribed = false;
  let resolveDelayedSub;
  const raceBackend = {
    demo: false,
    financeSnapshot: async () => ({
      configured: false, keySource: 'missing', lifetimeSlotsUsed: 0, trialSlotLimit: 10,
      items: [], accounts: [], transactions: [], categories: [],
    }),
    onFinanceChanged: () => new Promise((resolve) => {
      resolveDelayedSub = () => resolve(() => { window.unmountRaceUnsubscribed = true; });
    }),
  };
  const nowSec = Math.floor(Date.now() / 1000);

  let usageState = {
    fetchedAt: Date.now(),
    providers: [
      {
        provider: 'claude_code',
        label: 'Claude',
        sharedBy: ['Gayble', 'Negron', 'Opussy'],
        windows: [
          { name: 'five_hour', used_percent: 92, window_minutes: 300, resets_at: nowSec + 7200 },
          { name: 'weekly', used_percent: 46, window_minutes: 10080, resets_at: nowSec + 250000 },
        ],
        credits: {
          available: 2,
          credits: [{ id: 'cr-claude-1', title: 'Extra reset', granted_at: nowSec - 1000, expires_at: nowSec + 500000 }],
        },
      },
      {
        provider: 'codex',
        label: 'Codex',
        sharedBy: ['Null'],
        windows: [
          { name: 'five_hour', used_percent: 31, window_minutes: 300, resets_at: nowSec + 14400 },
        ],
        credits: {
          available: 1,
          credits: [{ id: 'cr-codex-1', title: 'Codex reset', granted_at: nowSec - 1000, expires_at: nowSec + 500000 }],
        },
      },
    ],
    apiAccounts: [
      { id: 'venice:VENICE_API_KEY', label: 'Venice', sharedBy: ['Painter'], balanceUsd: 18.4 },
    ],
  };

  let financeState = {
    configured: true,
    keySource: 'saved',
    clientIdHint: '••••899a',
    lifetimeSlotsUsed: 1,
    trialSlotLimit: 10,
    lastSyncedAt: Date.now() - 240000,
    spendFromDate: '2026-12-01',
    spendToDate: '2026-12-05',
    items: [{ itemId: 'item-1', institutionId: 'ins_1', institutionName: 'Example Bank', linkedAt: Date.now() - 86400000, lastSyncedAt: Date.now() - 240000 }],
    accounts: [
      { accountId: 'acc-1', itemId: 'item-1', institutionName: 'Example Bank', name: 'Travel Card', mask: '4242', kind: 'credit', subtype: 'credit card', currentBalance: 410.25, limit: 5000, currency: 'USD' },
      { accountId: 'acc-2', itemId: 'item-1', institutionName: 'Example Bank', name: 'Dining Card', mask: '8899', kind: 'credit', subtype: 'credit card', currentBalance: 125.50, limit: 3000, currency: 'USD' },
    ],
    categories: [
      { category: 'Medical', amount: 210.00, count: 1 },
      { category: 'Food and drink', amount: 16.50, count: 1 },
    ],
    months: [
      { month: '2026-12', total: 226.50, categories: [{ category: 'Medical', amount: 210.00, count: 1 }, { category: 'Food and drink', amount: 16.50, count: 1 }] },
      { month: '2026-11', total: 42.00, categories: [{ category: 'Entertainment', amount: 42.00, count: 1 }] },
    ],
    transactions: [
      { transactionId: 'tx-1', itemId: 'item-1', accountId: 'acc-1', name: 'COFFEE ROASTERS #104', merchantName: 'Coffee Roasters', amount: 16.50, currency: 'USD', date: '2026-12-05', pending: false, category: 'Food and drink' },
      { transactionId: 'tx-2', itemId: 'item-1', accountId: 'acc-2', name: 'City Clinic', merchantName: 'City Clinic', amount: 210.00, currency: 'USD', date: '2026-12-04', pending: false, category: 'Medical' },
      { transactionId: 'tx-3', itemId: 'item-1', accountId: 'acc-1', name: 'Hardware Depot refund', merchantName: 'Hardware Depot refund', amount: -18.61, currency: 'USD', date: '2026-12-03', pending: false, category: 'Shopping' },
      { transactionId: 'tx-nov-film', itemId: 'item-1', accountId: 'acc-1', name: 'Film Club', amount: 42.00, currency: 'USD', date: '2026-11-20', pending: false, category: 'Entertainment' },
      { transactionId: 'tx-nov-return', itemId: 'item-1', accountId: 'acc-1', name: 'Returned card payment', amount: 1234.56, currency: 'USD', date: '2026-11-10', pending: false, category: 'Loan payments', reversed: true },
      { transactionId: 'tx-nov-pay', itemId: 'item-1', accountId: 'acc-1', name: 'Autopay payment', amount: -1234.56, currency: 'USD', date: '2026-11-05', pending: false, category: 'Loan payments', reversed: true },
    ],
  };

  let financeListeners = [];
  window.simulateMacBankLinked = () => {
    financeState = {
      ...financeState,
      lifetimeSlotsUsed: financeState.lifetimeSlotsUsed + 1,
      items: [
        ...financeState.items,
        { itemId: 'item-2', institutionId: 'ins_2', institutionName: 'Chase', linkedAt: Date.now(), lastSyncedAt: Date.now() },
      ],
      accounts: [
        ...financeState.accounts,
        { accountId: 'acc-3', itemId: 'item-2', institutionName: 'Chase', name: 'Checking', mask: '1180', kind: 'depository', subtype: 'checking', currentBalance: 3204.18, currency: 'USD' },
        { accountId: 'acc-4', itemId: 'item-2', institutionName: 'Chase', name: 'Auto Loan', mask: '7731', kind: 'loan', subtype: 'auto', currentBalance: 18420.66, currency: 'USD' },
      ],
    };
    for (const cb of financeListeners) cb();
  };

  const host = {
    machine: { id: 'mac', name: 'MacBook Pro' },
    supports: (cap) => cap === 'usage_v1' || cap === 'finance_v1',
    connection: { get: () => ({ status: { kind: 'connected', hostId: 'mac' } }) },
    backend: {
      demo: false,
      ptyList: async () => [],
      usageSnapshot: async () => usageState,
      usagePlanReset: async (tool, credit, key) => {
        window.events.push({ kind: 'reset', tool, credit, key });
        const plan = {
          provider: tool,
          windows: [
            { name: 'five_hour', used_percent: 0, window_minutes: 300, resets_at: nowSec + 18000 },
            { name: 'weekly', used_percent: 46, window_minutes: 10080, resets_at: nowSec + 250000 },
          ],
          partial: false,
          reset_credits: { available: 1, credits: [] },
        };
        return { outcome: 'reset', plan };
      },
      financeSnapshot: async () => financeState,
      financeKeysSave: async (cid, sec) => {
        window.events.push({ kind: 'keysSave', cid, sec });
        if (cid === 'stall-keychain') {
          return await new Promise(() => {}); // Simulate hung Keychain prompt on host
        }
        financeState = { ...financeState, configured: true, clientIdHint: '••••' + cid.slice(-4) };
        return financeState;
      },
      onFinanceChanged: async (cb) => {
        financeListeners.push(cb);
        return () => {};
      },
      financeLinkBegin: async (hostBrowser, options) => {
        window.events.push({ kind: 'linkBegin', hostBrowser, inAppReturn: options?.inAppReturn === true });
        if (hostBrowser) {
          return { hostBrowserOpened: true };
        }
        return {
          linkToken: 'link-hosted-token-xyz',
          hostedLinkUrl: 'https://secure.plaid.com/link/hosted-test-session',
          hostBrowserOpened: false,
        };
      },
      financeLinkComplete: async (linkToken) => {
        window.events.push({ kind: 'linkComplete', linkToken });
        return { completed: false, snapshot: financeState };
      },
      financeSync: async () => {
        window.events.push({ kind: 'sync' });
        financeState = { ...financeState, lastSyncedAt: Date.now() };
        return financeState;
      },
      financeItemUnlink: async (itemId) => {
        window.events.push({ kind: 'unlink', itemId });
        financeState = {
          ...financeState,
          items: financeState.items.filter((i) => i.itemId !== itemId),
          accounts: financeState.accounts.filter((a) => a.itemId !== itemId),
          transactions: financeState.transactions.filter((t) => t.itemId !== itemId),
          categories: financeState.items.length <= 1 ? [] : financeState.categories,
        };
        return financeState;
      },
    },
  };

  function Harness() {
    const [screen, setScreen] = useState('more');
    const [showBalances, setShowBalances] = useState(false);
    const [mountRaceCard, setMountRaceCard] = useState(true);
    window.triggerUnmountRace = () => {
      setMountRaceCard(false);
      setTimeout(() => resolveDelayedSub && resolveDelayedSub(), 20);
    };
    window.go = (next) => { if (next !== 'finance') setShowBalances(false); setScreen(next); };
    return React.createElement('div', { className: 'ph-app' },
      React.createElement('div', { className: 'phone-frame' },
        mountRaceCard && React.createElement('div', { hidden: true }, React.createElement(PlaidSettingsCard, { backend: raceBackend, highlight: false })),
        screen !== 'more' && React.createElement('header', { className: 'ph-head' },
          React.createElement('button', { type: 'button', className: 'ph-back', onClick: () => window.go('more') }, '‹ More'),
          React.createElement('h1', { className: 'ph-head-title' }, screen === 'finance' ? 'Finance' : 'Usage'),
          screen === 'finance' && React.createElement('button', {
            type: 'button',
            className: 'ph-icon ph-fin-toggle',
            'aria-pressed': showBalances,
            'aria-label': showBalances ? 'Hide balances' : 'Show balances',
            onClick: () => setShowBalances((v) => !v),
          }, showBalances ? 'Hide' : 'Show'),
        ),
        screen === 'more'
          ? React.createElement(PhoneMore, { hosts: [host], covered: false, onOpen: (item) => window.go(item) })
          : screen === 'usage'
          ? React.createElement(PhoneUsage, { hosts: [host], covered: false })
          : React.createElement(PhoneFinance, {
              hosts: [host],
              covered: false,
              showBalances,
              slowHintMs: 40,
              rpcTimeoutMs: 180,
              onAskAgent: (hostId, draft) => window.agentDrafts.push({ hostId, draft }),
              getBankSignIn: () => window.sheetImpl ?? null,
            }),
      ),
    );
  }

  createRoot(document.querySelector('#root')).render(React.createElement(Harness));
</script>`;

async function uiScenario(url) {
  const { app, BrowserWindow } = require('electron');
  const assert = require('node:assert/strict');
  await app.whenReady();
  const win = new BrowserWindow({ show: false, width: 393, height: 852, webPreferences: { backgroundThrottling: false } });
  const run = (fn) => win.webContents.executeJavaScript(`(${fn.toString()})()`);
  async function wait(predicate, label = '') {
    for (let i = 0; i < 200; i++) {
      if (await run(predicate)) return;
      await new Promise((r) => setTimeout(r, 25));
    }
    throw new Error(`Timed out ${label}: ` + await run(() => document.body.innerText));
  }
  try {
    await win.loadURL(url);
    await wait(() => document.querySelectorAll('.ph-more-tile').length === 7, '7 More tiles');

    // Verify PlaidSettingsCard cleans up delayed onFinanceChanged subscription if unmounted early
    await run(() => window.triggerUnmountRace());
    await wait(() => window.unmountRaceUnsubscribed === true, 'PlaidSettingsCard unsubscribes delayed onFinanceChanged after unmount');

    // 1. Verify Finance & Usage tile summaries and zero amber dots on either tile
    await wait(() => document.body.innerText.includes('2 cards linked') && document.body.innerText.includes('Claude has 8% left'), 'tile summaries');
    const dots = await run(() => {
      return [...document.querySelectorAll('.ph-more-tile')].map((tile) => ({
        title: tile.querySelector('strong')?.textContent,
        hasDot: Boolean(tile.querySelector('.ph-more-dot')),
      }));
    });
    assert.equal(dots.find((d) => d.title === 'Finance')?.hasDot, false, 'Finance tile never shows amber dot');
    assert.equal(dots.find((d) => d.title === 'Usage')?.hasDot, false, 'Usage tile never shows amber dot');

    // 2. Tap Usage: verify attached per-provider resets and reset redemption
    await run(() => [...document.querySelectorAll('.ph-more-tile')].find((t) => t.querySelector('strong').textContent === 'Usage').click());
    await wait(() => document.body.innerText.includes('Claude · MacBook Pro'), 'Usage screen');
    const attachedCount = await run(() => document.querySelectorAll('.ph-card.ph-meters .ph-resets-in-card').length);
    assert.equal(attachedCount, 2, 'Claude resets and Codex resets live inside their provider cards');
    assert.match(await run(() => document.body.innerText), /\$18\.40/, 'Prepaid API balance renders');

    await run(() => [...document.querySelectorAll('.ph-resets-in-card > button.ph-srow')].find((b) => b.innerText.includes('Claude resets')).click());
    await wait(() => document.querySelector('.ph-reset button'), 'expanded Claude reset row');
    await run(() => document.querySelector('.ph-reset button').click());
    await wait(() => document.querySelector('[role="alertdialog"]'), 'reset confirmation dialog');
    await run(() => [...document.querySelectorAll('[role="alertdialog"] button')].find((b) => b.textContent === 'Use reset').click());
    await wait(() => window.events.some((e) => e.kind === 'reset' && e.tool === 'claude_code'), 'reset redeemed');
    await wait(() => document.body.innerText.includes('100%'), 'Claude 5-hour window refilled to 100%');

    // 3. Return to More, open Finance: verify Overview/Accounts/Transactions tabs, default •••• masking, eye toggle persistence, category drill-down, search, sheets, and Trial slot warnings
    await run(() => document.querySelector('.ph-back').click());
    await wait(() => document.querySelectorAll('.ph-more-tile').length === 7, 'back to More');
    await run(() => [...document.querySelectorAll('.ph-more-tile')].find((t) => t.querySelector('strong').textContent === 'Finance').click());
    await wait(() => document.querySelector('.ph-fin-tabs') && document.body.innerText.includes('Coffee Roasters'), 'Finance Overview screen');

    const maskedBody = await run(() => document.body.innerText);
    assert.equal(maskedBody.includes('$'), false, 'zero dollar amounts exposed before tapping eye toggle');
    assert.ok(maskedBody.includes('••••'), 'amounts masked as •••• by default');
    assert.ok(maskedBody.includes('Synced '), 'synced timestamp shown');
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-in').length), 0, 'masked mode does not leak green money-in color');

    // Open a refund's detail sheet while balances are hidden: must not leak "received" or money-in color
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Hardware Depot refund')).click());
    await wait(() => document.querySelector('.ph-sheet'), 'refund sheet in masked mode');
    const maskedRefundSheet = await run(() => document.querySelector('.ph-sheet').innerText);
    assert.ok(maskedRefundSheet.includes('••••'), 'refund sheet masks amount when hidden');
    assert.equal(maskedRefundSheet.includes('$'), false, 'refund sheet exposes no dollar sign when hidden');
    assert.equal(/\breceived\b/i.test(maskedRefundSheet), false, 'refund sheet does not leak "received" when balances are hidden');
    assert.equal(await run(() => document.querySelectorAll('.ph-sheet .ph-fin-in').length), 0, 'refund sheet hides green money-in class when masked');
    assert.equal(await run(() => document.activeElement === document.querySelector('.ph-sheet')), true, 'opening a sheet moves focus into the dialog');
    await run(() => document.querySelector('.ph-sheet [aria-label="Close"]').click());
    await wait(() => !document.querySelector('.ph-sheet'), 'masked refund sheet closed');

    // Toggle eye button ON
    await run(() => document.querySelector('.ph-fin-toggle').click());
    await wait(() => document.body.innerText.includes('$535.75') && document.body.innerText.includes('$226.50') && document.body.innerText.includes('$16.50'), 'Overview amounts revealed');
    assert.ok(await run(() => document.querySelector('.ph-fin-in')?.innerText.includes('+$18.61')), 'refund shown in green with +');
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Hardware Depot refund')).click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('+$18.61'), 'refund sheet in revealed mode');
    assert.match(await run(() => document.querySelector('.ph-sheet').innerText), /\+\$18\.61 received/, 'refund sheet shows "received" once balances are revealed');
    await run(() => document.querySelector('.ph-sheet [aria-label="Close"]').click());
    await wait(() => !document.querySelector('.ph-sheet'), 'revealed refund sheet closed');

    // Month stepper on Overview Spending card: newest month first, step back to November, step forward again
    assert.match(await run(() => document.querySelector('.ph-fin-spend').innerText), /December 2026[\s\S]*\$226\.50 spent/);
    assert.equal(await run(() => document.body.innerText.includes('Film Club')), false, 'November purchases hidden while December is shown');
    assert.equal(await run(() => document.querySelector('[aria-label="Next month"]').disabled), true, 'cannot step past the newest month');
    await run(() => document.querySelector('[aria-label="Previous month"]').click());
    await wait(() => document.querySelector('.ph-fin-spend').innerText.includes('November 2026'), 'stepped back to November');
    const novOverview = await run(() => document.body.innerText);
    assert.ok(novOverview.includes('Film Club') && novOverview.includes('Entertainment'), 'November purchases and categories shown');
    assert.equal(novOverview.includes('Coffee Roasters'), false, 'December purchases hidden in November');
    assert.equal(novOverview.includes('Medical'), false, 'December categories hidden in November');
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-reversed').length), 2, 'both halves of the returned payment are struck through');
    assert.ok(novOverview.includes('Returned'), 'returned payment labelled');

    // Open returned payment sheet: mounts on .phone-frame above tab bar, closes with ×
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Autopay payment')).click());
    await wait(() => document.querySelector('.ph-sheet'), 'returned payment sheet');
    assert.match(await run(() => document.querySelector('.ph-sheet').innerText), /bank returned this payment/);
    assert.equal(
      await run(() => document.querySelector('.ph-sheet-back').parentElement.className),
      'phone-frame',
      'sheets mount on .phone-frame, above the tab bar, not inside the scrolling page',
    );
    assert.deepEqual(
      await run(() => ['.ph-content.ph-finance', '.ph-content.ph-finance .ph-srow strong'].map((q) => getComputedStyle(document.querySelector(q)).userSelect)),
      ['none', 'none'],
      'a slow drag cannot select the page and its balances',
    );
    await run(() => document.querySelector('.ph-sheet [aria-label="Close"]').click());
    await wait(() => !document.querySelector('.ph-sheet'), 'sheet closed via ×');
    await run(() => document.querySelector('[aria-label="Next month"]').click());
    await wait(() => document.querySelector('.ph-fin-spend').innerText.includes('December 2026'), 'back to December');

    // Tapping a category on Overview opens Transactions pre-filtered to that category
    await run(() => [...document.querySelectorAll('.ph-fin-cat')].find((b) => b.innerText.includes('Food and drink')).click());
    await wait(
      () =>
        document.querySelector('[role="radio"][aria-checked="true"]')?.textContent === 'Transactions' &&
        document.querySelector('.ph-fin-chip.on')?.innerText.includes('Food and drink'),
      'category tap opened Transactions filtered to Food and drink',
    );
    const filteredTxBody = await run(() => document.body.innerText);
    assert.ok(filteredTxBody.includes('1 transaction') && filteredTxBody.includes('Coffee Roasters') && filteredTxBody.includes('Sat, Dec 5'), 'filtered day group shown');
    assert.equal(filteredTxBody.includes('City Clinic'), false, 'non-matching category hidden');

    // Clear category filter via Category picker sheet, then search by raw bank wording and empty-state reset
    await run(() => document.querySelector('.ph-fin-chip.on').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('All categories'), 'category picker sheet');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.trim() === 'All categories').click());
    await wait(() => !document.querySelector('.ph-sheet') && document.body.innerText.includes('City Clinic'), 'category filter cleared');

    await run(() => {
      const el = document.querySelector('.ph-fin-search input');
      const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
      setter.call(el, '#104');
      el.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await wait(() => document.body.innerText.includes('1 transaction') && document.body.innerText.includes('Coffee Roasters') && !document.body.innerText.includes('City Clinic'), 'search matches raw bank wording');
    await run(() => {
      const el = document.querySelector('.ph-fin-search input');
      const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
      setter.call(el, 'no-such-merchant');
      el.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await wait(() => document.body.innerText.includes('Nothing matches'), 'empty search state shown');
    await run(() => document.querySelector('.ph-empty .ph-more-link').click());
    await wait(() => document.body.innerText.includes('City Clinic') && document.body.innerText.includes('Coffee Roasters'), 'Clear filters restores transactions');

    // Open purchase sheet: showBalances persists, raw bank wording shown, opt-in agent draft works
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Coffee Roasters')).click());
    await wait(() => document.querySelector('.ph-sheet'), 'purchase sheet open');
    const txSheetText = await run(() => document.querySelector('.ph-sheet').innerText);
    assert.match(txSheetText, /\$16\.50/, 'eye toggle state persists into sheet');
    assert.match(txSheetText, /COFFEE ROASTERS #104/, 'raw bank wording shown in sheet');
    await run(() => [...document.querySelectorAll('.ph-sheet button')].find((b) => b.innerText.includes('Ask an agent about this purchase')).click());
    await wait(() => window.agentDrafts.length === 1, 'opt-in agent draft recorded');
    assert.match(await run(() => window.agentDrafts[0].draft), /Coffee Roasters for \$16\.50/);

    // Switch to Accounts tab
    await run(() => [...document.querySelectorAll('.ph-fin-tabs [role="radio"]')].find((b) => b.textContent === 'Accounts').click());
    await wait(() => document.body.innerText.includes('Credit cards') && document.body.innerText.includes('Travel Card ••4242'), 'Accounts tab rendered');
    assert.match(await run(() => document.body.innerText), /Credit cards · \$535\.75 owed/);

    // In-app sheet (BankSignInPlugin) via Link a bank sheet: asks for in-app return, checks once, no Safari card
    await run(() => {
      window.events.length = 0;
      window.sheetImpl = async (url) => { window.events.push({ kind: 'sheet', url }); return 'completed'; };
      document.querySelector('[aria-label="Link a bank"]').click();
    });
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Sign in on this iPhone'), 'Link a bank sheet open');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.includes('Sign in on this iPhone')).click());
    await wait(() => document.body.innerText.includes('Bank sign-in closed before a bank was linked.'), 'sheet exit without a bank reported');
    assert.deepEqual(
      await run(() => window.events.filter((e) => ['linkBegin', 'sheet', 'linkComplete'].includes(e.kind))),
      [
        { kind: 'linkBegin', hostBrowser: false, inAppReturn: true },
        { kind: 'sheet', url: 'https://secure.plaid.com/link/hosted-test-session' },
        { kind: 'linkComplete', linkToken: 'link-hosted-token-xyz' },
      ],
    );
    assert.equal(await run(() => !!document.querySelector('a.ph-fin-safari-link')), false, 'no Safari waiting card for the sheet');

    // Dismissing the sheet checks silently: no notice
    await run(() => {
      window.events.length = 0;
      window.sheetImpl = async () => 'cancelled';
      document.querySelector('[aria-label="Link a bank"]').click();
    });
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Sign in on this iPhone'), 'Link sheet open for cancel test');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.includes('Sign in on this iPhone')).click());
    await wait(() => window.events.some((e) => e.kind === 'linkComplete'), 'cancelled sheet still checked once');
    await wait(() => !document.body.innerText.includes('Bank sign-in closed before'), 'cancel shows no notice');
    await run(() => { window.sheetImpl = null; window.events.length = 0; });

    // Hosted Link fallback renders explicit <a href> tap-to-open Safari link in pending card
    await run(() => {
      window.open = () => null; // Simulate iOS WKWebView blocking async window.open
      document.querySelector('[aria-label="Link a bank"]').click();
    });
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Sign in on this iPhone'), 'Link sheet open for Safari fallback');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.includes('Sign in on this iPhone')).click());
    await wait(() => document.querySelector('a.ph-fin-safari-link'), 'Safari tap-to-open fallback link rendered');
    const safariHref = await run(() => document.querySelector('a.ph-fin-safari-link')?.getAttribute('href'));
    assert.equal(safariHref, 'https://secure.plaid.com/link/hosted-test-session');
    assert.deepEqual(await run(() => window.events.find((e) => e.kind === 'linkBegin')), { kind: 'linkBegin', hostBrowser: false, inAppReturn: false }, 'no sheet: plain Safari Hosted Link');
    await run(() => [...document.querySelectorAll('.ph-card button')].find((b) => b.textContent === 'Cancel').click());
    await wait(() => !document.querySelector('a.ph-fin-safari-link'), 'pending Hosted Link dismissed');

    // Linking a 2nd bank on Mac keeps waiting banner visible, then groups Cash + Loans with owed label
    await run(() => document.querySelector('[aria-label="Link a bank"]').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Open sign-in on MacBook Pro'), 'Link sheet open for Mac browser');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.includes('Open sign-in on MacBook Pro')).click());
    await wait(() => document.body.innerText.includes('Complete bank sign-in in the browser window opened on MacBook Pro'), 'Mac browser waiting banner visible with 1 bank already linked');
    assert.equal(
      await run(() => document.body.innerText.includes('Bank linked and synced.')),
      false,
      'must not prematurely report Bank linked and synced while waiting for 2nd bank',
    );
    await run(() => window.simulateMacBankLinked());
    await wait(() => document.body.innerText.includes('Bank linked and synced.') && document.body.innerText.includes('Auto Loan ••7731'), '2nd bank linked clears waiting banner and updates grouped accounts');
    const groupedAccountsText = await run(() => document.body.innerText);
    assert.match(groupedAccountsText, /Cash · \$3,204\.18/);
    assert.match(groupedAccountsText, /Loans · \$18,420\.66 owed/);

    // Unlink Chase via its Account sheet (Unlink now lives inside each account's sheet)
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Auto Loan ••7731')).click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Unlink Chase…'), 'Chase account sheet open');
    assert.match(await run(() => document.querySelector('.ph-sheet').innerText), /\$18,420\.66 owed/, 'Loan sheet marks balance as owed');
    await run(() => document.querySelector('.ph-sheet .ph-fin-danger').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Unlink Chase?'), 'unlink Chase confirmation sheet');
    await run(() => document.querySelector('.ph-sheet .ph-fin-danger').click());
    await wait(() => !document.body.innerText.includes('Auto Loan ••7731'), 'Chase unlinked');

    // Open Travel Card account sheet: verify Recent purchases and Unlink Trial slot warning
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Travel Card ••4242')).click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Coffee Roasters'), 'account sheet shows recent purchases');
    await run(() => document.querySelector('.ph-sheet .ph-fin-danger').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Unlink Example Bank?'), 'unlink Example Bank confirmation sheet');
    const unlinkText = await run(() => document.querySelector('.ph-sheet').innerText);
    assert.match(unlinkText, /You won’t get this Trial slot back/);
    assert.match(unlinkText, /another of your 10 slots/);
    await run(() => document.querySelector('.ph-sheet .ph-fin-danger').click());
    await wait(() => window.events.some((e) => e.kind === 'unlink' && e.itemId === 'item-1'), 'item unlinked');
    await wait(() => document.body.innerText.includes('No banks linked yet'), 'transitioned to empty linked state with monotonic slot counter');
    assert.match(await run(() => document.body.innerText), /2 of 10 Trial slots used in Deck/);

    // Verify stalled financeKeysSave shows Keychain approval hint and recovers cleanly via timeout instead of wedging busy
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Replace Plaid keys')).click());
    await wait(() => document.querySelector('#ph-plaid-cid'), 'Update Plaid keys form');
    await run(() => {
      const setNative = (el, val) => {
        const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set;
        setter.call(el, val);
        el.dispatchEvent(new Event('input', { bubbles: true }));
      };
      setNative(document.querySelector('#ph-plaid-cid'), 'stall-keychain');
      setNative(document.querySelector('#ph-plaid-sec'), 'prod-secret-123456');
      document.querySelector('form.ph-fin-form button[type="submit"]').click();
    });
    await wait(() => document.body.innerText.includes('Waiting on MacBook Pro'), 'slow Keychain approval hint appears');
    await wait(
      () =>
        document.body.innerText.includes('took too long to respond') &&
        !document.querySelector('form.ph-fin-form button[type="submit"]').disabled,
      'stalled financeKeysSave times out cleanly and re-enables Test and save',
    );
  } finally {
    win.destroy();
  }
}

test('PhoneMore, PhoneUsage, and PhoneFinance UI flows enforce privacy masking, attached resets, and Trial slot warnings', { timeout: 120000 }, async () => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'apex-phone-usage-finance-'));
  const server = await createServer({
    configFile: false,
    cacheDir: path.join(temp, 'cache'),
    server: { host: '127.0.0.1', port: 0 },
    logLevel: 'error',
    plugins: [{
      name: 'usage-finance-fixture',
      configureServer(s) {
        s.middlewares.use('/__usage_finance', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await s.transformIndexHtml('/__usage_finance', uiFixture));
        });
      },
    }],
  });
  try {
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__usage_finance`;
    const main = path.join(temp, 'main.cjs');
    await writeFile(
      main,
      `(${uiScenario.toString()})(${JSON.stringify(url)}).then(() => require('electron').app.exit(0), error => { console.error(error); require('electron').app.exit(1); });`,
    );
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 45000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await rm(temp, { recursive: true, force: true });
  }
});
