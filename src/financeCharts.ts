// Pure maths behind the phone Finance charts: daily spending totals, the net-worth series and the
// axis scales. No React and no DOM, so `tests/finance-charts.test.mjs` can run it directly.
import { financeAccountGroup, isFinanceSpendTransaction, isOwedAccount } from "./moreDataStore.ts";
import type { FinanceAccount, FinanceCategorySpend, FinanceNetWorthDay, FinanceTransaction } from "./types.ts";

const toCents = (amount: number) => Math.round(amount * 100);

/** `2026-12` → 31. Returns 0 for anything that is not a real month. */
export function daysInFinanceMonth(month: string): number {
  const match = /^(\d{4})-(\d{2})$/.exec(month);
  if (!match) return 0;
  const monthNumber = Number(match[2]);
  if (monthNumber < 1 || monthNumber > 12) return 0;
  return new Date(Date.UTC(Number(match[1]), monthNumber, 0)).getUTCDate();
}

/** `2026-01` → `2025-12`. */
export function previousFinanceMonth(month: string): string {
  const [year, monthNumber] = month.split("-").map(Number);
  const prior = new Date(Date.UTC(year, monthNumber - 2, 1));
  return `${prior.getUTCFullYear()}-${String(prior.getUTCMonth() + 1).padStart(2, "0")}`;
}

export interface MonthSpendSeries {
  /** `YYYY-MM` */
  month: string;
  daysInMonth: number;
  /** Last day with data: today for the month in progress, the last day for a finished month, 0 for a future month. */
  through: number;
  /** Running total in dollars at the end of each day, `through` entries long. */
  cumulative: number[];
  total: number;
}

/** Spending for one month as a running total per day, using the same rules as the host's month totals. */
export function monthSpendSeries(
  transactions: ReadonlyArray<FinanceTransaction>,
  month: string,
  todayIso: string,
): MonthSpendSeries {
  const daysInMonth = daysInFinanceMonth(month);
  const todayMonth = todayIso.slice(0, 7);
  const through =
    month === todayMonth
      ? Math.min(daysInMonth, Math.max(1, Number(todayIso.slice(8, 10)) || 1))
      : month < todayMonth
        ? daysInMonth
        : 0;
  const perDay = new Array<number>(daysInMonth).fill(0);
  for (const tx of transactions) {
    if (!tx.date.startsWith(`${month}-`) || !isFinanceSpendTransaction(tx)) continue;
    const day = Number(tx.date.slice(8, 10));
    if (day >= 1 && day <= daysInMonth) perDay[day - 1] += toCents(tx.amount);
  }
  const cumulative: number[] = [];
  let running = 0;
  for (let day = 1; day <= through; day++) {
    running += perDay[day - 1];
    cumulative.push(running / 100);
  }
  return { month, daysInMonth, through, cumulative, total: running / 100 };
}

/** Category totals for one month, largest first. Used when a host sends no month totals of its own. */
export function monthSpendCategories(
  transactions: ReadonlyArray<FinanceTransaction>,
  month: string,
): FinanceCategorySpend[] {
  const byCategory = new Map<string, { cents: number; count: number }>();
  for (const tx of transactions) {
    if (!tx.date.startsWith(`${month}-`) || !isFinanceSpendTransaction(tx)) continue;
    const entry = byCategory.get(tx.category) ?? { cents: 0, count: 0 };
    entry.cents += toCents(tx.amount);
    entry.count += 1;
    byCategory.set(tx.category, entry);
  }
  return [...byCategory]
    .map(([category, entry]) => ({ category, amount: entry.cents / 100, count: entry.count }))
    .sort((a, b) => b.amount - a.amount || a.category.localeCompare(b.category));
}

export interface SpendComparison {
  /** Last day of the earlier month the comparison runs through. */
  compareDay: number;
  /** What the earlier month had reached by `compareDay`. */
  compared: number;
  change: number;
  /** Unsigned percent with one decimal, or null when the earlier month had nothing to compare against. */
  percent: number | null;
  /** True while the month is still in progress, so the comparison is "by the same day". */
  sameDay: boolean;
}

/** A month in progress is compared with the earlier month on the same day; a finished month with the whole earlier month. */
export function compareSpend(current: MonthSpendSeries, previous: MonthSpendSeries): SpendComparison | null {
  if (current.through < 1 || previous.through < 1) return null;
  const sameDay = current.through < current.daysInMonth;
  const compareDay = sameDay ? Math.min(current.through, previous.through) : previous.through;
  const compared = previous.cumulative[compareDay - 1] ?? 0;
  const change = (toCents(current.total) - toCents(compared)) / 100;
  const percent = compared > 0 ? Math.round(Math.abs(change / compared) * 1000) / 10 : null;
  return { compareDay, compared, change, percent, sameDay };
}

export interface NetWorthNow {
  cash: number;
  investments: number;
  other: number;
  /** Credit cards and loans together, as a positive number. */
  owed: number;
  netWorth: number;
}

/** Today's net worth from the linked accounts' current balances. */
export function netWorthNow(accounts: ReadonlyArray<FinanceAccount>): NetWorthNow {
  const cents = { cash: 0, investments: 0, other: 0, owed: 0 };
  for (const account of accounts) {
    const balance = toCents(account.currentBalance ?? 0);
    if (!Number.isFinite(balance)) continue;
    if (isOwedAccount(account)) cents.owed += balance;
    else {
      const group = financeAccountGroup(account);
      if (group === "cash") cents.cash += balance;
      else if (group === "investment") cents.investments += balance;
      else cents.other += balance;
    }
  }
  return {
    cash: cents.cash / 100,
    investments: cents.investments / 100,
    other: cents.other / 100,
    owed: cents.owed / 100,
    netWorth: (cents.cash + cents.investments + cents.other - cents.owed) / 100,
  };
}

const dayNumber = (iso: string): number | null => {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!match) return null;
  const ms = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  return Number.isFinite(ms) ? Math.round(ms / 86_400_000) : null;
};

/**
 * The host's daily history when it is usable: one finite value per day, oldest first, no gaps.
 * Anything else (an older host, or a damaged list) falls back to a single point for today, so the
 * page still shows the current total instead of a broken chart.
 */
export function netWorthSeries(
  history: ReadonlyArray<FinanceNetWorthDay> | null | undefined,
  accounts: ReadonlyArray<FinanceAccount>,
  todayIso: string,
): { points: FinanceNetWorthDay[]; fromHost: boolean } {
  const fallback = {
    points: [{ date: todayIso, netWorth: netWorthNow(accounts).netWorth, estimated: false }],
    fromHost: false,
  };
  if (!Array.isArray(history) || history.length === 0) return fallback;
  let previousDay: number | null = null;
  for (const point of history) {
    const day = point && typeof point.date === "string" ? dayNumber(point.date) : null;
    if (day === null || !Number.isFinite(point.netWorth)) return fallback;
    if (previousDay !== null && day !== previousDay + 1) return fallback;
    previousDay = day;
  }
  return {
    points: history.map((point) => ({ date: point.date, netWorth: point.netWorth, estimated: point.estimated === true })),
    fromHost: true,
  };
}

export const NET_WORTH_RANGES = [
  { key: "1W", label: "1 week", days: 7 },
  { key: "1M", label: "1 month", days: 30 },
  { key: "3M", label: "3 months", days: 91 },
  { key: "MAX", label: "All history", days: Infinity },
] as const;
export type NetWorthRangeKey = (typeof NET_WORTH_RANGES)[number]["key"];

/** Index of the first point a range shows. */
export function netWorthRangeStart(pointCount: number, range: NetWorthRangeKey): number {
  const days = NET_WORTH_RANGES.find((item) => item.key === range)?.days ?? Infinity;
  const latest = Math.max(0, pointCount - 1);
  return Number.isFinite(days) ? Math.max(0, latest - days) : 0;
}

/** A range is offered only when it shows more days than the next shorter one, so no two buttons draw the same chart. */
export function netWorthRangeEnabled(pointCount: number, range: NetWorthRangeKey): boolean {
  const index = NET_WORTH_RANGES.findIndex((item) => item.key === range);
  if (index <= 0) return true;
  return pointCount - 1 > NET_WORTH_RANGES[index - 1].days;
}

export interface AxisScale {
  lo: number;
  hi: number;
  step: number;
  ticks: number[];
}

const STEP_BASES = [1, 2, 2.5, 5];

/** Round axis bounds and at most `maxSteps` even steps covering `low`..`high`. */
export function niceScale(low: number, high: number, maxSteps = 3.2): AxisScale {
  if (!Number.isFinite(low) || !Number.isFinite(high)) return { lo: 0, hi: 1, step: 1, ticks: [0, 1] };
  if (high < low) [low, high] = [high, low];
  const span = Math.max(high - low, Math.max(Math.abs(high), 1) * 0.002, 1);
  let step = 1;
  outer: for (let power = -2; power <= 12; power++) {
    for (const base of STEP_BASES) {
      step = base * 10 ** power;
      if (span / step <= maxSteps) break outer;
    }
  }
  let lo = Math.floor(low / step) * step;
  let hi = Math.ceil(high / step) * step;
  if (hi === lo) {
    lo -= step;
    hi += step;
  }
  const ticks: number[] = [];
  for (let index = 0; lo + index * step <= hi + step / 1000; index++) ticks.push(lo + index * step);
  return { lo, hi, step, ticks };
}

/** `1500` → `$1.5K`, `12000` → `$12K`, `2_500_000` → `$2.5M`, `-800` → `-$800`. Axis labels only. */
export function formatAxisMoney(value: number): string {
  const abs = Math.abs(value);
  const sign = value < 0 ? "-" : "";
  const trim = (n: number) => String(Math.round(n * 100) / 100);
  if (abs >= 1_000_000) return `${sign}$${trim(abs / 1_000_000)}M`;
  if (abs >= 1_000) return `${sign}$${trim(abs / 1_000)}K`;
  return `${sign}$${trim(abs)}`;
}
