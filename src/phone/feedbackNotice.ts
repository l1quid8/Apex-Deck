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
