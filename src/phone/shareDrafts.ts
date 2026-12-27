// Follows every shared note from the moment a place is picked until it is sent or discarded.
//
// The App Group inbox holds the original share. What the person did with it since (where it went, which
// files they took out, the words now in the box, where its new thread will run) is kept here on the phone,
// so a restart brings back the draft they left and not the share as it first arrived. This record is also
// the one that counts when the native inbox refuses a write: a share that was sent stays sent.

import { assignShareBatch, consumeShareBatch, unassignShareBatch, type ShareDestination, type SharedNote } from "./shareInbox.ts";

/** Where an unsent new thread will start, and with whom. */
export type ShareStart = { workspaceId: string; agents?: string[]; tree?: string };

type Saved = {
  /** Sent or discarded. Kept only until the native copy is gone too. */
  done?: true;
  /** Where it was put. Null once it was taken back out, whatever the native copy still says. */
  to?: ShareDestination | null;
  /** Its words are in the box already, so a restart must not add them a second time. */
  placed?: true;
  /** Files the person took out of the box. */
  removed?: string[];
};

type Book = { shares: Record<string, Saved>; boxes: Record<string, string>; starts: Record<string, ShareStart> };

type Live = {
  to: ShareDestination;
  files: string[];
  hasText: boolean;
  /** The box has been seen holding it. Until then an empty box only means it hasn't been drawn yet. */
  seen: boolean;
  /** Going out with a message, so an emptied box says nothing about it. */
  held: boolean;
};

type Bridge = {
  assign(id: string, to: ShareDestination): Promise<boolean>;
  unassign(id: string): Promise<boolean>;
  consume(id: string): Promise<boolean>;
};

const BOOK_KEY = "apex-deck.phone.share-drafts.v1";

const nativeBridge: Bridge = { assign: assignShareBatch, unassign: unassignShareBatch, consume: consumeShareBatch };

type PhoneStorage = Pick<Storage, "getItem" | "setItem"> | null;

function phoneStorage(): PhoneStorage {
  try { return typeof localStorage === "undefined" ? null : localStorage; } catch { return null; }
}

const isRecord = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);

function readBook(storage: PhoneStorage): Book {
  try {
    const raw: unknown = JSON.parse(storage?.getItem(BOOK_KEY) ?? "null");
    if (isRecord(raw) && isRecord(raw.shares) && isRecord(raw.boxes) && isRecord(raw.starts)) return raw as Book;
  } catch { /* An unreadable record is the same as none: the native inbox still has the shares. */ }
  return { shares: {}, boxes: {}, starts: {} };
}

export class ShareDrafts {
  private readonly book: Book;
  private readonly live = new Map<string, Live>();
  /** Shares going out with queued messages, oldest first. Two queued messages can read the same. */
  private readonly queued = new Map<string, string[][]>();

  private readonly bridge: Bridge;
  private readonly storage: PhoneStorage;

  constructor(bridge: Bridge = nativeBridge, storage: PhoneStorage = phoneStorage()) {
    this.bridge = bridge;
    this.storage = storage;
    this.book = readBook(storage);
  }

  private save() {
    try { this.storage?.setItem(BOOK_KEY, JSON.stringify(this.book)); } catch { /* It lasts for this session. */ }
  }

  private entry(id: string): Saved { return this.book.shares[id] ??= {}; }

  /** Words and starting places are kept only for boxes that still hold a share. */
  private tidy() {
    const used = new Set(Object.values(this.book.shares).flatMap((share) => share.to ? [share.to.key] : []));
    for (const key of Object.keys(this.book.boxes)) if (!used.has(key)) delete this.book.boxes[key];
    for (const key of Object.keys(this.book.starts)) if (!used.has(key)) delete this.book.starts[key];
  }

  hasDraftFor(key: string): boolean {
    return Object.values(this.book.shares).some(share => !share.done && share.to?.key === key);
  }

  isDone(id: string): boolean { return this.book.shares[id]?.done === true; }

  /** Where a share was put, by this phone's own record first. */
  destination(id: string, native?: ShareDestination): ShareDestination | undefined {
    const to = this.book.shares[id]?.to;
    return to === undefined ? native : to ?? undefined;
  }

  /** The person picked a place. Call it before the box changes. */
  place(note: SharedNote, to: ShareDestination, start?: ShareStart) {
    const id = note.batchId;
    if (!id) return;
    const share = this.entry(id);
    share.to = to;
    delete share.placed;
    if (start) this.book.starts[to.key] = start;
    this.tidy();
    this.save();
    this.track(note, to);
    void this.bridge.assign(id, to);
  }

  private track(note: SharedNote, to: ShareDestination) {
    this.live.set(note.batchId!, {
      to, hasText: Boolean(note.text.trim()), seen: false, held: false,
      files: [...note.files.map((file) => file.id), ...(this.book.shares[note.batchId!]?.removed ?? [])],
    });
  }

  /** A share without the files the person already took out of it. */
  remaining(note: SharedNote): SharedNote {
    const removed = new Set(this.book.shares[note.batchId ?? ""]?.removed ?? []);
    return removed.size ? { ...note, files: note.files.filter((file) => !removed.has(file.id)) } : note;
  }

  /** What a share looked like when the app last closed, and the words saved with its box.
   *  Null when nothing of it was left. `boxText` is what the box holds now. */
  restore(note: SharedNote, to: ShareDestination, boxText: string): { note: SharedNote; saved: string } | null {
    const id = note.batchId!;
    const share = this.entry(id);
    share.to = to;
    const left = { ...this.remaining(note), text: share.placed ? "" : note.text };
    const saved = this.book.boxes[to.key] ?? "";
    if (!left.files.length && !left.text.trim() && (!note.text.trim() || !(boxText.trim() || saved.trim()))) return null;
    this.track(note, to);
    return { note: left, saved };
  }

  startOf(key: string): ShareStart | undefined { return this.book.starts[key]; }

  /** The new thread's project, worktree or agents changed before it was sent. */
  setStart(key: string, start: ShareStart) {
    if (!Object.values(this.book.shares).some((share) => share.to?.key === key)) return;
    if (JSON.stringify(this.book.starts[key]) === JSON.stringify(start)) return;
    this.book.starts[key] = start;
    this.save();
  }

  /** A box changed. Remembers what is left of the shares in it and lets go of any with nothing left. */
  boxChanged(key: string, text: string, fileIds: readonly string[], keepText = true) {
    const gone: string[] = [];
    const present = new Set(fileIds);
    let changed = false;
    for (const [id, share] of this.live) {
      if (share.to.key !== key || share.held) continue;
      const files = share.files.filter((file) => present.has(file));
      const words = share.hasText && Boolean(text.trim());
      if (files.length || words) {
        share.seen = true;
        const saved = this.entry(id);
        const removed = share.files.filter((file) => !present.has(file));
        if (!saved.placed || (saved.removed ?? []).join("\n") !== removed.join("\n")) {
          saved.placed = true;
          if (removed.length) saved.removed = removed; else delete saved.removed;
          changed = true;
        }
        if (keepText && this.book.boxes[key] !== text) { this.book.boxes[key] = text; changed = true; }
      } else if (share.seen) gone.push(id);
    }
    if (changed) this.save();
    if (gone.length) void this.finish(gone);
  }

  /** The thread and new-thread boxes holding a share. An assistant's box reports its own changes. */
  threadBoxes(): string[] {
    return [...new Set([...this.live.values()].flatMap((share) => share.to.kind === "alfred" ? [] : [share.to.key]))];
  }

  /** Send was pressed: the shares in this box now, and no later one, go with this message. */
  hold(key: string): string[] {
    const ids: string[] = [];
    for (const [id, share] of this.live) if (share.to.key === key && !share.held) { share.held = true; ids.push(id); }
    return ids;
  }

  /** The message didn't go. `putBack` when its box had been emptied and is only now being filled again. */
  release(ids: readonly string[], putBack = false) {
    for (const id of ids) {
      const share = this.live.get(id);
      if (!share) continue;
      share.held = false;
      if (putBack) share.seen = false;
    }
  }

  queue(message: string, ids: string[]) { this.queued.set(message, [...this.queued.get(message) ?? [], ids]); }

  /** The oldest shares waiting under `message`, or `exact` ones: two messages waiting there can read the same. */
  private next(message: string, exact?: string[]): string[] {
    const sets = this.queued.get(message) ?? [];
    if (exact && !sets.includes(exact)) return [];
    const ids = exact ?? sets[0] ?? [], rest = sets.filter((set) => set !== ids);
    if (rest.length) this.queued.set(message, rest); else this.queued.delete(message);
    return ids;
  }

  delivered(message: string, exact?: string[]) { void this.finish(this.next(message, exact)); }
  returned(message: string, putBack = false, exact?: string[]) { this.release(this.next(message, exact), putBack); }

  /** An unsent new thread became a real one. */
  move(from: string, to: ShareDestination) {
    let moved = false;
    for (const [id, saved] of Object.entries(this.book.shares)) {
      if (saved.to?.key !== from) continue;
      saved.to = to;
      const share = this.live.get(id);
      if (share) { share.to = to; share.seen = false; }
      moved = true;
      void this.bridge.assign(id, to);
    }
    if (!moved) return;
    if (this.book.boxes[from] !== undefined) this.book.boxes[to.key] = this.book.boxes[from];
    this.tidy();
    this.save();
  }

  /** The place is gone. Its shares go back to being asked about; returns the ones to ask about. */
  async takeOut(gone: (to: ShareDestination, id: string) => boolean): Promise<string[]> {
    const ids = Object.entries(this.book.shares).flatMap(([id, share]) => !share.done && share.to && gone(share.to, id) ? [id] : []);
    if (!ids.length) return ids;
    for (const id of ids) {
      const share = this.entry(id);
      share.to = null;
      delete share.placed;
      this.live.delete(id);
    }
    for (const [message, sets] of this.queued) this.queued.set(message, sets.map((set) => set.filter((id) => !ids.includes(id))));
    this.tidy();
    this.save();
    await Promise.all(ids.map((id) => this.bridge.unassign(id)));
    return ids;
  }

  /** Sent or discarded. Recorded here first, so a native delete that fails can't bring the share back. */
  async finish(ids: readonly string[]): Promise<void> {
    if (!ids.length) return;
    for (const id of ids) {
      this.live.delete(id);
      this.book.shares[id] = { done: true };
    }
    this.tidy();
    this.save();
    await this.clearDone(ids);
  }

  /** Delete the native copies of finished shares, and forget each one once its copy is really gone. */
  async clearDone(ids: readonly string[] = Object.keys(this.book.shares)): Promise<void> {
    const waiting = ids.filter((id) => this.isDone(id));
    const cleared = await Promise.all(waiting.map((id) => this.bridge.consume(id).catch(() => false)));
    if (!cleared.includes(true)) return;
    waiting.forEach((id, at) => { if (cleared[at] && this.isDone(id)) delete this.book.shares[id]; });
    this.save();
  }
}
