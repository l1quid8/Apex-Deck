import { useEffect, useRef, useState, type MouseEvent } from "react";
import { createPortal } from "react-dom";

import { availableCount, clockCountdown, exactDeadline, liveCredits, outcomeLine, resetAsk, SOON_SECONDS, type ResetOutcome } from "./resetCredits.ts";
import { AUTO_USE_TITLE, autoUseHint, autoUseLine, setAutoResets, useAutoResets } from "./autoResets.ts";
import type { Backend } from "./backend";
import type { AgentTool, PlanWindow, ResetCredit, ResetCredits } from "./types";
import { countdown } from "./battery";
import { ResetIcon } from "./QuickControls";

/** About how tall the deadline card is, to choose above or below. */
const TIP_HEIGHT = 96;

/** The time in Unix seconds, read again every second. */
function useSeconds(): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

/** A card under an expiry while the pointer rests on it: the exact deadline and when the credit was granted. */
function DeadlineCard({ credit, at }: { credit: ResetCredit; at: DOMRect }) {
  const left = Math.min(window.innerWidth - 248, Math.max(8, at.left));
  // Opens above when it wouldn't fit below.
  const place = at.bottom + 6 + TIP_HEIGHT <= window.innerHeight ? { top: at.bottom + 6 } : { bottom: window.innerHeight - at.top + 6 };
  return createPortal(
    <div className="reset-tip" role="tooltip" style={{ left, ...place }}>
      <div className="reset-tip-key">{credit.title ?? "Usage reset"} · expires</div>
      <div className="reset-tip-value">{credit.expires_at != null ? exactDeadline(credit.expires_at) : "Never"}</div>
      {credit.granted_at > 0 && <>
        <div className="reset-tip-key">Granted</div>
        <div className="reset-tip-value">{exactDeadline(credit.granted_at)}</div>
      </>}
    </div>,
    document.body,
  );
}

interface Props {
  credits: ResetCredits;
  /** The provider's plan windows, to say what a reset would give back. */
  windows: PlanWindow[];
  /** The provider's name, such as "Codex". */
  provider: string;
  tool: AgentTool;
  /** The machine that holds the credits, for its automatic use of them. */
  backend: Backend;
  /** Spend `credit`, or the provider's pick when null. `account` marks whose it was when Use was pressed. */
  use(credit: ResetCredit | null, account: string | null): Promise<ResetOutcome>;
}

/** The Resets cell of a bot's quick menu: a count on the reset icon and the time to
 *  the next expiry, opening under the icon strip into one card per credit, each counting down to the
 *  second. Use asks in place before it spends anything. */
export function QuickResets({ credits, windows, provider, tool, backend, use }: Props) {
  const now = useSeconds();
  const auto = useAutoResets(backend);
  const [open, setOpen] = useState(false);
  /** The credit being asked about; null for the provider's pick, undefined when not asking. */
  const [asking, setAsking] = useState<ResetCredit | null | undefined>(undefined);
  /** Whose credit is being asked about. A later sign-in must not change it. */
  const askedFor = useRef("");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ text: string; good: boolean } | null>(null);
  const [tip, setTip] = useState<{ credit: ResetCredit; at: DOMRect } | null>(null);
  const live = liveCredits(credits, now);
  const count = availableCount(credits, now);
  const first = live[0];
  if (count === 0 && !status) return null;

  const hover = (credit: ResetCredit) => ({
    onMouseEnter: (event: MouseEvent<HTMLElement>) => setTip({ credit, at: event.currentTarget.getBoundingClientRect() }),
    onMouseLeave: () => setTip(null),
  });

  const confirm = (credit: ResetCredit | null) => {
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
      .finally(() => setBusy(false));
  };
  const ask = (credit: ResetCredit | null) => { setTip(null); setStatus(null); askedFor.current = credits.account ?? ""; setAsking(credit); };

  const card = (credit: ResetCredit) => {
    const soon = credit.expires_at != null && credit.expires_at - now < SOON_SECONDS;
    const line = autoUseLine(auto, tool, credit, now);
    return (
      <div key={credit.id} className={soon ? "reset-credit soon" : "reset-credit"}>
        <span className="reset-credit-title">{credit.title ?? "Usage reset"}</span>
        <span className="reset-credit-expiry" {...hover(credit)}>
          {line ? <time dateTime={new Date(line.at * 1000).toISOString()}>{line.text}</time> : credit.expires_at != null ? <>Expires in <time dateTime={new Date(credit.expires_at * 1000).toISOString()}>{clockCountdown(credit.expires_at, now)}</time></> : "Never expires"}
        </span>
        {line && <span className="reset-credit-deadline">Expires {exactDeadline(credit.expires_at!)}</span>}
        <button type="button" className="reset-credit-use" onClick={() => ask(credit)}>Use</button>
      </div>
    );
  };

  return (
    <div className="quick-resets">
      <button type="button" className="quick-cell quick-resets-trigger" aria-expanded={open || asking !== undefined} disabled={count === 0}
        aria-label={`Resets: ${count} left${first?.expires_at != null ? `, next expires in ${clockCountdown(first.expires_at, now)}` : ""}`}
        onClick={() => { setOpen((was) => !(was || asking !== undefined)); setAsking(undefined); setStatus(null); }}>
        <span className="quick-cell-icon" aria-hidden="true"><ResetIcon /><span className="quick-cell-badge">{count}</span></span>
        {first?.expires_at != null
          ? <span className="quick-cell-label quick-resets-next" {...hover(first)}><time dateTime={new Date(first.expires_at * 1000).toISOString()}>{countdown(first.expires_at, now)}</time></span>
          : <span className="quick-cell-label quick-resets-next">{count ? "Resets" : "None left"}</span>}
      </button>
      {asking !== undefined ? (() => { const ask = resetAsk(windows, asking, provider, now); return (
        <div className="reset-confirm quick-wide" role="alertdialog" aria-label={`Reset ${provider} usage`}>
          <p><b>Reset {provider} usage now?</b></p>
          {ask.usage && <p>{ask.usage.name} is <b>{ask.usage.used}% used</b>{ask.usage.after}</p>}
          {ask.barely && <p className="reset-warn">Barely used — this would spend a credit for little gain.</p>}
          <p>{ask.spends}</p>
          <div className="reset-confirm-actions">
            <button type="button" className="ghost" disabled={busy} onClick={() => setAsking(undefined)}>Cancel</button>
            <button type="button" className="reset-go" disabled={busy} onClick={() => confirm(asking)}>{busy ? "Resetting…" : "Use reset"}</button>
          </div>
        </div>
      ); })() : open && (
        <div className="reset-credits quick-wide">
          {live.map(card)}
          {live.length === 0 && count > 0 && (
            // The provider gave only a count, so Use spends whichever it picks.
            <div className="reset-credit">
              <span className="reset-credit-title">{count === 1 ? "1 reset" : `${count} resets`}</span>
              <span className="reset-credit-expiry">Expiry not given</span>
              <button type="button" className="reset-credit-use" onClick={() => ask(null)}>Use</button>
            </div>
          )}
          {live.length > 0 && count > live.length && <p className="muted reset-more">+{count - live.length} more</p>}
          {auto && (
            <label className="reset-auto">
              <span><b>{AUTO_USE_TITLE}</b><small>{autoUseHint(auto.leadSeconds)}</small></span>
              <input type="checkbox" role="switch" checked={auto.enabled} onChange={(event) => {
                setStatus(null);
                setAutoResets(backend, event.currentTarget.checked).catch((error) => setStatus({ text: `Couldn't save that: ${error instanceof Error ? error.message : String(error)}`, good: false }));
              }} />
            </label>
          )}
        </div>
      )}
      {status && <p className={status.good ? "reset-status good quick-wide" : "reset-status meh quick-wide"} role="status">{status.text}</p>}
      {tip && <DeadlineCard credit={tip.credit} at={tip.at} />}
    </div>
  );
}
