// The one owner of the phone's "Waiting for you" labels. A connection only
// streams what happens from then on, so each machine is also asked what is
// pending. Replies and events can cross, so an event number settles which is
// newer. Approvals already covered by a newer read are never brought back.

import type { PhoneHost } from "../phoneBackend";
import type { RoomEvent, RoomState } from "../types";
import { machineThreadKey } from "./chatRoutes.ts";

/** A change to one thread's approvals. Only IDs are kept, never the action. */
type Change =
  | { type: "asked"; request: string; by: string; seq?: number }
  | { type: "answered"; request: string; seq?: number }
  | { type: "agent_done"; by: string; seq?: number }
  | { type: "all_done"; seq?: number };

/** Who asked, by request. */
type Pending = Map<string, string>;

const asPending = (cards: readonly { id: string; request: string }[]): Pending =>
  new Map(cards.map(card => [card.request, card.id]));

function applyChange(pending: Pending, change: Change) {
  if (change.type === "asked") pending.set(change.request, change.by);
  else if (change.type === "answered") pending.delete(change.request);
  else if (change.type === "all_done") pending.clear();
  else for (const [request, by] of pending) if (by === change.by) pending.delete(request);
}

/** `stopsClear`: a stopped or finished agent takes its approvals with it. */
function changeFrom(event: RoomEvent, stopsClear: boolean): Change | null {
  const seq = event.recovery_seq;
  switch (event.type) {
    case "approval_requested": return { type: "asked", request: event.request, by: event.id, seq };
    case "approval_resolved": return { type: "answered", request: event.request, seq };
    case "participant_idle": case "failed": return stopsClear ? { type: "agent_done", by: event.id, seq } : null;
    case "idle": case "stopped": return stopsClear ? { type: "all_done", seq } : null;
    default: return null;
  }
}

/** Seconds between tries while connected: 2, 4, 8, then every 30. */
const retryDelay = (failed: number) => (failed <= 3 ? 2 ** failed : 30) * 1000;

export function createApprovalTracker(publish: (key: string, requests: string[]) => void) {
  // Labels outlast a watcher, so a change to the paired machines blanks none.
  const machines = new Map<string, Map<string, Pending>>();

  function watch(host: PhoneHost) {
    const hostId = host.machine.id;
    const rooms = machines.get(hostId) ?? new Map<string, Pending>();
    machines.set(hostId, rooms);
    // For this connection only: the event number of the read each thread's
    // approvals came from. Older events and reads are already in it.
    const covered = new Map<string, number>();
    let live = true;
    let online = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // The reads in flight, each holding what changed since it was asked.
    let listing: { changes: [string, Change][]; opened: Set<string> } | undefined;
    let opening: { room: string; changes: Change[] } | undefined;

    const supported = () => host.supports("room_approvals_v1");
    const show = (room: string) => publish(machineThreadKey(hostId, room), [...rooms.get(room)?.keys() ?? []]);
    const newer = (change: Change, seq: number | undefined) => seq == null || change.seq == null || change.seq > seq;

    /** A read of one thread, replayed over with what changed meanwhile. */
    function replace(room: string, snapshot: Pending, seq: number | undefined, changes: readonly Change[]) {
      const before = covered.get(room);
      if (before != null && seq != null && seq < before) return false;
      for (const change of changes) if (newer(change, seq)) applyChange(snapshot, change);
      rooms.set(room, snapshot);
      // An older computer restarts these numbers when it reopens a thread.
      if (seq != null && supported()) covered.set(room, seq);
      show(room);
      return true;
    }

    function record(room: string, change: Change) {
      listing?.changes.push([room, change]);
      if (opening?.room === room) opening.changes.push(change);
      const seq = covered.get(room);
      if (!newer(change, seq)) return;
      let pending = rooms.get(room);
      if (!pending) {
        if (change.type !== "asked") return;
        rooms.set(room, pending = new Map());
      }
      const size = pending.size;
      applyChange(pending, change);
      if (change.type === "asked" || pending.size !== size) show(room);
    }

    async function list(failed = 0) {
      const ask = host.backend.roomApprovalsList;
      if (!ask || !supported()) return;
      const read = listing = { changes: [] as [string, Change][], opened: new Set<string>() };
      let found: Awaited<ReturnType<typeof ask>>;
      try {
        found = await ask();
      } catch {
        if (listing !== read) return;
        listing = undefined;
        // Keep the labels as they are until a read works.
        timer = setTimeout(() => void list(failed + 1), retryDelay(failed + 1));
        return;
      }
      if (listing !== read) return;
      listing = undefined;
      const changes = (room: string) => read.changes.filter(([at]) => at === room).map(([, change]) => change);
      for (const [room, { approvals, recovery_seq }] of Object.entries(found.rooms)) {
        replace(room, asPending(approvals), recovery_seq, changes(room));
      }
      // A thread the machine doesn't list isn't open there, so nothing is
      // pending in it, unless it was opened after the list was made.
      for (const room of new Set([...rooms.keys(), ...read.changes.map(([at]) => at)])) {
        if (Object.hasOwn(found.rooms, room) || read.opened.has(room)) continue;
        const pending: Pending = new Map();
        for (const change of changes(room)) applyChange(pending, change);
        covered.delete(room);
        rooms.set(room, pending);
        show(room);
      }
    }

    function update() {
      const connected = host.connection.get().status.kind === "connected";
      if (connected === online) return;
      online = connected;
      clearTimeout(timer);
      covered.clear();
      listing = undefined;
      opening = undefined;
      if (online) void list();
    }

    const unsubscribe = host.connection.subscribe(update);
    update();
    return {
      hear(room: string, event: RoomEvent) {
        const change = live && changeFrom(event, supported());
        if (change) record(room, change);
      },
      /** Call when a thread starts loading. Only one thread loads at a time.
       *  Apply its state, or cancel if it fails or the thread closes. */
      beginRoomRead(room: string) {
        const read = opening = { room, changes: [] as Change[] };
        return {
          apply({ approvals, recovery_seq }: Pick<RoomState, "approvals" | "recovery_seq">) {
            if (!live || opening !== read) return;
            opening = undefined;
            if (replace(room, asPending(approvals), recovery_seq, read.changes)) listing?.opened.add(room);
          },
          cancel() { if (opening === read) opening = undefined; },
        };
      },
      /** The machine took this phone's answer. */
      answered(room: string, request: string) {
        if (live) record(room, { type: "answered", request });
      },
      stop() {
        live = false;
        online = false;
        clearTimeout(timer);
        listing = undefined;
        opening = undefined;
        unsubscribe();
      },
    };
  }

  return { watch };
}
