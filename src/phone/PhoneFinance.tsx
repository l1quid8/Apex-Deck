import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useBackLayer } from "../backLayers";
import {
  accountKindWords,
  accountTitleWithMask,
  buildAccountAgentPrompt,
  buildTransactionAgentPrompt,
  cleanError,
  FINANCE_RPC_TIMEOUT_MS,
  financeAccountGroup,
  financeMonthKeys,
  formatFinanceDay,
  formatFinanceMoney,
  formatFinanceMonth,
  formatShortIsoDate,
  formatSyncAge,
  isCreditAccount,
  isFinanceSpendTransaction,
  isOwedAccount,
  localIsoDate,
  updateFinanceCache,
  useFinanceSnapshot,
  withFinanceTimeout,
  type FinanceAccountGroup,
} from "../moreDataStore";
import {
  compareSpend,
  monthSpendCategories,
  monthSpendSeries,
  netWorthNow,
  netWorthSeries,
  previousFinanceMonth,
} from "../financeCharts";
import type { PhoneHost } from "../phoneBackend";
import type { FinanceAccount, FinanceItem, FinanceTransaction } from "../types";
import { ChevronDown, ChevronRight, Coins, CreditCard, Plus, RefreshCw, X } from "./icons";
import { FinanceNetWorthPage, FinanceSpendingPage, formatChange, formatOwed } from "./PhoneFinancePages";
import { FinanceTxAvatar } from "./FinanceTxAvatar";
import { FinanceBankAvatar } from "./FinanceBankAvatar";
import { nativeBankSignIn, type BankSignInOpener } from "./bankSignIn";

export interface FinanceHostLink {
  id: string;
  name: string;
  status: "online" | "offline" | "connecting";
}

/** Sheets mount on the phone frame, beside the tab bar. Inside the scrolling page the tab bar draws over them. */
const overTabBar = (sheet: ReactNode) =>
  createPortal(
    sheet,
    document.querySelector(".ph-app .phone-frame") ?? document.querySelector(".ph-app") ?? document.body,
  );

type FinanceTab = "overview" | "accounts" | "transactions";
/** Finance itself, or one of the two full pages its Overview cards open. */
export type FinancePage = "home" | "net-worth" | "spending";

type ActiveSheet =
  | { kind: "account"; account: FinanceAccount }
  | { kind: "transaction"; tx: FinanceTransaction }
  | { kind: "link" }
  | { kind: "unlink"; item: FinanceItem }
  | { kind: "pick"; what: "month" | "account" | "category" }
  | null;

const ACCOUNT_GROUPS: ReadonlyArray<{ key: FinanceAccountGroup; label: string; owed: boolean }> = [
  { key: "cash", label: "Cash", owed: false },
  { key: "credit", label: "Credit cards", owed: true },
  { key: "loan", label: "Loans", owed: true },
  { key: "investment", label: "Investments", owed: false },
  { key: "other", label: "Other", owed: false },
];

declare global {
  interface Window {
    Plaid?: {
      create(config: {
        token: string;
        onSuccess(
          publicToken: string,
          metadata: { institution?: { institution_id?: string; name?: string } | null },
        ): void;
        onExit?(err?: { display_message?: string; error_message?: string } | null): void;
      }): { open(): void; destroy?(): void };
    };
  }
}

let plaidScriptPromise: Promise<void> | null = null;

/** Lazy-load Plaid's inline Link script only on demand when Hosted Link is unavailable. */
function loadPlaidInlineScript(): Promise<void> {
  if (typeof window !== "undefined" && window.Plaid) return Promise.resolve();
  if (plaidScriptPromise) return plaidScriptPromise;
  plaidScriptPromise = new Promise<void>((resolve, reject) => {
    const existing = document.querySelector<HTMLScriptElement>('script[data-plaid-link="1"]');
    if (existing) {
      existing.addEventListener("load", () => resolve(), { once: true });
      existing.addEventListener("error", () => reject(new Error("Could not load Plaid Link.")), { once: true });
      return;
    }
    const script = document.createElement("script");
    script.src = "https://cdn.plaid.com/link/v2/stable/link-initialize.js";
    script.async = true;
    script.dataset.plaidLink = "1";
    script.onload = () => resolve();
    script.onerror = () => {
      plaidScriptPromise = null;
      reject(new Error("Could not load Plaid Link from cdn.plaid.com."));
    };
    document.head.appendChild(script);
  });
  return plaidScriptPromise;
}

const IN_APP_RECOVERY_WINDOW_MS = 15 * 60 * 1000;

interface PendingHostedLink {
  hostId: string;
  token: string;
  url: string | null;
  itemCount: number;
  slotsUsed: number;
  itemIds: string[];
}

interface PendingInAppLink {
  hostId: string;
  token: string;
  itemCount: number;
  slotsUsed: number;
  itemIds: string[];
  startedAt: number;
}

interface MacBrowserBaseline {
  hostId: string;
  itemCount: number;
  slotsUsed: number;
  itemIds: string[];
}

function safeHostedLinkHref(rawUrl: string | null | undefined): string | null {
  if (!rawUrl) return null;
  try {
    const parsed = new URL(rawUrl);
    const host = parsed.hostname.toLowerCase();
    if (parsed.protocol === "https:" && (host === "plaid.com" || host.endsWith(".plaid.com"))) {
      return parsed.toString();
    }
    if (parsed.protocol === "http:" && (host === "127.0.0.1" || host === "localhost")) {
      return parsed.toString();
    }
  } catch {
    return null;
  }
  return null;
}

function linkCompletedNotice(items: ReadonlyArray<FinanceItem>, knownIds?: ReadonlyArray<string>): string {
  const target =
    (knownIds ? items.find((i) => !knownIds.includes(i.itemId)) : undefined) ??
    items[items.length - 1];
  return target?.error
    ? "Bank linked — tap Sync once Plaid finishes preparing initial purchases."
    : "Bank linked and synced.";
}

function useNowMs(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

function shortMonthChipLabel(month: string, latestMonth?: string): string {
  const full = formatFinanceMonth(month);
  const [monthName, year] = full.split(" ");
  if (!monthName) return full;
  if (latestMonth && year && latestMonth.slice(0, 4) !== year) {
    return `${monthName.slice(0, 3)} ${year}`;
  }
  return monthName;
}

function FinanceSheet({
  title,
  locked,
  onClose,
  children,
}: {
  title: string;
  locked?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const sheetRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  // Locked means a request is running: Back waits, as Close and Escape do.
  useBackLayer(() => { if (!locked) onClose(); });

  useEffect(() => {
    sheetRef.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !locked) {
        onCloseRef.current();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [locked]);

  return overTabBar(
    <div
      className="ph-sheet-back"
      onClick={(e) => {
        if (e.target === e.currentTarget && !locked) onClose();
      }}
    >
      <div ref={sheetRef} className="ph-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1}>
        <div className="ph-handle" />
        <div className="ph-sheet-title">
          <h3>{title}</h3>
          <button
            type="button"
            className="ph-icon"
            aria-label="Close"
            disabled={locked}
            onClick={onClose}
          >
            <X size={20} />
          </button>
        </div>
        <div className="ph-sheet-body">{children}</div>
      </div>
    </div>,
  );
}

function DetailLine({ label, value }: { label: string; value: ReactNode }) {
  return (
    <p className="ph-fin-line">
      <span>{label}</span>
      <span>{value}</span>
    </p>
  );
}

export function PhoneFinance({
  hosts,
  links,
  covered,
  showBalances,
  onAskAgent,
  rpcTimeoutMs = FINANCE_RPC_TIMEOUT_MS,
  slowHintMs = 3_500,
  getBankSignIn = nativeBankSignIn,
  page: controlledPage,
  onPageChange,
  nowMs: fixedNowMs,
}: {
  hosts: PhoneHost[];
  links?: FinanceHostLink[];
  covered: boolean;
  showBalances: boolean;
  onAskAgent?: (hostId: string, promptDraft: string) => void;
  rpcTimeoutMs?: number;
  slowHintMs?: number;
  /** The in-app sign-in sheet, or null when this build has none (Safari hand-off). */
  getBankSignIn?: () => BankSignInOpener | null;
  /** Which page is showing. The app owns it so the top bar can say "Back to Finance". */
  page?: FinancePage;
  onPageChange?: (page: FinancePage) => void;
  /** A fixed clock for tests. */
  nowMs?: number;
}) {
  const liveNowMs = useNowMs();
  const nowMs = fixedNowMs ?? liveNowMs;
  const [ownPage, setOwnPage] = useState<FinancePage>("home");
  const page = controlledPage ?? ownPage;
  const setPage = onPageChange ?? setOwnPage;
  const todayIso = useMemo(() => localIsoDate(nowMs), [nowMs]);

  const isHostOnline = (host: PhoneHost) => {
    const link = links?.find((item) => item.id === host.machine.id);
    if (link) return link.status === "online";
    return !host.connection || host.connection.get().status.kind === "connected";
  };

  const capableHosts = hosts.filter(
    (host) => host.supports?.("finance_v1") !== false && typeof host.backend.financeSnapshot === "function",
  );
  const [selectedHostId, setSelectedHostId] = useState<string>(() => capableHosts[0]?.machine.id ?? "");
  const activeHost =
    capableHosts.find((h) => h.machine.id === selectedHostId && isHostOnline(h)) ??
    capableHosts.find(isHostOnline) ??
    capableHosts[0] ??
    null;
  const activeOnline = activeHost ? isHostOnline(activeHost) : false;
  const activeName =
    (activeHost && links?.find((l) => l.id === activeHost.machine.id)?.name) ||
    activeHost?.machine.name ||
    "your Mac";

  const { data: snapshot, error: loadError, loading } = useFinanceSnapshot(
    activeHost && activeOnline ? activeHost.backend : null,
  );

  const [activeTab, setActiveTab] = useState<FinanceTab>("overview");
  const [editingKeys, setEditingKeys] = useState(false);
  const [clientId, setClientId] = useState("");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [slowSave, setSlowSave] = useState(false);
  const [notice, setNotice] = useState<{ text: string; bad?: boolean } | null>(null);
  const [pendingHosted, setPendingHosted] = useState<PendingHostedLink | null>(null);
  const [pendingInApp, setPendingInApp] = useState<PendingInAppLink | null>(null);
  const [macBrowserBaseline, setMacBrowserBaseline] = useState<MacBrowserBaseline | null>(null);
  const pendingInAppChecking = useRef(false);
  const [sheet, setSheet] = useState<ActiveSheet>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [selectedMonth, setSelectedMonth] = useState<string | null>(null);
  const [selectedAccountId, setSelectedAccountId] = useState<string | null>(null);
  const [selectedCategory, setSelectedCategory] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState("");

  const activeHostId = activeHost?.machine.id ?? "";
  const backend = activeHost?.backend ?? null;

  useEffect(() => {
    setPendingHosted((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setPendingInApp((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setMacBrowserBaseline((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setSelectedMonth(null);
    setSelectedAccountId(null);
    setSelectedCategory(null);
    setSearchQuery("");
    setSheet(null);
  }, [activeHostId]);

  // The two chart pages exist only while a bank is linked. Anything else (another Mac picked, the
  // last bank unlinked, keys being replaced) goes back to Finance itself.
  const hasLinkedBank = Boolean(snapshot && snapshot.configured && !editingKeys && snapshot.items.length > 0);
  const pageHostId = useRef(activeHostId);
  useEffect(() => {
    const hostChanged = pageHostId.current !== activeHostId;
    pageHostId.current = activeHostId;
    if (page !== "home" && (hostChanged || (!hasLinkedBank && !loading))) setPage("home");
  }, [activeHostId, hasLinkedBank, loading, page, setPage]);

  useEffect(() => {
    if (busy !== "saving-keys") {
      setSlowSave(false);
      return;
    }
    const timer = setTimeout(() => setSlowSave(true), slowHintMs);
    return () => clearTimeout(timer);
  }, [busy, slowHintMs]);

  const checkPendingHostedLink = useCallback(
    async (silent = false) => {
      if (!backend?.financeLinkComplete || !pendingHosted || pendingHosted.hostId !== activeHostId) return;
      if (!silent) setBusy("checking-link");
      const baselineIds = (snapshot?.items ?? []).map((i) => i.itemId);
      try {
        const reply = await withFinanceTimeout(
          backend.financeLinkComplete(pendingHosted.token),
          activeName,
          rpcTimeoutMs,
        );
        updateFinanceCache(backend, reply.snapshot);
        if (reply.completed) {
          setPendingHosted(null);
          setNotice({ text: linkCompletedNotice(reply.snapshot.items, baselineIds) });
        } else if (!silent) {
          setNotice({ text: "Still waiting for bank sign-in to finish in Safari." });
        }
      } catch (err) {
        if (!silent) setNotice({ text: cleanError(err), bad: true });
      } finally {
        if (!silent) setBusy(null);
      }
    },
    [activeHostId, activeName, backend, pendingHosted, rpcTimeoutMs, snapshot?.items],
  );

  useEffect(() => {
    if (!pendingHosted) return;
    const onVisible = () => {
      if (document.visibilityState === "visible") void checkPendingHostedLink(true);
    };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onVisible);
    return () => {
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", onVisible);
    };
  }, [pendingHosted, checkPendingHostedLink]);

  const checkPendingInAppLink = useCallback(async () => {
    if (
      !backend?.financeLinkComplete ||
      !pendingInApp ||
      pendingInApp.hostId !== activeHostId ||
      !activeOnline ||
      pendingInAppChecking.current
    ) {
      return;
    }
    if (Date.now() - pendingInApp.startedAt >= IN_APP_RECOVERY_WINDOW_MS) {
      setPendingInApp(null);
      return;
    }
    pendingInAppChecking.current = true;
    const target = pendingInApp;
    try {
      const reply = await withFinanceTimeout(
        backend.financeLinkComplete(target.token),
        activeName,
        rpcTimeoutMs,
      );
      updateFinanceCache(backend, reply.snapshot);
      if (reply.completed) {
        setPendingInApp((cur) => (cur?.token === target.token ? null : cur));
        setNotice({ text: linkCompletedNotice(reply.snapshot.items, target.itemIds) });
      }
    } catch (err) {
      const msg = cleanError(err).toLowerCase();
      if (msg.includes("expired") || msg.includes("wasn't started")) {
        setPendingInApp((cur) => (cur?.token === target.token ? null : cur));
      }
    } finally {
      pendingInAppChecking.current = false;
    }
  }, [activeHostId, activeName, activeOnline, backend, pendingInApp, rpcTimeoutMs]);

  useEffect(() => {
    if (!pendingInApp) return;
    const onResume = () => {
      if (document.visibilityState === "visible") void checkPendingInAppLink();
    };
    document.addEventListener("visibilitychange", onResume);
    window.addEventListener("focus", onResume);
    return () => {
      document.removeEventListener("visibilitychange", onResume);
      window.removeEventListener("focus", onResume);
    };
  }, [pendingInApp, checkPendingInAppLink]);

  const wasOnlineRef = useRef(activeOnline);
  useEffect(() => {
    const cameOnline = !wasOnlineRef.current && activeOnline;
    wasOnlineRef.current = activeOnline;
    if (cameOnline && pendingInApp) {
      void checkPendingInAppLink();
    }
  }, [activeOnline, pendingInApp, checkPendingInAppLink]);

  // Clear pending link watchers automatically once the daemon pushes a new bank connection.
  useEffect(() => {
    if (!snapshot) return;
    if (pendingInApp && pendingInApp.hostId === activeHostId) {
      const addedNewBank =
        snapshot.items.length > pendingInApp.itemCount ||
        snapshot.lifetimeSlotsUsed > pendingInApp.slotsUsed ||
        snapshot.items.some((i) => !pendingInApp.itemIds.includes(i.itemId));
      if (addedNewBank) {
        const knownIds = pendingInApp.itemIds;
        setPendingInApp(null);
        setNotice({ text: linkCompletedNotice(snapshot.items, knownIds) });
      }
    }
    if (pendingHosted && pendingHosted.hostId === activeHostId) {
      const addedNewBank =
        snapshot.items.length > pendingHosted.itemCount ||
        snapshot.lifetimeSlotsUsed > pendingHosted.slotsUsed ||
        snapshot.items.some((i) => !pendingHosted.itemIds.includes(i.itemId));
      if (addedNewBank) {
        const knownIds = pendingHosted.itemIds;
        setPendingHosted(null);
        setNotice({ text: linkCompletedNotice(snapshot.items, knownIds) });
      }
    }
    if (macBrowserBaseline && macBrowserBaseline.hostId === activeHostId) {
      const addedNewBank =
        snapshot.items.length > macBrowserBaseline.itemCount ||
        snapshot.lifetimeSlotsUsed > macBrowserBaseline.slotsUsed ||
        snapshot.items.some((i) => !macBrowserBaseline.itemIds.includes(i.itemId));
      if (addedNewBank) {
        const knownIds = macBrowserBaseline.itemIds;
        setMacBrowserBaseline(null);
        setNotice({ text: linkCompletedNotice(snapshot.items, knownIds) });
      }
    }
  }, [activeHostId, macBrowserBaseline, pendingHosted, pendingInApp, snapshot]);

  const pasteInto = async (setter: (val: string) => void, fieldName: string) => {
    try {
      const clip = await navigator.clipboard.readText();
      if (clip && clip.trim()) {
        setter(clip.trim());
        setNotice(null);
      } else {
        setNotice({ text: `Clipboard is empty — copy your ${fieldName} first.`, bad: true });
      }
    } catch {
      setNotice({ text: `Paste is blocked by this browser; long-press the ${fieldName} field to paste.`, bad: true });
    }
  };

  const saveKeys = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!backend?.financeKeysSave || busy) return;
    const cid = clientId.trim();
    const sec = secret.trim();
    if (!cid || !sec) {
      setNotice({ text: "Paste both your Plaid Client ID and Production / Trial secret.", bad: true });
      return;
    }
    setBusy("saving-keys");
    setNotice(null);
    try {
      const next = await withFinanceTimeout(backend.financeKeysSave(cid, sec), activeName, rpcTimeoutMs);
      updateFinanceCache(backend, next);
      setClientId("");
      setSecret("");
      setEditingKeys(false);
      setNotice({ text: `Saved Plaid keys on ${activeName}.` });
    } catch (err) {
      setNotice({ text: cleanError(err), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const removeKeys = async () => {
    if (!backend?.financeKeysRemove || busy) return;
    setBusy("removing-keys");
    setNotice(null);
    try {
      const next = await withFinanceTimeout(backend.financeKeysRemove(), activeName, rpcTimeoutMs);
      updateFinanceCache(backend, next);
      setEditingKeys(false);
      setNotice({ text: "Removed Plaid keys from Keychain." });
    } catch (err) {
      setNotice({ text: cleanError(err), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const startLink = async (hostBrowser: boolean) => {
    if (!backend?.financeLinkBegin || !activeHost || busy) return;
    setBusy(hostBrowser ? "link-mac" : "link");
    setNotice(null);
    const baselineIds = (snapshot?.items ?? []).map((i) => i.itemId);
    const baselineCount = snapshot?.items.length ?? 0;
    const baselineSlots = snapshot?.lifetimeSlotsUsed ?? 0;
    setPendingInApp(null);
    const openSheet = hostBrowser || !backend.financeLinkComplete ? null : getBankSignIn();
    try {
      const session = await withFinanceTimeout(
        backend.financeLinkBegin(hostBrowser, openSheet ? { inAppReturn: true } : undefined),
        activeName,
        rpcTimeoutMs,
      );
      if (session.hostBrowserOpened) {
        setMacBrowserBaseline({
          hostId: activeHost.machine.id,
          itemCount: baselineCount,
          slotsUsed: baselineSlots,
          itemIds: baselineIds,
        });
        setNotice({ text: `Opened bank sign-in in the browser on ${activeName}.` });
        return;
      }
      const safeHostedUrl = safeHostedLinkHref(session.hostedLinkUrl);
      if (openSheet && safeHostedUrl && session.linkToken && backend.financeLinkComplete) {
        // In-app sheet: Plaid returns here when sign-in finishes or exits, and app-to-app OAuth
        // banks (like Chase) can jump out to their app and finish in Safari after the sheet closes.
        // Keep the link token for background/resume recovery if this first check misses or errs.
        const outcome = await openSheet(safeHostedUrl);
        if (outcome === "busy") return;
        const recoveryEntry: PendingInAppLink = {
          hostId: activeHost.machine.id,
          token: session.linkToken,
          itemCount: baselineCount,
          slotsUsed: baselineSlots,
          itemIds: baselineIds,
          startedAt: Date.now(),
        };
        try {
          const reply = await withFinanceTimeout(
            backend.financeLinkComplete(session.linkToken),
            activeName,
            rpcTimeoutMs,
          );
          updateFinanceCache(backend, reply.snapshot);
          if (reply.completed) {
            setNotice({ text: linkCompletedNotice(reply.snapshot.items, baselineIds) });
          } else {
            setPendingInApp(recoveryEntry);
            if (outcome === "completed") {
              setNotice({ text: "Bank sign-in closed before a bank was linked." });
            }
          }
        } catch (err) {
          setPendingInApp(recoveryEntry);
          if (outcome === "completed") throw err;
        }
        return;
      }
      if (safeHostedUrl && session.linkToken) {
        setPendingHosted({
          hostId: activeHost.machine.id,
          token: session.linkToken,
          url: safeHostedUrl,
          itemCount: baselineCount,
          slotsUsed: baselineSlots,
          itemIds: baselineIds,
        });
        window.open(safeHostedUrl, "_blank", "noopener,noreferrer");
        return;
      }
      if (session.linkToken) {
        await loadPlaidInlineScript();
        if (!window.Plaid) throw new Error("Plaid Link failed to initialize.");
        const handler = window.Plaid.create({
          token: session.linkToken,
          onSuccess: (publicToken, metadata) => {
            if (!backend.financeLinkExchange) return;
            setBusy("exchanging");
            const inst = metadata?.institution;
            withFinanceTimeout(
              backend.financeLinkExchange(publicToken, inst?.institution_id ?? null, inst?.name ?? null),
              activeName,
              rpcTimeoutMs,
            )
              .then((next) => {
                updateFinanceCache(backend, next);
                setNotice({ text: linkCompletedNotice(next.items, baselineIds) });
              })
              .catch((err) => setNotice({ text: cleanError(err), bad: true }))
              .finally(() => setBusy(null));
          },
          onExit: (err) => {
            if (err) {
              setNotice({
                text: err.display_message || err.error_message || "Bank sign-in closed with an error.",
                bad: true,
              });
            }
          },
        });
        handler.open();
      }
    } catch (err) {
      setNotice({ text: cleanError(err), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const syncAll = async () => {
    if (!backend?.financeSync || busy) return;
    setBusy("syncing");
    setNotice(null);
    try {
      const next = await withFinanceTimeout(backend.financeSync(null), activeName, rpcTimeoutMs);
      updateFinanceCache(backend, next);
    } catch (err) {
      setNotice({ text: cleanError(err), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const confirmUnlink = async (item: FinanceItem) => {
    if (!backend?.financeItemUnlink || busy) return;
    setBusy("unlinking");
    setNotice(null);
    try {
      const next = await withFinanceTimeout(backend.financeItemUnlink(item.itemId), activeName, rpcTimeoutMs);
      updateFinanceCache(backend, next);
      setSheet(null);
      setNotice({ text: `Unlinked ${item.institutionName}.` });
    } catch (err) {
      setNotice({ text: cleanError(err), bad: true });
    } finally {
      setBusy(null);
    }
  };

  const copyText = (id: string, text: string) => {
    void navigator.clipboard?.writeText(text).then(
      () => {
        setCopiedId(id);
        setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1500);
      },
      () => setNotice({ text: "Could not copy to clipboard.", bad: true }),
    );
  };

  if (hosts.length === 0) {
    return (
      <main className="ph-content ph-finance" inert={covered}>
        <div className="ph-empty">
          <p>Pair a machine to set up Finance with your Plaid Trial keys.</p>
        </div>
      </main>
    );
  }

  if (!activeHost) {
    return (
      <main className="ph-content ph-finance" inert={covered}>
        <div className="ph-card">
          <p className="ph-muted">Update Apex Deck on your paired machine to use Finance.</p>
        </div>
      </main>
    );
  }

  if (!activeOnline && !snapshot) {
    return (
      <main className="ph-content ph-finance" inert={covered}>
        <div className="ph-card">
          <p className="ph-muted">{activeName} is offline. Reconnect to view or sync your accounts.</p>
        </div>
      </main>
    );
  }

  const machinePicker = capableHosts.length > 1 && (
    <div className="ph-segment" role="radiogroup" aria-label="Finance machine">
      {capableHosts.map((h) => {
        const label = links?.find((l) => l.id === h.machine.id)?.name ?? h.machine.name;
        const selected = h.machine.id === activeHost.machine.id;
        return (
          <button
            key={h.machine.id}
            type="button"
            role="radio"
            aria-checked={selected}
            onClick={() => setSelectedHostId(h.machine.id)}
          >
            {label}
          </button>
        );
      })}
    </div>
  );

  const pendingHostedCard = pendingHosted && pendingHosted.hostId === activeHost.machine.id && (
    <div className="ph-card">
      <p className="ph-sheet-text">
        Finish signing in to your bank in Safari, then tap <b>Finish linking</b> below to sync your accounts.
      </p>
      <div className="ph-fin-actions">
        {pendingHosted.url && (
          <a
            href={pendingHosted.url}
            target="_blank"
            rel="noopener noreferrer"
            className="ph-wide ph-fin-safari-link"
          >
            Open bank sign-in in Safari
          </a>
        )}
        <button
          type="button"
          className="primary ph-wide"
          disabled={Boolean(busy)}
          onClick={() => void checkPendingHostedLink(false)}
        >
          {busy === "checking-link" ? "Checking…" : "Finish linking"}
        </button>
        <button
          type="button"
          className="ph-wide"
          disabled={Boolean(busy)}
          onClick={() => setPendingHosted(null)}
        >
          Cancel
        </button>
      </div>
    </div>
  );

  const macBrowserWaitingCard = macBrowserBaseline && macBrowserBaseline.hostId === activeHost.machine.id && (
    <div className="ph-card">
      <p className="ph-sheet-text" role="status">
        Complete bank sign-in in the browser window opened on {activeName}. This screen updates automatically when finished.
      </p>
      <div className="ph-fin-actions">
        <button
          type="button"
          className="ph-wide"
          disabled={Boolean(busy)}
          onClick={() => setMacBrowserBaseline(null)}
        >
          Dismiss
        </button>
      </div>
    </div>
  );

  const showTabbed = hasLinkedBank;

  if (!showTabbed) {
    return (
      <main className="ph-content ph-finance" inert={covered}>
        {machinePicker}

        {!snapshot && loading ? (
          <p className="ph-muted" role="status">Loading Finance from {activeName}…</p>
        ) : !snapshot ? (
          <div className="ph-card">
            <p className="ph-amber" role="alert">{loadError || `Could not load Finance from ${activeName}.`}</p>
          </div>
        ) : !snapshot.configured || editingKeys ? (
          <>
            <p className="ph-intro">
              Bring your own free Plaid Trial keys (up to 10 bank connections). Keys stay in Keychain on {activeName} and never enter chat snapshots.
            </p>
            <div className="ph-section">Your Plaid keys · {activeName}</div>
            <div className="ph-card">
              <form className="ph-fin-form" onSubmit={(e) => void saveKeys(e)}>
                <div className="ph-fin-field">
                  <label htmlFor="ph-plaid-cid">Client ID</label>
                  <div className="ph-fin-input-row">
                    <input
                      id="ph-plaid-cid"
                      type="text"
                      value={clientId}
                      onChange={(e) => setClientId(e.target.value)}
                      placeholder="From dashboard.plaid.com → Keys"
                      autoCapitalize="off"
                      autoCorrect="off"
                      spellCheck={false}
                      disabled={Boolean(busy)}
                    />
                    <button
                      type="button"
                      disabled={Boolean(busy)}
                      onClick={() => void pasteInto(setClientId, "Client ID")}
                    >
                      Paste
                    </button>
                  </div>
                </div>
                <div className="ph-fin-field">
                  <label htmlFor="ph-plaid-sec">Production / Trial secret</label>
                  <div className="ph-fin-input-row">
                    <input
                      id="ph-plaid-sec"
                      type="password"
                      value={secret}
                      onChange={(e) => setSecret(e.target.value)}
                      placeholder="Production or Trial secret (not Sandbox)"
                      autoCapitalize="off"
                      autoCorrect="off"
                      spellCheck={false}
                      disabled={Boolean(busy)}
                    />
                    <button
                      type="button"
                      disabled={Boolean(busy)}
                      onClick={() => void pasteInto(setSecret, "Secret")}
                    >
                      Paste
                    </button>
                  </div>
                </div>
                {notice && (
                  <p className={`ph-sheet-text ${notice.bad ? "ph-amber" : "ph-mint"}`} role={notice.bad ? "alert" : "status"}>
                    {notice.text}
                  </p>
                )}
                {slowSave && !notice && (
                  <p className="ph-sheet-text ph-amber" role="status">
                    Waiting on {activeName} — if macOS is showing a Keychain prompt on your Mac screen, unlock or allow it there.
                  </p>
                )}
                <div className="ph-fin-actions">
                  <button
                    type="submit"
                    className="primary ph-wide"
                    disabled={Boolean(busy) || !activeOnline}
                  >
                    {busy === "saving-keys" ? "Checking & saving…" : "Test and save"}
                  </button>
                  {editingKeys && (
                    <button
                      type="button"
                      className="ph-wide"
                      disabled={Boolean(busy)}
                      onClick={() => {
                        setEditingKeys(false);
                        setNotice(null);
                      }}
                    >
                      Cancel
                    </button>
                  )}
                </div>
              </form>
            </div>
          </>
        ) : (
          <>
            <p className="ph-intro">
              Read-only via your Plaid Trial keys ({snapshot.clientIdHint ?? "Keychain"}).{" "}
              <b>{snapshot.lifetimeSlotsUsed} of {snapshot.trialSlotLimit} Trial slots used in Deck.</b>
            </p>
            {pendingHostedCard}
            {macBrowserWaitingCard}
            {notice && (
              <p className={`ph-sheet-text ${notice.bad ? "ph-amber" : "ph-mint"}`} role={notice.bad ? "alert" : "status"}>
                {notice.text}
              </p>
            )}
            <div className="ph-card">
              <p className="ph-sheet-text">
                No banks linked yet. Linking a bank uses 1 of your {snapshot.trialSlotLimit} free Plaid Trial connections (connections tested outside Deck also count toward Plaid’s limit).
              </p>
              <div className="ph-fin-actions">
                <button
                  type="button"
                  className="primary ph-wide"
                  disabled={Boolean(busy) || !activeOnline}
                  onClick={() => void startLink(false)}
                >
                  {busy === "link" ? "Starting Plaid Link…" : "Link a bank"}
                </button>
                <button
                  type="button"
                  className="ph-wide"
                  disabled={Boolean(busy) || !activeOnline}
                  onClick={() => void startLink(true)}
                >
                  {busy === "link-mac" ? `Opening on ${activeName}…` : `Open sign-in on ${activeName}`}
                </button>
              </div>
            </div>
            <div className="ph-section">Plaid keys · {activeName}</div>
            <div className="ph-list">
              <button type="button" className="ph-srow" disabled={Boolean(busy)} onClick={() => setEditingKeys(true)}>
                <span className="ph-grow">
                  <strong>Replace Plaid keys</strong>
                  <small>Client ID {snapshot.clientIdHint ?? "saved"} · {snapshot.keySource === "environment" ? "From environment" : "Saved in Keychain"}</small>
                </span>
                <ChevronRight size={16} />
              </button>
              {snapshot.keySource === "saved" && (
                <button type="button" className="ph-srow ph-fin-danger" disabled={Boolean(busy)} onClick={() => void removeKeys()}>
                  <span className="ph-grow">
                    <strong>Remove Plaid keys</strong>
                    <small>Deletes Client ID and Secret from {activeName} Keychain</small>
                  </span>
                </button>
              )}
            </div>
          </>
        )}
      </main>
    );
  }

  // Tabbed Finance view (snapshot is guaranteed configured with >= 1 linked item)
  const snap = snapshot!;
  const accounts = snap.accounts;
  const transactions = snap.transactions;
  const itemsById = new Map(snap.items.map((item) => [item.itemId, item]));
  const accountById = new Map(accounts.map((acc) => [acc.accountId, acc]));

  // Months, newest first. The current month is always offered, even before its first purchase.
  const currentMonth = todayIso.slice(0, 7);
  const txMonthKeys = financeMonthKeys(transactions);
  const monthKeys = txMonthKeys.includes(currentMonth)
    ? txMonthKeys
    : [currentMonth, ...txMonthKeys].sort().reverse();
  const oldestMonth = txMonthKeys[txMonthKeys.length - 1] ?? currentMonth;
  // Track the month by key, not position, so a sync that adds a newer month keeps you where you were.
  const shownMonth = selectedMonth && monthKeys.includes(selectedMonth) ? selectedMonth : currentMonth;
  const spendCurrency = accounts[0]?.currency ?? transactions[0]?.currency ?? "USD";
  // Hosts that send `months` supply the totals; for older hosts they are worked out here.
  const monthSpend = (month: string) => {
    const series = monthSpendSeries(transactions, month, todayIso);
    const fromHost = Array.isArray(snap.months) ? snap.months.find((m) => m.month === month) : undefined;
    const earlier = previousFinanceMonth(month);
    return {
      series,
      total: fromHost?.total ?? series.total,
      categories: fromHost?.categories ?? monthSpendCategories(transactions, month),
      previous: earlier >= oldestMonth ? monthSpendSeries(transactions, earlier, todayIso) : null,
    };
  };

  const monthTransactions = transactions.filter((tx) => tx.date.startsWith(`${shownMonth}-`));

  const worth = netWorthNow(accounts);
  const worthSeries = netWorthSeries(snap.netWorthHistory, accounts, todayIso);

  // Transactions tab filters
  const activeAccountFilter = selectedAccountId && accountById.has(selectedAccountId) ? selectedAccountId : null;
  const trimmedQuery = searchQuery.trim().toLowerCase();
  const filteredTransactions = monthTransactions.filter((tx) => {
    if (activeAccountFilter && tx.accountId !== activeAccountFilter) return false;
    if (selectedCategory && tx.category !== selectedCategory) return false;
    if (trimmedQuery) {
      const acc = accountById.get(tx.accountId);
      const haystack = `${tx.merchantName ?? ""} ${tx.name} ${tx.category} ${acc ? accountTitleWithMask(acc) : ""}`.toLowerCase();
      if (!haystack.includes(trimmedQuery)) return false;
    }
    return true;
  });

  const filteredSpent = filteredTransactions
    .filter(isFinanceSpendTransaction)
    .reduce((sum, tx) => sum + tx.amount, 0);

  const dayGroups: Array<{ date: string; items: FinanceTransaction[] }> = [];
  const dayGroupMap = new Map<string, FinanceTransaction[]>();
  for (const tx of filteredTransactions) {
    let list = dayGroupMap.get(tx.date);
    if (!list) {
      list = [];
      dayGroupMap.set(tx.date, list);
      dayGroups.push({ date: tx.date, items: list });
    }
    list.push(tx);
  }
  dayGroups.sort((a, b) => b.date.localeCompare(a.date));

  const monthCategoryChoices = (() => {
    const set = new Set<string>();
    for (const tx of monthTransactions) {
      if (tx.category) set.add(tx.category);
    }
    if (selectedCategory) set.add(selectedCategory);
    return [...set].sort((a, b) => a.localeCompare(b));
  })();

  const hasActiveFilter = Boolean(activeAccountFilter || selectedCategory || trimmedQuery);

  const openCategoryInTransactions = (category: string) => {
    setSelectedCategory(category);
    setSelectedAccountId(null);
    setSearchQuery("");
    setActiveTab("transactions");
    setPage("home");
  };

  const openAccountInTransactions = (accountId: string) => {
    const hasInShownMonth = transactions.some(
      (tx) => tx.accountId === accountId && tx.date.startsWith(`${shownMonth}-`),
    );
    if (!hasInShownMonth) {
      const accountMonths = financeMonthKeys(transactions.filter((tx) => tx.accountId === accountId));
      if (accountMonths[0]) setSelectedMonth(accountMonths[0]);
    }
    setSelectedAccountId(accountId);
    setSelectedCategory(null);
    setSearchQuery("");
    setActiveTab("transactions");
    setSheet(null);
  };

  const renderTxAmount = (tx: FinanceTransaction) => {
    const isMoneyIn = tx.amount < 0 && !tx.reversed;
    const text = tx.reversed
      ? formatFinanceMoney(Math.abs(tx.amount), tx.currency, showBalances)
      : formatFinanceMoney(tx.amount, tx.currency, showBalances, { signedPurchase: true });
    return (
      <span
        className={`ph-srow-value ph-fin-amt ph-fin-amt-bright${showBalances && isMoneyIn ? " ph-fin-in" : ""}${tx.reversed ? " ph-fin-reversed" : ""}`}
      >
        {text}
      </span>
    );
  };

  const renderTxRow = (tx: FinanceTransaction, showAccount = true) => {
    const acc = accountById.get(tx.accountId);
    return (
      <button
        key={tx.transactionId}
        type="button"
        className="ph-srow ph-wt-row ph-fin-tx"
        onClick={() => setSheet({ kind: "transaction", tx })}
      >
        <FinanceTxAvatar tx={tx} accountKind={acc?.kind} />
        <span className="ph-grow">
          <strong>{tx.merchantName || tx.name}</strong>
          <small>
            {tx.category}
            {showAccount ? (acc ? ` · ${accountTitleWithMask(acc)}` : "") : ` · ${formatFinanceDay(tx.date, todayIso)}`}
            {tx.pending ? " · Pending" : ""}
            {tx.reversed ? " · Returned" : ""}
          </small>
        </span>
        {renderTxAmount(tx)}
      </button>
    );
  };

  const accountIdsWithAccounts = new Set(accounts.map((a) => a.itemId));
  const orphanItems = snap.items.filter((item) => !accountIdsWithAccounts.has(item.itemId));
  const hasNativeSignIn = Boolean(backend?.financeLinkComplete && getBankSignIn());

  return (
    <main className="ph-content ph-finance ph-fin-tabbed" inert={covered}>
      {page === "net-worth" && (
        <FinanceNetWorthPage
          points={worthSeries.points}
          fromHost={worthSeries.fromHost}
          now={worth}
          accounts={accounts}
          currency={spendCurrency}
          showBalances={showBalances}
          todayIso={todayIso}
        />
      )}
      {page === "spending" && (() => {
        const shown = monthSpend(shownMonth);
        return (
          <FinanceSpendingPage
            monthKeys={monthKeys}
            current={shown.series}
            previous={shown.previous}
            total={shown.total}
            categories={shown.categories}
            currency={spendCurrency}
            showBalances={showBalances}
            onMonth={setSelectedMonth}
            onPickMonth={() => setSheet({ kind: "pick", what: "month" })}
            onCategory={openCategoryInTransactions}
          />
        );
      })()}
      {page === "home" && (
      <>
      <div className="ph-fin-tabs">
        {machinePicker}
        <div className="ph-segment" role="radiogroup" aria-label="Finance sections">
          {(["overview", "accounts", "transactions"] as const).map((tab) => (
            <button
              key={tab}
              type="button"
              role="radio"
              aria-checked={activeTab === tab}
              onClick={() => setActiveTab(tab)}
            >
              {tab === "overview" ? "Overview" : tab === "accounts" ? "Accounts" : "Transactions"}
            </button>
          ))}
        </div>
      </div>

      <div className="ph-fin-body" key={activeTab}>
        {pendingHostedCard}
        {macBrowserWaitingCard}
        {notice && (
          <p className={`ph-sheet-text ${notice.bad ? "ph-amber" : "ph-mint"}`} role={notice.bad ? "alert" : "status"}>
            {notice.text}
          </p>
        )}

        {activeTab === "overview" && (() => {
          const bankCount = snap.items.length;
          const previousDay = worthSeries.points.length > 1 ? worthSeries.points[worthSeries.points.length - 2] : null;
          const lastDay = worthSeries.points[worthSeries.points.length - 1];
          const worthChange = previousDay ? worth.netWorth - previousDay.netWorth : 0;
          const since = previousDay ? (lastDay.date === todayIso ? "yesterday" : formatShortIsoDate(previousDay.date)) : "";
          const hasInvestments = accounts.some((a) => !isOwedAccount(a) && financeAccountGroup(a) === "investment");
          const hasOther = accounts.some((a) => !isOwedAccount(a) && financeAccountGroup(a) === "other");
          const worthStats = [
            { label: "Cash", value: formatFinanceMoney(worth.cash, spendCurrency, showBalances) },
            ...(hasInvestments ? [{ label: "Investments", value: formatFinanceMoney(worth.investments, spendCurrency, showBalances) }] : []),
            ...(hasOther ? [{ label: "Other", value: formatFinanceMoney(worth.other, spendCurrency, showBalances) }] : []),
            { label: "Owed", value: formatOwed(worth.owed, spendCurrency, showBalances) },
          ];

          const thisMonth = monthSpend(currentMonth);
          const lastMonth = thisMonth.previous;
          const pace = lastMonth ? compareSpend(thisMonth.series, lastMonth) : null;
          const monthWord = formatFinanceMonth(currentMonth).split(" ")[0];
          const lastMonthWord = lastMonth ? formatFinanceMonth(lastMonth.month).split(" ")[0] : "";
          const lastShort = lastMonth ? formatShortIsoDate(`${lastMonth.month}-01`).split(" ")[0] : "";
          const daysLeft = thisMonth.series.daysInMonth - thisMonth.series.through;
          const showPace = Boolean(pace && lastMonth && lastMonth.total > 0);
          const paceShare = showPace && lastMonth ? thisMonth.total / lastMonth.total : 0;
          const tickShare = showPace && lastMonth && pace ? pace.compared / lastMonth.total : 0;
          const percentWords = (share: number) => `${Math.round(share * 100)}%`;

          return (
            <>
              <div className="ph-fin-intro-row">
                <p className="ph-intro">
                  <span>
                    {snap.lastSyncedAt ? `Synced ${formatSyncAge(snap.lastSyncedAt, nowMs)}` : "Not synced yet"}
                    {" · "}
                    {bankCount} {bankCount === 1 ? "bank" : "banks"}
                  </span>
                </p>
                <button
                  type="button"
                  className="ph-fin-sync-btn"
                  disabled={Boolean(busy) || !activeOnline}
                  aria-label="Sync accounts and purchases"
                  onClick={() => void syncAll()}
                >
                  <RefreshCw size={14} />
                  <span>{busy === "syncing" ? "Syncing…" : "Sync"}</span>
                </button>
              </div>

              <button type="button" className="ph-fin-total-card" data-fin-card="net-worth" onClick={() => setPage("net-worth")}>
                <span className="ph-fin-tc-head">
                  <span className="ph-fin-tc-icon ph-fin-tc-mint"><Coins size={19} /></span>
                  <span className="ph-fin-tc-label">Net worth</span>
                  <ChevronRight size={16} />
                </span>
                <span className="ph-fin-tc-value ph-fin-amt">{formatFinanceMoney(worth.netWorth, spendCurrency, showBalances)}</span>
                <span className="ph-fin-tc-note">
                  {previousDay && showBalances ? (
                    <>
                      <b className={worthChange < 0 ? undefined : "ph-fin-up"}>
                        {formatChange(worthChange, previousDay.netWorth, spendCurrency)}
                      </b>{" "}
                      since {since}
                    </>
                  ) : (
                    `Across ${accounts.length} ${accounts.length === 1 ? "account" : "accounts"}`
                  )}
                </span>
                <span className="ph-fin-tc-foot ph-fin-tc-stats">
                  {worthStats.map((stat) => (
                    <span key={stat.label}>
                      <small>{stat.label}</small>
                      <b className="ph-fin-amt">{stat.value}</b>
                    </span>
                  ))}
                </span>
              </button>

              <button
                type="button"
                className="ph-fin-total-card ph-fin-total-second"
                data-fin-card="spending"
                onClick={() => {
                  setSelectedMonth(null);
                  setPage("spending");
                }}
              >
                <span className="ph-fin-tc-head">
                  <span className="ph-fin-tc-icon ph-fin-tc-cyan"><CreditCard size={19} /></span>
                  <span className="ph-fin-tc-label">Spending <small>in {monthWord}</small></span>
                  <ChevronRight size={16} />
                </span>
                <span className="ph-fin-tc-value ph-fin-amt">{formatFinanceMoney(thisMonth.total, spendCurrency, showBalances)}</span>
                <span className="ph-fin-tc-note">
                  {pace && pace.percent !== null && pace.change !== 0 ? (
                    <>
                      <b>{pace.percent.toFixed(1)}% {pace.change > 0 ? "more" : "less"}</b> than this time last month
                    </>
                  ) : pace && pace.change === 0 && pace.compared > 0 ? (
                    "Same as this time last month"
                  ) : pace && pace.change > 0 ? (
                    "Nothing spent by this time last month"
                  ) : transactions.length === 0 ? (
                    "No purchases synced yet"
                  ) : (
                    "Nothing from last month to compare"
                  )}
                </span>
                <span className="ph-fin-tc-foot">
                  {showPace && lastMonth && pace && (
                    <span className="ph-fin-pace" aria-hidden="true">
                      <span className="ph-fin-pace-tick-label" style={{ left: `${Math.min(88, Math.max(12, tickShare * 100))}%` }}>
                        {lastShort} {pace.compareDay}
                        {showBalances ? ` · ${formatFinanceMoney(pace.compared, spendCurrency, true)}` : ""}
                      </span>
                      <span className="ph-fin-pace-track">
                        <span className="ph-fin-pace-fill" style={{ width: `${Math.min(100, paceShare * 100)}%` }} />
                        <span className="ph-fin-pace-tick" style={{ left: `${Math.min(100, tickShare * 100)}%` }} />
                      </span>
                    </span>
                  )}
                  <span className="ph-fin-pace-words">
                    {showPace && lastMonth ? (
                      <span>
                        <b>{percentWords(paceShare)}</b> of {lastMonthWord}’s {formatFinanceMoney(lastMonth.total, spendCurrency, showBalances)}
                      </span>
                    ) : (
                      <span>Day {thisMonth.series.through} of {thisMonth.series.daysInMonth}</span>
                    )}
                    <span>
                      <b>{daysLeft}</b> {daysLeft === 1 ? "day" : "days"} left
                    </span>
                  </span>
                </span>
              </button>
            </>
          );
        })()}

        {activeTab === "accounts" && (
          <>
            <div className="ph-list ph-fin-first">
              <button
                type="button"
                className="ph-srow"
                aria-label="Link a bank"
                disabled={Boolean(busy) || !activeOnline}
                onClick={() => setSheet({ kind: "link" })}
              >
                <span className="ph-srow-icon"><Plus size={20} /></span>
                <span className="ph-grow">
                  <strong>Link a bank</strong>
                  <small>{snap.lifetimeSlotsUsed} of {snap.trialSlotLimit} Trial slots used</small>
                </span>
                <ChevronRight size={16} />
              </button>
            </div>

            {snap.items.filter((item) => item.error).map((item) => (
              <p key={`err:${item.itemId}`} className="ph-sheet-text ph-amber" role="alert">
                {item.institutionName}: {item.error}
              </p>
            ))}

            {ACCOUNT_GROUPS.map((group) => {
              const groupAccounts = accounts.filter((a) => financeAccountGroup(a) === group.key);
              if (groupAccounts.length === 0) return null;
              const groupTotal = groupAccounts.reduce((sum, a) => sum + (a.currentBalance ?? 0), 0);
              const groupCurrency = groupAccounts[0]?.currency ?? spendCurrency;
              return (
                <div key={group.key}>
                  <div className="ph-section">
                    <span>
                      {group.label} ·{" "}
                      <b className="ph-fin-amt ph-fin-amt-bright">
                        {formatFinanceMoney(groupTotal, groupCurrency, showBalances)}
                      </b>
                      {group.owed ? " owed" : ""}
                    </span>
                  </div>
                  <div className="ph-list">
                    {groupAccounts.map((acc) => {
                      const item = itemsById.get(acc.itemId);
                      const syncAt = item?.lastSyncedAt ?? snap.lastSyncedAt;
                      return (
                        <button
                          key={acc.accountId}
                          type="button"
                          className="ph-srow ph-wt-row ph-fin-acc"
                          onClick={() => setSheet({ kind: "account", account: acc })}
                        >
                          <FinanceBankAvatar name={acc.institutionName} logo={item?.logo} />
                          <span className="ph-grow">
                            <strong>{accountTitleWithMask(acc)}</strong>
                            <small>
                              {acc.institutionName}
                              {syncAt ? ` · ${formatSyncAge(syncAt, nowMs)}` : ""}
                            </small>
                          </span>
                          <span className="ph-srow-value ph-fin-amt ph-fin-amt-bright">
                            {formatFinanceMoney(acc.currentBalance, acc.currency, showBalances)}
                          </span>
                          <ChevronRight size={16} />
                        </button>
                      );
                    })}
                  </div>
                </div>
              );
            })}

            <div className="ph-section">Connection</div>
            <div className="ph-list">
              <div className="ph-srow">
                <span className="ph-grow">
                  <strong>{snap.lifetimeSlotsUsed} of {snap.trialSlotLimit} Trial slots used in Deck</strong>
                  <small>
                    Client ID {snap.clientIdHint ?? "saved"} · Slots used outside Deck also count toward Plaid’s 10-connection Trial limit
                  </small>
                </span>
              </div>
              {orphanItems.map((item) => (
                <button
                  key={`orphan-unlink:${item.itemId}`}
                  type="button"
                  className="ph-srow ph-fin-danger"
                  disabled={Boolean(busy)}
                  onClick={() => setSheet({ kind: "unlink", item })}
                >
                  <span className="ph-grow">
                    <strong>Unlink {item.institutionName}…</strong>
                    <small>No accounts loaded yet</small>
                  </span>
                  <ChevronRight size={16} />
                </button>
              ))}
            </div>
          </>
        )}

        {activeTab === "transactions" && (
          <>
            <form
              role="search"
              className="ph-more-search ph-fin-search"
              onSubmit={(e) => e.preventDefault()}
            >
              <label>
                <svg
                  width="20"
                  height="20"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeLinecap="round"
                  aria-hidden="true"
                >
                  <circle cx="11" cy="11" r="6.5" />
                  <path d="m16 16 4.5 4.5" />
                </svg>
                <input
                  type="search"
                  aria-label="Search purchases"
                  placeholder="Search purchases"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                />
              </label>
            </form>

            <div className="ph-fin-chips">
              {(
                <button
                  type="button"
                  className="ph-fin-sync-btn ph-fin-chip"
                  onClick={() => setSheet({ kind: "pick", what: "month" })}
                >
                  <span>{shortMonthChipLabel(shownMonth, monthKeys[0])}</span>
                  <ChevronDown size={14} />
                </button>
              )}
              <button
                type="button"
                className={`ph-fin-sync-btn ph-fin-chip${activeAccountFilter ? " on" : ""}`}
                onClick={() => setSheet({ kind: "pick", what: "account" })}
              >
                <span>
                  {activeAccountFilter && accountById.get(activeAccountFilter)
                    ? accountTitleWithMask(accountById.get(activeAccountFilter)!)
                    : "All accounts"}
                </span>
                <ChevronDown size={14} />
              </button>
              <button
                type="button"
                className={`ph-fin-sync-btn ph-fin-chip${selectedCategory ? " on" : ""}`}
                onClick={() => setSheet({ kind: "pick", what: "category" })}
              >
                <span>{selectedCategory ?? "All categories"}</span>
                <ChevronDown size={14} />
              </button>
            </div>

            <p className="ph-intro ph-fin-count">
              {filteredTransactions.length} {filteredTransactions.length === 1 ? "transaction" : "transactions"}
              {" · "}
              <b className="ph-fin-amt">{formatFinanceMoney(filteredSpent, spendCurrency, showBalances)}</b>
              {" spent"}
            </p>

            {dayGroups.map(({ date, items }) => (
              <div key={date}>
                <div className="ph-section ph-fin-day">{formatFinanceDay(date, todayIso)}</div>
                <div className="ph-list">
                  {items.map((tx) => renderTxRow(tx, true))}
                </div>
              </div>
            ))}

            {filteredTransactions.length === 0 && (
              <div className="ph-empty">
                <p>{hasActiveFilter ? "Nothing matches. Clear a filter to see more." : "No transactions for this month."}</p>
                {hasActiveFilter && (
                  <button
                    type="button"
                    className="ph-more-link"
                    onClick={() => {
                      setSelectedAccountId(null);
                      setSelectedCategory(null);
                      setSearchQuery("");
                    }}
                  >
                    Clear filters
                  </button>
                )}
              </div>
            )}
          </>
        )}
      </div>
      </>
      )}

      {sheet?.kind === "account" && (() => {
        const acc = accountById.get(sheet.account.accountId) ?? sheet.account;
        const item = itemsById.get(acc.itemId);
        const title = accountTitleWithMask(acc);
        const owed = isOwedAccount(acc);
        const syncAt = item?.lastSyncedAt ?? snap.lastSyncedAt;
        const accTransactions = transactions.filter((tx) => tx.accountId === acc.accountId);
        const copyPayload = `${acc.institutionName} ${title} (${accountKindWords(acc)}): ${formatFinanceMoney(acc.currentBalance, acc.currency, true)}${owed ? " owed" : ""}`;
        return (
          <FinanceSheet title={title} onClose={() => setSheet(null)}>
            <p className="ph-fin-big">
              <FinanceBankAvatar name={acc.institutionName} logo={item?.logo} large />
              <b className="ph-fin-amt">{formatFinanceMoney(acc.currentBalance, acc.currency, showBalances)}</b>{" "}
              {owed ? "owed" : "balance"}
            </p>
            <div className="ph-fin-lines">
              <DetailLine label="Bank" value={acc.institutionName} />
              <DetailLine label="Type" value={accountKindWords(acc)} />
              {acc.limit != null && (
                <DetailLine
                  label="Credit limit"
                  value={<span className="ph-fin-amt">{formatFinanceMoney(acc.limit, acc.currency, showBalances)}</span>}
                />
              )}
              {acc.availableBalance != null && !owed && (
                <DetailLine
                  label="Available"
                  value={<span className="ph-fin-amt">{formatFinanceMoney(acc.availableBalance, acc.currency, showBalances)}</span>}
                />
              )}
              <DetailLine label="Synced" value={syncAt ? formatSyncAge(syncAt, nowMs) : "Not synced yet"} />
            </div>

            <div className="ph-section">
              Recent
              {accTransactions.length > 0 && (
                <button
                  type="button"
                  className="ph-section-action"
                  onClick={() => openAccountInTransactions(acc.accountId)}
                >
                  See all
                </button>
              )}
            </div>
            <div className="ph-list ph-fin-sheet-list">
              {accTransactions.slice(0, 3).map((tx) => renderTxRow(tx, false))}
              {accTransactions.length === 0 && (
                <p className="ph-sheet-text">No purchases synced for this account yet.</p>
              )}
            </div>

            <p className="ph-sheet-text ph-quiet">
              Agents cannot read this {isCreditAccount(acc) ? "card" : "account"} unless you send it below.
            </p>
            <div className="ph-wt-sheet-list">
              {onAskAgent && (
                <button
                  type="button"
                  className="ph-srow"
                  onClick={() => {
                    const prompt = buildAccountAgentPrompt(acc);
                    setSheet(null);
                    onAskAgent(activeHost.machine.id, prompt);
                  }}
                >
                  <span className="ph-grow">
                    <strong>Ask an agent about this {isCreditAccount(acc) ? "card" : "account"}</strong>
                    <small>Prefills only this summary into a new chat draft.</small>
                  </span>
                </button>
              )}
              <button
                type="button"
                className="ph-srow"
                onClick={() => copyText(acc.accountId, copyPayload)}
              >
                <span className="ph-grow">
                  <strong>{copiedId === acc.accountId ? "Copied" : "Copy details"}</strong>
                </span>
              </button>
              {item && (
                <button
                  type="button"
                  className="ph-srow ph-fin-danger"
                  disabled={Boolean(busy)}
                  onClick={() => setSheet({ kind: "unlink", item })}
                >
                  <span className="ph-grow">
                    <strong>Unlink {item.institutionName}…</strong>
                    <small>Removes every {item.institutionName} account from Deck</small>
                  </span>
                </button>
              )}
            </div>
          </FinanceSheet>
        );
      })()}

      {sheet?.kind === "transaction" && (() => {
        const tx = transactions.find((t) => t.transactionId === sheet.tx.transactionId) ?? sheet.tx;
        const acc = accountById.get(tx.accountId);
        const title = tx.merchantName || tx.name;
        const isMoneyIn = tx.amount < 0 && !tx.reversed;
        const amtText = tx.reversed
          ? formatFinanceMoney(Math.abs(tx.amount), tx.currency, showBalances)
          : formatFinanceMoney(tx.amount, tx.currency, showBalances, { signedPurchase: true });
        const copyPayload = `${title} · ${formatFinanceMoney(tx.amount, tx.currency, true, { signedPurchase: true })} · ${tx.date}${acc ? ` · ${accountTitleWithMask(acc)}` : ""} (${tx.category})`;
        return (
          <FinanceSheet title={title} onClose={() => setSheet(null)}>
            <p className="ph-fin-big">
              <FinanceTxAvatar tx={tx} accountKind={acc?.kind} large />
              <b className={`ph-fin-amt${tx.reversed ? " ph-fin-reversed" : ""}${showBalances && isMoneyIn ? " ph-fin-in" : ""}`}>
                {amtText}
              </b>
              {tx.reversed ? " returned" : showBalances && isMoneyIn ? " received" : ""}
            </p>
            {tx.reversed && (
              <p className="ph-sheet-text">
                {tx.amount < 0
                  ? "The bank returned this payment, so it does not count toward your payments or spending."
                  : "This returns an earlier payment that did not go through."}
              </p>
            )}
            <div className="ph-fin-lines">
              <DetailLine label="Date" value={formatFinanceDay(tx.date, todayIso)} />
              {acc && <DetailLine label="Account" value={accountTitleWithMask(acc)} />}
              <DetailLine label="Category" value={tx.category} />
              <DetailLine label="Status" value={tx.reversed ? "Returned" : tx.pending ? "Pending" : "Posted"} />
              {tx.name && tx.name !== title && <DetailLine label="Bank’s wording" value={tx.name} />}
            </div>
            <div className="ph-wt-sheet-list">
              {onAskAgent && (
                <button
                  type="button"
                  className="ph-srow"
                  onClick={() => {
                    const prompt = buildTransactionAgentPrompt(tx, acc);
                    setSheet(null);
                    onAskAgent(activeHost.machine.id, prompt);
                  }}
                >
                  <span className="ph-grow">
                    <strong>Ask an agent about this purchase</strong>
                    <small>Prefills only this purchase into a new chat draft.</small>
                  </span>
                </button>
              )}
              <button
                type="button"
                className="ph-srow"
                onClick={() => copyText(tx.transactionId, copyPayload)}
              >
                <span className="ph-grow">
                  <strong>{copiedId === tx.transactionId ? "Copied" : "Copy details"}</strong>
                </span>
              </button>
            </div>
          </FinanceSheet>
        );
      })()}

      {sheet?.kind === "link" && (
        <FinanceSheet title="Link a bank" onClose={() => setSheet(null)}>
          <p className="ph-sheet-text">
            Linking uses 1 of your {snap.trialSlotLimit} Plaid Trial slots. {snap.lifetimeSlotsUsed}{" "}
            {snap.lifetimeSlotsUsed === 1 ? "is" : "are"} used so far.
          </p>
          <div className="ph-wt-sheet-list">
            <button
              type="button"
              className="ph-srow"
              disabled={Boolean(busy) || !activeOnline}
              onClick={() => {
                setSheet(null);
                void startLink(false);
              }}
            >
              <span className="ph-grow">
                <strong>Sign in on this iPhone</strong>
                <small>
                  {hasNativeSignIn
                    ? "Opens your bank’s sign-in inside Apex"
                    : "Opens your bank’s sign-in in Safari"}
                </small>
              </span>
              <ChevronRight size={16} />
            </button>
            <button
              type="button"
              className="ph-srow"
              disabled={Boolean(busy) || !activeOnline}
              onClick={() => {
                setSheet(null);
                void startLink(true);
              }}
            >
              <span className="ph-grow">
                <strong>Open sign-in on {activeName}</strong>
                <small>Opens Plaid sign-in in {activeName}’s default browser</small>
              </span>
              <ChevronRight size={16} />
            </button>
          </div>
        </FinanceSheet>
      )}

      {sheet?.kind === "unlink" && (() => {
        const item = itemsById.get(sheet.item.itemId) ?? sheet.item;
        const itemAccounts = accounts.filter((a) => a.itemId === item.itemId);
        const names = itemAccounts.map(accountTitleWithMask);
        const isUnlinking = busy === "unlinking";
        return (
          <FinanceSheet
            title={`Unlink ${item.institutionName}?`}
            locked={Boolean(busy)}
            onClose={() => setSheet(null)}
          >
            <p className="ph-sheet-text">
              Removes <b>{names.length > 0 ? names.join(", ") : item.institutionName}</b> and their synced purchases from {activeName}.
            </p>
            <p className="ph-fin-warn">
              <b>You won’t get this Trial slot back.</b> Linking {item.institutionName} again uses another of your {snap.trialSlotLimit} slots.
            </p>
            <div className="ph-wt-sheet-list">
              <button
                type="button"
                className="ph-srow ph-fin-danger"
                disabled={Boolean(busy) || !activeOnline}
                onClick={() => void confirmUnlink(item)}
              >
                <span className="ph-grow">
                  <strong>{isUnlinking ? `Unlinking ${item.institutionName}…` : `Unlink ${item.institutionName}`}</strong>
                </span>
              </button>
            </div>
            <button
              type="button"
              className="ph-wide ph-wt-cancel"
              disabled={Boolean(busy)}
              onClick={() => setSheet(null)}
            >
              Keep {item.institutionName} linked
            </button>
          </FinanceSheet>
        );
      })()}

      {sheet?.kind === "pick" && (() => {
        const what = sheet.what;
        const title = what === "month" ? "Month" : what === "account" ? "Account" : "Category";
        const options: Array<{ key: string; label: string; on: boolean; pick: () => void }> =
          what === "month"
            ? monthKeys.map((m) => ({
                key: m,
                label: formatFinanceMonth(m),
                on: m === shownMonth,
                pick: () => setSelectedMonth(m),
              }))
            : what === "account"
              ? [
                  { key: "", label: "All accounts", on: !activeAccountFilter, pick: () => setSelectedAccountId(null) },
                  ...accounts.map((a) => ({
                    key: a.accountId,
                    label: accountTitleWithMask(a),
                    on: activeAccountFilter === a.accountId,
                    pick: () => setSelectedAccountId(a.accountId),
                  })),
                ]
              : [
                  { key: "", label: "All categories", on: !selectedCategory, pick: () => setSelectedCategory(null) },
                  ...monthCategoryChoices.map((cat) => ({
                    key: cat,
                    label: cat,
                    on: selectedCategory === cat,
                    pick: () => setSelectedCategory(cat),
                  })),
                ];

        return (
          <FinanceSheet title={title} onClose={() => setSheet(null)}>
            <div className="ph-wt-sheet-list">
              {options.map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  className="ph-srow"
                  onClick={() => {
                    opt.pick();
                    setSheet(null);
                  }}
                >
                  <span className="ph-grow">
                    <strong className={opt.on ? "ph-mint" : undefined}>{opt.label}</strong>
                  </span>
                </button>
              ))}
            </div>
          </FinanceSheet>
        );
      })()}
    </main>
  );
}
