// The links between a sub-thread and its parent, inside the conversation: ↰ at the top of a sub-thread,
// ↳ under the parent's reply it was started from. The title area stays title only. Shared by the
// desktop and the phone; each places the rows in its own transcript.

import { useState } from "react";
import type { SeedMessage, SubThreadSeed } from "./generated/protocol";
import { visibleReply } from "./replyDecision";
import type { ParentThread, SubThreadTarget } from "./subThreads";
import { splitTldr } from "./tldr";

function Mark({ up = false }: { up?: boolean }) {
  return <svg className="sub-link-mark" aria-hidden="true" viewBox="0 0 12 12" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d={up ? "M9.5 9.5V5H3M5.5 2.5 3 5l2.5 2.5" : "M2.5 2.5v4.5h6.5M6.5 4.5 9 7l-2.5 2.5"} />
  </svg>;
}
const Chevron = () => <svg className="sub-link-go" aria-hidden="true" viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round"><path d="m4.5 2.5 3.5 3.5-3.5 3.5" /></svg>;

/** What the sub-thread was started from: two lines each, or all of it once pressed. */
function StartedFrom({ messages, onResize }: { messages: SeedMessage[]; onResize?(open: boolean): void }) {
  const [open, setOpen] = useState(false);
  return <button type="button" className="sub-link-quote" aria-expanded={open} title={open ? "Show less" : "Show all"} onClick={() => { onResize?.(!open); setOpen(!open); }}>
    {messages.map((message, index) => <span key={index} className="sub-link-said">
      <strong>{message.human ? "You" : message.speakerLabel}</strong>
      <span className="sub-link-text">{message.human ? splitTldr(message.text).text : visibleReply(message.text)}{message.truncated ? "…" : ""}</span>
    </span>)}
  </button>;
}

/** Top of a sub-thread: its parent, and the reply it was started from when there was one. `onQuote` hears that the quote is about to open or fold. */
export function ParentThreadLink({ parent, seed, onOpen, onQuote }: { parent: ParentThread; seed?: SubThreadSeed | null; onOpen(): void; onQuote?(open: boolean): void }) {
  // The saved copy belongs to the parent it names; a different one would be the wrong conversation.
  const from = seed?.parentId === parent.id ? seed : null;
  const title = parent.title || from?.parentTitle || "Parent thread";
  const said = [from?.prompt, from?.reply].filter((message): message is SeedMessage => Boolean(message));
  return <div className="sub-links parent">
    <button type="button" className="sub-link" disabled={!parent.open} aria-label={`Back to ${title}`} title={parent.open ? undefined : "That thread is in Trash or was deleted."} onClick={onOpen}>
      <Mark up /><span className="sub-link-title">{title}</span>{parent.open && <Chevron />}
    </button>
    {said.length > 0 && <StartedFrom messages={said} onResize={onQuote} />}
  </div>;
}

/** The sub-threads started at one place in the parent, one row each. */
export function SubThreadLinks({ targets, onOpen }: { targets: readonly SubThreadTarget[]; onOpen(id: string): void }) {
  return <div className="sub-links">
    {targets.map((target) => <button key={target.id} type="button" className="sub-link" aria-label={`Open sub-thread ${target.title}`} onClick={() => onOpen(target.id)}>
      <Mark /><span className="sub-link-title">{target.title}</span><Chevron />
    </button>)}
  </div>;
}
