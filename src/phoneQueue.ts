// A message sent from the phone while its bots are still working waits on the
// phone, as on the desktop, instead of landing in the thread mid-reply. The
// desktop's ParticipantQueues does the waiting; this keeps it in step with
// what the thread's machine reports and words each queued line.

import type { ParticipantMessage, ParticipantQueues } from "./turnQueue";
import type { RoomEvent, RoomSnapshot } from "./types";
export { queuedSticky } from "./turnQueue.ts";
import { splitTldr } from "./tldr.ts";

/** Keep a thread's queue in step with its machine: a bot that finishes lets what waits for it go. */
export function queueHears(queue: ParticipantQueues, event: RoomEvent) {
  switch (event.type) {
    case "turn_started": queue.started(event.id); break;
    case "participant_idle": queue.idle(event.id); break;
    // A failed reply holds what waits for that bot until the person resumes it, as on the desktop.
    case "failed": queue.error(event.id); break;
    // Room Idle cannot release newer reservations; recipient idle also covers pre-start cancellation.
    case "idle": queue.roomIdle(); break;
  }
}

// A thread can have both a list read and an open-thread load in flight when
// its first send creates a queue. Only request a fresh snapshot until one
// actually reaches that queue, including while it is still choosing recipients.
const reconciled = new WeakSet<ParticipantQueues>();
export function needsFirstQueueRead(queue: ParticipantQueues) {
  return !reconciled.has(queue);
}

/** Match the queue to who the machine says is working, after a reload or a reconnect. */
export function queueSync(
  queue: ParticipantQueues, active: readonly string[],
  unchanged: ReturnType<ParticipantQueues["activityGuard"]> = () => true,
  snapshot?: Pick<RoomSnapshot, "participantHolds" | "clientMessages">,
) {
  reconciled.add(queue);
  const syncActivity = () => {
    for (const id of active) if (queue.state[id] !== "working" && unchanged(id)) queue.started(id);
    // Reconcile all workers before the first idle can start another post.
    const finished = Object.keys(queue.state).filter(id =>
      queue.state[id] === "working" && !active.includes(id) && unchanged(id, snapshot?.clientMessages));
    if (finished.length) queue.syncIdle(finished);
  };
  if (snapshot) queue.syncHostHolds(snapshot.participantHolds?.participants ?? {}, syncActivity);
  else syncActivity();
}


export interface QueuedView {
  id: number;
  text: string;
  /** Who it is for: "Null", "Null and Jigga". */
  who: string;
  /** "Queued for Null", "Paused for Null and Jigga", "Waiting for Tyler's MacBook". */
  line: string;
  /** Some bot it is for is mid-reply, so it can be sent now by interrupting. */
  steerable: boolean;
  /** Held back by a Stop, a failed reply, or a dropped machine, so it needs Resume. */
  held: boolean;
  unconfirmed?: boolean;
}

const list = (names: string[]) => names.length <= 1 ? names[0] ?? "" : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;

/** How each queued message reads under the chat. */
export function queuedViews(
  items: readonly ParticipantMessage[], working: readonly string[], paused: readonly string[], lost: boolean,
  name: (id: string) => string, machine: string,
): QueuedView[] {
  return items.filter((item) => item.kind === "message").map((item) => {
    const who = list(item.to.map(name));
    const held = lost || !!item.held || item.to.some((id) => paused.includes(id));
    const unconfirmed = !!(item.failed && item.hostMessageId);
    return {
      id: item.id,
      unconfirmed,
      text: splitTldr(item.text).text,
      who,
      line: unconfirmed ? `Delivery to ${who} unconfirmed` : item.refused ?? (lost ? `Waiting for ${machine}` : held ? `Paused for ${who}` : `Queued for ${who}`),
      steerable: !lost && !item.held && item.to.some((id) => working.includes(id)),
      held,
    };
  });
}

/** Put a message that didn't go back in the box, ahead of anything typed since. */
export function giveBack<F>(
  now: { text: string; files: F[]; skills?: string[] },
  back: { text: string; files: F[]; skills?: string[] },
): { text: string; files: F[]; skills?: string[] } {
  const text = now.text.trim() ? `${back.text}\n${now.text}` : back.text;
  const files = [...back.files, ...now.files.filter((file) => !back.files.includes(file))];
  if (now.skills === undefined && back.skills === undefined) return { text, files };
  const merged = [...(back.skills ?? []), ...(now.skills ?? [])];
  return { text, files, skills: [...new Set(merged)] };
}
