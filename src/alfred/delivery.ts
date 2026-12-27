import { assistantIdentityKey, type AssistantRef } from "../assistantIdentity.ts";
import { LOST, NOT_CONNECTED, RequestNotSent } from "../daemon/client.ts";
import type { Commands } from "../generated/protocol.ts";
import type { PersonalAssistantRecord } from "../personalAssistant.ts";
import { sameAssistant, type DeviceStorage } from "./sharedOwner.ts";

export const DELIVERY_CAPABILITY = "alfred_delivery_v1";
const prefix = "apex.alfred.outbox.v1:";
type Envelope = Commands["personal_send_checked"];
type ShareOutcome = "accepted" | "return" | "discarded";
export type QueuedShares = (ids: string[], status: ShareOutcome) => void;
type Item = {
  batchIds?: string[];
  routeId: string;
  createdAt: number;
  envelope: Envelope;
  state: "queued" | "unconfirmed" | "review";
  attempted?: boolean;
  problem?: string;
};
export type PendingMessage = {
  id: string;
  text: string;
  state: Item["state"] | "sending";
  shareOnRemove?: ShareOutcome;
  problem?: string;
};
export const deliveryLabels: Record<PendingMessage["state"], string> = {
  queued: "Queued on this device",
  sending: "Sending…",
  unconfirmed: "Delivery unconfirmed",
  review: "Needs review",
};

export type DeliveryControls = {
  pending: PendingMessage[];
  retry(id: string): void;
  discard(id: string): void;
};

function owner({ expectedHostId: hostId, assistantId }: Envelope) { return { hostId, assistantId }; }
function storageKey(envelope: Envelope) {
  return prefix + JSON.stringify([assistantIdentityKey(owner(envelope)), envelope.requestId]);
}

function readItem(key: string, raw: string): Item | undefined {
  try {
    const item: Item = JSON.parse(raw);
    const e = item.envelope;
    if (!e || key !== storageKey(e) || e.expectedHostId === "local"
      || typeof e.requestId !== "string" || !/^[A-Za-z0-9:_-]{1,128}$/.test(e.requestId)
      || typeof e.text !== "string" || !e.text.trim()
      || !Number.isSafeInteger(e.afterEvent) || e.afterEvent < 0
      || (e.viewContext != null && e.viewContext.hostId !== e.expectedHostId)
      || (item.batchIds != null && (!Array.isArray(item.batchIds) || item.batchIds.some(id => typeof id !== "string" || !id)))
      || typeof item.routeId !== "string" || !item.routeId || !Number.isSafeInteger(item.createdAt)
      || !["queued", "unconfirmed", "review"].includes(item.state)
      || (item.attempted !== undefined && typeof item.attempted !== "boolean")
      || (item.problem != null && typeof item.problem !== "string")) return;
    return item;
  } catch { return; }
}

function attempted(item: Item) {
  return item.state !== "queued" && item.attempted !== false;
}

function contextKey(view: Envelope["viewContext"]) {
  return view ? JSON.stringify([view.hostId, view.focusedThreadId ?? null, view.openThreadIds ?? [], view.followedThreadIds ?? []]) : "";
}

export class AlfredOutbox {
  revision = 0;
  private items = new Map<string, Item>();
  private sending = new Map<string, Item>();
  private blocked = new WeakMap<Item, "accepted" | "unsaved">();
  private store?: DeviceStorage;
  private onShares?: QueuedShares;
  constructor(storage?: DeviceStorage, onShares?: QueuedShares) {
    this.onShares = onShares;
    try {
      this.store = storage ?? window.localStorage;
      this.sync();
    } catch { this.store = undefined; }
  }

  sync(key?: string | null) {
    const store = this.store;
    if (!store || (key != null && !key.startsWith(prefix))) return false;
    const keys = key != null ? new Set([key]) : new Set(this.items.keys());
    if (key == null) {
      for (let i = 0; i < (store.length ?? 0); i++) {
        const saved = store.key?.(i);
        if (saved?.startsWith(prefix)) keys.add(saved);
      }
    }
    const before = this.revision;
    for (const id of keys) {
      const previous = this.items.get(id);
      if (previous) this.current(previous);
      else {
        const item = readItem(id, store.getItem(id) ?? "");
        if (item) { this.items.set(id, item); this.revision++; }
      }
    }
    return this.revision !== before;
  }
  hasQueuedShare(id: string) {
    for (const item of this.items.values()) if (item.batchIds?.includes(id)) return true;
    return false;
  }
  private rows(ref: AssistantRef) {
    return [...this.items.values()].filter(item => sameAssistant(ref, owner(item.envelope)))
      .sort((a,b) => a.createdAt - b.createdAt);
  }
  private active(ref: AssistantRef) {
    const attempt = this.sending.get(assistantIdentityKey(ref));
    if (!attempt) return;
    const row = this.items.get(storageKey(attempt.envelope));
    if (row?.state !== "unconfirmed" || this.blocked.has(row)) return;
    if (row === attempt || JSON.stringify(row.envelope) === JSON.stringify(attempt.envelope)) return row;
  }
  private shareOnRemove(item: Item): ShareOutcome {
    if (this.blocked.get(item) === "accepted") return "accepted";
    return attempted(item) ? "discarded" : "return";
  }
  list(ref: AssistantRef): PendingMessage[] {
    const active = this.active(ref);
    return this.rows(ref).map(item => ({
      id: item.envelope.requestId, text: item.envelope.text,
      shareOnRemove: item.batchIds?.length ? this.shareOnRemove(item) : undefined,
      state: active === item ? "sending" : this.blocked.has(item) ? "review"
        : item.state === "unconfirmed" && !attempted(item) ? "queued" : item.state,
      problem: this.blocked.get(item) === "accepted" ? "Accepted. Check device storage and remove the local copy."
        : this.blocked.has(item) ? "Couldn’t update the queue. Check device storage before retrying." : item.problem,
    }));
  }

  private save(item: Item) {
    const key = storageKey(item.envelope);
    try {
      if (!this.store) throw new Error();
      const raw = JSON.stringify(item);
      const checked = readItem(key, raw);
      if (!checked) throw new Error();
      this.store.setItem(key, raw);
      this.items.set(key, checked);
      this.revision++;
      return checked;
    } catch { throw new Error("Couldn’t save this message on this device. Check available storage and try again."); }
  }
  add(routeId: string, envelope: Envelope, batchIds?: string[]) {
    const key = storageKey(envelope);
    this.sync(key);
    const previous = this.items.get(key);
    if (previous) {
      if (previous.envelope.text !== envelope.text ||
          JSON.stringify(previous.envelope.viewContext?.design) !== JSON.stringify(envelope.viewContext?.design) ||
          JSON.stringify(previous.batchIds ?? []) !== JSON.stringify(batchIds ?? []))
        throw new Error("This request ID belongs to a different message. Review the conversation.");
      return false;
    }
    const rows = this.rows(owner(envelope));
    const createdAt = Math.max(Date.now(), (rows.at(-1)?.createdAt ?? 0) + 1);
    this.save({routeId, createdAt, envelope, state:"queued", batchIds: batchIds?.length ? batchIds : undefined});
    return true;
  }
  private current(item: Item) {
    const key = storageKey(item.envelope);
    if (this.items.get(key) !== item) return false;
    const raw = this.store!.getItem(key);
    if (raw === JSON.stringify(item)) return true;
    const replacement = raw && readItem(key, raw);
    if (replacement) this.items.set(key, replacement);
    else this.items.delete(key);
    this.revision++;
    return false;
  }
  private remove(item: Item, status: ShareOutcome = this.shareOnRemove(item)) {
    const key = storageKey(item.envelope);
    if (!this.current(item)) return;
    try { this.store!.removeItem(key); }
    catch { this.store!.setItem(key, ""); }
    this.items.delete(key);
    this.revision++;
    if (item.batchIds?.length) this.onShares?.(item.batchIds, status);
  }
  private failed(item: Item, problem: string, retryable: boolean, mayHaveSent = attempted(item)) {
    const next: Item = {...item, state: retryable ? "unconfirmed" : "review", attempted: mayHaveSent, problem};
    if (item.problem === next.problem && item.state === next.state && attempted(item) === mayHaveSent) return;
    try { if (this.current(item)) this.save(next); }
    catch {
      if (this.items.get(storageKey(item.envelope)) !== item) return;
      this.blocked.set(item, "unsaved");
      this.revision++;
    }
  }
  private confirm(item: Item) {
    try { this.remove(item, "accepted"); }
    catch { this.blocked.set(item, "accepted"); this.revision++; }
  }
  forget(routeId: string, hostIds: readonly string[], savedRoutes: readonly string[]) {
    let complete = true;
    try { this.sync(); } catch { complete = false; }
    for (const item of this.items.values()) {
      if (item.routeId !== routeId && (!hostIds.includes(item.envelope.expectedHostId) || savedRoutes.includes(item.routeId))) continue;
      try { this.remove(item); }
      catch {
        if (!this.blocked.has(item)) this.blocked.set(item, "unsaved");
        complete = false;
      }
    }
    return complete;
  }
  change(ref: AssistantRef, id: string, action: "retry" | "discard") {
    const item = this.rows(ref).find(row => row.envelope.requestId === id);
    if (!item || this.active(ref) === item) return;
    if (action === "discard" || this.blocked.get(item) === "accepted") this.remove(item);
    else if (this.current(item)) this.save({...item, state:item.state === "queued" ? "queued" : "unconfirmed", problem:undefined});
  }
  reconcile(record: PersonalAssistantRecord) {
    const ref = {hostId:record.hostId, assistantId:record.id};
    for (const item of this.rows(ref)) {
      const event = record.events?.find(e => e.requestId === item.envelope.requestId);
      if (!event) continue;
      const {text, viewContext} = item.envelope;
      if (event.source?.kind !== "human" || event.source.text !== text.trim()
        || contextKey(event.source.viewContext) !== contextKey(viewContext)) {
        this.failed(item, "This request ID belongs to a different message. Review the conversation.", false);
      } else if (!viewContext?.design) this.confirm(item);
    }
  }

  async deliver(ref: AssistantRef, lane: () => {
    supported: boolean;
    afterEvent?: number;
    submit(envelope: Envelope): Promise<{eventId?: string}>;
  } | undefined, changed: () => void) {
    const key = assistantIdentityKey(ref);
    while (!this.active(ref)) {
      let item = this.rows(ref)[0];
      if (!item || item.state === "review" || this.blocked.has(item)) return;
      const target = lane();
      if (!target) return;
      if (!target.supported) {
        this.failed(item, "Update the assistant’s machine, then retry this message.", false);
        changed();
        return;
      }
      const id = storageKey(item.envelope);
      const previousAttempt = attempted(item);
      try {
        if (!this.current(item)) continue;
        if (item.state === "queued" || item.attempted !== true) {
          const afterEvent = item.state === "queued"
            ? Math.max(item.envelope.afterEvent, target.afterEvent ?? 0) : item.envelope.afterEvent;
          item = this.save({...item, state:"unconfirmed", attempted:previousAttempt || undefined, envelope:{...item.envelope, afterEvent}});
        }
        this.sending.set(key, item);
        changed();
        const receipt = await target.submit(structuredClone(item.envelope));
        if (!receipt?.eventId) throw new Error("Delivery wasn’t confirmed. Check the conversation before retrying.");
        const acknowledged = this.sending.get(key) === item && this.active(ref);
        if (acknowledged) this.confirm(acknowledged);
      } catch (cause) {
        if (!this.items.has(id)) continue;
        if (this.items.get(id) !== item || this.blocked.has(item)) return;
        const problem = cause instanceof Error ? cause.message : String(cause);
        const retryable = problem === LOST || problem === NOT_CONNECTED
          || (cause instanceof Error && "reason" in cause && cause.reason === "alfred_link_changed") || !lane();
        const mayHaveSent = previousAttempt || (attempted(item) && !(cause instanceof RequestNotSent));
        const waiting = mayHaveSent ? "Waiting to confirm delivery." : "Waiting for a connection.";
        this.failed(item, retryable ? waiting : problem, retryable, mayHaveSent);
        return;
      } finally {
        if (this.sending.get(key) === item) this.sending.delete(key);
        changed();
      }
    }
  }
}
