// The desktop's message buttons, with only Quote/Reply and Copy exposed on the phone, plus
// Start sub-thread from this reply under an agent's reply where the thread can have one.
// The chevron reveals Read aloud, Pin, Retry/Revert and Fork, in the desktop's order.
// Your row mirrors a bot's. A compact date keeps the time on the same line.
// Touch screens show it all the time; a mouse shows it while the message is hovered.

import type { Message, RevertPlan } from "../types";
import { useBackLayer } from "../backLayers";
import { DeckIcon } from "../DeckIcon";
import { ReadAloudAction } from "../ReadAloudAction";
import { actionChevron } from "../messageActions";
import { goBackTitle, type GoBack, type RevertScope } from "../revertConfirm";
import { SUB_THREAD_FROM_REPLY } from "../subThreads";

const forkIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M5 2v5a3 3 0 0 0 3 3 3 3 0 0 1 3 3v1M11 2v4" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round"/><circle cx="5" cy="2.5" r="1.2" fill="currentColor"/><circle cx="11" cy="2.5" r="1.2" fill="currentColor"/></svg>;
const retryIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v2.5h-2.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>;
const revertIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 4v3.5h3.5M3.4 7.3A5 5 0 1 1 4.5 11.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>;

/** Local calendar days, as in messageTime; rounded to allow for daylight saving. */
function phoneMessageTime(when: Date, now: number, compact = false): string {
  const clock = new Date(now);
  const midnight = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  const days = Math.round((midnight(clock) - midnight(when)) / 86_400_000);
  const time = when.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  if (days >= 0 && days < 7) {
    const weekday = when.toLocaleDateString("en-US", { weekday: "short" });
    return `${weekday} ${compact ? time.replace(" AM", "a").replace(" PM", "p") : time}`;
  }
  const differentYear = when.getFullYear() !== clock.getFullYear();
  return when.toLocaleDateString("en-US", {
    month: compact && differentYear ? "numeric" : "short", day: "numeric",
    ...(differentYear ? { year: compact ? "2-digit" : "numeric" } as const : {}),
  });
}

export function MessageActions(props: {
  message: Message;
  now?: number;
  /** The bot's name, for Quote's label. */
  who: string;
  /** What the bubble shows, which Read aloud reads. */
  shown: string;
  expanded: boolean; onToggle(): void;
  copied: boolean; onCopy(): void;
  onQuote(): void;
  pinned: boolean; pinning: boolean; onPin(): void;
  /** A bot is working: Retry and Revert wait until it stops. */
  busy: boolean; onGoBack(): void;
  /** Absent where a thread can't be forked. */
  onFork?: () => void;
  /** Start a sub-thread from this reply. Absent where the thread can't have them; ignored on your own messages. */
  onSubThread?: () => void;
  /** Why it is off, such as "1-level max" inside a sub-thread. */
  subThreadBlocked?: string;
  /** The Retry or Revert question for this message is open. */
  asking: boolean;
}) {
  const { message } = props;
  const mine = message.speaker.kind === "human";
  const goBackKind: GoBack = mine ? "revert" : "retry";
  const goBackLabel = goBackKind === "retry" ? "Retry" : "Revert to here";
  const goBackHint = props.busy ? "Stop the agents first" : goBackKind === "retry" ? "Retry: delete this reply and after, put files back, ask again" : "Revert: delete everything after, put files back, your text returns to the box";
  const pinLabel = `${props.pinned ? "Unpin" : "Pin"} ${mine ? "your message" : "response"}`;
  const disclosure = <button key="more" type="button" className="msg-action action-disclosure" data-message-more={message.seq}
    title={props.expanded ? "Hide message actions" : "Show message actions"}
    aria-label={props.expanded ? "Hide message actions" : "Show message actions"} aria-expanded={props.expanded}
    onClick={props.onToggle}>
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={actionChevron(message.speaker.kind, props.expanded) === "‹" ? "M15 6 9 12l6 6" : "m9 6 6 6-6 6"} />
    </svg>
  </button>;
  const when = message.at === undefined ? null : new Date(message.at);
  const now = props.now ?? Date.now();
  const stamp = when === null ? null
    : <time key="time" className="message-time" dateTime={when.toISOString()} title={when.toLocaleString()} aria-label={when.toLocaleString()}>
      <span className="message-time-label">{phoneMessageTime(when, now)}</span>
      <span className="message-time-compact" aria-hidden="true">{phoneMessageTime(when, now, true)}</span>
    </time>;
  const primary = [
    <button key="quote" type="button" className="msg-action quote" title="Quote" onClick={props.onQuote}
      aria-label={mine ? "Quote your message" : `Quote response from ${props.who}`}>
      <DeckIcon name="reply" size={18} />
    </button>,
    <button key="copy" type="button" className="msg-action copy" title="Copy" aria-label={props.copied ? "Copied" : "Copy message"} onClick={props.onCopy}>
      {props.copied ? <span className="copied">Copied</span> : <DeckIcon name="copy" size={16} />}
    </button>,
    !mine && props.onSubThread && <button key="sub-thread" type="button" className="msg-action sub-thread" title={props.subThreadBlocked || SUB_THREAD_FROM_REPLY}
      aria-label={props.subThreadBlocked ? `${SUB_THREAD_FROM_REPLY} (${props.subThreadBlocked})` : SUB_THREAD_FROM_REPLY}
      disabled={Boolean(props.subThreadBlocked)} onClick={props.onSubThread}>
      <DeckIcon name="sub-thread" size={18} />
    </button>,
  ];
  const extra = [
    !mine && <ReadAloudAction key="read-aloud" text={props.shown} />,
    <button key="pin" type="button" className="msg-action pin-action" title={pinLabel} aria-label={pinLabel} aria-pressed={props.pinned} disabled={props.pinning} onClick={props.onPin}>
      <svg width="16" height="16" viewBox="0 0 24 24" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M8 3h8l-1 7 4 4v2H5v-2l4-4Z" fill={props.pinned ? "currentColor" : "none"}/><path d="M12 16v6" /></svg>
    </button>,
    <button key="goback" type="button" className={`msg-action ${goBackKind}`} disabled={props.busy} aria-label={goBackLabel} title={goBackHint} onClick={props.onGoBack}>{goBackKind === "retry" ? retryIcon : revertIcon}</button>,
    props.onFork && <button key="fork" type="button" className="msg-action fork" aria-label="Fork from here" title="Fork from here" onClick={props.onFork}>{forkIcon}</button>,
  ];
  const ordered = <T,>(items: T[]) => mine ? [...items].reverse() : items;
  const held = props.expanded || props.asking;
  return <span className={`message-actions collapsed-actions${held ? " held" : ""}`}>
    {mine && stamp}
    {mine && disclosure}
    {/* Keep Read aloud mounted while folded so closing the row doesn't stop playback. */}
    {mine && <span className="message-action-items" hidden={!props.expanded}>{ordered(extra)}</span>}
    <span className="message-primary-actions">{ordered(primary)}</span>
    {!mine && <span className="message-action-items" hidden={!props.expanded}>{extra}</span>}
    {!mine && disclosure}
    {!mine && stamp}
  </span>;
}

/** The Retry/Revert question waiting on a message, as on the desktop. */
export type GoingBack = { hostId: string; paneId: string; kind: GoBack; message: Message; plan: RevertPlan; scope: RevertScope; ticked: string[] };

/** The Retry/Revert question under a message's actions: the desktop's words and choices, in the flow of the chat. */
export function GoBackAsk(props: {
  going: GoingBack;
  /** The bot whose reply it is, for Retry's first line. */
  who: string;
  /** A bot's name, for who ran a command that can't be undone. */
  nameOf(id: string): string;
  onScope(scope: RevertScope): void;
  onTick(path: string): void;
  onAnswer(always: boolean): void;
  onCancel(): void;
}) {
  const { kind, plan, scope, ticked } = props.going;
  useBackLayer(props.onCancel);
  const showFiles = plan.available && plan.files.length > 0 && !(kind === "revert" && scope === "chat");
  return <div className="steer-pop goback-pop ph-goback" role="dialog" aria-label={kind === "retry" ? "Retry?" : "Revert?"}
    onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); props.onCancel(); } }}>
    <strong>{goBackTitle(kind, plan, props.who)}</strong>
    {plan.note && <p>{plan.note}</p>}
    {kind === "revert" && plan.available && plan.files.length > 0 && <div className="goback-scope" role="radiogroup" aria-label="What goes back">
      {([["both", "Files and chat"], ["chat", "Chat only"], ["files", "Files only"]] as const).map(([value, label]) =>
        <label key={value}><input type="radio" name={`goback-${props.going.paneId}`} checked={scope === value} onChange={() => props.onScope(value)} />{label}</label>)}
    </div>}
    {showFiles && <ul className="goback-files">
      {plan.files.map((file) => <li key={file.path}>
        <label title={file.conflict ? "Also changed outside this thread's turns. Untick to keep it as it is now." : undefined}>
          <input type="checkbox" checked={ticked.includes(file.path)} onChange={() => props.onTick(file.path)} />
          <code>{file.path}</code>
          {file.delete && <em>deleted</em>}
          {file.conflict && <em className="warn">also changed elsewhere</em>}
        </label>
      </li>)}
    </ul>}
    {showFiles && plan.skipped.length > 0 && <p>Too big to save, so left as they are: {plan.skipped.join(", ")}</p>}
    {plan.effects.length > 0 && <p className="goback-effects">Can't be undone: {plan.effects.map((effect, i) => <span key={i}><code>{effect.command}</code> ({props.nameOf(effect.by)}){i < plan.effects.length - 1 ? ", " : ""}</span>)}</p>}
    {kind === "revert" && scope !== "files" && <p>Your message goes back in the box, unsent.</p>}
    <div className="row">
      <button type="button" className="primary small" autoFocus onClick={() => props.onAnswer(false)}>Allow once</button>
      <button type="button" className="ghost small" onClick={() => props.onAnswer(true)}>Allow always</button>
      <button type="button" className="link" onClick={props.onCancel}>Cancel</button>
    </div>
  </div>;
}
