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
import { bankInitials, financeTxAvatarKind, institutionLogoDataUrl, merchantInitials, merchantLogoUrl } from '../src/financeMerchant.ts';
import { completeInAppBankLink } from '../src/financeLink.ts';
import { FINANCE_SHOW_BALANCES_KEY, loadFinanceShowBalances, saveFinanceShowBalances } from '../src/phone/financePrivacy.ts';

test('completeInAppBankLink retries Plaid lag and transient reconnect errors on both completed and cancelled outcomes', async () => {
  const snap = { configured: true, items: [] };
  const slept = [];
  const sleep = async (ms) => { slept.push(ms); };

  // Completed outcome: attempt 1 throws (WebSocket waking up), attempt 2 lags (completed=false), attempt 3 succeeds.
  let calls = 0;
  const recovered = await completeInAppBankLink({
    complete: async () => {
      calls += 1;
      if (calls === 1) throw new Error('socket closed');
      if (calls === 2) return { completed: false, snapshot: snap };
      return { completed: true, snapshot: snap };
    },
    linkToken: 'lt-chase',
    outcome: 'completed',
    delaysMs: [0, 10, 20, 30],
    sleep,
  });
  assert.equal(calls, 3);
  assert.deepEqual(slept, [10, 20]);
  assert.equal(recovered.reply?.completed, true);
  assert.equal(recovered.lastError, null);

  // Cancelled outcome (e.g. Chase App-to-App OAuth finished in Safari while sheet was dismissed):
  // still retries and succeeds on attempt 2.
  let cancelCalls = 0;
  const cancelRecovered = await completeInAppBankLink({
    complete: async () => {
      cancelCalls += 1;
      if (cancelCalls === 1) throw new Error('reconnecting');
      return { completed: true, snapshot: snap };
    },
    linkToken: 'lt-chase-2',
    outcome: 'cancelled',
    delaysMs: [0, 15],
    sleep: async () => {},
  });
  assert.equal(cancelCalls, 2);
  assert.equal(cancelRecovered.reply?.completed, true);
  assert.equal(cancelRecovered.lastError, null);

  // Unmounted / stopped early does not keep polling.
  let stopCalls = 0;
  const stopped = await completeInAppBankLink({
    complete: async () => {
      stopCalls += 1;
      return { completed: false, snapshot: snap };
    },
    linkToken: 'lt-stop',
    outcome: 'completed',
    delaysMs: [0, 10, 20],
    sleep: async () => {},
    shouldStop: () => stopCalls >= 1,
  });
  assert.equal(stopCalls, 1);
  assert.equal(stopped.reply?.completed, false);

  // Stalled 28s RPC timeout stops retrying once maxTotalMs is exceeded instead of stacking 5×28s.
  let clock = 1_000;
  let timeoutCalls = 0;
  const timeoutSlept = [];
  const budgeted = await completeInAppBankLink({
    complete: async () => {
      timeoutCalls += 1;
      clock += 28_000;
      throw new Error('this Mac took too long to respond');
    },
    linkToken: 'lt-timeout',
    outcome: 'completed',
    delaysMs: [0, 1_000, 2_000, 3_000, 4_000],
    maxTotalMs: 25_000,
    now: () => clock,
    sleep: async (ms) => {
      timeoutSlept.push(ms);
      clock += ms;
    },
  });
  assert.equal(timeoutCalls, 1);
  assert.deepEqual(timeoutSlept, []);
  assert.match(String(budgeted.lastError), /took too long/);
});

test('finance balance visibility defaults hidden, never writes on load, and remembers explicit choices', () => {
  const store = new Map();
  let writes = 0;
  const storage = {
    getItem: (key) => (store.has(key) ? store.get(key) : null),
    setItem: (key, value) => { writes += 1; store.set(key, String(value)); },
  };
  assert.equal(loadFinanceShowBalances(storage), false);
  assert.equal(writes, 0, 'loading default preference never writes to storage');

  assert.equal(saveFinanceShowBalances(storage, true), true);
  assert.equal(store.get(FINANCE_SHOW_BALANCES_KEY), 'shown');
  assert.equal(loadFinanceShowBalances(storage), true);

  assert.equal(saveFinanceShowBalances(storage, false), true);
  assert.equal(store.get(FINANCE_SHOW_BALANCES_KEY), 'hidden');
  assert.equal(loadFinanceShowBalances(storage), false);

  for (const unexpected of ['', 'true', '1', 'SHOWN', 'yes']) {
    store.set(FINANCE_SHOW_BALANCES_KEY, unexpected);
    assert.equal(loadFinanceShowBalances(storage), false, `unexpected value ${JSON.stringify(unexpected)} stays hidden`);
  }

  assert.equal(loadFinanceShowBalances(null), false);
  assert.equal(loadFinanceShowBalances(undefined), false);
  assert.equal(saveFinanceShowBalances(null, true), false);
  assert.equal(loadFinanceShowBalances({ getItem() { throw new Error('blocked'); } }), false);
  assert.equal(saveFinanceShowBalances({ setItem() { throw new Error('quota'); } }, true), false);
});

test('merchant marks: initials, safe logo addresses, and fixed icons for money movement', () => {
  assert.equal(merchantInitials('Coffee Roasters'), 'CR');
  assert.equal(merchantInitials('COFFEE ROASTERS #104 SEATTLE'), 'CR');
  assert.equal(merchantInitials('  7-Eleven  '), '7');
  assert.equal(merchantInitials('# - trader joe’s'), 'TJ');
  assert.equal(merchantInitials('émile & co'), 'ÉC');
  assert.equal(merchantInitials('*** ###'), '');
  assert.equal(merchantInitials(null), '');

  assert.equal(merchantLogoUrl('https://plaid-merchant-logos.plaid.com/starbucks_956.png'), 'https://plaid-merchant-logos.plaid.com/starbucks_956.png');
  for (const bad of [null, undefined, '', 'not a url', 'https://other.example/shop.png', 'http://plaid-merchant-logos.plaid.com/a.png', 'data:image/png;base64,AAAA', 'javascript:alert(1)', 'file:///etc/hosts', 'https://user:pass@logos.example/a.png']) {
    assert.equal(merchantLogoUrl(bad), null, String(bad));
  }

  assert.equal(financeTxAvatarKind({ category: 'Food and drink' }), 'merchant');
  assert.equal(financeTxAvatarKind({ category: 'Transfer in' }), 'transfer');
  assert.equal(financeTxAvatarKind({ category: 'Transfer out' }), 'transfer');
  assert.equal(financeTxAvatarKind({ category: 'Loan payments' }, 'loan'), 'merchant');
  assert.equal(financeTxAvatarKind({ category: 'Loan payments' }, 'credit'), 'card-payment');
});

test('bank marks: two-letter initials floor and strict PNG data URL validation', () => {
  assert.equal(bankInitials('Chase'), 'CH');
  assert.equal(bankInitials('SoFi'), 'SO');
  assert.equal(bankInitials('Example Bank'), 'EB');
  assert.equal(bankInitials('Wells Fargo'), 'WF');
  assert.equal(bankInitials('  7-Eleven  '), '7E');
  assert.equal(bankInitials('émile'), 'ÉM');
  assert.equal(bankInitials('A'), 'A');
  assert.equal(bankInitials('*** ###'), '');
  assert.equal(bankInitials(null), '');

  const tinyPng = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=';
  assert.equal(institutionLogoDataUrl(tinyPng), tinyPng);

  const atLimit = 'data:image/png;base64,iVBORw0KGgo' + 'A'.repeat(65536 - 11);
  assert.equal(institutionLogoDataUrl(atLimit), atLimit);
  const overLimit = atLimit + 'A';
  assert.equal(institutionLogoDataUrl(overLimit), null);

  for (const bad of [
    null,
    undefined,
    '',
    ` ${tinyPng}`,
    `${tinyPng}\n`,
    tinyPng.slice(0, 40) + '\n' + tinyPng.slice(40),
    'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=',
    'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQg=',
    'data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==',
    'data:image/png;base64,iVBORw0KGgoAAAA',
    'https://plaid-merchant-logos.plaid.com/bank.png',
    'javascript:alert(1)',
  ]) {
    assert.equal(institutionLogoDataUrl(bad), null, String(bad));
  }
});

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
  import { loadFinanceShowBalances, saveFinanceShowBalances } from '/src/phone/financePrivacy.ts';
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

  // A fixed "today" (Dec 9, 2026) so the month in progress and its pace do not move with the real clock.
  const FIN_NOW = new Date(2026, 11, 9, 12).getTime();
  const netWorthHistory = Array.from({ length: 40 }, (_, i) => {
    const date = new Date(Date.UTC(2026, 11, 9 - (39 - i))).toISOString().slice(0, 10);
    return { date, netWorth: i === 39 ? -535.75 : i === 38 ? -500 : -900 + i * 10, estimated: date < '2026-12-01' };
  });
  let financeState = {
    netWorthHistory,
    configured: true,
    keySource: 'saved',
    clientIdHint: '••••899a',
    lifetimeSlotsUsed: 1,
    trialSlotLimit: 10,
    lastSyncedAt: FIN_NOW - 240000,
    spendFromDate: '2026-12-01',
    spendToDate: '2026-12-05',
    items: [{ itemId: 'item-1', institutionId: 'ins_1', institutionName: 'Example Bank', logo: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', linkedAt: FIN_NOW - 86400000, lastSyncedAt: FIN_NOW - 240000 }],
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
      { month: '2026-11', total: 142.00, categories: [{ category: 'Groceries', amount: 100.00, count: 1 }, { category: 'Entertainment', amount: 42.00, count: 1 }] },
    ],
    transactions: [
      { transactionId: 'tx-1', itemId: 'item-1', accountId: 'acc-1', name: 'COFFEE ROASTERS #104', merchantName: 'Coffee Roasters', logoUrl: 'https://plaid-merchant-logos.plaid.com/coffee.svg', amount: 16.50, currency: 'USD', date: '2026-12-05', pending: false, category: 'Food and drink' },
      { transactionId: 'tx-2', itemId: 'item-1', accountId: 'acc-2', name: 'City Clinic', merchantName: 'City Clinic', logoUrl: 'https://plaid-merchant-logos.plaid.com/gone.svg', amount: 210.00, currency: 'USD', date: '2026-12-04', pending: false, category: 'Medical' },
      { transactionId: 'tx-3', itemId: 'item-1', accountId: 'acc-1', name: 'Hardware Depot refund', merchantName: 'Hardware Depot refund', amount: -18.61, currency: 'USD', date: '2026-12-03', pending: false, category: 'Shopping' },
      { transactionId: 'tx-move', itemId: 'item-1', accountId: 'acc-2', name: 'Transfer to savings', logoUrl: 'https://plaid-merchant-logos.plaid.com/coffee.svg', amount: 300.00, currency: 'USD', date: '2026-12-02', pending: false, category: 'Transfer out' },
      { transactionId: 'tx-nov-film', itemId: 'item-1', accountId: 'acc-1', name: 'Film Club', logoUrl: 'https://other.example/film.svg', amount: 42.00, currency: 'USD', date: '2026-11-20', pending: false, category: 'Entertainment' },
      { transactionId: 'tx-nov-market', itemId: 'item-1', accountId: 'acc-2', name: 'Corner Market', amount: 100.00, currency: 'USD', date: '2026-11-03', pending: false, category: 'Groceries' },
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
        // Passes the PNG data-URL header regex but has zeroed/corrupt IHDR+CRC so the browser fires onError.
        { itemId: 'item-2', institutionId: 'ins_2', institutionName: 'Chase', logo: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA', linkedAt: Date.now(), lastSyncedAt: Date.now() },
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
        if (typeof window.linkCompleteImpl === 'function') {
          return await window.linkCompleteImpl(linkToken, financeState);
        }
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
    const [showBalances, setShowBalances] = useState(() => loadFinanceShowBalances(localStorage));
    // Same as PhoneApp: the app owns the Finance page so the top bar can say "Back to Finance".
    const [financePage, setFinancePage] = useState('home');
    const onChartPage = screen === 'finance' && financePage !== 'home';
    const [mountRaceCard, setMountRaceCard] = useState(true);
    window.triggerUnmountRace = () => {
      setMountRaceCard(false);
      setTimeout(() => resolveDelayedSub && resolveDelayedSub(), 20);
    };
    window.go = (next) => { if (next !== 'finance') { setFinancePage('home'); } setScreen(next); };
    const toggleBalances = () => {
      const next = !showBalances;
      setShowBalances(next);
      saveFinanceShowBalances(localStorage, next);
    };
    return React.createElement('div', { className: 'ph-app' },
      React.createElement('div', { className: 'phone-frame' },
        mountRaceCard && React.createElement('div', { hidden: true }, React.createElement(PlaidSettingsCard, { backend: raceBackend, highlight: false })),
        screen !== 'more' && React.createElement('header', { className: 'ph-head' },
          onChartPage
            ? React.createElement('button', { type: 'button', className: 'ph-back', onClick: () => setFinancePage('home') }, '‹ Finance')
            : React.createElement('button', { type: 'button', className: 'ph-back', onClick: () => window.go('more') }, '‹ More'),
          React.createElement('h1', { className: 'ph-head-title' }, onChartPage ? (financePage === 'net-worth' ? 'Net worth' : 'Spending') : screen === 'finance' ? 'Finance' : 'Usage'),
          screen === 'finance' && React.createElement('button', {
            type: 'button',
            className: 'ph-icon ph-fin-toggle',
            'aria-pressed': showBalances,
            'aria-label': showBalances ? 'Hide balances' : 'Show balances',
            onClick: toggleBalances,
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
              page: financePage,
              onPageChange: setFinancePage,
              nowMs: FIN_NOW,
              slowHintMs: 40,
              rpcTimeoutMs: 180,
              linkPollDelaysMs: { completed: [0, 10, 10], cancelled: [0, 10] },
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
  // Merchant logos never leave this machine in the test: one address answers with a picture, the rest are missing.
  const imageRequests = new Set();
  win.webContents.session.protocol.handle('https', (request) => {
    imageRequests.add(request.url);
    return request.url === 'https://plaid-merchant-logos.plaid.com/coffee.svg'
      ? new Response('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#0a7"/></svg>', { headers: { 'content-type': 'image/svg+xml' } })
      : new Response('', { status: 404 });
  });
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
    await wait(() => document.querySelector('.ph-fin-tabs') && document.querySelector('[data-fin-card="spending"]'), 'Finance Overview screen');
    const tab = async (name) => {
      await win.webContents.executeJavaScript(`[...document.querySelectorAll('.ph-fin-tabs [role="radio"]')].find((b) => b.textContent === ${JSON.stringify(name)}).click()`);
      await win.webContents.executeJavaScript(`new Promise((r) => requestAnimationFrame(() => r(true)))`);
    };
    const card = (name) => win.webContents.executeJavaScript(`document.querySelector('[data-fin-card="${name}"]').click()`);
    const slider = () => run(() => {
      const plot = document.querySelector('.ph-fin-plot');
      return { now: Number(plot.getAttribute('aria-valuenow')), max: Number(plot.getAttribute('aria-valuemax')), text: plot.getAttribute('aria-valuetext') };
    });
    const key = (name) => win.webContents.executeJavaScript(`document.querySelector('.ph-fin-plot').dispatchEvent(new KeyboardEvent('keydown', { key: ${JSON.stringify(name)}, bubbles: true }))`);

    // Overview is two cards and nothing else: no chart, no category list, no purchases.
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-total-card').length), 2, 'Overview shows exactly two cards');
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-body svg.ph-fin-series, .ph-fin-plot, .ph-fin-cat, .ph-fin-tx').length), 0, 'no chart, categories or purchases on Overview');
    const maskedBody = await run(() => document.body.innerText);
    assert.equal(maskedBody.includes('$'), false, 'zero dollar amounts exposed before tapping eye toggle');
    assert.ok(maskedBody.includes('••••'), 'amounts masked as •••• by default');
    assert.ok(maskedBody.includes('Synced 4m ago · 1 bank'), 'synced line shown');
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-in').length), 0, 'masked mode does not leak green money-in color');

    // Both chart pages keep every dollar amount hidden while balances are hidden.
    await card('net-worth');
    await wait(() => document.querySelector('[data-fin-page="net-worth"]'), 'Net worth page (masked)');
    assert.equal(await run(() => document.body.innerText.includes('$')), false, 'masked Net worth page shows no dollar amount');
    assert.equal((await slider()).text.includes('$'), false, 'masked Net worth chart reads out no amount');
    await run(() => document.querySelector('.ph-back').click());
    await wait(() => document.querySelector('.ph-fin-tabs'), 'back to Finance from masked Net worth');
    await card('spending');
    await wait(() => document.querySelector('[data-fin-page="spending"]'), 'Spending page (masked)');
    assert.equal(await run(() => document.body.innerText.includes('$')), false, 'masked Spending page shows no dollar amount');
    assert.equal((await slider()).text.includes('$'), false, 'masked Spending chart reads out no amount');
    await run(() => document.querySelector('.ph-back').click());
    await wait(() => document.querySelector('.ph-fin-tabs'), 'back to Finance from masked Spending');

    // Open a refund's detail sheet while balances are hidden: must not leak "received" or money-in color
    await tab('Transactions');
    await wait(() => document.body.innerText.includes('Hardware Depot refund'), 'Transactions tab');

    // Each row leads with a round mark: the merchant's logo, initials when there is none or it fails,
    // and a fixed icon for a transfer whatever logo the bank attached.
    const marks = () => Object.fromEntries([...document.querySelectorAll('.ph-fin-tx')].map((row) => {
      const mark = row.firstElementChild;
      const box = mark.getBoundingClientRect();
      return [row.querySelector('strong').textContent, {
        kind: mark.dataset.kind,
        isMark: mark.classList.contains('ph-fin-logo') && row.querySelectorAll('.ph-fin-logo').length === 1,
        hidden: mark.getAttribute('aria-hidden'),
        text: mark.textContent,
        img: mark.querySelector('img') ? [mark.querySelector('img').alt, mark.querySelector('img').naturalWidth > 0] : null,
        icon: Boolean(mark.querySelector('svg')),
        box: [Math.round(box.left), Math.round(box.width), Math.round(box.height)],
        amountRight: Math.round(row.querySelector('.ph-fin-amt').getBoundingClientRect().right),
        rowRight: Math.round(row.getBoundingClientRect().right),
        // What a screen reader says: everything in the row except what is hidden from it.
        name: (() => { const copy = row.cloneNode(true); copy.querySelectorAll('[aria-hidden="true"]').forEach((n) => n.remove()); return copy.textContent; })(),
      }];
    }));
    await wait(() => {
      const kind = (name) => [...document.querySelectorAll('.ph-fin-tx')].find((row) => row.querySelector('strong').textContent === name)?.firstElementChild.dataset.kind;
      return kind('Coffee Roasters') === 'logo' && kind('City Clinic') === 'initials' && !document.querySelector('.ph-fin-tx img[src$="gone.svg"]');
    }, 'logo loaded and the missing one fell back');
    assert.ok(imageRequests.has('https://plaid-merchant-logos.plaid.com/coffee.svg'));
    const decMarks = await run(marks);
    assert.deepEqual(Object.keys(decMarks), ['Coffee Roasters', 'City Clinic', 'Hardware Depot refund', 'Transfer to savings']);
    for (const [name, mark] of Object.entries(decMarks)) {
      assert.equal(mark.isMark, true, `${name} leads with exactly one mark`);
      assert.equal(mark.hidden, 'true', `${name}'s mark is hidden from screen readers`);
      assert.deepEqual(mark.box, decMarks['Coffee Roasters'].box, `${name}'s mark is the same size on the same left edge`);
      assert.equal(mark.amountRight, mark.rowRight - 20, `${name}'s amount still ends at the right edge`);
      assert.ok(mark.name.startsWith(name), `${name}'s row still reads its name first: ${mark.name}`);
    }
    assert.deepEqual(decMarks['Coffee Roasters'].box.slice(1), [36, 36]);
    assert.deepEqual([decMarks['Coffee Roasters'].kind, decMarks['Coffee Roasters'].text, decMarks['Coffee Roasters'].img], ['logo', '', ['', true]], 'a loaded logo replaces the initials and has no alt text');
    assert.deepEqual([decMarks['City Clinic'].kind, decMarks['City Clinic'].text, decMarks['City Clinic'].img], ['initials', 'CC', null], 'a logo that fails to load becomes initials');
    assert.deepEqual([decMarks['Hardware Depot refund'].kind, decMarks['Hardware Depot refund'].text, decMarks['Hardware Depot refund'].img], ['initials', 'HD', null], 'no logo means initials');
    assert.deepEqual([decMarks['Transfer to savings'].kind, decMarks['Transfer to savings'].icon, decMarks['Transfer to savings'].img], ['transfer', true, null], 'a transfer shows its own icon, never a logo');
    assert.equal(decMarks['Coffee Roasters'].name.includes('$'), false, 'marks do not change masking');

    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Hardware Depot refund')).click());
    await wait(() => document.querySelector('.ph-sheet'), 'refund sheet in masked mode');
    assert.deepEqual(
      await run(() => { const m = document.querySelector('.ph-sheet .ph-fin-big .ph-fin-logo'); return [m.dataset.kind, m.textContent, m.getAttribute('aria-hidden'), Math.round(m.getBoundingClientRect().width)]; }),
      ['initials', 'HD', 'true', 44],
      'the detail sheet carries the same mark, larger',
    );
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
    await wait(() => document.querySelector('.ph-fin-in')?.innerText.includes('+$18.61'), 'refund shown in green with +');
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Hardware Depot refund')).click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('+$18.61'), 'refund sheet in revealed mode');
    assert.match(await run(() => document.querySelector('.ph-sheet').innerText), /\+\$18\.61 received/, 'refund sheet shows "received" once balances are revealed');
    await run(() => document.querySelector('.ph-sheet [aria-label="Close"]').click());
    await wait(() => !document.querySelector('.ph-sheet'), 'revealed refund sheet closed');

    // Overview cards, revealed: net worth with its split, spending with its pace against last month.
    await tab('Overview');
    await wait(() => document.querySelector('[data-fin-card="net-worth"]')?.innerText.includes('$535.75'), 'Overview amounts revealed');
    // Leaving Finance and returning remembers the revealed eye state.
    await run(() => document.querySelector('.ph-back').click());
    await wait(() => document.querySelectorAll('.ph-more-tile').length === 7, 'back to More after revealing balances');
    await run(() => [...document.querySelectorAll('.ph-more-tile')].find((t) => t.querySelector('strong').textContent === 'Finance').click());
    await wait(() => document.querySelector('[data-fin-card="net-worth"]')?.innerText.includes('$535.75'), 're-entering Finance keeps balances revealed');
    const worthCard = await run(() => document.querySelector('[data-fin-card="net-worth"]').innerText.replace(/\s+/g, ' '));
    assert.match(worthCard, /Net worth -\$535\.75 −\$35\.75 \(−7\.15%\) since yesterday Cash \$0\.00 Owed −\$535\.75/);
    const spendCard = await run(() => document.querySelector('[data-fin-card="spending"]').innerText.replace(/\s+/g, ' '));
    assert.match(spendCard, /Spending in December \$226\.50 126\.5% more than this time last month Nov 9 · \$100\.00 160% of November’s \$142\.00 22 days left/);
    assert.deepEqual(
      await run(() => [document.querySelector('.ph-fin-pace-fill').style.width, document.querySelector('.ph-fin-pace-tick').style.left.slice(0, 5)]),
      ['100%', '70.42'],
      'pace fill is capped at the whole track; the tick sits at last month on the same day',
    );

    // Net worth card opens a full page: Back says Finance, the Overview tabs are gone.
    await card('net-worth');
    await wait(() => document.querySelector('[data-fin-page="net-worth"]'), 'Net worth page');
    assert.deepEqual(
      await run(() => [document.querySelector('.ph-back').textContent, document.querySelector('.ph-head-title').textContent, Boolean(document.querySelector('.ph-fin-tabs')), Boolean(document.querySelector('.ph-sheet'))]),
      ['‹ Finance', 'Net worth', false, false],
      'Net worth is a page of its own, not a sheet over Overview',
    );
    const worthPage = await run(() => document.body.innerText.replace(/\s+/g, ' '));
    assert.match(worthPage, /As of Dec 9 · USD -\$535\.75 −\$35\.75 \(−7\.15%\) since yesterday/);
    assert.match(worthPage, /Dec 9 · Recorded -\$535\.75/);
    assert.match(worthPage, /Recorded daily since Dec 1 Estimated from your transactions/);
    assert.match(worthPage, /Breakdown · Dec 9 Debt −\$535\.75 Travel Card ••4242 −\$410\.25 Dining Card ••8899 −\$125\.50/);
    assert.deepEqual(
      await run(() => [...document.querySelectorAll('.ph-fin-ranges button')].map((b) => [b.textContent, b.getAttribute('aria-pressed'), b.disabled])),
      [['1W', 'false', false], ['1M', 'true', false], ['3M', 'false', false], ['MAX', 'false', true]],
      '40 days of history: MAX would repeat 3M, so it is not offered',
    );
    assert.deepEqual(await slider(), { now: 30, max: 30, text: 'Dec 9, -$535.75, recorded' });
    const pathLengths = () => run(() => ['.ph-fin-plot .ph-fin-line-estimated', '.ph-fin-plot .ph-fin-line-recorded'].map((q) => (document.querySelector(q).getAttribute('d').match(/M/g) || []).length));
    assert.deepEqual(await pathLengths(), [22, 8], '1 month: 22 dashed day-to-day stretches up to Dec 1, then 8 solid ones');
    // The dashed line ends on the first recorded day (Dec 1, day 22 of 30) and the solid line starts there.
    const seam = await run(() => {
      const d = (q) => document.querySelector(q).getAttribute('d');
      const plot = document.querySelector('.ph-fin-plot svg').viewBox.baseVal.width;
      const [dashEnd] = d('.ph-fin-plot .ph-fin-line-estimated').match(/L[\d.-]+ [\d.-]+$/);
      const [solidStart] = d('.ph-fin-plot .ph-fin-line-recorded').match(/^M[\d.-]+ [\d.-]+/);
      const [solidEnd] = d('.ph-fin-plot .ph-fin-line-recorded').match(/L[\d.-]+ [\d.-]+$/);
      const first = Number(d('.ph-fin-plot .ph-fin-line-estimated').match(/^M([\d.-]+)/)[1]);
      const x = (text) => Number(text.slice(1).split(' ')[0]);
      return { joined: dashEnd.slice(1) === solidStart.slice(1), share: (x(solidStart) - first) / (x(solidEnd) - first), plot };
    });
    assert.equal(seam.joined, true, 'dashed and solid lines meet at one point, no gap');
    assert.ok(Math.abs(seam.share - 22 / 30) < 0.002, `solid line starts on Dec 1, the day the legend names (${seam.share})`);
    assert.deepEqual(
      await run(() => [...document.querySelectorAll('.ph-fin-ranges button')].map((b) => b.getAttribute('aria-label'))),
      ['1 week', '1 month', '3 months', 'All history, not enough history yet'],
      'a greyed-out range says why',
    );
    assert.match(worthPage, /Longer ranges unlock as more days of history build up\./);
    await key('Home');
    assert.deepEqual(await slider(), { now: 0, max: 30, text: 'Nov 9, -$810.00, estimated' });
    assert.equal(await run(() => document.querySelector('.ph-fin-point').hasAttribute('data-estimated')), true, 'marker turns grey on an estimated day');
    await key('ArrowLeft');
    assert.equal((await slider()).now, 0, 'cannot step before the first day shown');
    // Drag: a press three quarters of the way across lands on the matching day.
    await run(() => {
      const plot = document.querySelector('.ph-fin-plot');
      const rect = plot.getBoundingClientRect();
      const at = (type, share) => plot.dispatchEvent(new PointerEvent(type, { pointerId: 7, button: 0, clientX: rect.left + rect.width * share, clientY: rect.top + 20, bubbles: true }));
      at('pointerdown', 0.25);
      at('pointermove', 0.75);
      at('pointerup', 0.75);
    });
    const dragged = await slider();
    assert.ok(dragged.now >= 22 && dragged.now <= 23, `drag to three quarters selects day ${dragged.now} of 30`);
    await run(() => [...document.querySelectorAll('.ph-fin-ranges button')].find((b) => b.textContent === '1W').click());
    await wait(() => document.querySelector('.ph-fin-plot').getAttribute('aria-valuemax') === '7', '1 week range');
    assert.deepEqual(await pathLengths(), [0, 7], '1 week is all recorded days: no dashed line');
    assert.equal(await run(() => document.body.innerText.includes('Estimated from your transactions')), false, 'no estimate legend when nothing shown is estimated');
    assert.equal(await run(() => document.querySelector('.ph-fin-xaxis-ends').innerText.replace(/\s+/g, ' ')), 'Dec 2 Dec 9');
    await run(() => [...document.querySelectorAll('.ph-fin-ranges button')].find((b) => b.textContent === '3M').click());
    await wait(() => document.querySelector('.ph-fin-plot').getAttribute('aria-valuemax') === '39', '3 month range shows all 40 days');
    await run(() => document.querySelector('.ph-back').click());
    await wait(() => document.querySelector('.ph-fin-tabs') && document.querySelector('.ph-head-title').textContent === 'Finance', 'Back returns to Finance Overview');

    // Spending card opens the Spending page: December so far against all of November.
    await card('spending');
    await wait(() => document.querySelector('[data-fin-page="spending"]'), 'Spending page');
    assert.deepEqual(
      await run(() => [document.querySelector('.ph-back').textContent, document.querySelector('.ph-head-title').textContent, Boolean(document.querySelector('.ph-fin-tabs'))]),
      ['‹ Finance', 'Spending', false],
    );
    const spendPage = await run(() => document.body.innerText.replace(/\s+/g, ' '));
    assert.match(spendPage, /December 2026 \$226\.50 spent so far \$126\.50 more than Nov 1–9 \(\+126\.5%\)/);
    assert.match(spendPage, /Dec 9 \$226\.50 Nov 9 \$100\.00/);
    assert.equal(spendPage.includes('Film Club'), false, 'no purchase list on the Spending page');
    assert.equal(await run(() => document.querySelector('[aria-label="Next month"]').disabled), true, 'cannot step past the newest month');
    assert.deepEqual(await slider(), { now: 9, max: 31, text: 'Day 9. Dec 9: $226.50. Nov 9: $100.00.' });
    assert.deepEqual(
      await run(() => ['.ph-fin-plot .ph-fin-line-current', '.ph-fin-plot .ph-fin-line-previous'].map((q) => document.querySelector(q).getAttribute('points').split(' ').length)),
      [9, 30],
      'December is drawn through today, November for the whole month',
    );
    assert.equal(await run(() => document.querySelector('.ph-fin-today-tag')?.textContent), 'Today');
    await key('ArrowRight');
    assert.deepEqual(await slider(), { now: 10, max: 31, text: 'Day 10. Dec 10: no data yet. Nov 10: $100.00.' });
    assert.match(await run(() => document.querySelector('.ph-fin-readout-pair').innerText.replace(/\s+/g, ' ')), /Dec 10 No data yet Nov 10 \$100\.00/);
    await key('End');
    assert.deepEqual(await slider(), { now: 31, max: 31, text: 'Day 31. Dec 31: no data yet. Nov 30: $142.00.' });
    await key('Home');
    await key('PageUp');
    assert.deepEqual(await slider(), { now: 8, max: 31, text: 'Day 8. Dec 8: $226.50. Nov 8: $100.00.' });
    await run(() => {
      const plot = document.querySelector('.ph-fin-plot');
      const rect = plot.getBoundingClientRect();
      plot.dispatchEvent(new PointerEvent('pointerdown', { pointerId: 9, button: 0, clientX: rect.left + rect.width * 0.12, clientY: rect.top + 20, bubbles: true }));
      plot.dispatchEvent(new PointerEvent('pointerup', { pointerId: 9, button: 0, clientX: rect.left + rect.width * 0.12, clientY: rect.top + 20, bubbles: true }));
    });
    assert.deepEqual(await slider(), { now: 4, max: 31, text: 'Day 4. Dec 4: $210.00. Nov 4: $100.00.' }, 'a tap about an eighth of the way across reads day 4; the Dec 3 refund is not spending');

    // Month stepper: November is a finished month with nothing earlier to compare against.
    await run(() => document.querySelector('[aria-label="Previous month"]').click());
    await wait(() => document.querySelector('.ph-fin-month').innerText.includes('November 2026'), 'stepped back to November');
    const novPage = await run(() => document.body.innerText.replace(/\s+/g, ' '));
    assert.match(novPage, /November 2026 \$142\.00 spent Nov/, 'finished month says "spent" and has no comparison line');
    assert.ok(novPage.includes('Groceries') && novPage.includes('Entertainment'), 'November categories shown');
    assert.equal(novPage.includes('Medical'), false, 'December categories hidden in November');
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-readout-pair > div').length), 1, 'one readout when there is no earlier month');
    assert.equal(await run(() => Boolean(document.querySelector('.ph-fin-today-tag'))), false, 'no Today mark on a finished month');
    assert.deepEqual(await slider(), { now: 30, max: 30, text: 'Day 30. Nov 30: $142.00.' });
    assert.equal(await run(() => document.querySelector('[aria-label="Previous month"]').disabled), true, 'cannot step before the oldest month');

    // A November category opens Transactions on November; clearing it shows the returned payment.
    await run(() => [...document.querySelectorAll('.ph-fin-cat')].find((b) => b.innerText.includes('Entertainment')).click());
    await wait(
      () => document.querySelector('[role="radio"][aria-checked="true"]')?.textContent === 'Transactions' && document.body.innerText.includes('Film Club'),
      'November category opened Transactions',
    );
    assert.equal(await run(() => document.querySelector('.ph-head-title').textContent), 'Finance', 'the category tap left the Spending page');
    await run(() => document.querySelector('.ph-fin-chip.on').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('All categories'), 'category picker sheet (November)');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.trim() === 'All categories').click());
    await wait(() => !document.querySelector('.ph-sheet') && document.body.innerText.includes('Autopay payment'), 'all November transactions');
    const novTx = await run(() => document.body.innerText);
    assert.equal(novTx.includes('Coffee Roasters'), false, 'December purchases hidden in November');
    assert.equal(await run(() => document.querySelectorAll('.ph-fin-reversed').length), 2, 'both halves of the returned payment are struck through');
    assert.ok(novTx.includes('Returned'), 'returned payment labelled');

    // Open returned payment sheet: mounts on .phone-frame above tab bar, closes with ×
    assert.deepEqual(
      await run(() => ['Autopay payment', 'Returned card payment', 'Film Club'].map((name) => {
        const mark = [...document.querySelectorAll('.ph-fin-tx')].find((row) => row.querySelector('strong').textContent === name).firstElementChild;
        return [mark.dataset.kind, mark.textContent, Boolean(mark.querySelector('svg')), Boolean(mark.querySelector('img'))];
      })),
      [['card-payment', '', true, false], ['card-payment', '', true, false], ['initials', 'FC', false, false]],
      'card payments show a card icon; an off-host logo falls back to initials',
    );
    assert.equal(imageRequests.has('https://other.example/film.svg'), false, 'off-host merchant logo never requested');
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

    // Back on Overview the Spending card always opens the month in progress.
    await tab('Overview');
    await wait(() => document.querySelector('[data-fin-card="spending"]'), 'Overview again');
    await card('spending');
    await wait(() => document.querySelector('.ph-fin-month')?.innerText.includes('December 2026'), 'Spending page reopens on December');
    // The month name opens the month list.
    await run(() => document.querySelector('.ph-fin-month-name').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('November 2026'), 'month picker sheet over the Spending page');
    await run(() => document.querySelector('.ph-sheet [aria-label="Close"]').click());
    await wait(() => !document.querySelector('.ph-sheet'), 'month picker closed');

    // Tapping a category on the Spending page opens Transactions pre-filtered to that category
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
    await wait(() => {
      const marks = [...document.querySelectorAll('.ph-fin-acc .ph-fin-bank-logo')];
      return marks.length === 2 && marks.every((m) => m.dataset.kind === 'logo');
    }, 'Example Bank account rows loaded their PNG bank logo');
    const exampleAccMarks = await run(() => [...document.querySelectorAll('.ph-fin-acc')].map((row) => {
      const mark = row.firstElementChild;
      const img = mark.querySelector('img');
      const box = mark.getBoundingClientRect();
      const style = img ? getComputedStyle(img) : null;
      return {
        title: row.querySelector('strong').textContent,
        kind: mark.dataset.kind,
        hidden: mark.getAttribute('aria-hidden'),
        box: [Math.round(box.width), Math.round(box.height)],
        img: img ? [img.alt, img.naturalWidth > 0, style.objectFit, style.paddingTop] : null,
      };
    }));
    assert.deepEqual(exampleAccMarks, [
      { title: 'Travel Card ••4242', kind: 'logo', hidden: 'true', box: [36, 36], img: ['', true, 'contain', '3px'] },
      { title: 'Dining Card ••8899', kind: 'logo', hidden: 'true', box: [36, 36], img: ['', true, 'contain', '3px'] },
    ]);

    // In-app sheet (BankSignInPlugin) via Link a bank sheet: asks for in-app return, retries completion lag, no Safari card
    await run(() => {
      window.events.length = 0;
      window.linkCompleteImpl = null;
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
        { kind: 'linkComplete', linkToken: 'link-hosted-token-xyz' },
        { kind: 'linkComplete', linkToken: 'link-hosted-token-xyz' },
      ],
    );
    assert.equal(await run(() => !!document.querySelector('a.ph-fin-safari-link')), false, 'no Safari waiting card for the sheet');

    // Dismissing the sheet retries briefly and stays silent when no bank was linked
    await run(() => {
      window.events.length = 0;
      window.linkCompleteImpl = null;
      window.sheetImpl = async () => 'cancelled';
      document.querySelector('[aria-label="Link a bank"]').click();
    });
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Sign in on this iPhone'), 'Link sheet open for cancel test');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.includes('Sign in on this iPhone')).click());
    await wait(() => window.events.filter((e) => e.kind === 'linkComplete').length === 2, 'cancelled sheet checked twice');
    await wait(() => !document.body.innerText.includes('Bank sign-in closed before'), 'cancel shows no notice');

    // Dismissing the sheet after an App-to-App OAuth hop still links when retry #2 succeeds after a reconnect error
    await run(() => {
      window.events.length = 0;
      let attempts = 0;
      window.sheetImpl = async () => 'cancelled';
      window.linkCompleteImpl = async (_token, snap) => {
        attempts += 1;
        if (attempts === 1) throw new Error('reconnecting');
        return { completed: true, snapshot: snap };
      };
      document.querySelector('[aria-label="Link a bank"]').click();
    });
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Sign in on this iPhone'), 'Link sheet open for cancel-recovery test');
    await run(() => [...document.querySelectorAll('.ph-sheet .ph-srow')].find((b) => b.innerText.includes('Sign in on this iPhone')).click());
    await wait(() => document.body.innerText.includes('Bank linked and synced.'), 'cancelled sheet recovers bank after transient reconnect error');
    await run(() => { window.sheetImpl = null; window.linkCompleteImpl = null; window.events.length = 0; });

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
    // Chase carries a corrupt PNG payload: browser fires onError, drops <img>, and falls back to 2-letter "CH" initials.
    await wait(() => {
      const chaseMarks = [...document.querySelectorAll('.ph-fin-acc')]
        .filter((row) => row.innerText.includes('Chase'))
        .map((row) => row.firstElementChild);
      return chaseMarks.length === 2 && chaseMarks.every((m) => m.dataset.kind === 'initials' && !m.querySelector('img'));
    }, 'corrupt Chase PNG falls back to initials');
    const chaseRowMarks = await run(() => [...document.querySelectorAll('.ph-fin-acc')]
      .filter((row) => row.innerText.includes('Chase'))
      .map((row) => {
        const mark = row.firstElementChild;
        return [row.querySelector('strong').textContent, mark.dataset.kind, mark.textContent, Boolean(mark.querySelector('img'))];
      }));
    assert.deepEqual(chaseRowMarks, [
      ['Checking ••1180', 'initials', 'CH', false],
      ['Auto Loan ••7731', 'initials', 'CH', false],
    ]);

    // Unlink Chase via its Account sheet (Unlink now lives inside each account's sheet)
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Auto Loan ••7731')).click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Unlink Chase…'), 'Chase account sheet open');
    assert.deepEqual(
      await run(() => {
        const m = document.querySelector('.ph-sheet .ph-fin-big .ph-fin-bank-logo');
        return [m.dataset.kind, m.textContent, m.getAttribute('aria-hidden'), Math.round(m.getBoundingClientRect().width), Boolean(m.querySelector('img'))];
      }),
      ['initials', 'CH', 'true', 44, false],
      'Account detail sheet falls back to 44px two-letter bank initials when logo is invalid',
    );
    assert.match(await run(() => document.querySelector('.ph-sheet').innerText), /\$18,420\.66 owed/, 'Loan sheet marks balance as owed');
    await run(() => document.querySelector('.ph-sheet .ph-fin-danger').click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Unlink Chase?'), 'unlink Chase confirmation sheet');
    await run(() => document.querySelector('.ph-sheet .ph-fin-danger').click());
    await wait(() => !document.body.innerText.includes('Auto Loan ••7731'), 'Chase unlinked');

    // Open Travel Card account sheet: verify 44px bank logo with 4px inset, Recent purchases, and Unlink Trial slot warning
    await run(() => [...document.querySelectorAll('.ph-srow')].find((b) => b.innerText.includes('Travel Card ••4242')).click());
    await wait(() => document.querySelector('.ph-sheet')?.innerText.includes('Coffee Roasters') && document.querySelector('.ph-sheet .ph-fin-big .ph-fin-bank-logo')?.dataset.kind === 'logo', 'account sheet shows 44px bank logo and recent purchases');
    assert.deepEqual(
      await run(() => {
        const m = document.querySelector('.ph-sheet .ph-fin-big .ph-fin-bank-logo');
        const img = m.querySelector('img');
        const style = getComputedStyle(img);
        return [m.dataset.kind, m.getAttribute('aria-hidden'), Math.round(m.getBoundingClientRect().width), img.naturalWidth > 0, style.objectFit, style.paddingTop];
      }),
      ['logo', 'true', 44, true, 'contain', '4px'],
      'Account detail sheet shows 44px bank PNG with contain fit and 4px padding',
    );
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
    win.webContents.session.protocol.unhandle('https');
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

test('PhoneApp remembers the Finance eye toggle across navigation and reload', { timeout: 120000 }, async () => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'apex-phone-finance-eye-'));
  const server = await createServer({ cacheDir: path.join(temp, 'cache'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error' });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    const url = `http://localhost:${server.httpServer.address().port}/phone.html`;
    await writeFile(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        try {
          const win = new BrowserWindow({ show: false, width: 393, height: 852, webPreferences: { backgroundThrottling: false } });
          const run = (code) => win.webContents.executeJavaScript(code);
          const wait = async (code, label) => {
            for (let i = 0; i < 400; i++) {
              if (await run(code)) return;
              await new Promise((r) => setTimeout(r, 25));
            }
            throw new Error('Timed out: ' + label);
          };
          const openFinance = async () => {
            await wait('!!document.querySelector("nav.ph-tabs button[aria-label^=More]")', 'More tab');
            await run('document.querySelector("nav.ph-tabs button[aria-label^=More]").click()');
            await wait('[...document.querySelectorAll(".ph-more-tile strong")].some((el) => el.textContent === "Finance")', 'Finance tile');
            await run('[...document.querySelectorAll(".ph-more-tile")].find((t) => t.querySelector("strong")?.textContent === "Finance").click()');
            await wait('!!document.querySelector(".ph-fin-toggle")', 'Finance eye button');
          };
          const eyePressed = () => run('document.querySelector(".ph-fin-toggle")?.getAttribute("aria-pressed")');
          const stored = () => run('localStorage.getItem(' + JSON.stringify(${JSON.stringify(FINANCE_SHOW_BALANCES_KEY)}) + ')');

          const reloadFresh = async () => {
            await run('window.__financeEyeReloadSentinel = 1');
            await win.loadURL(${JSON.stringify(url)});
            await wait('!!document.querySelector("nav.ph-tabs button[aria-label^=More]")', 'app mounted after reload');
            assert.equal(await run('window.__financeEyeReloadSentinel'), undefined, 'reload created a fresh document');
          };

          await win.loadURL(${JSON.stringify(url)});
          await wait('!!document.querySelector("nav.ph-tabs button[aria-label^=More]")', 'initial app mount');
          assert.equal(await stored(), null, 'initial mount writes nothing before any choice');
          await openFinance();
          assert.equal(await eyePressed(), 'false', 'defaults hidden before any choice');
          assert.equal(await stored(), null, 'opening Finance without toggling writes nothing');

          // Rapid double-tap stays in sync between UI state and storage (hidden -> shown -> hidden).
          await run('(() => { const b = document.querySelector(".ph-fin-toggle"); b.click(); b.click(); })()');
          await wait('localStorage.getItem(' + JSON.stringify(${JSON.stringify(FINANCE_SHOW_BALANCES_KEY)}) + ') === "hidden" && document.querySelector(".ph-fin-toggle")?.getAttribute("aria-pressed") === "false"', 'rapid double-tap returns to hidden and syncs storage');
          assert.equal(await stored(), 'hidden', 'rapid double-tap keeps storage aligned with UI');

          // Toggle ON -> persists across leaving Finance and reloading the phone app.
          await run('document.querySelector(".ph-fin-toggle").click()');
          await wait('document.querySelector(".ph-fin-toggle")?.getAttribute("aria-pressed") === "true"', 'eye toggled on');
          assert.equal(await stored(), 'shown');
          await run('document.querySelector(".ph-back").click()');
          await wait('[...document.querySelectorAll(".ph-more-tile strong")].some((el) => el.textContent === "Finance")', 'returned to More');
          await run('[...document.querySelectorAll(".ph-more-tile")].find((t) => t.querySelector("strong")?.textContent === "Finance").click()');
          await wait('!!document.querySelector(".ph-fin-toggle")', 'returned to Finance');
          assert.equal(await eyePressed(), 'true', 'shown choice survives tab navigation');

          await reloadFresh();
          assert.equal(await stored(), 'shown', 'mount after reload does not reset stored shown choice');
          await openFinance();
          assert.equal(await eyePressed(), 'true', 'shown choice survives reload on first Finance frame');

          // Toggle OFF -> persists across leaving Finance and reloading the phone app.
          await run('document.querySelector(".ph-fin-toggle").click()');
          await wait('document.querySelector(".ph-fin-toggle")?.getAttribute("aria-pressed") === "false"', 'eye toggled off');
          assert.equal(await stored(), 'hidden');
          await run('document.querySelector(".ph-back").click()');
          await wait('[...document.querySelectorAll(".ph-more-tile strong")].some((el) => el.textContent === "Finance")', 'returned to More after hiding');
          await run('[...document.querySelectorAll(".ph-more-tile")].find((t) => t.querySelector("strong")?.textContent === "Finance").click()');
          await wait('!!document.querySelector(".ph-fin-toggle")', 'returned to Finance after hiding');
          assert.equal(await eyePressed(), 'false', 'hidden choice survives tab navigation');

          await reloadFresh();
          assert.equal(await stored(), 'hidden', 'mount after reload does not reset stored hidden choice');
          await openFinance();
          assert.equal(await eyePressed(), 'false', 'hidden choice survives reload on first Finance frame');

          win.destroy();
          app.exit(0);
        } catch (error) {
          console.error(error?.stack || error);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 45000, attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await rm(temp, { recursive: true, force: true });
  }
});
