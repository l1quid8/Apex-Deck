import { useEffect, useRef, useState } from "react";
import { spendOnce } from "../resetCredits";
import { countdown, isLow, liveWindows, percent, windowLabel } from "../battery";
import {
  applyUsagePlanUpdate,
  formatSharedNames,
  refreshUsage,
  rereadUsage,
  useUsageSnapshot,
} from "../moreDataStore";
import type { PhoneHost } from "../phoneBackend";
import type { UsageApiAccountEntry, UsageProviderEntry } from "../types";
import { RefreshCw } from "./icons";
import { PhoneResets } from "./PhoneResets";

export interface UsageHostLink {
  id: string;
  name: string;
  status: "online" | "offline" | "connecting";
}

function useNowSeconds(): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), 15_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

function HostUsageSection({
  host,
  hostName,
  online,
  nowSeconds,
  resetKeys,
}: {
  host: PhoneHost;
  hostName: string;
  online: boolean;
  nowSeconds: number;
  resetKeys: React.MutableRefObject<Map<string, string>>;
}) {
  const { data, error, loading } = useUsageSnapshot(online ? host.backend : null);
  const spendReset = host.backend.usagePlanReset;

  if (!online && !data) {
    return (
      <section aria-label={hostName}>
        <div className="ph-section">{hostName}</div>
        <div className="ph-card">
          <p className="ph-muted">{hostName} is offline. Reconnect to check its plan limits and resets.</p>
        </div>
      </section>
    );
  }

  if (!data && loading) {
    return (
      <section aria-label={hostName}>
        <div className="ph-section">{hostName}</div>
        <p className="ph-muted" role="status">Reading plan limits on {hostName}…</p>
      </section>
    );
  }

  if (!data && error) {
    return (
      <section aria-label={hostName}>
        <div className="ph-section">{hostName}</div>
        <div className="ph-card">
          <p className="ph-amber" role="alert">{error}</p>
          <button type="button" className="ph-wide" onClick={() => void refreshUsage(host.backend)}>Try again</button>
        </div>
      </section>
    );
  }

  if (!data || (data.providers.length === 0 && data.apiAccounts.length === 0)) {
    return (
      <section aria-label={hostName}>
        <div className="ph-section">{hostName}</div>
        <div className="ph-card">
          <p className="ph-muted">No provider plans or prepaid API balances reported on {hostName}.</p>
        </div>
      </section>
    );
  }

  const offlineReason = online ? "" : `${hostName} is offline`;

  const renderProvider = (entry: UsageProviderEntry) => {
    const live = [...liveWindows(entry.windows, nowSeconds)].sort(
      (a, b) => (a.window_minutes ?? Infinity) - (b.window_minutes ?? Infinity),
    );
    const sharedLine = formatSharedNames(entry.sharedBy);
    return (
      <div key={`${host.machine.id}:${entry.provider}:${entry.model ?? ""}`}>
        <div className="ph-section">{entry.label} · {hostName}</div>
        <div className="ph-card ph-meters" role="group" aria-label={`What ${entry.label} has left`}>
          {live.length === 0 ? (
            <div className="ph-meter">
              <p><span>Plan</span><b>Not reported</b></p>
              <span className="ph-meter-track" aria-hidden="true" />
              <small>Sign in or run a turn on {hostName} to report limits</small>
            </div>
          ) : (
            live.map((w) => {
              const left = Math.max(0, 1 - Math.min(100, w.used_percent) / 100);
              const low = isLow(left);
              const name = windowLabel(w);
              const title = name.charAt(0).toUpperCase() + name.slice(1);
              return (
                <div key={w.name} className={`ph-meter${low ? " low" : ""}`}>
                  <p><span>{title}</span><b>{percent(left)}%{low && " low"}</b></p>
                  <span className="ph-meter-track" aria-hidden="true">
                    <i style={{ width: `${percent(left)}%` }} />
                  </span>
                  {w.resets_at != null && <small>Resets in {countdown(w.resets_at, nowSeconds)}</small>}
                </div>
              );
            })
          )}
          {sharedLine && <p className="ph-meter-note">{sharedLine}</p>}
          {entry.credits && spendReset && (
            <PhoneResets
              embedded
              label={`${entry.label} resets`}
              credits={entry.credits}
              windows={entry.windows}
              provider={entry.label}
              tool={entry.provider}
              backend={host.backend}
              offline={offlineReason}
              use={(credit, account) => {
                return spendOnce(resetKeys.current, `${host.machine.id}:${entry.provider}`, credit, (key) => spendReset(entry.provider, credit?.id ?? null, key, account)).then((reply) => {
                  if (reply.plan) {
                    applyUsagePlanUpdate(host.backend, entry.provider, reply.plan);
                  } else {
                    void rereadUsage(host.backend);
                  }
                  return reply.outcome;
                  // Refused: what is listed may be another account's, or already used.
                }, (error) => { void rereadUsage(host.backend); throw error; });
              }}
            />
          )}
        </div>
      </div>
    );
  };

  const renderApiAccount = (account: UsageApiAccountEntry) => {
    const sharedLine = formatSharedNames(account.sharedBy);
    return (
      <div key={`${host.machine.id}:${account.id}`}>
        <div className="ph-section">{account.label} · API key</div>
        <div className="ph-card ph-meters" role="group" aria-label={`What ${account.label} has left`}>
          <div className="ph-meter">
            <p>
              <span>Balance</span>
              <b>{account.balanceUsd != null ? `$${account.balanceUsd.toFixed(2)}` : "Not reported"}</b>
            </p>
            <span className="ph-meter-track" aria-hidden="true" />
            <small>Prepaid balance on {hostName}</small>
          </div>
          {sharedLine && <p className="ph-meter-note">{sharedLine}</p>}
        </div>
      </div>
    );
  };

  return (
    <section aria-label={hostName}>
      {error && <p className="ph-sheet-text ph-amber" role="status">Showing cached figures ({error})</p>}
      {data.providers.map(renderProvider)}
      {data.apiAccounts.map(renderApiAccount)}
    </section>
  );
}

export function PhoneUsage({
  hosts,
  links,
  covered,
}: {
  hosts: PhoneHost[];
  links?: UsageHostLink[];
  covered: boolean;
}) {
  const nowSeconds = useNowSeconds();
  const resetKeys = useRef(new Map<string, string>());
  const [refreshing, setRefreshing] = useState(false);

  const capableHosts = hosts.filter(
    (host) => host.supports?.("usage_v1") !== false && typeof host.backend.usageSnapshot === "function",
  );

  const isHostOnline = (host: PhoneHost) => {
    const link = links?.find((item) => item.id === host.machine.id);
    if (link) return link.status === "online";
    return !host.connection || host.connection.get().status.kind === "connected";
  };

  const onlineCapable = capableHosts.filter(isHostOnline);

  const refreshAll = () => {
    if (onlineCapable.length === 0 || refreshing) return;
    setRefreshing(true);
    void Promise.all(onlineCapable.map((host) => refreshUsage(host.backend))).finally(() =>
      setRefreshing(false),
    );
  };

  return (
    <main className="ph-content ph-usage" inert={covered}>
      <div className="ph-fin-intro-row">
        <p className="ph-intro">What every plan has left, and when it starts over.</p>
        {onlineCapable.length > 0 && (
          <button
            type="button"
            className="ph-fin-sync-btn"
            disabled={refreshing}
            aria-label="Refresh usage"
            onClick={refreshAll}
          >
            <RefreshCw size={14} />
            <span>{refreshing ? "Refreshing…" : "Refresh"}</span>
          </button>
        )}
      </div>

      {hosts.length === 0 ? (
        <div className="ph-empty">
          <p>Pair a machine to see your provider plans and prepaid balances.</p>
        </div>
      ) : capableHosts.length === 0 ? (
        <div className="ph-card">
          <p className="ph-muted">Update Apex Deck on your paired machine to view host-wide plan usage here.</p>
        </div>
      ) : (
        capableHosts.map((host) => {
          const link = links?.find((item) => item.id === host.machine.id);
          return (
            <HostUsageSection
              key={host.machine.id}
              host={host}
              hostName={link?.name ?? host.machine.name}
              online={isHostOnline(host)}
              nowSeconds={nowSeconds}
              resetKeys={resetKeys}
            />
          );
        })
      )}
    </main>
  );
}
