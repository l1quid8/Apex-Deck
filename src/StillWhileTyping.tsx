import { memo, startTransition, useLayoutEffect, useRef, useState, type ReactNode } from "react";

/** How long the typing has to rest before the messages are drawn again. */
const REST_MS = 200;

/**
 * Whether the chat is redrawing for a key: `typed` is new since the last redraw.
 * Asks for one more redraw once the typing rests, which the next key can interrupt.
 */
export function useTyping(typed: object): boolean {
  const shown = useRef(typed);
  const [, catchUp] = useState(typed);
  const typing = shown.current !== typed;
  useLayoutEffect(() => {
    shown.current = typed;
    const timer = setTimeout(() => startTransition(() => catchUp(typed)), REST_MS);
    return () => clearTimeout(timer);
  }, [typed]);
  return typing;
}

interface Props {
  /** From useTyping. */
  typing: boolean;
  /** What the messages show. A change in one of these is drawn at once, also together with a key. */
  now: readonly unknown[];
  draw: () => ReactNode;
}

/**
 * The finished messages of a chat, left alone while someone types.
 *
 * The message box keeps its text in the chat's own state, so every key redraws
 * the chat. With hundreds of messages that takes longer than the gap between two
 * keys, and the window shows nothing until the typing stops. A redraw for a key
 * skips this part unless something it shows changed as well; any other redraw draws
 * it as usual. The redraw after the typing covers whatever `now` leaves out. The app
 * does the same with whole threads while a message to several of them is written.
 */
export const StillWhileTyping = memo(function StillWhileTyping({ draw }: Props) {
  return draw();
}, (before, after) => after.typing && before.now.every((value, i) => Object.is(value, after.now[i])));
