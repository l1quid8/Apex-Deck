import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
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
  MASKED_AMOUNT,
  updateFinanceCache,
  useFinanceSnapshot,
  withFinanceTimeout,
  type FinanceAccountGroup,
} from "../moreDataStore";
import type { PhoneHost } from "../phoneBackend";
import type { FinanceAccount, FinanceItem, FinanceTransaction } from "../types";
import { ChevronDown, ChevronLeft, ChevronRight, Plus, RefreshCw, X } from "./icons";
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

type ActiveSheet =
  | { kind: "account"; account: FinanceAccount }
  | { kind: "transaction"; tx: FinanceTransaction }
  | { kind: "link" }
  | { kind: "unlink"; item: FinanceItem }
  | { kind: "pick"; what: "month" | "account" | "category" }
  | null;

const CATEGORY_COLORS = ["var(--mint)", "var(--brand-cyan)", "var(--amber)", "#c9d1d9"];
const categoryColor = (idx: number) => CATEGORY_COLORS[idx] ?? "var(--muted)";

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

interface PendingHostedLink {
  hostId: string;
  token: string;
  url: string | null;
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
}) {
  const nowMs = useNowMs();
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
  const [macBrowserBaseline, setMacBrowserBaseline] = useState<MacBrowserBaseline | null>(null);
  const [sheet, setSheet] = useState<ActiveSheet>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [selectedMonth, setSelectedMonth] = useState<string | null>(null);
  const [selectedAccountId, setSelectedAccountId] = useState<string | null>(null);
  const [selectedCategory, setSelectedCategory] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [showAllCategories, setShowAllCategories] = useState(false);

  const activeHostId = activeHost?.machine.id ?? "";
  const backend = activeHost?.backend ?? null;

  useEffect(() => {
    setPendingHosted((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setMacBrowserBaseline((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setSelectedMonth(null);
    setSelectedAccountId(null);
    setSelectedCategory(null);
    setSearchQuery("");
    setShowAllCategories(false);
    setSheet(null);
  }, [activeHostId]);

  useEffect(() => {
    setShowAllCategories(false);
  }, [selectedMonth]);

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

  // Clear Mac browser waiting banner automatically only once a new bank connection arrives.
  useEffect(() => {
    if (!macBrowserBaseline || !snapshot || macBrowserBaseline.hostId !== activeHostId) return;
    const addedNewBank =
      snapshot.items.length > macBrowserBaseline.itemCount ||
      snapshot.lifetimeSlotsUsed > macBrowserBaseline.slotsUsed ||
      snapshot.items.some((i) => !macBrowserBaseline.itemIds.includes(i.itemId));
    if (addedNewBank) {
      const knownIds = macBrowserBaseline.itemIds;
      setMacBrowserBaseline(null);
      setNotice({ text: linkCompletedNotice(snapshot.items, knownIds) });
    }
  }, [activeHostId, macBrowserBaseline, snapshot]);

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
          itemCount: snapshot?.items.length ?? 0,
          slotsUsed: snapshot?.lifetimeSlotsUsed ?? 0,
          itemIds: baselineIds,
        });
        setNotice({ text: `Opened bank sign-in in the browser on ${activeName}.` });
        return;
      }
      const safeHostedUrl = safeHostedLinkHref(session.hostedLinkUrl);
      if (openSheet && safeHostedUrl && session.linkToken && backend.financeLinkComplete) {
        // In-app sheet: no Safari waiting card and no focus polling, so nothing else
        // races this one check of the token. Plaid also returns here when the person
        // exits, and a dismissed sheet may have finished just before: the Mac decides.
        const outcome = await openSheet(safeHostedUrl);
        if (outcome === "busy") return;
        try {
          const reply = await withFinanceTimeout(
            backend.financeLinkComplete(session.linkToken),
            activeName,
            rpcTimeoutMs,
          );
          updateFinanceCache(backend, reply.snapshot);
          if (reply.completed) {
            setNotice({ text: linkCompletedNotice(reply.snapshot.items, baselineIds) });
          } else if (outcome === "completed") {
            setNotice({ text: "Bank sign-in closed before a bank was linked." });
          }
        } catch (err) {
          if (outcome === "completed") throw err;
        }
        return;
      }
      if (safeHostedUrl && session.linkToken) {
        setPendingHosted({
          hostId: activeHost.machine.id,
          token: session.linkToken,
          url: safeHostedUrl,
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

  const showTabbed = Boolean(snapshot && snapshot.configured && !editingKeys && snapshot.items.length > 0);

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

  const spendWindow =
    snap.spendFromDate && snap.spendToDate
      ? snap.spendFromDate === snap.spendToDate
        ? formatShortIsoDate(snap.spendToDate)
        : `${formatShortIsoDate(snap.spendFromDate)} to ${formatShortIsoDate(snap.spendToDate)}`
      : "";

  // Hosts that send `months` get a month-by-month view; older hosts keep the all-time view.
  const monthView = Array.isArray(snap.months);
  const monthKeys = monthView ? financeMonthKeys(transactions) : [];
  // Track the month by key, not position, so a sync that adds a newer month keeps you where you were.
  const selectedMonthIdx = selectedMonth ? monthKeys.indexOf(selectedMonth) : -1;
  const shownMonthIdx = selectedMonthIdx >= 0 ? selectedMonthIdx : 0;
  const shownMonth = monthKeys[shownMonthIdx];
  const shownMonthSpend = shownMonth ? snap.months?.find((m) => m.month === shownMonth) : undefined;
  const shownCategories = monthView ? (shownMonthSpend?.categories ?? []) : snap.categories;
  const shownTotalSpent = monthView
    ? (shownMonthSpend?.total ?? 0)
    : snap.categories.reduce((sum, cat) => sum + cat.amount, 0);
  const spendCurrency = accounts[0]?.currency ?? transactions[0]?.currency ?? "USD";

  const monthTransactions = monthView && shownMonth
    ? transactions.filter((tx) => tx.date.startsWith(`${shownMonth}-`))
    : transactions;

  // Accounts grouped by type
  const cashAccounts = accounts.filter((a) => financeAccountGroup(a) === "cash");
  const owedAccounts = accounts.filter(isOwedAccount);
  const cashTotal = cashAccounts.reduce((sum, a) => sum + (a.currentBalance ?? 0), 0);
  const owedTotal = owedAccounts.reduce((sum, a) => sum + (a.currentBalance ?? 0), 0);
  const cashCurrency = cashAccounts[0]?.currency ?? spendCurrency;
  const owedCurrency = owedAccounts[0]?.currency ?? spendCurrency;
  const cashDisplay = showBalances
    ? (cashAccounts.length > 0 ? formatFinanceMoney(cashTotal, cashCurrency, true) : "—")
    : MASKED_AMOUNT;
  const owedDisplay = showBalances
    ? (owedAccounts.length > 0 ? formatFinanceMoney(owedTotal, owedCurrency, true) : "—")
    : MASKED_AMOUNT;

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
  };

  const openAccountInTransactions = (accountId: string) => {
    if (monthView && shownMonth) {
      const hasInShownMonth = transactions.some(
        (tx) => tx.accountId === accountId && tx.date.startsWith(`${shownMonth}-`),
      );
      if (!hasInShownMonth) {
        const accountMonths = financeMonthKeys(transactions.filter((tx) => tx.accountId === accountId));
        if (accountMonths[0]) setSelectedMonth(accountMonths[0]);
      }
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

  const visibleCategories = showAllCategories ? shownCategories : shownCategories.slice(0, 4);
  const accountIdsWithAccounts = new Set(accounts.map((a) => a.itemId));
  const orphanItems = snap.items.filter((item) => !accountIdsWithAccounts.has(item.itemId));
  const hasNativeSignIn = Boolean(backend?.financeLinkComplete && getBankSignIn());

  return (
    <main className="ph-content ph-finance ph-fin-tabbed" inert={covered}>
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

        {activeTab === "overview" && (
          <>
            <div className="ph-fin-intro-row">
              <p className="ph-intro">
                <span>
                  Read-only via your Plaid Trial keys.{" "}
                  {snap.lastSyncedAt ? `Synced ${formatSyncAge(snap.lastSyncedAt, nowMs)}` : "Not synced yet"}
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

            <button
              type="button"
              className="ph-card ph-fin-totals"
              onClick={() => setActiveTab("accounts")}
            >
              <span>
                <small>Cash</small>
                <b className="ph-fin-amt">{cashDisplay}</b>
              </span>
              <span>
                <small>Owed</small>
                <b className="ph-fin-amt">{owedDisplay}</b>
              </span>
              <ChevronRight size={16} />
            </button>

            <div className="ph-section">
              Spending{!monthView && spendWindow ? ` · ${spendWindow}` : ""}
            </div>
            <div className="ph-card ph-fin-spend">
              {monthView && shownMonth && (
                <div className="ph-fin-month" role="group" aria-label="Month">
                  <button
                    type="button"
                    className="ph-icon"
                    aria-label="Previous month"
                    disabled={shownMonthIdx >= monthKeys.length - 1}
                    onClick={() => setSelectedMonth(monthKeys[shownMonthIdx + 1] ?? null)}
                  >
                    <ChevronLeft size={22} />
                  </button>
                  <button
                    type="button"
                    className="ph-fin-month-name"
                    onClick={() => setSheet({ kind: "pick", what: "month" })}
                  >
                    {formatFinanceMonth(shownMonth)}
                    <ChevronDown size={16} />
                  </button>
                  <button
                    type="button"
                    className="ph-icon"
                    aria-label="Next month"
                    disabled={shownMonthIdx === 0}
                    onClick={() => setSelectedMonth(monthKeys[shownMonthIdx - 1] ?? null)}
                  >
                    <ChevronRight size={22} />
                  </button>
                </div>
              )}

              <p className="ph-fin-spent">
                <b className="ph-fin-amt">{formatFinanceMoney(shownTotalSpent, spendCurrency, showBalances)}</b> spent
              </p>

              {shownCategories.length > 0 ? (
                <>
                  <span className="ph-fin-split" aria-hidden="true">
                    {shownCategories.map((cat, idx) => (
                      <i
                        key={cat.category}
                        style={{ flexGrow: Math.max(0.01, cat.amount), background: categoryColor(idx) }}
                      />
                    ))}
                  </span>
                  <div className="ph-fin-cats">
                    {visibleCategories.map((cat, idx) => (
                      <button
                        key={cat.category}
                        type="button"
                        className="ph-fin-cat"
                        onClick={() => openCategoryInTransactions(cat.category)}
                      >
                        <i style={{ background: categoryColor(idx) }} />
                        <span className="ph-grow">{cat.category}</span>
                        <b className="ph-fin-amt">{formatFinanceMoney(cat.amount, spendCurrency, showBalances)}</b>
                        <ChevronRight size={16} />
                      </button>
                    ))}
                  </div>
                  {shownCategories.length > 4 && (
                    <button
                      type="button"
                      className="ph-fin-more"
                      onClick={() => setShowAllCategories((v) => !v)}
                    >
                      {showAllCategories ? "Show fewer" : `Show all ${shownCategories.length}`}
                    </button>
                  )}
                </>
              ) : (
                <p className="ph-sheet-text ph-fin-empty-spend">
                  {transactions.length === 0
                    ? "No purchases synced yet. Tap Sync once Plaid finishes preparing initial purchases."
                    : "No spending recorded for this month."}
                </p>
              )}
            </div>

            {monthTransactions.length > 0 && (
              <>
                <div className="ph-section">
                  Latest
                  <button
                    type="button"
                    className="ph-section-action"
                    onClick={() => {
                      setSelectedCategory(null);
                      setSelectedAccountId(null);
                      setSearchQuery("");
                      setActiveTab("transactions");
                    }}
                  >
                    See all
                  </button>
                </div>
                <div className="ph-list">
                  {monthTransactions.slice(0, 4).map((tx) => renderTxRow(tx, true))}
                </div>
              </>
            )}
          </>
        )}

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
                          className="ph-srow ph-wt-row"
                          onClick={() => setSheet({ kind: "account", account: acc })}
                        >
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
              {monthView && shownMonth && (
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
