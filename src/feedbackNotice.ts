/** Default lifetime for inline feedback alerts before they clear on their own. */
export const FEEDBACK_NOTICE_MS = 20_000;

export interface FeedbackNotice {
  id: number;
  text: string;
}

export const EMPTY_FEEDBACK_NOTICE: FeedbackNotice = { id: 0, text: "" };

/**
 * Record a new alert, or clear the text while keeping `id` monotonic so no two
 * alerts ever share an id and repeated identical text gets a fresh timer.
 */
export function nextFeedbackNotice(current: FeedbackNotice, text: string): FeedbackNotice {
  if (!text) return current.text ? { id: current.id, text: "" } : current;
  return { id: current.id + 1, text };
}

/** Clear only if the alert that started this timer is still the one showing. */
export function expireFeedbackNotice(current: FeedbackNotice, id: number): FeedbackNotice {
  return current.id === id && current.text ? { id: current.id, text: "" } : current;
}

export interface TimedNoticePayload {
  key: number;
  text: string;
  tone: "info" | "error";
  action?: { kind: string; id?: string; ids?: string[]; config?: { id: string } };
  source?: string;
  at?: number;
}

export interface TimedLowContextPayload {
  key: number;
  id: string;
  left: number;
  at?: number;
}

export type InlineNoticeEntryLike =
  | { kind: "notice"; notice: TimedNoticePayload }
  | { kind: "low"; low: TimedLowContextPayload }
  | { kind: string };

function noticeKeyOf(entry: InlineNoticeEntryLike): number | null {
  if (entry.kind === "notice" && "notice" in entry) return entry.notice.key;
  if (entry.kind === "low" && "low" in entry) return entry.low.key;
  return null;
}

function noticeTimeOf(entry: InlineNoticeEntryLike): number | null {
  if (entry.kind === "notice" && "notice" in entry && typeof entry.notice.at === "number") return entry.notice.at;
  if (entry.kind === "low" && "low" in entry && typeof entry.low.at === "number") return entry.low.at;
  return null;
}

function sameNoticeAction(
  a: TimedNoticePayload["action"],
  b: TimedNoticePayload["action"],
): boolean {
  if (!a && !b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  if (a.kind === "retry") return a.id === b.id;
  if (a.kind === "rejoin") return a.config?.id === b.config?.id;
  if (a.kind === "let") {
    const aIds = a.ids ?? [];
    const bIds = b.ids ?? [];
    return aIds.length === bIds.length && aIds.every((id, index) => id === bIds[index]);
  }
  return false;
}

/**
 * Append a desktop inline notice entry, replacing an identical active notice so
 * repeated alerts refresh their countdown instead of stacking duplicates.
 */
export function appendInlineNotice<T extends InlineNoticeEntryLike>(list: readonly T[], entry: T): T[] {
  if (entry.kind === "notice" && "notice" in entry) {
    const next = entry.notice;
    const filtered = list.filter((item) => {
      if (item.kind !== "notice" || !("notice" in item)) return true;
      const existing = item.notice;
      return !(
        existing.text === next.text
        && existing.tone === next.tone
        && existing.source === next.source
        && sameNoticeAction(existing.action, next.action)
      );
    });
    return [...filtered, entry];
  }
  if (entry.kind === "low" && "low" in entry) {
    const next = entry.low;
    const filtered = list.filter((item) => !(item.kind === "low" && "low" in item && item.low.id === next.id));
    return [...filtered, entry];
  }
  return [...list, entry];
}

/** Remove one desktop inline notice (or low-context alert) by its monotonic key. */
export function removeInlineNotice<T extends InlineNoticeEntryLike>(list: readonly T[], key: number): T[] {
  const next = list.filter((entry) => noticeKeyOf(entry) !== key);
  return next.length === list.length ? (list as T[]) : next;
}

/** Earliest-expiring timed inline notice in the thread, or null when none are active. */
export function earliestInlineNotice(list: readonly InlineNoticeEntryLike[]): { key: number; at: number } | null {
  let earliest: { key: number; at: number } | null = null;
  for (const entry of list) {
    const key = noticeKeyOf(entry);
    const at = noticeTimeOf(entry);
    if (key === null || at === null) continue;
    if (!earliest || at < earliest.at || (at === earliest.at && key < earliest.key)) {
      earliest = { key, at };
    }
  }
  return earliest;
}

/** Delay in milliseconds until the earliest active inline notice should clear. */
export function nextInlineNoticeExpiry(
  list: readonly InlineNoticeEntryLike[],
  now: number,
  timeoutMs = FEEDBACK_NOTICE_MS,
): { key: number; delay: number } | null {
  const earliest = earliestInlineNotice(list);
  if (!earliest) return null;
  return { key: earliest.key, delay: Math.max(0, earliest.at + timeoutMs - now) };
}

/**
 * Expire the notice whose timer fired (`targetKey`) along with any other inline
 * notices already past their lifetime at `now`.
 */
export function expireInlineNotices<T extends InlineNoticeEntryLike>(
  list: readonly T[],
  targetKey: number,
  now: number,
  timeoutMs = FEEDBACK_NOTICE_MS,
): T[] {
  const next = list.filter((entry) => {
    const key = noticeKeyOf(entry);
    if (key === null) return true;
    if (key === targetKey) return false;
    const at = noticeTimeOf(entry);
    return at === null || at + timeoutMs > now;
  });
  return next.length === list.length ? (list as T[]) : next;
}
