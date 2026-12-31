/** Serializes a room's turns; queued context never overlaps an active turn. */
import type { RoomSnapshot, TurnPolicy } from "./types";
import { hasMention } from "./recipients.ts";
import type { Mentionable } from "./slug.ts";
/** "turn" runs bots on the transcript as it is and posts no text (see ParticipantQueues.turn). */
export type TurnKind =
  "message" | "compact" | "curate" | "curate_undo" | "turn";
/** Context changes wait for the whole room and block every later turn. */
export function wholeRoom(kind: TurnKind): boolean {
  return kind === "compact" || kind === "curate" || kind === "curate_undo";
}
/** `hops` is set on "turn" items only: the cap on bot-to-bot rounds, null for the room's own. */
export interface QueuedMessage {
  id: number;
  text: string;
  kind: TurnKind;
  hops?: number | null;
  voice?: { requestId: string; canceled?: () => boolean };
}
export class TurnQueue {
  items: QueuedMessage[] = [];
  active = false;
  paused = false;
  private serial = 0;
  private post: (text: string, kind: TurnKind) => Promise<void>;
  private stop: () => Promise<void>;
  private changed: (items: QueuedMessage[]) => void;
  /** `unsent` is a message that never left and isn't kept here: the caller holds what it needs to give it back. */
  private failed: (error: unknown, unsent?: ParticipantMessage) => void;
  constructor(
    post: (text: string, kind: TurnKind) => Promise<void>,
    stop: () => Promise<void>,
    changed: (items: QueuedMessage[]) => void,
    failed: (error: unknown) => void = () => {},
  ) {
    this.post = post;
    this.stop = stop;
    this.changed = changed;
    this.failed = failed;
  }
  send(text: string, kind: TurnKind = "message"): number {
    const id = ++this.serial;
    this.items.push({ id, text, kind });
    this.publish();
    void this.drain();
    return id;
  }
  edit(id: number, text: string, kind: TurnKind = "message") {
    this.items = this.items.map((item) =>
      item.id === id ? { ...item, text, kind } : item,
    );
    this.publish();
  }
  remove(id: number) {
    this.items = this.items.filter((item) => item.id !== id);
    this.publish();
  }
  resume() {
    this.paused = false;
    void this.drain();
  }
  async steer(text: string) {
    // Reserve priority before stopping: stop may finish the current post.
    this.paused = true;
    this.items.unshift({ id: ++this.serial, text, kind: "message" });
    this.publish();
    try {
      if (this.active) await this.stop();
    } catch (error) {
      this.failed(error);
      return;
    }
    this.resume();
  }
  async halt() {
    this.paused = true;
    if (this.active) await this.stop();
  }
  private publish() {
    this.changed([...this.items]);
  }
  private async drain() {
    if (this.active || this.paused) return;
    this.active = true;
    try {
      while (this.items.length && !this.paused) {
        const item = this.items.shift()!;
        this.publish();
        try {
          await this.post(item.text, item.kind);
        } catch (error) {
          this.paused = true;
          this.failed(error);
        }
      }
    } finally {
      this.active = false;
    }
  }
}

export interface WireParts {
  /** Local admission evidence when an image was sent after an unknown-support notice. */
  imageWarning?: string;
  typed: string;
  paths: string[];
  tldr: boolean;
}
export interface ItemMeta {
  routing: string;
  parts: WireParts;
  servers: string[];
  skills?: string[];
}
export interface ParticipantMessage extends QueuedMessage {
  to: string[];
  pinned?: boolean;
  resumedRecipients?: true;
  hostMessageId?: string;
  hostWireText?: string;
  hostOptions?: { keepDefault?: boolean; interactiveAnswers?: boolean; skills?: string[] };
  /** Set when a job was over as this was sent: how many attempts it had. The message may start it again. */
  reopenAfter?: number;
  /** Queued in a job's thread when the job was stopped. It waits for Resume; what is sent later passes it. */
  held?: true;
  failed?: boolean;
  oneOff?: true;
  routing?: string;
  parts?: WireParts;
  servers?: string[];
  skills?: string[];
  refused?: string;
  failure?: string;
  unmade?: Admission;
}
export type ItemState =
  | "preparing"
  | "waiting"
  | "posting"
  | "failed"
  | "posted"
  | "removed"
  | "closed"
  | "unknown";
export interface Admission {
  kind: TurnKind;
  routing: string;
  servers?: string[];
  skills?: string[];
  to: string[] | null;
  label: string;
  keep: boolean;
  prepare(to: string[]): Promise<{ text: string; parts?: WireParts }>;
}
export class QueueClosed extends Error {
  constructor() {
    super("This thread's queue is closed.");
    this.name = "QueueClosed";
  }
}
export class Unsent extends Error {
  constructor(reason: string) {
    super(reason);
    this.name = "Unsent";
  }
}
export type QueueHold = "connection" | "stopped" | "failed" | "behind";
interface Making {
  a: Admission;
  item: ParticipantMessage;
  entered: boolean;
  canceled?: unknown;
  cancel?: (error: unknown) => void;
  running: boolean;
  generation?: number;
}
interface HostWorkDelivery {
  enabled(): boolean;
  shouldRetain?(error: unknown): boolean;
  /** `recipients`: who the host gave the message to, which can be a new copy instead of the lane's agent. */
  post(item: ParticipantMessage, messageId: string): Promise<{ state: string; recipients?: string[] }>;
  /** Whether the item only asks for a new copy of its lane's agent ("@thadious-2 …" without "@thadious"). The host starts the copy, so it needn't wait for the original. */
  newCopyOnly?(item: ParticipantMessage): boolean;
}

type DispatchState = "posting" | "transfer" | { awaitingStart: true; messageId?: string; disconnected?: boolean };

/** A recipient FIFO, shared by thread composers, slices, phone and voice. */
export class ParticipantQueues {
  readonly instance = globalThis.crypto.randomUUID();
  connectionPaused = false;
  items: ParticipantMessage[] = [];
  state: Record<string, "idle" | "working"> = {};
  paused = new Set<string>();
  private halted = new Set<string>();
  private activityRevision = new Map<string, number>();
  private dispatch = new Map<string, DispatchState>();
  private hostHolds = new Map<string, string | symbol>();
  private retiredPause = new Map<string, string>();
  private hostDelivery?: HostWorkDelivery;
  private participantHolds = new Set<string>();
  /** In a job's own thread: how many attempts it had if it is over and can start again, else null.
   * Undefined in any other thread. A job's workers run as one attempt, so a message waits for them all. */
  job: () => number | null | undefined = () => undefined;
  /** How many attempts the job in this thread has had. */
  attempts: () => number = () => 0;
  /** The attempt Stop was last pressed on from here. The thread shows its job as over only a moment later. */
  private stoppedAttempt = 0;
  /** What `job()` says, as a message written now means it: after Stop, it starts the job again. */
  written(): number | null | undefined {
    const said = this.job();
    return said === null && this.stoppedAttempt && this.stoppedAttempt === this.attempts() ? this.stoppedAttempt : said;
  }
  /** Steer in a job's own thread: ends every worker's turn for the next message, without cancelling the job. */
  interrupt?: () => Promise<void>;
  /** How many times the job in this thread was stopped from here. */
  private jobStops = 0;
  private serial = 0;
  private accepting: Promise<unknown> = Promise.resolve();
  private draining = false;
  private rerun = false;
  private closed = false;
  private availabilityEpoch = 0;
  private states = new Map<number, { state: ItemState; error?: unknown }>();
  private listeners = new Map<
    number,
    Set<(state: ItemState, error?: unknown) => void>
  >();
  private terminal: number[] = [];
  private making = new Map<number, Making>();
  private suspensions = new Map<symbol, string>();
  private targets: (text: string) => Promise<string[]>;
  private post: (
    text: string,
    to: string[],
    kind: TurnKind,
    hops?: number | null,
    voice?: { requestId: string; canceled?: () => boolean },
    oneOff?: true,
    parts?: WireParts,
    skills?: string[],
    reopenAfter?: number,
  ) => Promise<void>;
  private stop: (id?: string) => Promise<void>;
  private changed: (items: ParticipantMessage[]) => void;
  private failed: (error: unknown, unsent?: ParticipantMessage) => void;
  private available: () => boolean;
  private retainFailed: boolean;
  private ask: ((text: string) => Promise<string[]>) | null;
  private check:
    ((to: string[], item: ParticipantMessage) => string | null) | null;
  constructor(
    targets: (text: string) => Promise<string[]>,
    post: (
      text: string,
      to: string[],
      kind: TurnKind,
      hops?: number | null,
      voice?: { requestId: string; canceled?: () => boolean },
      oneOff?: true,
      parts?: WireParts,
      skills?: string[],
      reopenAfter?: number,
    ) => Promise<void>,
    stop: (id?: string) => Promise<void>,
    changed: (items: ParticipantMessage[]) => void,
    failed: (error: unknown, unsent?: ParticipantMessage) => void = () => {},
    available: () => boolean = () => true,
    retainFailed = true,
    ask: ((text: string) => Promise<string[]>) | null = null,
    check:
      ((to: string[], item: ParticipantMessage) => string | null) | null = null,
    hostDelivery?: HostWorkDelivery,
  ) {
    this.hostDelivery = hostDelivery;
    this.targets = targets;
    this.post = post;
    this.stop = stop;
    this.changed = changed;
    this.failed = failed;
    this.available = available;
    this.retainFailed = retainFailed;
    this.ask = ask;
    this.check = check;
  }
  private setState(id: number, state: ItemState, error?: unknown) {
    const previous = this.states.get(id)?.state;
    this.states.set(id, { state, error });
    this.listeners.get(id)?.forEach((cb) => cb(state, error));
    if (
      ["posted", "removed", "closed", "unknown"].includes(state) &&
      previous !== state
    ) {
      this.terminal.push(id);
      while (this.terminal.length > 1000) {
        const old = this.terminal.shift()!;
        if (
          ["posted", "removed", "closed", "unknown"].includes(this.status(old))
        )
          this.states.delete(old);
      }
    }
  }
  status(id: number): ItemState {
    return this.states.get(id)?.state ?? "unknown";
  }
  watch(
    id: number,
    cb: (state: ItemState, error?: unknown) => void,
  ): () => void {
    const callbacks = this.listeners.get(id) ?? new Set();
    callbacks.add(cb);
    this.listeners.set(id, callbacks);
    const s = this.states.get(id);
    cb(s?.state ?? "unknown", s?.error);
    return () => {
      callbacks.delete(cb);
      if (!callbacks.size) this.listeners.delete(id);
    };
  }
  unsent(): number {
    return [...this.states.values()].filter((s) =>
      ["preparing", "waiting", "posting", "failed"].includes(s.state),
    ).length;
  }
  private get suspended() {
    return this.suspensions.values().next().value as string | undefined;
  }
  private requireAvailable(epoch = this.availabilityEpoch) {
    if (this.closed) throw new QueueClosed();
    if (this.suspended) throw new Unsent(this.suspended);
    if (!this.available() || epoch !== this.availabilityEpoch)
      throw new Error("Not connected to the host; nothing was queued.");
  }
  suspend(reason: string): () => void {
    const token = Symbol();
    this.suspensions.set(token, reason);
    for (const m of this.making.values())
      this.cancelMaking(m, new Unsent(reason));
    return () => {
      if (this.suspensions.delete(token)) void this.drain();
    };
  }
  close() {
    if (this.closed) return;
    this.closed = true;
    for (const [id, s] of this.states) {
      if (s.state === "posting") continue;
      if (
        s.state === "failed" &&
        !this.items.find((i) => i.id === id)?.unmade &&
        !this.items.find((i) => i.id === id)?.refused
      )
        this.setState(id, "unknown");
      else if (["preparing", "waiting", "failed"].includes(s.state))
        this.setState(id, "closed");
    }
    for (const m of this.making.values())
      this.cancelMaking(m, new QueueClosed());
    this.items = [];
  }
  availabilityChanged() {
    if (this.closed) return;
    if (!this.available()) {
      this.availabilityEpoch++;
      // The whole turn can happen offline. The next open-thread read must
      // recover it even when the list has no busy row or queued work to read.
      for (const [id, state] of this.dispatch) {
        if (typeof state === "object") this.dispatch.set(id, { ...state, disconnected: true });
      }
      if (this.items.length || this.active) this.connectionPaused = true;
      this.publish();
      return;
    }
    if (this.connectionPaused) {
      this.connectionPaused = false;
      this.publish();
      void this.drain();
    }
  }
  holdOf(item: ParticipantMessage): QueueHold | null {
    if (this.connectionPaused) return "connection";
    for (const prior of this.items) {
      if (prior.id === item.id) break;
      if (prior.held) continue;
      if (
        (prior.unmade || prior.refused) &&
        (!prior.to.length ||
          wholeRoom(prior.kind) ||
          prior.to.some((id) => item.to.includes(id)))
      )
        return "behind";
    }
    if (item.held || this.heldTypedMessage(item)) return "stopped";
    const held = item.to.filter((id) => this.paused.has(id));
    return !held.length
      ? null
      : held.some((id) => this.halted.has(id))
        ? "stopped"
        : "failed";
  }
  get active() {
    return Object.values(this.state).includes("working");
  }
  /** `reopenAfter` is what `written()` said when the person pressed Send, for a caller with work to do
   * before it gets here. By then the job may have been stopped, which the message must not undo. */
  send(
    text: string,
    kind: TurnKind = "message",
    meta?: ItemMeta,
    reopenAfter?: number | null,
  ): Promise<number> {
    return this.enqueue(text, kind, undefined, undefined, meta, undefined, reopenAfter);
  }
  sendTo(
    text: string,
    to: string[],
    voice?: { requestId: string; canceled?: () => boolean },
    hostOptions?: ParticipantMessage["hostOptions"],
  ): Promise<number> {
    return this.enqueue(text, "message", to, voice, undefined, hostOptions);
  }
  private enqueue(
    text: string,
    kind: TurnKind,
    to?: string[],
    voice?: { requestId: string; canceled?: () => boolean },
    meta?: ItemMeta,
    hostOptions?: ParticipantMessage["hostOptions"],
    written: number | null | undefined = this.written(),
  ): Promise<number> {
    const id = ++this.serial;
    const refusedAtCall = this.suspended;
    // Read as it is sent: one that waits past a later cancel must not undo it.
    const reopenAfter = written ?? undefined;
    const jobStops = this.jobStops;
    this.setState(id, this.closed ? "closed" : "preparing");
    const accepted = this.accepting
      .then(async () => {
        if (refusedAtCall) throw new Unsent(refusedAtCall);
        this.requireAvailable();
        const epoch = this.availabilityEpoch;
        const ids = to ?? (await this.targets(meta?.routing ?? text));
        this.requireAvailable(epoch);
        const refusal = this.multiHoldRefusal(kind, ids);
        if (refusal) throw new Unsent(refusal);
        if (voice?.canceled?.())
          throw new Error("Voice turn canceled before dispatch");
        for (const target of ids)
          if (
            this.paused.has(target) &&
            !this.items.some((i) => !i.held && i.to.includes(target))
          ) {
            this.paused.delete(target);
            this.halted.delete(target);
          }
        this.items.push({
          id,
          text,
          kind,
          to: [...ids],
          ...(to ? { pinned: true } : {}),
          ...(voice ? { voice } : {}),
          ...(hostOptions ? { hostOptions } : {}),
          ...(reopenAfter ? { reopenAfter } : {}),
          ...(jobStops !== this.jobStops ? { held: true as const } : {}),
          ...meta,
        });
        this.setState(id, "waiting");
        this.publish();
        await this.drain();
        return id;
      })
      .catch((error) => {
        if (this.status(id) === "preparing")
          this.setState(id, this.closed ? "closed" : "removed", error);
        throw error;
      });
    this.accepting = accepted.catch(() => {});
    return accepted;
  }
  sendOnce(text: string, to: string[], meta?: ItemMeta): Promise<number> {
    return this.admit({
      kind: "message",
      routing: meta?.routing ?? text,
      servers: meta?.servers,
      skills: meta?.skills,
      to,
      label: meta?.parts.typed ?? text,
      keep: false,
      prepare: async () => ({ text, parts: meta?.parts }),
    }).done;
  }
  admit(a: Admission): { id: number; done: Promise<number> } {
    const id = ++this.serial;
    const reopenAfter = this.written() ?? undefined;
    const item: ParticipantMessage = {
      id,
      text: a.label,
      kind: a.kind,
      to: a.to ? [...a.to] : [],
      routing: a.routing,
      servers: a.servers,
      ...(a.skills?.length ? { skills: [...a.skills] } : {}),
      unmade: a,
      ...(a.to ? { pinned: true, oneOff: true as const } : {}),
      ...(reopenAfter ? { reopenAfter } : {}),
    };
    const m: Making = { a, item, entered: false, running: false };
    this.making.set(id, m);
    this.setState(id, this.closed ? "closed" : "preparing");
    if (this.closed) {
      this.making.delete(id);
      return { id, done: Promise.reject(new QueueClosed()) };
    }
    if (this.suspended) this.cancelMaking(m, new Unsent(this.suspended));
    let drain: Promise<void> = Promise.resolve();
    const accepted = this.accepting.then(async () => {
      m.entered = true;
      if (this.closed) throw new QueueClosed();
      if (this.status(id) === "removed") {
        if (this.making.has(id) && m.canceled) {
          this.making.delete(id);
          throw m.canceled;
        }
        return;
      }
      try {
        await this.make(m);
        this.requireAvailable();
      } catch (error) {
        if (this.closed) {
          this.setState(id, "closed", error);
          throw error;
        }
        if (this.status(id) === "removed") return;
        if (a.keep) {
          item.failed = true;
          item.unmade = a;
          item.failure = String(error).replace(/^Error: /, "");
          this.items.push(item);
          this.setState(id, "failed", error);
          this.publish();
        } else {
          this.setState(id, "removed", error);
          this.making.delete(id);
        }
        throw error;
      }
      if (this.closed) throw new QueueClosed();
      if (this.status(id) === "removed") return;
      delete item.unmade;
      this.making.delete(id);
      for (const target of item.to)
        if (
          this.paused.has(target) &&
          !this.items.some((i) => !i.held && i.to.includes(target))
        ) {
          this.paused.delete(target);
          this.halted.delete(target);
        }
      this.items.push(item);
      this.setState(id, "waiting");
      this.publish();
      drain = this.drain();
    });
    this.accepting = accepted.catch(() => {});
    return {
      id,
      done: accepted.then(async () => {
        await drain;
        return id;
      }),
    };
  }
  private cancelMaking(m: Making, error: unknown) {
    if (
      this.status(m.item.id) !== "preparing" &&
      !(error instanceof QueueClosed && m.running)
    )
      return;
    m.canceled = error;
    m.generation = (m.generation ?? 0) + 1;
    this.setState(
      m.item.id,
      error instanceof QueueClosed ? "closed" : m.a.keep ? "failed" : "removed",
      error,
    );
    m.cancel?.(error);
  }
  private async make(m: Making) {
    if (m.canceled) throw m.canceled;
    m.running = true;
    const generation = (m.generation = (m.generation ?? 0) + 1);
    const live = () => {
      if (m.generation !== generation)
        throw new Unsent("Preparation superseded");
      if (m.canceled) throw m.canceled;
    };
    try {
      await Promise.race([
        (async () => {
          this.requireAvailable();
          const epoch = this.availabilityEpoch;
          const to = m.a.to ?? (await this.targets(m.a.routing));
          live();
          this.requireAvailable(epoch);
          m.item.to = [...to];
          const refusal = this.multiHoldRefusal(m.a.kind, to);
          if (refusal) throw new Unsent(refusal);
          if (to.some(id => this.hostHolds.has(id))) m.item.resumedRecipients = true;
          const result = await m.a.prepare(to);
          live();
          this.requireAvailable(epoch);
          m.item.text = result.text;
          m.item.parts = result.parts;
        })(),
        new Promise<never>((_, reject) => (m.cancel = reject)),
      ]);
    } finally {
      m.running = false;
      m.cancel = undefined;
    }
  }
  giveUp(id: number) {
    if (this.closed) return;
    const m = this.making.get(id);
    if (m) this.cancelMaking(m, new Unsent("Stopped waiting"));
  }
  /** A read begun while a post is in flight can predate its arrival at the
   * machine, even if the receipt reaches us before the read completes. */
  activityGuard(connection: "continuous" | "reconnected" | "receipts" = "continuous") {
    const revisions = new Map(this.activityRevision);
    const dispatch = new Map(this.dispatch);
    return (id: string, messages?: RoomSnapshot["clientMessages"]) => {
      if (revisions.get(id) !== this.activityRevision.get(id)) return false;
      const post = dispatch.get(id);
      if (post === "posting") return false;
      // The host accepts a post before preparing the worker. An empty active
      // list in that window is not an idle, even across a disconnect.
      if (typeof post === "object" && post.messageId) {
        const record = messages?.[post.messageId];
        if (record) return record.state === "done" || record.state === "interrupted";
      }
      if (connection === "receipts") return false;
      return typeof post !== "object" || connection === "reconnected" || !!post.disconnected;
    };
  }

  get awaitingHostStart() {
    for (const post of this.dispatch.values()) if (typeof post === "object" && post.messageId) return true;
    return false;
  }

  private setActivity(id: string, state: "working" | "idle", dispatch?: DispatchState) {
    if (dispatch) this.dispatch.set(id, dispatch);
    else this.dispatch.delete(id);
    this.activityRevision.set(id, (this.activityRevision.get(id) ?? 0) + 1);
    this.state[id] = state;
  }

  started(id: string) {
    if (this.closed) return;
    this.setActivity(id, "working");
    if (!this.halted.has(id)) this.paused.delete(id);
    this.publish();
  }
  idle(id: string) {
    if (this.closed) return;
    this.setActivity(id, "idle");
    this.roomIdle();
  }
  syncIdle(ids: string[]) {
    if (this.closed || !ids.length) return;
    for (const id of ids) {
      // A transfer never reserved this worker. Its eventual running receipt
      // can supersede snapshot idle, but never a live participant_idle.
      this.setActivity(id, "idle", this.dispatch.get(id) === "transfer" ? "transfer" : undefined);
    }
    this.roomIdle();
  }
  roomIdle() {
    if (this.closed) return;
    this.publish();
    void this.drain();
  }
  retry(id: number) {
    if (this.closed || this.suspended || !this.available()) return;
    const m = this.making.get(id);
    if (m && !m.entered && this.status(id) === "failed") {
      m.canceled = undefined;
      this.setState(id, "preparing");
      return;
    }
    const item = this.items.find((i) => i.id === id);
    if (!item?.failed) return;
    // Sending it again now is a new decision about the job as it is now.
    this.decideAgain(item);
    if (item.unmade) {
      if (m?.running) return;
      const remake = m ?? {
        a: item.unmade,
        item,
        entered: true,
        running: false,
      };
      remake.canceled = undefined;
      this.making.set(id, remake);
      this.setState(id, "preparing");
      void this.make(remake).then(
        () => {
          if (this.closed || this.status(id) === "removed") return;
          delete item.unmade;
          item.failed = false;
          this.making.delete(id);
          this.setState(id, "waiting");
          this.publish();
          void this.drain();
        },
        (error) => {
          if (this.closed || this.status(id) === "removed") return;
          item.failed = true;
          item.failure = String(error).replace(/^Error: /, "");
          this.setState(id, "failed", error);
          this.publish();
        },
      );
      return;
    }
    this.connectionPaused = false;
    item.failed = false;
    delete item.refused;
    item.to.forEach((t) => this.paused.delete(t));
    this.setState(id, "waiting");
    this.publish();
    void this.drain();
  }
  error(id: string) {
    if (this.closed) return;
    this.paused.add(id);
    this.publish();
  }
  resume(id?: string) {
    this.resumeQueue(id, true);
  }
  /** The person sends this one again, knowing how the job stands now. */
  private decideAgain(item: ParticipantMessage) {
    delete item.held;
    const over = this.written();
    if (over !== undefined) item.reopenAfter = over ?? undefined;
  }
  private waiting() {
    return new Set([...this.items, ...[...this.making.values()].map((m) => m.item)]);
  }
  private resumeQueue(id: string | undefined, releaseParticipant: boolean) {
    if (this.closed || !this.available()) return;
    this.connectionPaused = false;
    if (releaseParticipant)
      for (const item of this.waiting())
        if (item.held && (!id || item.to.includes(id))) this.decideAgain(item);
    if (id) {
      this.paused.delete(id);
      this.halted.delete(id);
      if (releaseParticipant && this.participantHolds.delete(id)) {
        // Resume commits the displayed recipients even if another post changed the default.
        for (const item of this.items)
          if (item.kind === "message" && !item.voice && !item.unmade && item.to.includes(id))
            item.resumedRecipients = true;
      }
    } else {
      this.paused.clear();
      this.halted.clear();
    }
    this.publish();
    void this.drain();
  }
  async edit(
    id: number,
    text: string,
    kind: TurnKind = "message",
    meta?: ItemMeta,
    keepTo = false,
  ) {
    if (this.closed) return;
    const item = this.items.find((i) => i.id === id);
    if (!item || item.unmade || item.hostMessageId) return;
    this.requireAvailable();
    const epoch = this.availabilityEpoch;
    const to = keepTo ? item.to : await this.targets(meta?.routing ?? text);
    this.requireAvailable(epoch);
    if (!this.items.includes(item)) return;
    const next = { ...item, text, kind, to };
    if (!keepTo) delete next.resumedRecipients;
    delete next.refused;
    if (item.refused) next.failed = false;
    delete next.routing;
    delete next.parts;
    delete next.servers;
    if (meta) Object.assign(next, meta);
    if (!keepTo && item.oneOff) {
      delete next.oneOff;
      delete next.pinned;
    }
    this.items = this.items.map((i) => (i === item ? next : i));
    this.setState(id, next.failed ? "failed" : "waiting");
    this.publish();
    void this.drain();
  }
  remove(id: number) {
    if (this.closed) return;
    const m = this.making.get(id);
    if (m) {
      this.cancelMaking(m, new Unsent("Removed"));
      this.making.delete(id);
    }
    if (this.status(id) === "posting" || this.status(id) === "posted") return;
    this.items = this.items.filter((i) => i.id !== id);
    if (this.states.has(id)) this.setState(id, "removed");
    this.publish();
    void this.drain();
  }
  async steer(id: string, text: string) {
    if (this.closed || this.suspended) return;
    this.requireAvailable();
    this.paused.add(id);
    const item = {
      id: ++this.serial,
      text,
      kind: "message" as const,
      to: [id],
      pinned: true,
    };
    this.items.unshift(item);
    this.setState(item.id, "waiting");
    this.publish();
    try {
      await this.stopToSteer([id]);
      this.resumeQueue(id, false);
    } catch (error) {
      this.failed(error);
    }
  }
  /** A job's workers run as one attempt, so its message waits for them all. */
  private async stopToSteer(to: string[]) {
    if (this.job() !== undefined && this.interrupt) {
      if (this.active) await this.interrupt();
      return;
    }
    await Promise.all(to.filter((t) => this.state[t] === "working").map((t) => this.stop(t)));
  }
  canSteerQueued(item: ParticipantMessage): boolean {
    return this.items.includes(item) && !item.unmade && !item.failed && !item.held &&
      !item.to.some(id => this.isParticipantHalted(id));
  }
  async steerQueued(id: number) {
    if (this.closed || this.suspended) return;
    this.requireAvailable();
    const item = this.items.find((i) => i.id === id);
    if (!item || !this.canSteerQueued(item)) return;
    item.to.forEach((t) => this.paused.add(t));
    this.items = [item, ...this.items.filter((i) => i !== item)];
    this.publish();
    try {
      await this.stopToSteer(item.to);
      if (this.closed) return;
      item.to.forEach((t) => this.paused.delete(t));
      this.publish();
      void this.drain();
    } catch (error) {
      this.failed(error);
    }
  }
  turn(to: string[], hops: number | null) {
    if (this.closed || this.suspended || !this.available()) return;
    to.forEach((id) => this.paused.delete(id));
    const item = {
      id: ++this.serial,
      text: "",
      kind: "turn" as const,
      to,
      hops,
      pinned: true,
    };
    this.items.unshift(item);
    this.setState(item.id, "waiting");
    this.publish();
    void this.drain();
  }
  isParticipantHalted(id: string): boolean {
    return this.participantHolds.has(id);
  }
  syncHostHolds(holds: string[] | Record<string, { pauseId: string }>, syncActivity?: () => void) {
    // ID-only callers cannot distinguish pause generations. Treat each of
    // their updates as new, while duplicate phone reads share the host token.
    const previous = this.hostHolds;
    this.hostHolds = new Map();
    if (Array.isArray(holds)) {
      for (const id of holds) this.hostHolds.set(id, Symbol());
    } else {
      for (const [id, hold] of Object.entries(holds)) {
        if (hold.pauseId && this.retiredPause.get(id) === hold.pauseId) {
          const newer = previous.get(id);
          if (newer !== undefined) this.hostHolds.set(id, newer);
        } else this.hostHolds.set(id, hold.pauseId || Symbol());
      }
    }
    for (const item of this.items) {
      if (item.kind === "message" && !item.voice && item.to.some(id => this.hostHolds.has(id)))
        item.resumedRecipients = true;
    }
    // A room snapshot must install holds before idle can release a message,
    // and install activity before a transfer can start and receive a reply.
    syncActivity?.();
    void this.drain();
  }
  private multiHoldRefusal(kind: TurnKind, to: string[]) {
    if (kind === "message" && this.hostDelivery?.enabled() && to.length > 1 && to.some(id => this.hostHolds.has(id)))
      return "A selected agent is paused. Send to each agent separately.";
    return null;
  }
  private heldTypedMessage(item: ParticipantMessage, behind?: Set<string>) {
    return item.kind === "message" && !item.voice &&
      item.to.some(id => this.participantHolds.has(id) || behind?.has(id));
  }
  private holdJob(): boolean {
    if (this.job() === undefined) return false;
    this.jobStops++;
    this.stoppedAttempt = this.attempts();
    for (const item of this.waiting()) item.held = true;
    return true;
  }
  async haltParticipant(id: string, independent = false) {
    if (this.closed) return;
    if (independent && this.job() !== undefined && Object.keys(this.state).some(other => other !== id && this.state[other] === 'working')) {
      for (const item of this.waiting()) if (item.to.includes(id)) item.held = true;
    } else if (!this.holdJob()) this.participantHolds.add(id);
    this.publish();
    await this.requestStop(id);
  }
  async halt(id?: string) {
    if (this.closed) return;
    if (!this.holdJob())
      for (const t of id ? [id] : Object.keys(this.state)) {
        this.paused.add(t);
        this.halted.add(t);
      }
    this.publish();
    await this.requestStop(id);
  }
  private async requestStop(id?: string) {
    try {
      await this.stop(id);
    } catch (error) {
      this.failed(error);
    }
  }
  private publish() {
    if (!this.closed) this.changed([...this.items]);
  }
  private async drain() {
    if (
      this.closed ||
      this.suspended ||
      !this.available() ||
      this.connectionPaused
    )
      return;
    if (this.draining) {
      this.rerun = true;
      return;
    }
    this.draining = true;
    try {
      const blocked = new Set<string>();
      // A desktop participant hold preserves typed FIFO, while speech can still run.
      const heldRecipients = new Set<string>();
      const waitForResume = (item: ParticipantMessage) => {
        if (!this.heldTypedMessage(item, heldRecipients)) return false;
        item.to.forEach(id => heldRecipients.add(id));
        return true;
      };
      for (const id of this.items.map((i) => i.id)) {
        const item = this.items.find((i) => i.id === id);
        if (!item) continue;
        if (
          this.closed ||
          this.suspended ||
          !this.available() ||
          this.connectionPaused
        )
          break;
        if (item.voice?.canceled?.()) {
          this.remove(id);
          continue;
        }
        if (item.held) continue;
        if (item.unmade || item.refused) {
          if (!item.to.length || wholeRoom(item.kind)) break;
          item.to.forEach((t) => blocked.add(t));
          continue;
        }
        const hostTyped = item.kind === "message" && !item.voice && (item.hostMessageId || this.hostDelivery?.enabled());
        // A message that only starts a new copy of the lane's agent neither waits for that agent nor takes its turn.
        const copyOnly = !!hostTyped && item.to.length === 1 && !!this.hostDelivery?.newCopyOnly?.(item);
        const transferring = hostTyped && item.to.length === 1 && (copyOnly || this.hostHolds.has(item.to[0]));
        const multiRefusal = this.multiHoldRefusal(item.kind, item.to);
        if (multiRefusal && !item.failed) {
          item.refused = multiRefusal;
          item.failed = true;
          this.setState(id, "failed", new Unsent(multiRefusal));
          this.publish();
        }
        if (copyOnly && item.failed) continue;
        if (
          item.failed ||
          item.to.some(
            (t) =>
              (!copyOnly && blocked.has(t)) ||
              (!transferring && (this.paused.has(t) || this.state[t] === "working")),
          ) ||
          ((wholeRoom(item.kind) || this.job() !== undefined) && this.active)
        ) {
          if (wholeRoom(item.kind)) break;
          item.to.forEach((t) => blocked.add(t));
          continue;
        }
        if (!copyOnly && waitForResume(item)) continue;
        if (!transferring && !item.hostMessageId && !item.pinned && !item.resumedRecipients && this.ask) {
          const epoch = this.availabilityEpoch;
          let fresh: string[] | null = null,
            lost: unknown = null;
          try {
            fresh = await this.ask(item.routing ?? item.text);
          } catch (error) {
            lost = error;
          }
          if (
            this.closed ||
            this.suspended ||
            !this.available() ||
            epoch !== this.availabilityEpoch ||
            this.connectionPaused
          )
            break;
          if (!this.items.includes(item)) continue;
          // A participant Stop or Resume can arrive while routing is in flight.
          if (item.resumedRecipients || waitForResume(item)) continue;
          if (!fresh) {
            item.to.forEach((t) => {
              blocked.add(t);
              this.paused.add(t);
            });
            if (this.retainFailed) {
              item.failed = true;
              this.setState(id, "failed", lost);
            } else {
              this.items = this.items.filter((i) => i !== item);
              this.setState(id, "removed", lost);
            }
            this.failed(lost, this.retainFailed ? undefined : item);
            this.publish();
            continue;
          }
          item.to = fresh;
          if (this.multiHoldRefusal(item.kind, fresh) || (hostTyped && fresh.some(id => this.hostHolds.has(id)))) {
            item.resumedRecipients = true;
            this.rerun = true;
            fresh.forEach(id => blocked.add(id));
            continue;
          }
          if (
            item.to.some(
              (t) =>
                blocked.has(t) ||
                this.paused.has(t) ||
                this.state[t] === "working",
            ) ||
            (this.job() !== undefined && this.active)
          ) {
            item.to.forEach((t) => blocked.add(t));
            continue;
          }
          if (waitForResume(item)) {
            this.publish();
            continue;
          }
        }
        const refusal =
          item.kind === "message" && item.routing !== undefined
            ? this.check?.(item.to, item)
            : null;
        if (refusal) {
          item.failed = true;
          item.refused = refusal;
          this.setState(id, "failed", new Unsent(refusal));
          item.to.forEach((t) => blocked.add(t));
          this.failed(new Unsent(refusal));
          this.publish();
          continue;
        }
        const deliver = hostTyped && item.to.length === 1 ? this.hostDelivery : undefined;
        const participant = item.to[0];
        const previousActivity = this.state[participant] ?? "idle";
        const transferPause = transferring && !copyOnly && !item.hostMessageId ? this.hostHolds.get(participant) : undefined;
        if (transferring) {
          if (!copyOnly) this.dispatch.set(participant, "transfer");
        } else {
          for (const target of item.to) this.setActivity(target, "working", "posting");
        }
        const revision = this.activityRevision.get(participant);
        this.items = this.items.filter((i) => i !== item);
        this.setState(id, "posting");
        this.publish();
        try {
          if (deliver) {
            item.hostMessageId ??= globalThis.crypto.randomUUID();
            const receipt = await deliver.post(item, item.hostMessageId);
            const got = receipt.recipients?.length ? receipt.recipients : [participant];
            const running = receipt.state === "running" && got.includes(participant);
            // A fresh transfer that actually started this worker proves its
            // old pause was lifted. Never clear a newer hold or trust a replay.
            if (running && transferPause !== undefined) {
              if (typeof transferPause === "string") this.retiredPause.set(participant, transferPause);
              if (this.hostHolds.get(participant) === transferPause) this.hostHolds.delete(participant);
            }
            // An idle/start event may already describe a newer turn than this reply.
            if (revision === this.activityRevision.get(participant) || this.dispatch.get(participant) === "transfer") {
              // A message naming a new copy ("@thadious-2") queues in the original's lane, but the host
              // gives it to the copy. The lane must not wait on a turn that never runs; the copy's own
              // turn events mark it busy.
              if (running) {
                this.setActivity(participant, "working", { awaitingStart: true, messageId: item.hostMessageId });
              } else if (!transferring) this.setActivity(participant, previousActivity);
              this.publish();
            }
          } else await this.post(
            item.text,
            item.to,
            item.kind,
            item.hops,
            item.voice,
            item.oneOff,
            item.parts,
            item.skills ?? item.hostOptions?.skills,
            item.reopenAfter,
          );
          this.setState(id, "posted");
          if (wholeRoom(item.kind)) {
            item.to.forEach((t) => this.setActivity(t, "idle"));
            this.publish();
          }
        } catch (error) {
          item.to.forEach((t) => {
            if (!transferring) this.setActivity(t, "idle");
            if (!copyOnly) this.paused.add(t);
          });
          if (this.closed) {
            this.setState(id, "unknown", error);
            continue;
          }
          if ((this.retainFailed || deliver?.shouldRetain?.(error)) && item.kind !== "turn" && !item.voice) {
            this.items.unshift({ ...item, failed: true });
            this.setState(id, "failed", error);
          } else this.setState(id, "removed", error);
          this.failed(error);
          this.publish();
          if (wholeRoom(item.kind)) break;
        } finally {
          for (const target of item.to) {
            const pending = this.dispatch.get(target);
            if (pending === "posting") this.dispatch.set(target, { awaitingStart: true });
            if (pending === "transfer") this.dispatch.delete(target);
          }
        }
      }
    } finally {
      this.draining = false;
      if (this.rerun) {
        this.rerun = false;
        void this.drain();
      }
    }
  }
}

/**
 * Who an untagged message goes to while earlier ones still wait in the queue.
 * The thread only learns who was tagged last when a message is posted, so a
 * queued "@null" hasn't reached it yet; the untagged follow-up goes where the
 * last queued message goes, as it would once that one is posted. Null when the
 * thread's own answer stands: a tag in the text, a policy other than
 * last-tagged, or nothing queued.
 */
export function queuedSticky(
  text: string,
  people: readonly Mentionable[],
  policy: TurnPolicy,
  items: readonly ParticipantMessage[],
): string[] | null {
  if (policy !== "mention" || hasMention(text, people)) return null;
  const last = [...items]
    .reverse()
    .find((item) => item.kind === "message" && !item.oneOff);
  const to = last?.to.filter((id) => people.some((p) => p.id === id)) ?? [];
  return to.length ? to : null;
}
