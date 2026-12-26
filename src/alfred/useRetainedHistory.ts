import { useLayoutEffect, useRef, useState, type RefObject } from 'react';

const PAGE = 50;
export const RETAINED_MESSAGES = 500;

type Entry = { message: { id: string; at: number }; approvalId?: string };
export type HistoryCursor = { scope: string; id: string; at: number };
type Position = { chat: number | null; history?: HistoryCursor };

function readingPosition(list: HTMLElement) {
  const groups = list.getElementsByClassName('assistant-entry-group');
  const article = (index: number) => groups[index]?.querySelector('article');
  const top = list.getBoundingClientRect().top;
  let low = 0, high = groups.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if ((article(mid)?.getBoundingClientRect().bottom ?? 0) <= top) low = mid + 1;
    else high = mid;
  }
  return [article(low), article(low + 1)].flatMap(row => row ? [{ row, offset: row.getBoundingClientRect().top - top }] : []);
}

export function useRetainedHistory<T extends Entry>(
  entries: T[], scope: string | null | undefined, focus: { id: string; nonce: number } | null,
  list: RefObject<HTMLDivElement | null>, pinned: { current: boolean }, saved: Position
) {
  const [cursor, setCursor] = useState<HistoryCursor | undefined>(saved.chat != null ? saved.history : undefined);
  const [handled, setHandled] = useState<number | undefined>(undefined);
  const reveal = focus && focus.nonce !== handled ? focus : null;
  const previousScope = useRef(saved.history?.scope ?? scope);
  const anchors = useRef<ReturnType<typeof readingPosition>>([]);
  const active = scope && cursor?.scope === scope ? cursor : undefined;
  let start = scope ? Math.max(0, entries.length - PAGE) : 0;
  if (active && start) {
    const index = entries.findIndex(e => e.message.id === active.id);
    const earliest = index >= 0 ? index : entries.findIndex(e => e.message.at >= active.at);
    if (earliest >= 0) start = Math.min(start, earliest);
  }
  if (start) {
    const required = entries.findIndex(e => e.approvalId || e.message.id === reveal?.id);
    if (required >= 0) start = Math.min(start, required);
  }
  const shown = start ? entries.slice(start) : entries;
  const save = (next?: HistoryCursor) => {
    saved.history = next;
    setCursor(next);
  };
  const remember = (index: number) => {
    const message = entries[index]?.message;
    if (scope && message && active?.id !== message.id) save({ scope, id: message.id, at: message.at });
  };

  useLayoutEffect(() => {
    if (scope === undefined) {
      anchors.current = [];
      return;
    }
    if (previousScope.current !== scope) {
      previousScope.current = scope;
      anchors.current = [];
      pinned.current = true;
      saved.chat = null;
      save();
    }
    if (reveal) {
      setHandled(reveal.nonce);
      anchors.current = [];
      pinned.current = false;
      remember(start);
      return;
    }
    const el = list.current;
    if (!el || pinned.current || !anchors.current.length) return;
    const anchor = anchors.current.find(({ row }) => el.contains(row));
    if (anchor) {
      el.scrollTop += anchor.row.getBoundingClientRect().top - el.getBoundingClientRect().top - anchor.offset;
      saved.chat = el.scrollTop;
    } else anchors.current = [];
  }, [scope, shown[0]?.message.id, entries.length, entries.at(-1)?.message.id, reveal?.nonce, cursor]);

  const earlier = Math.min(PAGE, start);
  const loadEarlier = () => {
    if (!earlier) return;
    if (list.current) anchors.current = readingPosition(list.current);
    pinned.current = false;
    remember(start - earlier);
  };
  const onScroll = () => {
    if (!scope || !list.current) return;
    if (pinned.current) {
      anchors.current = [];
      if (active && !reveal) save();
    } else {
      anchors.current = readingPosition(list.current);
      if (!active) remember(start);
    }
  };
  return { shown, earlier, hasPages: entries.length > PAGE, loadEarlier, onScroll };
}
