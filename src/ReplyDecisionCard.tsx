import { useEffect, useRef, useState, type CSSProperties } from "react";
import type { Backend } from "./backend";
import { actOnDecision, decisionActions, gitButton, suggestionsMode, type DecisionAnswer, type PullStatusLine, type ReplyOffer } from "./replyDecision";
import { QuestionAnswers } from "./QuestionForm";
import "./replyDecision.css";

export function useReplyOffer(backend: Backend | null, id: string, enabled: boolean, seq: number | null, busy: boolean) {
  const [snapshot, setSnapshot] = useState<{ backend: Backend; room: string; offer: ReplyOffer } | null>(null);
  const [revision, setRevision] = useState(0);
  const refresh = () => setRevision(n => n + 1);
  useEffect(() => {
    setSnapshot(null);
    if (!enabled || !backend || backend.demo) return;
    let live = true;
    let version = 0;
    let timer: number;
    const read = async () => {
      const ticket = ++version;
      window.clearTimeout(timer);
      try {
        const next = await backend.call<ReplyOffer>("room_reply_decision", { id });
        if (live && version === ticket) setSnapshot({ backend, room: id, offer: next });
      } catch {
        if (live && version === ticket) setSnapshot(null);
      } finally {
        if (live && version === ticket) timer = window.setTimeout(read, 5000);
      }
    };
    const subscription = backend.onSettingsChanged?.(raw => {
      if (!live) return;
      setSnapshot({ backend, room: id, offer: { mode: suggestionsMode(raw), decision: null, replySeq: null, checkout: null } });
      void read();
    });
    void read();
    return () => {
      live = false;
      window.clearTimeout(timer);
      void subscription?.then(off => off()).catch(() => {});
    };
  }, [backend, id, enabled, seq, busy, revision]);
  return { offer: enabled && snapshot && snapshot.backend === backend && snapshot.room === id ? snapshot.offer : null, refresh };
}

const MARK = { ok: "✓", wait: "…", bad: "✕", unknown: "?" } as const;
/** Checks, conflicts and review: what was looked at before the button is offered. */
export function PullStatus({ status }: { status?: PullStatusLine[] }) {
  if (!status?.length) return null;
  return <ul className="pull-status" aria-label="Pull request status">
    {status.map(line => <li key={line.label} className={line.state}><span aria-hidden="true">{MARK[line.state] ?? "?"}</span><b>{line.label}</b> {line.text}</li>)}
  </ul>;
}

export function ReviewActionButton(props: React.ComponentProps<"button">) {
  return <button type="button" className="primary" {...props} />;
}

export function ReplyDecisionCard({ offer, backend, room, refresh, focused, report, who, color, phone }: {
  offer: ReplyOffer; backend: Backend; room: string; refresh(): void; focused: boolean; report(message: string, error: boolean): void;
  /** Who asked, for a question with several answers. */
  who?: string; color?: string; phone?: boolean;
}) {
  const card = offer.decision!;
  const working = useRef(false);
  const [busy, setBusy] = useState(false);
  const section = useRef<HTMLElement>(null);
  const primary = useRef<HTMLButtonElement>(null);
  const later = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!focused) return;
    function key(event: KeyboardEvent) {
      if (event.defaultPrevented || event.repeat || event.isComposing) return;
      if (document.querySelector('dialog[open], [aria-modal="true"]')) return;
      const target = event.target;
      if (target instanceof Element && !section.current?.contains(target) && target !== document.body) return;
      if (target instanceof Element && target.closest('textarea,input,select,[contenteditable=true],[role=dialog],dialog')) return;
      if (event.key === "Enter" && (event.metaKey || event.ctrlKey) && primary.current && !primary.current.disabled) {
        event.preventDefault(); primary.current.click();
      } else if (event.key === "Escape" && section.current?.contains(document.activeElement) && later.current) {
        event.preventDefault(); later.current.click();
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [focused]);
  async function choose(dismiss: boolean, answer?: DecisionAnswer) {
    if (working.current) return;
    working.current = true;
    setBusy(true);
    try {
      const message = await actOnDecision(backend, room, offer, dismiss, answer);
      if (message) report(message, false);
    } catch (error) { report(String(error), true); }
    finally { refresh(); working.current = false; setBusy(false); }
  }
  const label = card.cancellable ? "Cancel" : card.primary;
  const choices = card.kind === "question" && card.choices && card.choices.length > 1 ? card.choices : null;
  // The agent needs a pick, so it looks like the question form. Its turn is over: nothing waits on this.
  if (choices) return <section className={`qform qform-ask reply-question${phone ? " phone" : ""}`} ref={section} aria-label={`${who ?? "The agent"} asks`} aria-busy={busy}>
    <div className="qform-head">
      <span className="qform-who" style={color ? { "--agent-color": color } as CSSProperties : undefined}>{who ?? "The agent"} asks</span>
      <span className="qform-tag">Question</span>
      {card.dismissible && <button type="button" className="qform-skip" ref={later} disabled={busy} onClick={() => void choose(true)}>Not yet</button>}
    </div>
    <p className="qform-q">{card.question}</p>
    <QuestionAnswers question={card.question} options={choices.map(label => ({ label }))} disabled={busy}
      onPick={label => void choose(false, { choice: label })} onType={text => void choose(false, { typed: text })} />
    <div className="qform-foot"><span className="qform-so-far">Turn ended · answer anytime</span></div>
  </section>;
  return <section className="reply-decision" ref={section} aria-label="Reply decision" aria-busy={busy}>
    {card.dismissible && <button className="dismiss" disabled={busy} aria-label="Dismiss decision" onClick={() => void choose(true)}>×</button>}
    {card.context && <p className="context">{card.context}</p>}
    <strong>{card.question}</strong>
    <PullStatus status={card.status} />
    {card.detail && <details><summary>Show check output</summary><pre>{card.detail}</pre></details>}
    {label && <div className="actions">
      <ReviewActionButton ref={primary}
        data-deck-git={card.kind === "question" ? undefined : gitButton(backend, room, decisionActions[card.kind], card.head)} disabled={busy || !!card.blocked} title={card.blocked} onClick={() => void choose(false)}>{label}</ReviewActionButton>
      {card.dismissible && <button ref={later} disabled={busy} onClick={() => void choose(true)}>Not yet</button>}
      <small>{card.blocked ? card.blocked : card.turns === 0 ? "0 turns · Deck runs it" : "1 model turn"}</small>
    </div>}
  </section>;
}
