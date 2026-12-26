import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "./backend.ts";
import { liveWindows, percent } from "./battery.ts";
import type {
  AgentTool,
  FinanceAccount,
  FinanceSnapshot,
  FinanceTransaction,
  PlanUsage,
  UsageSnapshot,
} from "./types.ts";

export const MASKED_AMOUNT = "••••";
export const FINANCE_RPC_TIMEOUT_MS = 28_000;

/** Bound Finance RPCs so a dropped mobile link or blocked host Keychain dialog never wedges UI busy state forever. */
export function withFinanceTimeout<T>(
  work: Promise<T>,
  hostName = "your Mac",
  timeoutMs = FINANCE_RPC_TIMEOUT_MS,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(
        new Error(
          `${hostName} took too long to respond. If macOS is showing a Keychain prompt on ${hostName}, unlock or allow it there and try again.`,
        ),
      );
    }, timeoutMs);
    work.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (err) => {
        clearTimeout(timer);
        reject(err);
      },
    );
  });
}

export interface CachedState<T> {
  data?: T;
  error?: string;
  loading?: boolean;
}

interface StoreEntry<T> {
  state: CachedState<T>;
  listeners: Set<() => void>;
  lastRead: number;
  pending?: Promise<void>;
  watchingEvents?: boolean;
}

const usageStores = new WeakMap<Backend, StoreEntry<UsageSnapshot>>();
const financeStores = new WeakMap<Backend, StoreEntry<FinanceSnapshot>>();

const emptyUsage: CachedState<UsageSnapshot> = {};
const emptyFinance: CachedState<FinanceSnapshot> = {};

function notify<T>(entry: StoreEntry<T>) {
  for (const listener of entry.listeners) listener();
}

function getUsageEntry(backend: Backend): StoreEntry<UsageSnapshot> {
  let entry = usageStores.get(backend);
  if (!entry) {
    entry = { state: emptyUsage, listeners: new Set(), lastRead: 0 };
    usageStores.set(backend, entry);
  }
  return entry;
}

function getFinanceEntry(backend: Backend): StoreEntry<FinanceSnapshot> {
  let entry = financeStores.get(backend);
  if (!entry) {
    entry = { state: emptyFinance, listeners: new Set(), lastRead: 0 };
    financeStores.set(backend, entry);
    if (typeof backend.onFinanceChanged === "function") {
      entry.watchingEvents = true;
      void backend
        .onFinanceChanged(() => {
          void refreshFinance(backend);
        })
        .catch(() => {});
    }
  }
  return entry;
}

export function subscribeUsage(backend: Backend, listener: () => void): () => void {
  const entry = getUsageEntry(backend);
  entry.listeners.add(listener);
  return () => {
    entry.listeners.delete(listener);
  };
}

export function usageState(backend: Backend): CachedState<UsageSnapshot> {
  return usageStores.get(backend)?.state ?? emptyUsage;
}

export function getCachedUsage(backend: Backend): UsageSnapshot | undefined {
  return usageStores.get(backend)?.state.data;
}

export function refreshUsage(backend: Backend): Promise<void> {
  if (typeof backend.usageSnapshot !== "function") return Promise.resolve();
  const entry = getUsageEntry(backend);
  if (entry.pending) return entry.pending;
  entry.state = { ...entry.state, loading: true };
  notify(entry);
  entry.pending = backend
    .usageSnapshot()
    .then((data) => {
      entry.lastRead = Date.now();
      entry.state = { data, loading: false };
    })
    .catch((err) => {
      entry.state = { data: entry.state.data, error: cleanError(err), loading: false };
    })
    .finally(() => {
      entry.pending = undefined;
      notify(entry);
    });
  return entry.pending;
}

/** Read usage as it is from now on: a read already on its way may have left before what just changed. */
export function rereadUsage(backend: Backend): Promise<void> {
  const pending = usageStores.get(backend)?.pending;
  return pending ? pending.then(() => refreshUsage(backend)) : refreshUsage(backend);
}

/** Stale-while-revalidate read for More tab switches so provider quota endpoints aren't hammered. */
export function refreshUsageIfStale(backend: Backend, maxAgeMs = 15_000): Promise<void> | undefined {
  if (typeof backend.usageSnapshot !== "function") return undefined;
  if (typeof document !== "undefined" && document.hidden) return undefined;
  const entry = getUsageEntry(backend);
  if (entry.state.data && Date.now() - entry.lastRead < maxAgeMs) return undefined;
  return refreshUsage(backend);
}

export function applyUsagePlanUpdate(backend: Backend, tool: AgentTool, plan: PlanUsage | null | undefined) {
  if (!plan) return;
  const entry = usageStores.get(backend);
  if (!entry?.state.data) return;
  const nextProviders = entry.state.data.providers.map((item) =>
    item.provider === tool
      ? {
          ...item,
          windows: plan.windows,
          credits: plan.reset_credits !== undefined ? plan.reset_credits : item.credits,
        }
      : item,
  );
  entry.state = { ...entry.state, data: { ...entry.state.data, providers: nextProviders } };
  notify(entry);
}

export function useUsageSnapshot(backend: Backend | null, refreshIntervalMs = 60_000): CachedState<UsageSnapshot> {
  const entry = backend ? getUsageEntry(backend) : null;
  const snapshot = useSyncExternalStore(
    (listener) => (backend ? subscribeUsage(backend, listener) : () => {}),
    () => entry?.state ?? emptyUsage,
  );
  useEffect(() => {
    if (!backend) return;
    void refreshUsageIfStale(backend, 10_000);
    if (!(refreshIntervalMs > 0)) return;
    const timer = setInterval(() => {
      void refreshUsageIfStale(backend, refreshIntervalMs);
    }, refreshIntervalMs);
    return () => clearInterval(timer);
  }, [backend, refreshIntervalMs]);
  return snapshot;
}

export function subscribeFinance(backend: Backend, listener: () => void): () => void {
  const entry = getFinanceEntry(backend);
  entry.listeners.add(listener);
  return () => {
    entry.listeners.delete(listener);
  };
}

export function financeState(backend: Backend): CachedState<FinanceSnapshot> {
  return financeStores.get(backend)?.state ?? emptyFinance;
}

export function getCachedFinance(backend: Backend): FinanceSnapshot | undefined {
  return financeStores.get(backend)?.state.data;
}

export function updateFinanceCache(backend: Backend, data: FinanceSnapshot) {
  const entry = getFinanceEntry(backend);
  entry.lastRead = Date.now();
  entry.state = { data, loading: false };
  notify(entry);
}

export function refreshFinance(backend: Backend): Promise<void> {
  if (typeof backend.financeSnapshot !== "function") return Promise.resolve();
  const entry = getFinanceEntry(backend);
  if (entry.pending) return entry.pending;
  entry.state = { ...entry.state, loading: true };
  notify(entry);
  entry.pending = withFinanceTimeout(backend.financeSnapshot(), backend.host?.name || "your Mac")
    .then((data) => {
      entry.lastRead = Date.now();
      entry.state = { data, loading: false };
    })
    .catch((err) => {
      entry.state = { data: entry.state.data, error: cleanError(err), loading: false };
    })
    .finally(() => {
      entry.pending = undefined;
      notify(entry);
    });
  return entry.pending;
}

export function refreshFinanceIfStale(backend: Backend, maxAgeMs = 30_000): Promise<void> | undefined {
  if (typeof backend.financeSnapshot !== "function") return undefined;
  if (typeof document !== "undefined" && document.hidden) return undefined;
  const entry = getFinanceEntry(backend);
  if (entry.state.data && Date.now() - entry.lastRead < maxAgeMs) return undefined;
  return refreshFinance(backend);
}

export function useFinanceSnapshot(backend: Backend | null): CachedState<FinanceSnapshot> {
  const entry = backend ? getFinanceEntry(backend) : null;
  const snapshot = useSyncExternalStore(
    (listener) => (backend ? subscribeFinance(backend, listener) : () => {}),
    () => entry?.state ?? emptyFinance,
  );
  useEffect(() => {
    if (!backend) return;
    void refreshFinanceIfStale(backend, 10_000);
  }, [backend]);
  return snapshot;
}

// ---------------------------------------------------------------- summaries & formatting

export function cleanError(err: unknown): string {
  return (err instanceof Error ? err.message : String(err)).replace(/^Error:\s*/, "");
}

/** Glanceable Usage tile subtitle. Never triggers a tab/tile amber attention dot. */
export function usageTileSummary(snapshots: ReadonlyArray<UsageSnapshot | undefined>, nowSeconds = Date.now() / 1000): string {
  let lowest: { label: string; left: number } | null = null;
  let apiCount = 0;

  for (const snap of snapshots) {
    if (!snap) continue;
    apiCount += snap.apiAccounts.length;
    for (const provider of snap.providers) {
      for (const w of liveWindows(provider.windows, nowSeconds)) {
        const left = Math.max(0, 1 - Math.min(100, w.used_percent) / 100);
        if (!lowest || left < lowest.left) {
          lowest = { label: provider.label, left };
        }
      }
    }
  }

  if (lowest) {
    return `${lowest.label} has ${percent(lowest.left)}% left`;
  }
  if (apiCount > 0) {
    return `${apiCount} API ${apiCount === 1 ? "balance" : "balances"}`;
  }
  return "Plan limits and resets";
}

/** Neutral Finance tile subtitle. Never exposes dollar balances or amounts on the More grid. */
export function financeTileSummary(snapshots: ReadonlyArray<FinanceSnapshot | undefined>): string {
  const loaded = snapshots.filter((s): s is FinanceSnapshot => Boolean(s));
  if (loaded.length === 0) return "Accounts and spending";

  let totalAccounts = 0;
  let allCreditCards = true;
  let totalItems = 0;
  let anyConfigured = false;

  for (const snap of loaded) {
    if (snap.configured) anyConfigured = true;
    totalItems += snap.items.length;
    for (const acc of snap.accounts) {
      totalAccounts += 1;
      const isCard = acc.kind.toLowerCase() === "credit" || (acc.subtype ?? "").toLowerCase().includes("credit");
      if (!isCard) allCreditCards = false;
    }
  }

  if (totalAccounts > 0) {
    if (allCreditCards) {
      return `${totalAccounts} ${totalAccounts === 1 ? "card" : "cards"} linked`;
    }
    return `${totalAccounts} ${totalAccounts === 1 ? "account" : "accounts"} linked`;
  }
  if (totalItems > 0) {
    return `${totalItems} ${totalItems === 1 ? "bank" : "banks"} linked`;
  }
  return anyConfigured ? "No banks linked" : "Set up Plaid keys";
}

export function formatSharedNames(names: readonly string[]): string {
  if (names.length === 0) return "";
  if (names.length === 1) return `Used by ${names[0]}.`;
  if (names.length === 2) return `Shared by ${names[0]} and ${names[1]}.`;
  return `Shared by ${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}.`;
}

export function formatFinanceMoney(
  amount: number | null | undefined,
  currency = "USD",
  showBalances: boolean,
  options?: { signedPurchase?: boolean },
): string {
  if (!showBalances) return MASKED_AMOUNT;
  if (amount == null || !Number.isFinite(amount)) return "—";
  const abs = Math.abs(amount);
  let formatted: string;
  try {
    formatted = new Intl.NumberFormat("en-US", {
      style: "currency",
      currency: currency || "USD",
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    }).format(abs);
  } catch {
    formatted = `$${abs.toFixed(2)}`;
  }
  if (options?.signedPurchase) {
    // Plaid: positive = purchase, negative = payment/refund/credit.
    return amount < 0 ? `+${formatted}` : formatted;
  }
  return amount < 0 ? `-${formatted}` : formatted;
}

export function isCreditAccount(account: Pick<FinanceAccount, "kind" | "subtype">): boolean {
  return account.kind.toLowerCase() === "credit" || (account.subtype ?? "").toLowerCase().includes("credit");
}

export function isLoanAccount(account: Pick<FinanceAccount, "kind" | "subtype">): boolean {
  const kind = account.kind.toLowerCase();
  const sub = (account.subtype ?? "").toLowerCase();
  return kind === "loan" || sub.includes("loan") || sub.includes("mortgage");
}

export function isOwedAccount(account: Pick<FinanceAccount, "kind" | "subtype">): boolean {
  return isCreditAccount(account) || isLoanAccount(account);
}

export type FinanceAccountGroup = "cash" | "credit" | "loan" | "investment" | "other";

export function financeAccountGroup(account: Pick<FinanceAccount, "kind" | "subtype">): FinanceAccountGroup {
  if (isCreditAccount(account)) return "credit";
  if (isLoanAccount(account)) return "loan";
  const kind = account.kind.toLowerCase();
  if (kind === "depository") return "cash";
  if (kind === "investment") return "investment";
  return "other";
}

/** Mirrors host `compute_category_spending`: positive, non-reversed purchases excluding money movement. */
export function isFinanceSpendTransaction(tx: Pick<FinanceTransaction, "amount" | "reversed" | "category">): boolean {
  if (!(tx.amount > 0) || !Number.isFinite(tx.amount)) return false;
  if (tx.reversed) return false;
  const cat = tx.category.trim().toLowerCase();
  return cat !== "loan payments" && cat !== "card payment" && cat !== "transfer in" && cat !== "transfer out";
}

export function localIsoDate(nowMs = Date.now()): string {
  const d = new Date(nowMs);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function formatFinanceDay(iso: string | null | undefined, todayIso?: string): string {
  if (!iso) return "";
  const trimmed = iso.trim();
  if (todayIso && trimmed === todayIso) return "Today";
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(trimmed);
  if (!match) return formatShortIsoDate(trimmed);
  const y = Number(match[1]);
  const m = Number(match[2]);
  const day = Number(match[3]);
  if (!y || m < 1 || m > 12 || day < 1 || day > 31) return trimmed;
  return new Date(Date.UTC(y, m - 1, day)).toLocaleDateString("en-US", {
    weekday: "short",
    month: "short",
    day: "numeric",
    timeZone: "UTC",
  });
}

export function accountTitleWithMask(account: Pick<FinanceAccount, "name" | "mask">): string {
  return account.mask ? `${account.name} ••${account.mask}` : account.name;
}

export function accountKindWords(account: Pick<FinanceAccount, "kind" | "subtype">): string {
  const raw = (account.subtype || account.kind || "account").replace(/_/g, " ").trim();
  return raw ? raw.charAt(0).toUpperCase() + raw.slice(1) : "Account";
}

export function formatSyncAge(lastSyncedAt: number | null | undefined, nowMs = Date.now()): string {
  if (!lastSyncedAt || !(lastSyncedAt > 0)) return "Not synced yet";
  const diffSec = Math.max(0, Math.floor((nowMs - lastSyncedAt) / 1000));
  if (diffSec < 60) return "just now";
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  return `${days}d ago`;
}

const SHORT_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function formatShortIsoDate(iso: string | null | undefined): string {
  if (!iso) return "";
  const match = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso.trim());
  if (!match) return iso;
  const monthIdx = Number(match[2]) - 1;
  const day = Number(match[3]);
  if (monthIdx < 0 || monthIdx > 11 || !Number.isFinite(day)) return iso;
  return `${SHORT_MONTHS[monthIdx]} ${day}`;
}

/** Explicit user-initiated prompt draft for a single account. Never auto-sent. */
export function buildAccountAgentPrompt(account: FinanceAccount): string {
  const title = accountTitleWithMask(account);
  const kind = accountKindWords(account).toLowerCase();
  const bal = account.currentBalance != null
    ? `${formatFinanceMoney(account.currentBalance, account.currency, true)}${isOwedAccount(account) ? " owed" : " balance"}`
    : "balance not reported";
  const limit = account.limit != null ? `, limit ${formatFinanceMoney(account.limit, account.currency, true)}` : "";
  return `Looking at my ${account.institutionName} ${title} (${kind}: ${bal}${limit}): `;
}

/** Explicit user-initiated prompt draft for a single transaction. Never auto-sent. */
export function buildTransactionAgentPrompt(tx: FinanceTransaction, account?: FinanceAccount): string {
  const merchant = tx.merchantName || tx.name;
  const amt = formatFinanceMoney(tx.amount, tx.currency, true, { signedPurchase: true });
  const where = account ? ` on ${accountTitleWithMask(account)}` : "";
  const status = tx.pending ? "pending" : "posted";
  return `Looking at this purchase — ${merchant} for ${amt} on ${tx.date}${where} (${tx.category}, ${status}): `;
}

/** Every month that has a transaction, newest first (`YYYY-MM`). */
export function financeMonthKeys(transactions: FinanceTransaction[]): string[] {
  const keys = new Set<string>();
  for (const tx of transactions) {
    if (/^\d{4}-\d{2}-/.test(tx.date)) keys.add(tx.date.slice(0, 7));
  }
  return [...keys].sort().reverse();
}

/** `2026-11` → `November 2026`. */
export function formatFinanceMonth(month: string): string {
  const [y, m] = month.split("-").map(Number);
  if (!y || !m) return month;
  return new Date(Date.UTC(y, m - 1, 1)).toLocaleDateString("en-US", { month: "long", year: "numeric", timeZone: "UTC" });
}
