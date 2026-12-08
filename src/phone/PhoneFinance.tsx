import { useCallback, useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  accountKindWords,
  accountTitleWithMask,
  buildAccountAgentPrompt,
  buildTransactionAgentPrompt,
  cleanError,
  FINANCE_RPC_TIMEOUT_MS,
  financeMonthKeys,
  formatFinanceMoney,
  formatFinanceMonth,
  formatShortIsoDate,
  formatSyncAge,
  isCreditAccount,
  updateFinanceCache,
  useFinanceSnapshot,
  withFinanceTimeout,
} from "../moreDataStore";
import type { PhoneHost } from "../phoneBackend";
import type { FinanceAccount, FinanceItem, FinanceTransaction } from "../types";
import { ChevronLeft, ChevronRight, Plus, RefreshCw } from "./icons";
import { nativeBankSignIn, type BankSignInOpener } from "./bankSignIn";

export interface FinanceHostLink {
  id: string;
  name: string;
  status: "online" | "offline" | "connecting";
}

/** Sheets mount on the phone frame, beside the tab bar. Inside the scrolling page the tab bar draws over them. */
const overTabBar = (sheet: ReactNode) => createPortal(sheet, document.querySelector(".ph-app .phone-frame") ?? document.querySelector(".ph-app") ?? document.body);

type ActiveSheet =
  | { kind: "account"; account: FinanceAccount }
  | { kind: "transaction"; tx: FinanceTransaction }
  | { kind: "unlink"; item: FinanceItem }
  | null;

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

  const activeHostId = activeHost?.machine.id ?? "";
  const backend = activeHost?.backend ?? null;

  useEffect(() => {
    setPendingHosted((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setMacBrowserBaseline((cur) => (cur && cur.hostId !== activeHostId ? null : cur));
    setSelectedMonth(null);
  }, [activeHostId]);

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

  const spendWindow =
    snapshot?.spendFromDate && snapshot?.spendToDate
      ? snapshot.spendFromDate === snapshot.spendToDate
        ? formatShortIsoDate(snapshot.spendToDate)
        : `${formatShortIsoDate(snapshot.spendFromDate)} to ${formatShortIsoDate(snapshot.spendToDate)}`
      : "";
  // Hosts that send `months` get a month-by-month view; older hosts keep the all-time list.
  const monthView = Array.isArray(snapshot?.months);
  const monthKeys = monthView ? financeMonthKeys(snapshot?.transactions ?? []) : [];
  // Track the month by key, not position, so a sync that adds a newer month keeps you where you were.
  const selectedMonthIdx = selectedMonth ? monthKeys.indexOf(selectedMonth) : -1;
  const shownMonthIdx = selectedMonthIdx >= 0 ? selectedMonthIdx : 0;
  const shownMonth = monthKeys[shownMonthIdx];
  const shownMonthSpend = shownMonth ? snapshot?.months?.find((m) => m.month === shownMonth) : undefined;
  const shownCategories = monthView ? (shownMonthSpend?.categories ?? []) : (snapshot?.categories ?? []);
  const shownTransactions = monthView
    ? (snapshot?.transactions ?? []).filter((tx) => tx.date.startsWith(`${shownMonth}-`))
    : (snapshot?.transactions ?? []).slice(0, 50);
  const maxCategorySpend = Math.max(0.01, ...shownCategories.map((c) => c.amount));
  const accountById = new Map((snapshot?.accounts ?? []).map((a) => [a.accountId, a]));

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

  return (
    <main className="ph-content ph-finance" inert={covered}>
      {capableHosts.length > 1 && (
        <div className="ph-segment" role="tablist" aria-label="Finance machine">
          {capableHosts.map((h) => {
            const label = links?.find((l) => l.id === h.machine.id)?.name ?? h.machine.name;
            const selected = h.machine.id === activeHost.machine.id;
            return (
              <button
                key={h.machine.id}
                type="button"
                role="tab"
                aria-selected={selected}
                onClick={() => setSelectedHostId(h.machine.id)}
              >
                {label}
              </button>
            );
          })}
        </div>
      )}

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
      ) : snapshot.items.length === 0 ? (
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
              No banks linked yet. Linking a bank uses 1 of your 10 free Plaid Trial connections (connections tested outside Deck also count toward Plaid’s limit).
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
      ) : (
        <>
          <div className="ph-fin-intro-row">
            <p className="ph-intro">
              <span>
                Read-only via your Plaid Trial keys.{" "}
                <b className="ph-synced">
                  {snapshot.lastSyncedAt ? `Last synced ${formatSyncAge(snapshot.lastSyncedAt, nowMs)}` : "Not synced yet"}
                </b>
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

          {pendingHostedCard}
          {macBrowserWaitingCard}

          {notice && (
            <p className={`ph-sheet-text ${notice.bad ? "ph-amber" : "ph-mint"}`} role={notice.bad ? "alert" : "status"}>
              {notice.text}
            </p>
          )}

          {snapshot.items.map((item, idx) => {
            const itemAccounts = snapshot.accounts.filter((a) => a.itemId === item.itemId);
            const allCards = itemAccounts.length > 0 && itemAccounts.every(isCreditAccount);
            const totalCurrent = itemAccounts.reduce((sum, a) => sum + (a.currentBalance ?? 0), 0);
            const currency = itemAccounts[0]?.currency ?? "USD";
            const countLabel = allCards
              ? `${itemAccounts.length} ${itemAccounts.length === 1 ? "card" : "cards"}`
              : `${itemAccounts.length} ${itemAccounts.length === 1 ? "account" : "accounts"}`;

            return (
              <div key={item.itemId}>
                <div className="ph-section">
                  <span>
                    {item.institutionName} · {countLabel}
                    {allCards && (
                      <>
                        {" · "}
                        <b className="ph-fin-amt">{formatFinanceMoney(totalCurrent, currency, showBalances)}</b> owed
                      </>
                    )}
                  </span>
                  {idx === 0 && (
                    <button
                      type="button"
                      className="ph-section-action ph-wt-add"
                      aria-label="Link a bank"
                      disabled={Boolean(busy) || !activeOnline}
                      onClick={() => void startLink(false)}
                    >
                      <Plus size={14} />
                      <span>Link</span>
                    </button>
                  )}
                </div>
                {item.error && (
                  <p className="ph-sheet-text ph-amber" role="alert">{item.error}</p>
                )}
                <div className="ph-list">
                  {itemAccounts.map((acc) => (
                    <button
                      key={acc.accountId}
                      type="button"
                      className="ph-srow ph-wt-row"
                      onClick={() => setSheet({ kind: "account", account: acc })}
                    >
                      <span className="ph-grow">
                        <strong>{accountTitleWithMask(acc)}</strong>
                        <small>{accountKindWords(acc)}</small>
                      </span>
                      <span className="ph-srow-value ph-fin-amt">
                        {formatFinanceMoney(acc.currentBalance, acc.currency, showBalances)}
                      </span>
                      <ChevronRight size={16} />
                    </button>
                  ))}
                </div>
              </div>
            );
          })}

          {monthView && shownMonth && (
            <div className="ph-section ph-fin-month" role="group" aria-label="Month">
              <button
                type="button"
                className="ph-section-action ph-fin-month-step"
                aria-label="Previous month"
                disabled={shownMonthIdx >= monthKeys.length - 1}
                onClick={() => setSelectedMonth(monthKeys[shownMonthIdx + 1] ?? null)}
              >
                <ChevronLeft size={16} />
              </button>
              <span className="ph-grow ph-fin-month-label">
                {formatFinanceMonth(shownMonth)}
                {" · "}
                <b className="ph-fin-amt">{formatFinanceMoney(shownMonthSpend?.total ?? 0, "USD", showBalances)}</b> spent
              </span>
              <button
                type="button"
                className="ph-section-action ph-fin-month-step"
                aria-label="Next month"
                disabled={shownMonthIdx === 0}
                onClick={() => setSelectedMonth(monthKeys[shownMonthIdx - 1] ?? null)}
              >
                <ChevronRight size={16} />
              </button>
            </div>
          )}

          {shownCategories.length > 0 && (
            <>
              {!monthView && <div className="ph-section">Spending{spendWindow ? ` · ${spendWindow}` : ""}</div>}
              <div className="ph-card ph-meters" role="group" aria-label="Spending by category">
                {shownCategories.map((cat) => {
                  const widthPct = Math.max(4, Math.min(100, Math.round((cat.amount / maxCategorySpend) * 100)));
                  return (
                    <div key={cat.category} className="ph-meter">
                      <p>
                        <span>{cat.category}</span>
                        <b className="ph-fin-amt">{formatFinanceMoney(cat.amount, "USD", showBalances)}</b>
                      </p>
                      <span className="ph-meter-track" aria-hidden="true">
                        <i style={{ width: `${widthPct}%` }} />
                      </span>
                    </div>
                  );
                })}
              </div>
            </>
          )}

          {shownTransactions.length > 0 && (
            <>
              <div className="ph-section">{monthView ? "Transactions" : "Recent"}</div>
              <div className="ph-list">
                {shownTransactions.map((tx) => (
                  <button
                    key={tx.transactionId}
                    type="button"
                    className="ph-srow ph-wt-row"
                    onClick={() => setSheet({ kind: "transaction", tx })}
                  >
                    <span className="ph-grow">
                      <strong>{tx.merchantName || tx.name}</strong>
                      <small>
                        {tx.category} · {formatShortIsoDate(tx.date)}
                        {tx.pending ? " · Pending" : ""}
                        {tx.reversed ? " · Returned" : ""}
                      </small>
                    </span>
                    <span className={`ph-srow-value ph-fin-amt${tx.reversed ? " ph-fin-reversed" : ""}`}>
                      {formatFinanceMoney(tx.amount, tx.currency, showBalances, { signedPurchase: true })}
                    </span>
                    <ChevronRight size={16} />
                  </button>
                ))}
              </div>
            </>
          )}

          <div className="ph-section">Connection</div>
          <div className="ph-list">
            <div className="ph-srow">
              <span className="ph-grow">
                <strong>{snapshot.lifetimeSlotsUsed} of {snapshot.trialSlotLimit} Trial slots used in Deck</strong>
                <small>
                  Client ID {snapshot.clientIdHint ?? "saved"} · Slots used outside Deck also count toward Plaid’s 10-connection Trial limit
                </small>
              </span>
            </div>
            <button
              type="button"
              className="ph-srow"
              disabled={Boolean(busy) || !activeOnline}
              onClick={() => void startLink(true)}
            >
              <span className="ph-grow">
                <strong>Link another bank on {activeName}</strong>
                <small>Opens Plaid sign-in in {activeName}’s default browser</small>
              </span>
              <ChevronRight size={16} />
            </button>
            {snapshot.items.map((item) => (
              <button
                key={`unlink:${item.itemId}`}
                type="button"
                className="ph-srow ph-fin-danger"
                disabled={Boolean(busy)}
                onClick={() => setSheet({ kind: "unlink", item })}
              >
                <span className="ph-grow">
                  <strong>Unlink {item.institutionName}…</strong>
                  <small>Permanently uses 1 of your 10 Plaid Trial slots</small>
                </span>
                <ChevronRight size={16} />
              </button>
            ))}
          </div>
        </>
      )}

      {sheet?.kind === "account" && (() => {
        const acc = sheet.account;
        const item = snapshot?.items.find((i) => i.itemId === acc.itemId);
        const title = accountTitleWithMask(acc);
        const balText = formatFinanceMoney(acc.currentBalance, acc.currency, showBalances);
        const copyPayload = `${acc.institutionName} ${title} (${accountKindWords(acc)}): ${formatFinanceMoney(acc.currentBalance, acc.currency, true)}${isCreditAccount(acc) ? " owed" : ""}`;
        return overTabBar(
          <div className="ph-sheet-back" onClick={(e) => { if (e.target === e.currentTarget) setSheet(null); }}>
            <div className="ph-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1}>
              <div className="ph-handle" />
              <div className="ph-sheet-title"><h3>{title}</h3></div>
              <div className="ph-sheet-body ph-wt-sheet-body">
                <p className="ph-sheet-text">
                  {acc.institutionName} · {accountKindWords(acc).toLowerCase()} ·{" "}
                  <span className="ph-fin-amt">{balText}</span>
                  {isCreditAccount(acc) ? " owed" : " balance"}
                </p>
                {acc.limit != null && (
                  <p className="ph-sheet-text">
                    Credit limit: <span className="ph-fin-amt">{formatFinanceMoney(acc.limit, acc.currency, showBalances)}</span>
                  </p>
                )}
                <p className="ph-sheet-text">
                  {item?.lastSyncedAt ? `Last synced ${formatSyncAge(item.lastSyncedAt, nowMs)} via incremental sync. ` : ""}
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
                        <small>Prefills only this {isCreditAccount(acc) ? "card’s" : "account’s"} summary into a new chat draft.</small>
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
                </div>
                <button type="button" className="ph-wide ph-wt-cancel" onClick={() => setSheet(null)}>Cancel</button>
              </div>
            </div>
          </div>
        );
      })()}

      {sheet?.kind === "transaction" && (() => {
        const tx = sheet.tx;
        const acc = accountById.get(tx.accountId);
        const title = tx.merchantName || tx.name;
        const amtText = formatFinanceMoney(tx.amount, tx.currency, showBalances, { signedPurchase: true });
        const copyPayload = `${title} · ${formatFinanceMoney(tx.amount, tx.currency, true, { signedPurchase: true })} · ${tx.date}${acc ? ` · ${accountTitleWithMask(acc)}` : ""} (${tx.category})`;
        return overTabBar(
          <div className="ph-sheet-back" onClick={(e) => { if (e.target === e.currentTarget) setSheet(null); }}>
            <div className="ph-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1}>
              <div className="ph-handle" />
              <div className="ph-sheet-title"><h3>{title}</h3></div>
              <div className="ph-sheet-body ph-wt-sheet-body">
                <p className="ph-sheet-text">
                  <span className="ph-fin-amt">{amtText}</span> · {formatShortIsoDate(tx.date)}
                  {acc ? ` · ${accountTitleWithMask(acc)}` : ""}
                </p>
                <p className="ph-sheet-text">{tx.category} · {tx.pending ? "Pending" : "Posted"}</p>
                {tx.reversed && (
                  <p className="ph-sheet-text ph-amber">
                    {tx.amount < 0
                      ? "The bank returned this payment, so it did not count."
                      : "This returns an earlier payment that did not go through."}
                  </p>
                )}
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
                <button type="button" className="ph-wide ph-wt-cancel" onClick={() => setSheet(null)}>Cancel</button>
              </div>
            </div>
          </div>
        );
      })()}

      {sheet?.kind === "unlink" && (() => {
        const item = sheet.item;
        const itemAccounts = (snapshot?.accounts ?? []).filter((a) => a.itemId === item.itemId);
        const names = itemAccounts.map(accountTitleWithMask);
        return overTabBar(
          <div className="ph-sheet-back" onClick={(e) => { if (e.target === e.currentTarget && !busy) setSheet(null); }}>
            <div className="ph-sheet" role="dialog" aria-modal="true" aria-label={`Unlink ${item.institutionName}?`} tabIndex={-1}>
              <div className="ph-handle" />
              <div className="ph-sheet-title"><h3>Unlink {item.institutionName}?</h3></div>
              <div className="ph-sheet-body ph-wt-sheet-body">
                <p className="ph-sheet-text">
                  Disconnecting removes{" "}
                  <b>{names.length > 0 ? names.join(" and ") : item.institutionName}</b> and wipes their synced purchases from {activeName}.
                </p>
                <p className="ph-fin-warn">
                  <b>Permanent Trial limit:</b> Disconnecting burns 1 of your 10 free Plaid Trial slots forever. Plaid does not refund disconnected slots, and relinking {item.institutionName} will cost another slot.
                </p>
                <div className="ph-wt-sheet-list">
                  <button
                    type="button"
                    className="ph-srow ph-fin-danger"
                    disabled={Boolean(busy) || !activeOnline}
                    onClick={() => void confirmUnlink(item)}
                  >
                    <span className="ph-grow">
                      <strong>{busy === "unlinking" ? `Unlinking ${item.institutionName}…` : `Unlink ${item.institutionName}`}</strong>
                      <small>Revokes the Plaid item, deletes the Keychain token, and clears local purchases.</small>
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
              </div>
            </div>
          </div>
        );
      })()}
    </main>
  );
}
