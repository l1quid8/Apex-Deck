import type { LiveSessionExchangeArgs, LiveSessionExchangeResult } from "./liveClient.ts";

export type LiveExchangeArgs = Omit<LiveSessionExchangeArgs, "hostId">;
type LiveExchanger = { liveSession?(args: LiveExchangeArgs): Promise<LiveSessionExchangeResult> };

/** The Live WebRTC session is exchanged by the machine that owns the call's thread,
 * keeping OPENAI_API_KEY strictly server-side. */
export async function exchangeLiveForScope(
  find: (hostId: string, room: string) => LiveExchanger | undefined,
  { hostId, ...args }: LiveSessionExchangeArgs,
): Promise<LiveSessionExchangeResult> {
  const entry = find(hostId, args.room);
  if (!entry) throw new Error("The call thread is no longer open");
  if (!entry.liveSession) {
    throw new Error("GPT-Live-1.2 is not available for this thread – update Deck and ensure OPENAI_API_KEY is set.");
  }
  return entry.liveSession(args);
}
