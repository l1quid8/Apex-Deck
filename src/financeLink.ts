import type { FinanceLinkCompleteReply } from "./types";

/**
 * Retry delays (ms) after the in-app bank sign-in sheet/window closes.
 * OAuth banks (notably Chase on iPhone) can lag slightly behind the redirect
 * before Plaid's `/link/token/get` populates `item_add_results`, or the phone's
 * relay socket may still be reconnecting after iOS resumes the app.
 */
export const IN_APP_COMPLETED_POLL_DELAYS_MS: readonly number[] = [0, 1000, 2000, 3000, 4000];

/**
 * Even when the user dismisses the iOS sheet (`cancelled`), an App-to-App OAuth
 * flow (like Chase jumping to the Chase app and finishing in Safari) may have
 * already completed on Plaid. Check briefly here while the Mac daemon keeps
 * watching the pending link token in the background.
 */
export const IN_APP_CANCELLED_POLL_DELAYS_MS: readonly number[] = [0, 1500];

/**
 * Total wall-clock budget (ms) across retries so a stalled 28s RPC timeout on Mac
 * Settings or iPhone never stacks 5×28s (~140s) of spinning UI before surfacing an error.
 */
export const IN_APP_POLL_MAX_TOTAL_MS = 25_000;

export const IN_APP_UNLINKED_NOTICE =
  "Bank sign-in closed before a bank was linked. If you just finished signing in, Apex Deck will keep checking in the background.";

export interface CompleteInAppBankLinkOptions {
  complete: (linkToken: string) => Promise<FinanceLinkCompleteReply>;
  linkToken: string;
  outcome: "completed" | "cancelled";
  delaysMs?: readonly number[];
  maxTotalMs?: number;
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
  shouldStop?: () => boolean;
}

export interface CompleteInAppBankLinkResult {
  reply: FinanceLinkCompleteReply | null;
  lastError: unknown;
}

const defaultSleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export async function completeInAppBankLink({
  complete,
  linkToken,
  outcome,
  delaysMs,
  maxTotalMs = IN_APP_POLL_MAX_TOTAL_MS,
  now = Date.now,
  sleep = defaultSleep,
  shouldStop,
}: CompleteInAppBankLinkOptions): Promise<CompleteInAppBankLinkResult> {
  const schedule =
    delaysMs && delaysMs.length > 0
      ? delaysMs
      : outcome === "completed"
        ? IN_APP_COMPLETED_POLL_DELAYS_MS
        : IN_APP_CANCELLED_POLL_DELAYS_MS;

  const startedAt = now();
  let lastReply: FinanceLinkCompleteReply | null = null;
  let lastError: unknown = null;

  for (let i = 0; i < schedule.length; i += 1) {
    const delay = schedule[i];
    if (shouldStop?.()) break;
    if (i > 0 && now() - startedAt + delay >= maxTotalMs) break;
    if (delay > 0) {
      await sleep(delay);
      if (shouldStop?.()) break;
      if (i > 0 && now() - startedAt >= maxTotalMs) break;
    }
    try {
      const reply = await complete(linkToken);
      lastReply = reply;
      lastError = null;
      if (reply.completed) {
        return { reply, lastError: null };
      }
    } catch (err) {
      lastError = err;
    }
  }

  return { reply: lastReply, lastError };
}
