import { memo, type ReactNode } from "react";

interface Props {
  /** The chat is redrawing for what was just typed; a full redraw follows once there is time. */
  typing: boolean;
  /** What must show at once, typing or not. Compared one by one. */
  now: readonly unknown[];
  draw: () => ReactNode;
}

/**
 * The finished messages of a chat, left alone while someone types.
 *
 * The message box keeps its text in the chat's own state, so every key redraws
 * the chat. With hundreds of messages on screen that takes longer than the gap
 * between two keys, and the window shows nothing until the typing stops. So a
 * redraw for a key skips this part, and ChatPane draws it again right after, in
 * pieces the next key can interrupt. Any other redraw draws it as usual.
 */
export const StillWhileTyping = memo(function StillWhileTyping({ draw }: Props) {
  return draw();
}, (before, after) => after.typing && before.now.every((value, i) => Object.is(value, after.now[i])));
