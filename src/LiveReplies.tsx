import { useEffect, useLayoutEffect, useState, type ReactNode } from "react";
import type { LiveText } from "./liveText.ts";
import { applyStepEvent, type TurnSteps } from "./workSteps.ts";

export type DrawReply<Turn> = (reply: [id: string, partial: string], turn: Turn | undefined) => ReactNode;

/**
 * The replies being written. Words that arrive between two redraws of the chat
 * redraw only this part (see liveText.ts).
 */
export function LiveReplies<Turn extends { work: TurnSteps }>({ text, drafts, working, onGrow, draw }: {
  text: LiveText;
  drafts: Record<string, string>;
  working: Record<string, Turn>;
  /** The transcript may have grown: follow it before the frame is painted. */
  onGrow: () => void;
  draw: DrawReply<Turn>;
}) {
  const [held, setHeld] = useState(text.held);
  useEffect(() => {
    const changed = () => setHeld(text.held);
    changed();
    return text.subscribe(changed);
  }, [text]);
  useLayoutEffect(() => { if (Object.keys(held).length > 0) onGrow(); }, [held]); // eslint-disable-line react-hooks/exhaustive-deps
  return Object.entries(drafts).map(([id, partial]) => {
    const more = held[id];
    const turn = working[id];
    if (!more) return draw([id, partial], turn);
    return draw([id, partial + more], turn && { ...turn, work: applyStepEvent(turn.work, { type: "delta", id, text: more }) });
  });
}
