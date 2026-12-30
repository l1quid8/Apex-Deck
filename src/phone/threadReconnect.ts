import type { PhoneHost } from "../phoneBackend";
import type { RoomEvent, RoomState } from "../types";
import type { ParticipantQueues } from "../turnQueue";
import { busyAfter } from "../phoneWorking.ts";
import { needsFirstQueueRead, queueSync } from "../phoneQueue.ts";
import { roomDeletedForGood } from "../roomRecovery.ts";
import { machineThreadKey } from "./chatRoutes.ts";

/** A connection change on another machine must never cancel this one's room reads. */
export function watchThreadReconnect(
  host: PhoneHost,
  rooms: (hostId: string) => string[],
  queues: ReadonlyMap<string, ParticipantQueues>,
  publish: (key: string, active: readonly string[]) => void,
) {
  const hostId = host.machine.id;
  let online = false;
  const pending = new Map<string, {
    events: Map<string | null, RoomEvent>;
    queue?: ParticipantQueues;
    holdsChanged: boolean;
  }>();

  async function refresh(id: string, retry?: { active?: readonly string[]; guard?: ReturnType<ParticipantQueues["activityGuard"]> }) {
    if (!host.backend.roomState) return;
    const key = machineThreadKey(hostId, id);
    const queue = queues.get(key);
    const unchanged = retry?.guard ?? queue?.activityGuard("reconnected");
    const read = { events: new Map<string | null, RoomEvent>(), queue, holdsChanged: false };
    pending.set(id, read);
    let state: RoomState;
    try {
      state = await host.backend.roomState(id);
    } catch (error) {
      if (pending.get(id) !== read) return;
      pending.delete(id);
      // A failed read cannot authorize releasing queued messages.
      const message = error instanceof Error ? error.message : String(error);
      if (read.events.size) return;
      if (message === `no group chat with id ${id}` || roomDeletedForGood(error)) publish(key, []);
      else if (retry?.active) publish(key, retry.active);
      return;
    }
    if (pending.get(id) !== read) return;
    pending.delete(id);
    const current = queues.get(key);
    const sameQueue = queue && current === queue;
    let active: readonly string[] = state.active;
    for (const event of read.events.values()) {
      if (state.recovery_seq != null && event.recovery_seq != null && event.recovery_seq <= state.recovery_seq) continue;
      active = busyAfter(active, event);
    }
    if ((!queue && current && needsFirstQueueRead(current)) || (sameQueue && read.holdsChanged)) {
      // Retain the row if the retry fails. Keep the original queue guard too:
      // a live idle during the first read may already have released a post.
      void refresh(id, { active, guard: sameQueue ? unchanged : current?.activityGuard() });
      return;
    }
    publish(key, active);
    if (sameQueue) {
      // A reply can clear the row before the worker is idle. Live queue events
      // already reached queueHears, so apply only untouched snapshot lanes.
      queueSync(queue, state.active, unchanged, state.snapshot);
      if (read.events.get(null)?.type === "idle") checkReceipts(id);
    }
  }

  // The worker's idle can be missed offline while its batch still has a
  // running receipt. The host emits room idle after saving the final receipt.
  // Check that exact post again without releasing unrelated reservations.
  function checkReceipts(id: string) {
    const queue = queues.get(machineThreadKey(hostId, id));
    if (online && queue?.awaitingHostStart) void refresh(id, { guard: queue.activityGuard("receipts") });
  }

  function update() {
    const connected = host.connection.get().status.kind === "connected";
    if (connected === online) return;
    online = connected;
    pending.clear();
    if (online) for (const id of new Set(rooms(hostId))) void refresh(id);
  }

  const stop = host.connection.subscribe(update);
  update();
  return {
    // Retain at most the last transition per bot while waiting, even during a long stream.
    hear(id: string, event: RoomEvent) {
      const read = pending.get(id);
      if (!read) {
        if (event.type === "idle") checkReceipts(id);
        return;
      }
      const { events } = read;
      switch (event.type) {
        case "idle": case "stopped":
          events.clear();
          events.set(null, event);
          break;
        case "message_added":
          if (event.message.speaker.kind === "bot") events.set(event.message.speaker.id, event);
          break;
        case "turn_started": case "activity": case "delta": case "participant_idle":
        case "passed": case "failed": case "compacted":
          events.set(event.id, event);
          break;
        case "state_changed":
          if (read.queue) read.holdsChanged = true;
          break;
      }
    },
    dispose() { stop(); online = false; pending.clear(); },
  };
}
