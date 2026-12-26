import { useEffect, useRef, useState } from "react";

import { availableCount, clockCountdown, exactDeadline, liveCredits, outcomeLine, resetAsk, SOON_SECONDS, type ResetOutcome } from "../resetCredits.ts";
import { useBackLayer } from "../backLayers.ts";
import { AUTO_USE_TITLE, autoUseHint, autoUseLine, setAutoResets, useAutoResets } from "../autoResets.ts";
import type { Backend } from "../backend";
import type { AgentTool, PlanWindow, ResetCredit, ResetCredits } from "../types";
import { ChevronDown, ChevronUp } from "./icons";

/** The time in Unix seconds, read again every second. */
function useSeconds(): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

/** The bot sheet's Resets group: the count and the next expiry, opening in
 *  place into one row per credit, each counting down to the second with its
 *  exact deadline under it (a phone has no hover). Use asks in place first. */
export function PhoneResets({ credits, windows, provider, tool, backend, offline, embedded = false, compact = false, label, use }: {
  credits: ResetCredits;
  windows: PlanWindow[];
  /** The provider's name, such as "Codex". */
  provider: string;
  tool: AgentTool;
  /** The machine that holds the credits, for its automatic use of them. */
  backend: Backend;
  /** Why the machine can't take it right now; empty while it's online. */
  offline: string;
  /** Render attached inside a provider usage card without a detached section header. */
  embedded?: boolean;
  /** iOS agent quick menu: summary beside usage; expanded controls span both columns. */
  compact?: boolean;
  /** Row label override, e.g. "Claude resets". Defaults to `${provider} resets` when embedded, or "Resets" standalone. */
  label?: string;
  /** Spend `credit`, or the provider's pick when null. `account` marks whose it was when Use was pressed. */
  use(credit: ResetCredit | null, account: string | null): Promise<ResetOutcome>;
}) {
  const now = useSeconds();
  const auto = useAutoResets(backend);
  const [open, setOpen] = useState(false);
  /** The credit being asked about; null for the provider's pick, undefined when not asking. */
  const [asking, setAsking] = useState<ResetCredit | null | undefined>(undefined);
  /** Whose credit is being asked about. A later sign-in must not change it. */
  const askedFor = useRef("");
  const [busy, setBusy] = useState(false);
  /** Set by the first tap at once: `busy` only greys the button when the sheet is next drawn. */
  const using = useRef(false);
  const [status, setStatus] = useState<{ text: string; good: boolean } | null>(null);
  const live = liveCredits(credits, now);
  const count = availableCount(credits, now);
  useBackLayer(() => { if (!busy) setAsking(undefined); }, asking !== undefined && (count > 0 || status !== null));
  if (count === 0 && !status) return null;
  const first = live[0];
  const rowLabel = label ?? (embedded ? `${provider} resets` : "Resets");
  const expanded = open || asking !== undefined;
  const toggle = () => { setOpen((was) => !(was || asking !== undefined)); setAsking(undefined); setStatus(null); };

  const confirm = (credit: ResetCredit | null) => {
    if (using.current) return;
    using.current = true;
    setBusy(true);
    use(credit, askedFor.current)
      .then((outcome) => {
        setStatus({ text: outcomeLine(outcome, provider).text, good: outcome === "reset" || outcome === "already_redeemed" });
        setAsking(undefined);
      })
      .catch((error) => {
        setStatus({ text: `Couldn't use the ${provider} reset: ${error instanceof Error ? error.message : String(error)}`, good: false });
        // Asking again starts from the list as it is now, which can be another account's.
        setAsking(undefined);
      })
      .finally(() => { using.current = false; setBusy(false); });
  };
  const ask = (credit: ResetCredit | null) => { setStatus(null); askedFor.current = credits.account ?? ""; setAsking(credit); };

  const row = (credit: ResetCredit | null) => {
    const soon = credit?.expires_at != null && credit.expires_at - now < SOON_SECONDS;
    const line = credit && autoUseLine(auto, tool, credit, now);
    return (
      <div key={credit?.id ?? "pick"} className={`ph-reset${soon ? " soon" : ""}`}>
        <span className="ph-grow">
          <strong>{credit ? credit.title ?? "Usage reset" : count === 1 ? "1 reset" : `${count} resets`}</strong>
          {credit?.expires_at != null ? <>
            <small className="ph-reset-left">{line ? <time dateTime={new Date(line.at * 1000).toISOString()}>{line.text}</time> : <>Expires in <time dateTime={new Date(credit.expires_at * 1000).toISOString()}>{clockCountdown(credit.expires_at, now)}</time></>}</small>
            <small>{line && "Expires "}{exactDeadline(credit.expires_at)}</small>
          </> : <small>{credit ? "Never expires" : "Expiry not given"}</small>}
        </span>
        <button type="button" disabled={Boolean(offline)} onClick={() => ask(credit)}>Use</button>
      </div>
    );
  };

  const details = asking !== undefined ? (() => { const words = resetAsk(windows, asking, provider, now); return (
        <div className="ph-reset-confirm" role="alertdialog" aria-label={`Reset ${provider} usage`}>
          <p><strong>Reset {provider} usage now?</strong></p>
          {words.usage && <p>{words.usage.name} is <b>{words.usage.used}% used</b>{words.usage.after}</p>}
          {words.barely && <p className="ph-amber">Barely used — this would spend a credit for little gain.</p>}
          <p>{words.spends}</p>
          <div className="ph-reset-actions">
            <button type="button" disabled={busy} onClick={() => setAsking(undefined)}>Cancel</button>
            <button type="button" className="primary" disabled={busy || Boolean(offline)} onClick={() => confirm(asking)}>{busy ? "Resetting…" : "Use reset"}</button>
          </div>
        </div>
      ); })() : open && <>
        {live.map(row)}
        {live.length === 0 && count > 0 && row(null)}
        {live.length > 0 && count > live.length && <p className="ph-reset-more">+{count - live.length} more</p>}
        {auto && (
          <div className="ph-reset ph-reset-auto">
            <span className="ph-grow"><strong>{AUTO_USE_TITLE}</strong><small>{autoUseHint(auto.leadSeconds)}</small></span>
            <button type="button" role="switch" aria-checked={auto.enabled} aria-label={AUTO_USE_TITLE} disabled={Boolean(offline)}
              className={`ph-composer-switch${auto.enabled ? " on" : ""}`} onClick={() => {
                setStatus(null);
                setAutoResets(backend, !auto.enabled).catch((error) => setStatus({ text: `Couldn't save that: ${error instanceof Error ? error.message : String(error)}`, good: false }));
              }}><span /></button>
          </div>
        )}
      </>;
  const feedback = (status || (offline && open)) && <p className={`ph-sheet-text ph-turn-note ${status?.good ? "ph-mint" : "ph-amber"}`} role="status">
      {status ? status.text : `${offline}. Resets can be used once it's back.`}
    </p>;

  if (compact) return <>
    <button type="button" className="ph-reset-bank-summary" aria-label={`Banked resets, ${count} left${first?.expires_at != null ? `, next expires ${exactDeadline(first.expires_at)}` : ""}`} aria-expanded={expanded} disabled={count === 0} onClick={toggle}>
      <span className="ph-bank-heading">Banked resets {expanded ? <ChevronUp size={14} /> : <ChevronDown size={14} />}</span>
      <strong className="ph-bank-count">{count}</strong>
      {first?.expires_at != null ? <span className="ph-bank-next">Next expires <time dateTime={new Date(first.expires_at * 1000).toISOString()} title={exactDeadline(first.expires_at)}>{clockCountdown(first.expires_at, now)}</time></span> : <span className="ph-bank-next">{first ? "No expiry" : count > 0 ? "Expiry not given" : "No available resets"}</span>}
    </button>
    {expanded && <div className="ph-resets ph-bank-details">{details}</div>}
    {feedback}
  </>;

  return <>
    {!embedded && <div className="ph-section">Usage resets</div>}
    <div className={embedded ? "ph-resets ph-resets-in-card" : "ph-group ph-resets"}>
      <button type="button" className="ph-srow" aria-expanded={expanded} disabled={count === 0} onClick={toggle}>
        <span className="ph-grow"><strong>{rowLabel}</strong>
          {first?.expires_at != null && <small className="ph-reset-next">Next expires <time dateTime={new Date(first.expires_at * 1000).toISOString()}>{clockCountdown(first.expires_at, now)}</time></small>}
        </span>
        <span className="ph-reset-pill">{count}</span>
        <span className="ph-srow-icon ph-muted-icon">{expanded ? <ChevronUp size={18} /> : <ChevronDown size={18} />}</span>
      </button>
      {details}
    </div>
    {feedback}
  </>;
}
