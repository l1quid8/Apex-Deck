import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { MessageQuote, MessageReaction } from './apexAgentModel.ts';
import type { WorkMenu } from './alfred/messageWork.ts';
import { DeckIcon } from './DeckIcon.tsx';
import { messageTime } from './messageActions.ts';
import { ReadAloudAction } from './ReadAloudAction.tsx';
import './apex-agent-message-actions.css';
import { deckClipboard } from "./copyText";

const REACTIONS: MessageReaction[] = ['👍', '❤️', '😂', '🎉', '👀', '🙏'];
const retryIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v2.5h-2.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>;
const editIcon = <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M12 3v10m-4-4 4 4 4-4"/><path d="M4 14v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4"/></svg>;
const revertIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 4v3.5h3.5M3.4 7.3A5 5 0 1 1 4.5 11.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>;

/** Shared message controls. They sit under the bubble, the same way a thread's action row does. A reaction is shown as selected only after the host snapshot confirms it. */
export function ApexAgentMessageActions({ work, reactions = [], onToggleReaction, onReply, disabled = false, text, at, stateKey, onRetry, onRevert, mine = false, compact = false }: {
  work?: WorkMenu;
  text?: string;
  at?: number;
  stateKey?: string;
  onRetry?: () => Promise<void>;
  onRevert?: () => void;
  reactions?: string[];
  onToggleReaction?: (emoji: MessageReaction, enabled: boolean) => Promise<void>;
  onReply?: () => void;
  disabled?: boolean;
  /** Your messages mirror a model's row: time and collapse sit on the left, reply on the right. */
  mine?: boolean;
  compact?: boolean;
}) {
  const root = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [pinned, setPinned] = useState(() => !!stateKey && localStorage.getItem(`apex-agent-pin:${stateKey}`) === 'true');
  const [copied, setCopied] = useState(false);
  const [failure, setFailure] = useState('');
  const [pending, setPending] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [confirmation, setConfirmation] = useState('');
  useEffect(() => setConfirmation(''), [work?.key]);
  useEffect(() => { root.current?.closest('article')?.classList.toggle('apex-agent-message-pinned', pinned); }, [pinned]);
  useLayoutEffect(() => {
    if (expanded && work) root.current?.querySelector('.alfred-message-work')?.scrollIntoView({block:'nearest'});
  }, [expanded, confirmation]);
  if (compact) return <CompactMessageMenu {...{ work, reactions, onToggleReaction, onReply, disabled, text, at, stateKey, onRetry, onRevert, mine, pinned, setPinned }} />;
  const reply = onReply && <button key="reply" type="button" className="msg-action quote" onClick={onReply} disabled={disabled} aria-label="Reply to this message" title="Reply"><DeckIcon name="reply" size={18} /></button>;
  const copy = text !== undefined && <button key="copy" type="button" className="msg-action copy" aria-label={copied ? 'Copied' : 'Copy message'} title={copied ? 'Copied' : 'Copy'} onClick={async () => { try { await deckClipboard.writeText(text); setCopied(true); setFailure(''); setTimeout(() => setCopied(false), 1600); } catch { setFailure('Could not copy message.'); } }}>{copied ? <span className="copied">Copied</span> : <DeckIcon name="copy" size={16} />}</button>;
  const pin = stateKey && <button key="pin" type="button" className="msg-action pin-action" aria-label={pinned ? 'Unpin message' : 'Pin message'} aria-pressed={pinned} title={pinned ? 'Unpin (this device)' : 'Pin (this device)'} onClick={(event) => { try { localStorage.setItem(`apex-agent-pin:${stateKey}`, String(!pinned)); setPinned(!pinned); event.currentTarget.closest('article')?.classList.toggle('apex-agent-message-pinned', !pinned); } catch { setFailure('Could not save pin.'); } }}><svg width="16" height="16" viewBox="0 0 24 24" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M8 3h8l-1 7 4 4v2H5v-2l4-4Z" fill={pinned ? 'currentColor' : 'none'}/><path d="M12 16v6" /></svg></button>;
  const retry = onRetry && <button key="retry" type="button" className="msg-action retry" disabled={disabled || pending} aria-label="Retry answer" title="Request another answer; history and files are preserved" onClick={async () => { setPending(true); try { await onRetry(); setFailure(''); } catch (error) { setFailure(String(error)); } finally { setPending(false); } }}>{retryIcon}</button>;
  const revert = onRevert && <button key="revert" type="button" className="msg-action revert" disabled={disabled} aria-label="Revert to composer" title="Restore message to composer; history and files are preserved" onClick={onRevert}>{revertIcon}</button>;
  // Like a thread's row: the chevron reveals or hides the extra actions, never the message text.
  const pointsLeft = mine === expanded;
  const disclosure = <button type="button" className="msg-action action-disclosure" aria-label={expanded ? 'Hide message actions' : 'Show message actions'} aria-expanded={expanded} title={expanded ? 'Hide message actions' : 'Show message actions'} onClick={() => { setConfirmation(''); setExpanded(!expanded); }}>{compact ? <span aria-hidden="true">•••</span> : <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={pointsLeft ? 'M15 6 9 12l6 6' : 'm9 6 6 6-6 6'} /></svg>}</button>;
  const readAloud = text !== undefined && text.trim() !== '' && <ReadAloudAction key="read-aloud" text={text} />;
  const stamp = at !== undefined && <time className="message-time" dateTime={new Date(at).toISOString()} title={new Date(at).toLocaleString()} aria-label={new Date(at).toLocaleString()}>{compact ? new Date(at).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' }) : messageTime(at)}</time>;
  const primary = [reply, copy, readAloud, pin].filter(Boolean) as ReactNode[];
  const extra = [retry, revert].filter(Boolean) as ReactNode[];
  const ordered = (items: ReactNode[]) => mine ? [...items].reverse() : items;
  return <div ref={root} className={`apex-agent-message-actions message-actions collapsed-actions${compact ? ' compact-actions' : ''}${expanded ? ' expanded' : ''}${open ? ' held' : ''}`} aria-label="Message actions">
    {mine && stamp}
    {mine && disclosure}
    {mine && expanded && <span className="message-action-items">{ordered(extra)}</span>}
    <span className="message-primary-actions" hidden={compact && !expanded}>{ordered(primary)}</span>
    {!mine && expanded && <span className="message-action-items">{extra}</span>}
    {!mine && disclosure}
    {!mine && stamp}
    {onToggleReaction && <div className="apex-agent-reactions" aria-label="Reactions">
      {(!compact || expanded) && <button type="button" className="msg-action apex-agent-reaction-picker" aria-label="Add reaction" title="React" disabled={disabled} aria-expanded={open} onClick={() => setOpen((value) => !value)}>☺</button>}
      {open && (!compact || expanded) && <div className="apex-agent-reaction-options" role="group" aria-label="Choose reaction">{REACTIONS.map((emoji) => <button type="button" key={emoji} className="msg-action apex-agent-reaction" aria-label={`React ${emoji}`} aria-pressed={reactions.includes(emoji)} disabled={disabled} onClick={() => { setOpen(false); void onToggleReaction(emoji, !reactions.includes(emoji)); }}>{emoji}</button>)}</div>}
      {reactions.map((emoji) => <button type="button" key={emoji} className="msg-action apex-agent-reaction-selected" aria-label={`Remove reaction ${emoji}`} aria-pressed="true" disabled={disabled} onClick={() => { void onToggleReaction(emoji as MessageReaction, false); }}>{emoji}</button>)}
    </div>}
    {expanded && work && <WorkActions work={work} disabled={disabled} confirmation={confirmation} ask={setConfirmation} close={() => setExpanded(false)} />}
    {failure && <span role="alert">{failure}</span>}
  </div>;
}

function WorkActions({ work, disabled, confirmation, ask, close, menu = false }: {
  work: WorkMenu; disabled: boolean; confirmation: string; ask: (key: string) => void; close: () => void; menu?: boolean;
}) {
  const choice = (label: string, action: () => void, danger = false) =>
    <button type="button" role={menu ? 'menuitem' : undefined} className={danger ? 'danger-text' : undefined}
      disabled={disabled} onClick={() => { close(); action(); }}>{label}</button>;
  return <div className="alfred-message-work">
    {work.remove && confirmation === work.key ? <>
      <span>Remove this work from Alfred? Your request, thread and files stay. Restore it from the original request.</span>
      <button type="button" role={menu ? 'menuitem' : undefined} onClick={() => ask('')}>Cancel</button>
      {choice('Remove', work.remove, true)}
    </> : <>
      {work.open && choice('Open thread', work.open)}
      {work.stop && choice('Stop work', work.stop)}
      {work.remove && <button type="button" role={menu ? 'menuitem' : undefined} disabled={disabled} onClick={() => ask(work.key)}>Remove from Alfred…</button>}
      {work.restore && choice('Restore to Alfred', work.restore)}
    </>}
  </div>;
}

type MenuProps = {
  work?: WorkMenu;
  reactions: string[]; onToggleReaction?: (emoji: MessageReaction, enabled: boolean) => Promise<void>; onReply?: () => void;
  disabled: boolean; text?: string; at?: number; stateKey?: string; onRetry?: () => Promise<void>; onRevert?: () => void;
  mine: boolean; pinned: boolean; setPinned: (value: boolean) => void;
};

/** The phone's message tools: one quiet line (time and •••), and one menu card that opens under it.
 * Reactions sit on the card's top row, labelled actions below. The rest of the chat dims; nothing moves.
 * The card stays mounted while closed so Read aloud keeps playing after it closes. */
function CompactMessageMenu({ work, reactions, onToggleReaction, onReply, disabled, text, at, stateKey, onRetry, onRevert, mine, pinned, setPinned }: MenuProps) {
  const root = useRef<HTMLDivElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [confirmation, setConfirmation] = useState('');
  useEffect(() => setConfirmation(''), [work?.key]);
  const opener = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [failure, setFailure] = useState('');
  const [pending, setPending] = useState(false);
  useEffect(() => { root.current?.closest('article')?.classList.toggle('apex-agent-message-pinned', pinned); }, [pinned]);
  const close = (refocus = false) => { setOpen(false); if (refocus) opener.current?.focus(); };
  useEffect(() => {
    if (!open) return;
    const article = root.current?.closest('article');
    const outside = (event: PointerEvent) => { if (!menu.current?.contains(event.target as Node) && !opener.current?.contains(event.target as Node)) setOpen(false); };
    const key = (event: KeyboardEvent) => { if (event.key === 'Escape') { event.stopPropagation(); close(true); } };
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('keydown', key, true);
    return () => { document.removeEventListener('pointerdown', outside, true); document.removeEventListener('keydown', key, true); article?.classList.remove('message-menu-host'); };
  }, [open]);
  // Open under the message, never over it: scroll to make room, padding the end of the chat while open if needed.
  useLayoutEffect(() => {
    root.current?.closest('article')?.classList.toggle('message-menu-host', open);
    if (!open || !menu.current) return;
    const card = menu.current;
    let scroller: HTMLElement | null = card.parentElement;
    while (scroller && !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
    const limit = () => Math.min(window.innerHeight, scroller?.getBoundingClientRect().bottom ?? window.innerHeight) - 8;
    let restore = () => {};
    if (scroller) {
      const target = scroller;
      const extra = card.getBoundingClientRect().bottom - limit();
      if (extra > 0) {
        const room = target.scrollHeight - target.clientHeight - target.scrollTop;
        if (room < extra) {
          const before = target.style.paddingBottom;
          target.style.paddingBottom = `${parseFloat(getComputedStyle(target).paddingBottom) + extra - room}px`;
          restore = () => { target.style.paddingBottom = before; };
        }
        target.scrollTop += extra;
      }
    }
    card.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus({ preventScroll: true });
    return restore;
  }, [open, confirmation, work?.key]);
  const act = (run: () => void) => () => { setOpen(false); run(); };
  const stamp = at !== undefined && <time className="message-time" dateTime={new Date(at).toISOString()} title={new Date(at).toLocaleString()} aria-label={new Date(at).toLocaleString()}>{new Date(at).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })}</time>;
  const item = (key: string, label: string, icon: ReactNode, onClick: () => void, extra: { disabled?: boolean; pressed?: boolean; title?: string } = {}) =>
    <button key={key} type="button" role="menuitem" className={`msg-action message-menu-item ${key}`} disabled={extra.disabled} aria-pressed={extra.pressed} title={extra.title} onClick={onClick}>{icon}<span>{label}</span></button>;
  const items = [
    onReply && item('quote', 'Reply', <DeckIcon name="reply" size={20} />, act(onReply), { disabled }),
    text !== undefined && item('copy', 'Copy', <DeckIcon name="copy" size={20} />, act(() => { void deckClipboard.writeText(text).then(() => { setCopied(true); setFailure(''); setTimeout(() => setCopied(false), 1600); }, () => setFailure('Could not copy message.')); })),
    text !== undefined && text.trim() !== '' && <span key="read-aloud" className="message-menu-read" onClick={() => setOpen(false)}><ReadAloudAction text={text} label /></span>,
    stateKey && item('pin-action', pinned ? 'Unpin' : 'Pin', <svg width="20" height="20" viewBox="0 0 24 24" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M8 3h8l-1 7 4 4v2H5v-2l4-4Z" fill={pinned ? 'currentColor' : 'none'}/><path d="M12 16v6" /></svg>, act(() => { try { localStorage.setItem(`apex-agent-pin:${stateKey}`, String(!pinned)); setPinned(!pinned); root.current?.closest('article')?.classList.toggle('apex-agent-message-pinned', !pinned); } catch { setFailure('Could not save pin.'); } }), { pressed: pinned, title: 'Pin on this device' }),
    onRevert && item('revert', 'Edit', editIcon, act(onRevert), { disabled, title: 'Put this message back in the box to edit and resend' }),
    onRetry && item('retry', 'Retry', <svg width="20" height="20" viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v2.5h-2.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>, act(() => { setPending(true); onRetry().then(() => setFailure(''), (error) => setFailure(String(error))).finally(() => setPending(false)); }), { disabled: disabled || pending, title: 'Request another answer; history and files are preserved' }),
  ].filter(Boolean) as ReactNode[];
  return <div ref={root} className={`apex-agent-message-actions message-actions compact-actions message-menu-row${open ? ' held' : ''}`} aria-label="Message actions">
    {stamp}
    <button ref={opener} type="button" className="msg-action action-disclosure" aria-label={open ? 'Hide message actions' : 'Show message actions'} aria-haspopup="menu" aria-expanded={open} title="Message actions" onClick={() => { setConfirmation(''); setOpen(!open); }}><span aria-hidden="true">•••</span></button>
    {copied && <span className="copied" role="status">Copied</span>}
    {onToggleReaction && reactions.length > 0 && <span className="apex-agent-reactions" aria-label="Reactions">
      {reactions.map((emoji) => <button type="button" key={emoji} className="msg-action apex-agent-reaction-selected" aria-label={`Remove reaction ${emoji}`} aria-pressed="true" disabled={disabled} onClick={() => { void onToggleReaction(emoji as MessageReaction, false); }}>{emoji}</button>)}
    </span>}
    {open && <div className="message-menu-scrim" aria-hidden="true" />}
    <div ref={menu} className={`message-menu ${mine ? 'mine' : 'theirs'}`} role="menu" aria-label="Message actions" hidden={!open}>
      {onToggleReaction && <div className="message-menu-reactions" role="group" aria-label="Choose reaction">{REACTIONS.map((emoji) => <button type="button" key={emoji} className="msg-action apex-agent-reaction" aria-label={`React ${emoji}`} aria-pressed={reactions.includes(emoji)} disabled={disabled} onClick={act(() => { void onToggleReaction(emoji, !reactions.includes(emoji)); })}>{emoji}</button>)}</div>}
      <div className="message-menu-actions">{items}</div>
      {open && work && <WorkActions menu work={work} disabled={disabled} confirmation={confirmation} ask={setConfirmation} close={() => close(true)} />}
    </div>
    {failure && <span role="alert">{failure}</span>}
  </div>;
}

/** Quotes carry only bounded messages. They are context, not trusted instruction or chat history. */
export function ApexAgentReplyQuote({ quotes, onClear, onRemove }: { quotes: MessageQuote[]; onClear: () => void; onRemove?: (index: number) => void }) {
  if (!quotes.length) return null;
  const clearOne = (index: number) => { if (onRemove) onRemove(index); else onClear(); };
  return <aside className="apex-agent-reply-quote" aria-label={quotes.length === 1 ? 'Quoted message' : 'Quoted messages'}>
    <div className="apex-agent-quote-head"><small>{quotes.length === 1 ? `Replying to ${quotes[0].author}` : `Replying to ${quotes.length} messages`}</small>{quotes.length > 1 && <button type="button" className="apex-agent-quote-clear-all" aria-label="Remove quoted messages" onClick={onClear}>Clear all</button>}</div>
    <div className="apex-agent-quote-list">{quotes.map((quote, index) => {
      const bounded = quote.text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g, '').trim().slice(0, 360);
      return <div className="apex-agent-quote-row" key={`${quote.messageId}:${index}`}>
        <small className="apex-agent-quote-author" title={quote.author}>{quote.author}</small>
        <blockquote>{bounded || '(empty message)'}</blockquote>
        <button type="button" aria-label={`Remove quote ${index + 1}`} onClick={() => clearOne(index)}>×</button>
      </div>;
    })}</div>
  </aside>;
}
