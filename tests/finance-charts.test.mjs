import assert from 'node:assert/strict';
import test from 'node:test';
import {
  compareSpend,
  daysInFinanceMonth,
  formatAxisMoney,
  monthSpendCategories,
  monthSpendSeries,
  netWorthNow,
  netWorthRangeEnabled,
  netWorthRangeStart,
  netWorthSeries,
  niceScale,
  previousFinanceMonth,
} from '../src/financeCharts.ts';

const tx = (date, amount, category = 'Groceries', extra = {}) => ({
  transactionId: `${date}:${amount}:${category}`, itemId: 'i', accountId: 'a', name: 'x', amount, currency: 'USD', date, pending: false, category, ...extra,
});

test('month helpers handle leap years and year boundaries', () => {
  assert.equal(daysInFinanceMonth('2026-12'), 31);
  assert.equal(daysInFinanceMonth('2026-11'), 30);
  assert.equal(daysInFinanceMonth('2028-02'), 29);
  assert.equal(daysInFinanceMonth('2027-02'), 28);
  assert.equal(daysInFinanceMonth('2026-13'), 0);
  assert.equal(daysInFinanceMonth('nope'), 0);
  assert.equal(previousFinanceMonth('2026-12'), '2026-11');
  assert.equal(previousFinanceMonth('2027-01'), '2026-12');
});

test('monthSpendSeries builds a running total that stops at today and skips non-spending', () => {
  const transactions = [
    tx('2026-12-01', 10.1),
    tx('2026-12-01', 0.2),
    tx('2026-12-03', 5),
    tx('2026-12-03', -4, 'Shopping'),                      // refund: not spending
    tx('2026-12-04', 900, 'Loan payments'),                // money movement
    tx('2026-12-05', 70, 'Card payment', { reversed: true }),
    tx('2026-12-09', 20),
    tx('2026-12-20', 99),                                  // dated after "today": not counted yet
    tx('2026-11-30', 7),
  ];
  const december = monthSpendSeries(transactions, '2026-12', '2026-12-09');
  assert.equal(december.daysInMonth, 31);
  assert.equal(december.through, 9);
  assert.deepEqual(december.cumulative, [10.3, 10.3, 15.3, 15.3, 15.3, 15.3, 15.3, 15.3, 35.3]);
  assert.equal(december.total, 35.3);

  const november = monthSpendSeries(transactions, '2026-11', '2026-12-09');
  assert.equal(november.through, 30);
  assert.equal(november.cumulative.length, 30);
  assert.equal(november.cumulative[28], 0);
  assert.equal(november.total, 7);

  const january = monthSpendSeries(transactions, '2027-01', '2026-12-09');
  assert.equal(january.through, 0);
  assert.deepEqual(january.cumulative, []);
});

test('compareSpend uses the same day for a month in progress and the whole month once it is over', () => {
  const day = (month, d) => `${month}-${String(d).padStart(2, '0')}`;
  const transactions = [
    tx(day('2026-12', 2), 1000), tx(day('2026-12', 18), 1470.18),
    tx(day('2026-11', 5), 1905), tx(day('2026-11', 25), 1110),
    tx(day('2026-10', 9), 2788.4),
  ];
  const december = monthSpendSeries(transactions, '2026-12', '2026-12-18');
  const november = monthSpendSeries(transactions, '2026-11', '2026-12-18');
  const october = monthSpendSeries(transactions, '2026-10', '2026-12-18');
  assert.deepEqual(compareSpend(december, november), { compareDay: 18, compared: 1905, change: 565.18, percent: 29.7, sameDay: true });
  assert.deepEqual(compareSpend(november, october), { compareDay: 31, compared: 2788.4, change: 226.6, percent: 8.1, sameDay: false });

  // Day 31 of a month in progress against a 30-day month reads that month's last day.
  const lateDecember = monthSpendSeries(transactions, '2026-12', '2026-12-30');
  assert.equal(compareSpend(lateDecember, november).compareDay, 30);
  // Nothing spent in the earlier month: a difference, but no percentage and no division by zero.
  const september = monthSpendSeries(transactions, '2026-09', '2026-12-18');
  assert.deepEqual(compareSpend(october, september), { compareDay: 30, compared: 0, change: 2788.4, percent: null, sameDay: false });
  assert.equal(compareSpend(monthSpendSeries(transactions, '2027-01', '2026-12-18'), december), null);
});

test('monthSpendCategories totals match the series total', () => {
  const transactions = [tx('2026-12-01', 10.1), tx('2026-12-02', 30, 'Dining'), tx('2026-12-02', 0.2), tx('2026-12-03', -4, 'Dining'), tx('2026-11-03', 8, 'Dining')];
  const categories = monthSpendCategories(transactions, '2026-12');
  assert.deepEqual(categories, [{ category: 'Dining', amount: 30, count: 1 }, { category: 'Groceries', amount: 10.3, count: 2 }]);
  assert.equal(categories.reduce((sum, c) => sum + c.amount, 0), monthSpendSeries(transactions, '2026-12', '2026-12-31').total);
});

test('netWorthNow adds assets and subtracts cards and loans without float drift', () => {
  const account = (kind, subtype, currentBalance) => ({ accountId: `${kind}-${currentBalance}`, itemId: 'i', institutionName: 'Bank', name: kind, kind, subtype, currentBalance, currency: 'USD' });
  const now = netWorthNow([
    account('depository', 'checking', 9880.22), account('depository', 'savings', 8540.33),
    account('investment', 'ira', 12500), account('credit', 'credit card', 3180.5), account('loan', 'auto', 1129.62),
    account('depository', 'checking', null),
  ]);
  assert.deepEqual(now, { cash: 18420.55, investments: 12500, other: 0, owed: 4310.12, netWorth: 26610.43 });
  assert.deepEqual(netWorthNow([]), { cash: 0, investments: 0, other: 0, owed: 0, netWorth: 0 });
});

test('netWorthSeries trusts a clean host history and falls back to one point otherwise', () => {
  const accounts = [{ accountId: 'a', itemId: 'i', institutionName: 'Bank', name: 'Checking', kind: 'depository', subtype: 'checking', currentBalance: 500, currency: 'USD' }];
  const history = [
    { date: '2026-02-27', netWorth: 100, estimated: true },
    { date: '2026-02-28', netWorth: 120, estimated: true },
    { date: '2026-03-01', netWorth: 130, estimated: false },
  ];
  assert.deepEqual(netWorthSeries(history, accounts, '2026-03-01'), { points: history, fromHost: true });
  const single = { points: [{ date: '2026-03-01', netWorth: 500, estimated: false }], fromHost: false };
  assert.deepEqual(netWorthSeries(undefined, accounts, '2026-03-01'), single);
  assert.deepEqual(netWorthSeries([], accounts, '2026-03-01'), single);
  assert.deepEqual(netWorthSeries([history[0], history[2]], accounts, '2026-03-01'), single, 'a gap is not drawn as a straight line');
  assert.deepEqual(netWorthSeries([history[1], history[0]], accounts, '2026-03-01'), single, 'out-of-order days rejected');
  assert.deepEqual(netWorthSeries([{ date: '2026-03-01', netWorth: NaN, estimated: false }], accounts, '2026-03-01'), single);
  assert.deepEqual(netWorthSeries([{ date: 'yesterday', netWorth: 1, estimated: false }], accounts, '2026-03-01'), single);
});

test('net worth ranges slice from the newest day and hide ranges that would repeat a shorter one', () => {
  assert.equal(netWorthRangeStart(183, '1W'), 175);
  assert.equal(netWorthRangeStart(183, '1M'), 152);
  assert.equal(netWorthRangeStart(183, '3M'), 91);
  assert.equal(netWorthRangeStart(183, 'MAX'), 0);
  assert.equal(netWorthRangeStart(5, '1M'), 0);
  assert.equal(netWorthRangeStart(0, '1W'), 0);
  assert.deepEqual(['1W', '1M', '3M', 'MAX'].map((r) => netWorthRangeEnabled(183, r)), [true, true, true, true]);
  assert.deepEqual(['1W', '1M', '3M', 'MAX'].map((r) => netWorthRangeEnabled(21, r)), [true, true, false, false]);
  assert.deepEqual(['1W', '1M', '3M', 'MAX'].map((r) => netWorthRangeEnabled(1, r)), [true, false, false, false]);
});

test('niceScale brackets the data with a few round steps, including flat and negative data', () => {
  const scale = niceScale(25320, 26610.43);
  assert.equal(scale.step, 500);
  assert.deepEqual(scale.ticks, [25000, 25500, 26000, 26500, 27000]);
  const flat = niceScale(26610.43, 26610.43);
  assert.ok(flat.lo < 26610.43 && flat.hi > 26610.43 && flat.ticks.length >= 2 && flat.ticks.length <= 5);
  const negative = niceScale(-4200, 1800);
  assert.ok(negative.lo <= -4200 && negative.hi >= 1800 && negative.ticks.includes(0));
  for (const [lo, hi] of [[0, 0], [0.5, 0.9], [3, 250000], [-1e7, 1e7]]) {
    const s = niceScale(lo, hi);
    assert.ok(s.lo <= lo && s.hi >= hi && s.ticks.length >= 2 && s.ticks.length <= 6, `${lo}..${hi} → ${JSON.stringify(s)}`);
  }
  assert.equal(formatAxisMoney(25500), '$25.5K');
  assert.equal(formatAxisMoney(12000), '$12K');
  assert.equal(formatAxisMoney(2500000), '$2.5M');
  assert.equal(formatAxisMoney(-800), '-$800');
  assert.equal(formatAxisMoney(0), '$0');
});
