// Keeping your place in a thread's transcript.
//
// The transcript follows new content only while you are at its bottom.
// Scrolled up, it stays where you are and offers pills instead: one to
// jump to the latest reply, one to bring an approval card back into view.
// These rules are plain functions so they can be tested without a browser.

import { joinNames, waitingVerb } from "./composerStatus.ts";

/** How close to the bottom still counts as at the bottom, in pixels. */
export const AT_BOTTOM_PX = 80;

/**
 * Whether a scroller sits at its bottom, or within AT_BOTTOM_PX of it. A
 * transcript that is not laid out (a hidden pane measures all zeros) counts
 * as at the bottom, so it opens at the latest message when it is shown.
 */
export function isAtBottom(scrollTop: number, scrollHeight: number, clientHeight: number): boolean {
  return scrollHeight - scrollTop - clientHeight <= AT_BOTTOM_PX;
}

/**
 * Whether a transcript that was following its end still does after a scroll event. Only moving up is
 * someone leaving. Without that, the end moved: the pane got shorter (the side panel opened) or a
 * reply arrived, and the transcript goes after it.
 */
export function stillFollowing(following: boolean, before: number, scrollTop: number, scrollHeight: number, clientHeight: number): boolean {
  return isAtBottom(scrollTop, scrollHeight, clientHeight) || (following && scrollTop >= before - 1);
}

/** The pill that jumps down: "3 new · Jump to latest". */
export function newPill(count: number): string {
  return `${count} new · Jump to latest`;
}

/** An open approval card's place on screen, in the same coordinates as the view. */
export interface CardBox {
  /** The bot that asked. */
  by: string;
  /** The request id from its `approval_requested` event. */
  request: string;
  top: number;
  bottom: number;
}

/** Cards wholly above or below the visible part of the transcript, oldest first. A card you can see part of is in view. */
export function cardsOutOfView(cards: CardBox[], viewTop: number, viewBottom: number): CardBox[] {
  return cards.filter((card) => card.bottom <= viewTop || card.top >= viewBottom);
}

/** The bots that own `cards`, each once, in order. */
export function owners(cards: CardBox[]): string[] {
  return [...new Set(cards.map((card) => card.by))];
}

/** "Null is waiting for you", "Null and Jigga are waiting for you". */
export function waitingLine(names: string[]): string {
  return `${joinNames(names)} ${waitingVerb(names.length)}`;
}

/** A message as the "New since you looked" divider sees it. */
export interface SeenMessage {
  seq: number;
  /** Your own messages never count as new. */
  bot: boolean;
}

/** Read transcript messages for the divider. */
export function seenList(messages: { seq: number; speaker: { kind: string } }[]): SeenMessage[] {
  return messages.map((m) => ({ seq: m.seq, bot: m.speaker.kind === "bot" }));
}

/**
 * Where "New since you looked" goes: the seq of the first bot message after
 * `lastSeen`, the newest message you saw at the bottom of the thread. Null
 * when nothing is new, and when there is no mark (threads saved before marks
 * existed, or a mark that is not a number). A mark past the newest message
 * means the thread was cleared since (messages count from 0 again), so all
 * of it is new.
 */
export function firstUnseen(messages: SeenMessage[], lastSeen: unknown): number | null {
  if (typeof lastSeen !== "number" || !Number.isFinite(lastSeen)) return null;
  const newest = messages.length > 0 ? messages[messages.length - 1].seq : -1;
  const mark = lastSeen > newest ? -1 : lastSeen;
  return messages.find((m) => m.bot && m.seq > mark)?.seq ?? null;
}

/** How many bot messages are at or after `from`, for the pill when a thread opens at its divider. */
export function unseenCount(messages: SeenMessage[], from: number | null): number {
  return from === null ? 0 : messages.filter((m) => m.bot && m.seq >= from).length;
}

/** The mark to save while you watch the bottom of a thread: the newest message's seq, or null when the saved mark already says so. */
export function seenMark(messages: SeenMessage[], saved: number | undefined): number | null {
  if (messages.length === 0) return null;
  const newest = messages[messages.length - 1].seq;
  return newest === saved ? null : newest;
}

/** Where you were reading a thread: the reply at the top of the screen and how far into it you were. */
export type ReadingPlace = {
  seq: number; gap: number;
  /** The reply's `originSeq`, which a revert never gives to another one. Its `seq` can be used again. */
  origin?: number;
};

/**
 * Where a thread opens. Back at the reply you were reading when it is there; "wait" while the
 * thread's replies are still loading and that one hasn't arrived yet; otherwise at the newest message.
 * There is no answer that leaves the thread where the screen happened to be, which was the top.
 */
export function placeToRestore(kept: ReadingPlace | undefined, seqs: readonly number[]): ReadingPlace | "wait" | "end" {
  if (!kept) return "end";
  if (seqs.includes(kept.seq)) return kept;
  // A later reply is already here, so that one is gone (taken back, or no longer in the thread).
  return seqs.some((seq) => seq > kept.seq) ? "end" : "wait";
}

type Numbered = { seq: number; originSeq?: number | null };

/** `place`, also naming its reply by the number that stays its own. */
export function namedPlace(place: ReadingPlace, messages: readonly Numbered[]): ReadingPlace {
  const reply = messages.find((message) => message.seq === place.seq);
  return typeof reply?.originSeq === "number" ? { ...place, origin: reply.originSeq } : place;
}

/**
 * Where a thread opens, as `placeToRestore`, once reverts are counted in: the reply may be gone with another one under
 * its number now, or gone from a thread that is `complete`, where waiting for it would only bring the wrong one.
 */
export function placeInThread(kept: ReadingPlace | undefined, messages: readonly Numbered[], complete: boolean): ReadingPlace | "wait" | "end" {
  const place = placeToRestore(kept, messages.map((message) => message.seq));
  if (place === "wait") return complete ? "end" : "wait";
  if (place === "end" || place.origin === undefined) return place;
  const there = messages.find((message) => message.seq === place.seq)?.originSeq;
  return typeof there !== "number" || there === place.origin ? place : "end";
}

/** A message element's vertical bounds, in the same coordinates as the scroller's top edge. */
export interface SeqBox {
  seq: number;
  top: number;
  bottom: number;
}

/**
 * Pick the reading anchor from message bounds inside a scroller: the first
 * message still visible below `viewTop` (ignoring a 1px sliver above the fold)
 * and its offset from `viewTop`.
 */
export function pickReadingPlace(boxes: readonly SeqBox[], viewTop: number): ReadingPlace | null {
  const first = boxes.find((box) => Number.isFinite(box.seq) && box.bottom > viewTop + 1);
  if (!first) return null;
  return { seq: first.seq, gap: first.top - viewTop };
}

/** New scrollTop that places a message whose top is `boxTop` at `gap` pixels below `viewTop`. */
export function restoreScrollTop(scrollTop: number, boxTop: number, viewTop: number, gap: number): number {
  return scrollTop + (boxTop - viewTop - gap);
}

/**
 * Read the current reading anchor from a scroller using bounding rects, so
 * nested `[data-seq]` nodes (desktop bot bubbles) and flat rows (mobile) share
 * one coordinate calculation. Returns null when sitting at the bottom.
 */
export function readReadingPlace(scroller: {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
  getBoundingClientRect(): { top: number };
  querySelectorAll(selector: string): Iterable<{ dataset: { seq?: string }; getBoundingClientRect(): { top: number; bottom: number } }>;
}): ReadingPlace | null {
  if (isAtBottom(scroller.scrollTop, scroller.scrollHeight, scroller.clientHeight)) return null;
  const viewTop = scroller.getBoundingClientRect().top;
  const boxes: SeqBox[] = [];
  for (const el of scroller.querySelectorAll("[data-seq]")) {
    const seq = Number(el.dataset.seq);
    if (!Number.isFinite(seq)) continue;
    const rect = el.getBoundingClientRect();
    boxes.push({ seq, top: rect.top, bottom: rect.bottom });
  }
  return pickReadingPlace(boxes, viewTop);
}

/**
 * Restore a saved reading anchor inside a scroller. Returns false when the
 * target `[data-seq]` element is not currently rendered.
 */
export function applyReadingPlace(
  scroller: {
    scrollTop: number;
    getBoundingClientRect(): { top: number };
    querySelector(selector: string): { getBoundingClientRect(): { top: number } } | null;
  },
  place: ReadingPlace,
): boolean {
  const el = scroller.querySelector(`[data-seq="${place.seq}"]`);
  if (!el) return false;
  scroller.scrollTop = restoreScrollTop(
    scroller.scrollTop,
    el.getBoundingClientRect().top,
    scroller.getBoundingClientRect().top,
    place.gap,
  );
  return true;
}

/** The parts of an element the wheel check reads. */
export interface ScrollNode {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
  parentElement: ScrollNode | null;
}

/**
 * Whether an upward wheel that started on `target` is taken by a scrollable box
 * nested inside `scroller` (a box that can still scroll up), so the transcript
 * itself does not move and should keep following the newest output.
 */
export function nestedScrollTakesWheelUp<T extends ScrollNode>(target: T | null, scroller: T, overflowY: (node: T) => string): boolean {
  for (let node: ScrollNode | null = target; node && node !== scroller; node = node.parentElement) {
    if (node.scrollTop > 0 && node.scrollHeight > node.clientHeight && /^(auto|scroll|overlay)$/.test(overflowY(node as T))) return true;
  }
  return false;
}
