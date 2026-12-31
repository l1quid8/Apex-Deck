import type { Backend } from "./backend";
import type { Message, ParticipantConfig, RoomEvent, RoomOptions, RoomSnapshot, RoomState } from "./types";

export async function loadRoomState(backend: Backend, id: string, participants: ParticipantConfig[], options: RoomOptions, cwd: string): Promise<RoomState> {
  const unsupported = (error: unknown) => /unknown variant [`'"]?room_state|unknown command.*room_state|unsupported.*room_state/i.test(String(error));
  if (backend.roomState) {
    try { return { ...await backend.roomState(id), live: true }; }
    catch (error) {
      // Only a genuinely missing room can require creation. Authorization and
      // connection failures must reach the caller without attempting a write.
      if (!unsupported(error) && !/no group chat with id/i.test(String(error))) throw error;
      if (unsupported(error)) {
        const snapshot = await backend.roomCreate(id, participants, options, cwd);
        return { snapshot, active: [], approvals: [], live: false };
      }
    }
  }
  const snapshot = await backend.roomCreate(id, participants, options, cwd);
  if (backend.roomState) return { ...await backend.roomState(id), live: true };
  return { snapshot, active: [], approvals: [], live: false };
}

/** The machine deleted this room for good. It never opens that id again, so only a new id can start a thread. */
export const roomDeletedForGood = (error: unknown) => /this thread was permanently deleted/i.test(String(error));

export const WAITING_FOR_OWNER = "Waiting for Deck…";

/** Structured check for the attach-mode waiting state. The component keys its
 *  retry loop on this boolean, never on display text. */
export function isWaitingForOwner(error: unknown): boolean {
  return String(error).includes("Waiting for Deck");
}

/** Read-only room read for pop-out windows: subscribe and read, never create. A
 *  missing room means the owner hasn't opened it (yet), so the view waits for
 *  the owner instead of resurrecting the room itself. Reconnect and the
 *  attach retry loop retry. */
export async function loadRoomAttach(backend: Backend, id: string): Promise<RoomState> {
  if (!backend.roomState) throw new Error(WAITING_FOR_OWNER);
  try {
    return { ...await backend.roomState(id), live: true };
  } catch (error) {
    if (/no group chat with id/i.test(String(error))) throw new Error(WAITING_FOR_OWNER);
    throw error;
  }
}

/** Attach mode's retry loop: while the owner hasn't opened the room, try again after 2s, 4s,
 *  then every 8s, until a read succeeds (reset) or the view goes away (dispose). Each try is the
 *  caller's read-only refresh, so the loop never creates the room. */
export function createAttachRetry(retry: () => void, delays: readonly number[] = [2000, 4000, 8000]) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let misses = 0; let disposed = false;
  const stop = () => { if (timer) clearTimeout(timer); timer = null; };
  return {
    missed() {
      stop();
      if (disposed) return;
      timer = setTimeout(() => { timer = null; retry(); }, delays[Math.min(misses++, delays.length - 1)]);
    },
    reset() { stop(); misses = 0; },
    dispose() { disposed = true; stop(); },
  };
}

/** Old helpers have no event boundary: reread durable totals instead of adding replayed deltas. The room is already open. */
export async function loadRoomTotals(backend: Backend, id: string): Promise<Pick<RoomSnapshot, "usage" | "changes">> {
  const snapshot = await backend.roomCreate(id, [], { policy: "mention", max_bot_hops: 0, status_emojis: false }, "");
  return { usage: snapshot.usage ?? {}, changes: snapshot.changes ?? [] };
}

/** Cursorless helpers return full snapshots: allow one read, plus one pending reread for a burst. */
export function createRoomTotalsRefresh<T>({ load, apply, fail, latestOnly }: {
  load(): Promise<T>; apply(state: T): void; fail(error: unknown): void;
  /** Skip superseded reads when applying one could release queued work. */
  latestOnly?: boolean;
}) {
  let disposed = false; let dirty = false; let inFlight: Promise<void> | null = null;
  const drain = async () => {
    while (dirty && !disposed) {
      dirty = false;
      try { const state = await load(); if (!disposed && !(latestOnly && dirty)) apply(state); }
      catch (error) { if (!disposed) fail(error); }
    }
  };
  const refresh = (): Promise<void> => {
    if (disposed) return Promise.resolve();
    dirty = true;
    if (!inFlight) inFlight = drain().finally(() => {
      inFlight = null;
      if (dirty && !disposed) return refresh();
    });
    return inFlight;
  };
  return {
    refresh,
    dispose() { disposed = true; dirty = false; },
  };
}

export function createRoomRecovery<T, E = never>({ load, apply, fail, event, represented }: {
  load(): Promise<T>; apply(state: T): void; fail(error: unknown): void; event?(event: E): void;
  represented?(state: T, event: E): boolean;
}) {
  let generation = 0; let disposed = false; let loading = false; let complete = false; let buffered: E[] = [];
  return {
    pending: () => !complete,
    // Events may arrive after the listener is attached and before refresh starts.
    // Keep them until a successful snapshot establishes which ones it represents.
    capture(value: E): boolean { if (complete && !loading) return false; buffered.push(value); return true; },
    async refresh(): Promise<void> {
      const ticket = ++generation; loading = true; complete = false;
      try {
        const state = await load();
        if (disposed || ticket !== generation) return;
        apply(state); const events = buffered; buffered = []; loading = false;
        events.filter(e => !represented?.(state, e)).forEach(e => event?.(e)); complete = true;
      } catch (error) { if (!disposed && ticket === generation) { loading = false; buffered = []; fail(error); } }
    },
    dispose() { disposed = true; generation++; loading = false; buffered = []; },
  };
}

/** Checkpoint-aware snapshots cover streams and progress when those fields are present. */
export function representedRoomEvent(state: RoomState, event: RoomEvent): boolean {
  if (state.recovery_seq == null || event.recovery_seq == null || event.recovery_seq > state.recovery_seq) return false;
  switch (event.type) {
    case "message_added": case "usage": case "changed": case "allowed_changed": case "compacted": case "curations_changed":
    case "turn_started": case "participant_idle": case "approval_requested": case "approval_resolved": case "idle": case "stopped":
    case "question_requested": case "question_resolved": case "next_steps": case "plan_changed": case "plan_run": case "plan_runs_reset": case "participant_changed": case "participants_changed":
      return true;
    case "delta": return state.streams !== undefined || !state.active.includes(event.id);
    case "activity": return state.activity !== undefined || !state.active.includes(event.id);
    case "work_step": case "todo": return state.progress !== undefined;
    default: return false;
  }
}

type Numbered = Pick<Message, "seq"> & Partial<Pick<Message, "speaker" | "text">>;

/** Who said what, so a replayed message can be told from a different one. */
const fingerprint = (m: Numbered) =>
  m.speaker && m.text !== undefined ? `${m.speaker.kind === "bot" ? `bot:${m.speaker.id}` : "human"}\n${m.text}` : undefined;

/**
 * Whether `incoming` is a different message from `kept`, which already holds
 * its number. A repeat of the same message is not; neither is a bare number,
 * which cannot be compared.
 */
export function messageCollision(kept: Numbered, incoming: Numbered): boolean {
  const a = fingerprint(kept), b = fingerprint(incoming);
  return a !== undefined && b !== undefined && a !== b;
}

/**
 * Which message holds a number in a thread whose state updates are drawn
 * later. The thread as last drawn misses messages accepted since, so two
 * messages arriving before the next draw would not be compared; this also
 * remembers those. A newly drawn thread is the record again, which also
 * frees the numbers of a cleared or rewound thread.
 */
export function trackShownNumbers<T extends { messages: readonly Numbered[] }>() {
  let drawn: T | null = null;
  let since = new Map<number, Numbered>();
  return {
    /** The message already holding `message`'s number, or none, in which case `message` now holds it. */
    holder(shown: T, message: Numbered): Numbered | undefined {
      if (shown !== drawn) { drawn = shown; since = new Map(); }
      const kept = shown.messages.find(m => m.seq === message.seq) ?? since.get(message.seq);
      if (!kept) since.set(message.seq, message);
      return kept;
    },
  };
}

/** One console line for a dropped message that reused a number, the same on desktop and phone. */
export function logMessageCollision(thread: string) {
  return (seq: number, kept: Numbered, dropped: Numbered) =>
    console.warn(`[${thread}] dropped a message reusing number ${seq}`, { kept, dropped });
}

/**
 * Accepts each message number once. Saved and live messages overlap during
 * recovery, so a repeat of the same message is expected and dropped quietly.
 * A different message under a number already taken means the host numbered
 * it wrongly; it is still dropped, but `onCollision` hears about it.
 */
export function messageDedup(onCollision?: (seq: number, kept: Numbered, dropped: Numbered) => void) {
  const seen = new Map<number, Numbered>();
  let next = 0;
  const remember = (message: Numbered) => {
    seen.set(message.seq, message);
    next = Math.max(next, message.seq + 1);
  };
  return {
    nextSeq: () => next,
    restore(messages: readonly Numbered[]) { seen.clear(); next = 0; messages.forEach(remember); },
    accept(message: number | Numbered) {
      const m = typeof message === "number" ? { seq: message } : message;
      const kept = seen.get(m.seq);
      if (!kept) { remember(m); return true; }
      if (messageCollision(kept, m)) onCollision?.(m.seq, kept, m);
      return false;
    },
    truncate(from: number) {
      for (const seq of seen.keys()) if (seq >= from) seen.delete(seq);
      next = Math.min(next, from);
    },
  };
}

/** Message sequence is authoritative when snapshot and in-flight events overlap. */
export function containsMessage(snapshot: RoomSnapshot, seq: number): boolean { return snapshot.transcript.some(m => m.seq === seq); }
