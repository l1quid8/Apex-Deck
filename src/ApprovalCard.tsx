import { useId, useRef, useState } from "react";

import { answerLabel, choicesFor, sendApprovalAnswer, kindLabel, requestLabel, scopeLine, showsScope, type Answer } from "./approvalChoices";
import { PhoneCommandCard } from "./phone/PhoneCommandCard";
import { Markdown } from "./Markdown";
import type { FileChange, ProposedAction } from "./types";
import { LOCAL_HOST_NAME } from "./hostFacts.ts";

/** A diff drawn line by line: added lines green, removed lines red. */
export function Diff({ text }: { text: string }) {
  if (!text.trim()) return <p className="diff-none">The tool did not say what changed in this file.</p>;
  return (
    <pre className="diff">
      {text
        .replace(/\n$/, "")
        .split("\n")
        .map((line, i) => {
          const kind = line.startsWith("+++") || line.startsWith("---") || line.startsWith("@@") ? "meta" : line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "same";
          return (
            <span key={i} className={`diff-line ${kind}`}>
              {line || " "}
              {"\n"}
            </span>
          );
        })}
    </pre>
  );
}

interface CardProps {
  phoneLook?: { seed: string; color: string };
  /** Delegated task surfaces approve the exact request once, not standing rules. */
  onceOnly?: boolean;
  hostName?: string;
  disabled?: boolean;
  action: ProposedAction;
  /** "Denied automatically in 6m" for a call Codex's hook will deny; null for everything else. */
  deadline?: string | null;
  /** The bot's name, for the line that says what Always allow covers. */
  name: string;
  /** Called once with the person's answer. `always` stops the same thing being asked again. */
  onDecide: (approve: boolean, always: boolean) => void | Promise<void>;
  /** The request id and the bot that asked, put on the card so the thread can find it on screen. */
  request?: string;
  by?: string;
}

/**
 * File edits, spending, risky actions, and multi-line or long (> 160 chars)
 * requests start open. A closed card doesn't preview the request, so these
 * are shown without a click.
 */
export function approvalStartsOpen(action: ProposedAction): boolean {
  if (action.kind === "edit" || action.kind === "spend" || action.risky) return true;
  const detail = action.detail ?? "";
  return detail.includes("\n") || detail.length > 160;
}

/**
 * Something a bot wants to do, with a yes or no to give. Opening the card
 * shows the whole request; closed, it says only who asks, and for what kind of thing.
 * The bot's turn waits until one is chosen. A risky card always
 * says what Always allow would cover; others say it in Always allow's tooltip
 * (plan cards, while it is hovered or focused).
 */
export function ApprovalCard({ phoneLook, onceOnly = false, action, deadline = null, name, onDecide, request, by, hostName = LOCAL_HOST_NAME, disabled = false }: CardProps) {
  const isPlan = action.kind === "plan";
  const [answered, setAnswered] = useState<Answer | null>(null);
  const pending = useRef(false);
  const [error, setError] = useState("");
  /** Always allow is hovered or focused, so its scope line shows. */
  const [previewing, setPreviewing] = useState(false);
  const [expanded, setExpanded] = useState(() => (isPlan ? false : approvalStartsOpen(action)));
  const scopeId = useId();
  const planId = useId();
  const detailId = useId();
  const preview = (on: boolean) => () => setPreviewing(on);
  const decide = (answer: Answer) => {
    if (pending.current || answered !== null || disabled || (action.expires_at != null && action.expires_at <= Date.now())) return;
    pending.current = true;
    setError("");
    void sendApprovalAnswer(answer, onDecide, setAnswered).catch(error => setError(`Could not send your answer: ${String(error)}`)).finally(() => { pending.current = false; });
  };
  if (phoneLook && !onceOnly && action.kind === "command") {
    return <PhoneCommandCard key={request} look={phoneLook} action={action} name={name} hostName={hostName}
      request={request} by={by} deadline={deadline} error={error} answered={answered} decide={decide}
      disabled={disabled || answered !== null || (action.expires_at != null && action.expires_at <= Date.now())} />;
  }

  const buttons = choicesFor(action).filter(answer => !onceOnly || answer !== "always").map((answer) => {
    const always = answer === "always";
    return (
      <button
        key={answer}
        data-answer={answer}
        className={answer === "once" ? "primary" : answer === "deny" ? "danger" : "ghost"}
        onClick={() => decide(answer)}
        disabled={answered !== null || disabled || (action.expires_at != null && action.expires_at <= Date.now())}
        aria-describedby={always ? scopeId : undefined}
        title={always && !isPlan && !action.risky ? scopeLine(name, action) : undefined}
        onMouseEnter={always ? preview(true) : undefined}
        onMouseLeave={always ? preview(false) : undefined}
        onFocus={always ? preview(true) : undefined}
        onBlur={always ? preview(false) : undefined}
      >
        {answered === answer ? answerLabel(action, answer).done : answerLabel(action, answer).ask}
      </button>
    );
  });

  if (isPlan) {
    return (
      <div className="approval approval-plan-card" role="group" aria-label={`Allow or deny: ${action.title}`} data-request={request} data-by={by} data-answered={answered !== null ? "" : undefined}>
        <div className="approval-head">
          <span className="approval-host" title={hostName}>Runs on {hostName}</span>
          <span className="approval-kind">{kindLabel(action)}</span>
          <strong>{action.title}</strong>
          <button type="button" className="ghost approval-plan-toggle" aria-expanded={expanded} aria-controls={planId} onClick={() => setExpanded(value => !value)}>
            {expanded ? "Collapse plan" : "Expand plan"}
          </button>
        </div>
        <div id={planId} className="approval-plan" data-expanded={expanded} tabIndex={0} role="region" aria-label="Plan details"><Markdown text={action.detail} onOpen={() => {}} /></div>
        <div className="approval-actions">
          {buttons}
          {!action.risky && <span className="approval-note">Nothing happens until you choose.</span>}
          {deadline && <span className="approval-deadline">{deadline}</span>}
        </div>
        {/* The line keeps its space while faded out, so hovering Always allow never resizes the card. */}
        {!onceOnly && showsScope(action) && (
          <p id={scopeId} className={`approval-scope${action.risky || previewing ? "" : " faded"}`}>{scopeLine(name, action)}</p>
        )}
        {error && <p role="alert">{error}</p>}
      </div>
    );
  }

  // A command's title only repeats the label with the bot's own account of it, so the row leaves it out.
  const showTitle = action.kind !== "command";

  return (
    <div
      className="approval approval-compact-card"
      role="group"
      aria-label={`Allow or deny: ${action.title}`}
      data-request={request}
      data-by={by}
      data-answered={answered !== null ? "" : undefined}
      data-expanded={expanded}
    >
      <div className="approval-compact-row">
        <button
          type="button"
          className="approval-compact-toggle"
          aria-expanded={expanded}
          aria-controls={detailId}
          title={`Runs on ${hostName}`}
          onClick={() => setExpanded(value => !value)}
        >
          <svg className="approval-compact-chevron" width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M4.5 2.5L8 6L4.5 9.5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <span className="approval-compact-text">
            <span className="approval-kind">{requestLabel(name, action)}</span>
            {showTitle && <strong className="approval-compact-title">{action.title}</strong>}
          </span>
        </button>
        <div className="approval-actions">
          {buttons}
        </div>
      </div>
      {!onceOnly && showsScope(action) && !action.risky && <p id={scopeId} className="approval-scope" hidden>{scopeLine(name, action)}</p>}
      {((!onceOnly && action.risky) || deadline) && (
        <div className="approval-compact-meta">
          {!onceOnly && action.risky && showsScope(action) && <p id={scopeId} className="approval-scope">{scopeLine(name, action)}</p>}
          {deadline && <span className="approval-deadline">{deadline}</span>}
        </div>
      )}
      <div id={detailId} className="approval-compact-panel" hidden={!expanded}>
        {action.kind === "edit" ? <Diff text={action.detail} />
          : <pre className="approval-detail">{action.detail}</pre>}
      </div>
      {error && <p className="approval-error" role="alert">{error}</p>}
    </div>
  );
}

export interface MadeChange {
  /** Order in which changes arrived, for a stable key. */
  seq: number;
  /** The participant that made it. */
  by: string;
  change: FileChange;
}
