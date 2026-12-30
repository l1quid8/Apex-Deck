/**
 * Shared pure helpers for explicit one-level sub-threads across desktop and phone.
 *
 * Guarantees:
 * - Linear-pass indexing by host + id (no transcript reads, no recursive walks).
 * - Strictly one level deep (cycles and depth > 1 are flattened safely without losing rows).
 * - Top-level-only project thread counts (`!row.parentId`).
 * - Never fabricates a parent or elevates an unresolved dangling child to a counted root.
 */

import type { ReplyQuote } from "./reply";
import type { Message } from "./types";

export const SUB_THREADS_CAPABILITY = "sub_threads_v1";
/** The host can start a sub-thread from one agent reply. Older hosts would drop the reply silently. */
export const SUB_THREADS_ANCHOR_CAPABILITY = "sub_threads_anchor_v1";

/** Label and tooltip of the action under an agent's reply. */
export const SUB_THREAD_FROM_REPLY = "Start sub-thread from this reply";
/** Why a sub-thread can't have one of its own. */
export const ONE_LEVEL_MAX = "1-level max";

/** The agent reply a sub-thread starts from, as `sub_thread_create` takes it: always both or neither. */
export interface SubThreadAnchor {
  fromSeq: number;
  fromOriginSeq: number;
}

/** What the message row or the highlight menu asks for. */
export interface SubThreadRequest {
  /** The agent reply to start from. Absent for your own messages, which can't be an anchor. */
  anchor?: SubThreadAnchor;
  /** Highlighted text, put in the sub-thread's message box as a quote. Never sent on its own. */
  quote?: ReplyQuote;
  /** Add to this existing sub-thread instead of starting a new one. */
  into?: string;
}

/** An existing sub-thread the highlight menu can add to. */
export interface SubThreadTarget {
  id: string;
  title: string;
  /** When it was last used, which tells unnamed ones apart. */
  usedAt?: number;
  /** The parent reply it was started from, by `originSeq`. */
  branchOriginSeq?: number;
  /** When it was started. */
  startedAt?: number;
  /** Its machine hasn't listed it yet: it has a link only when the reply it was started from is known. */
  placeUnknown?: boolean;
}

/** The thread a sub-thread belongs to, for the link at the top of its conversation. */
export interface ParentThread {
  id: string;
  /** Its title now. Absent when this machine's list doesn't have it. */
  title?: string;
  /** False when it is in Trash or gone, so there's nothing to open. */
  open: boolean;
}

/** First row of the picker. Existing sub-threads are often still called "New sub-thread". */
export const START_NEW_SUB_THREAD = "Start a new sub-thread";

/** "Used today 11:25 PM" or "Used Dec 21, 11:25 PM"; empty when unknown. */
export function subThreadUsed(target: SubThreadTarget, now = Date.now()): string {
  if (!target.usedAt) return "";
  const when = new Date(target.usedAt);
  const time = when.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  return when.toDateString() === new Date(now).toDateString() ? `Used today ${time}`
    : `Used ${when.toLocaleDateString("en-US", { month: "short", day: "numeric" })}, ${time}`;
}

/** The anchor for an agent's reply; undefined for any other message. */
export function subThreadAnchor(message: Pick<Message, "seq" | "originSeq" | "speaker">): SubThreadAnchor | undefined {
  if (message.speaker.kind !== "bot") return undefined;
  return { fromSeq: message.seq, fromOriginSeq: message.originSeq ?? message.seq };
}

/** A row that can name a thread's parent or sub-threads. */
export interface SubThreadRow extends SubThreadLinkable {
  title: string;
  archived?: boolean;
  trashedAt?: number | null;
  activeAt?: number;
  updatedAt?: number;
  branchOriginSeq?: number;
  subThreadStartedAt?: number;
  /** Its machine hasn't listed it yet, so when it was started isn't known by that machine's clock. */
  placeUnknown?: boolean;
}

/** The reply each sub-thread started on this screen came from, kept until its machine lists it. */
export type StartedHere = Map<string, number>;

/** Remember the reply one was just started from. Not the time: this screen's clock may differ from its machine's. */
export function noteStartedHere(started: StartedHere, hostId: string | undefined, id: string, anchor: SubThreadAnchor | undefined): void {
  if (anchor) started.set(subThreadKey(hostId, id), anchor.fromOriginSeq);
}

/** Where a saved thread was started: what its machine lists, or else what was noted when it was started here. */
export function startedAtPlace(row: SubThreadRow | undefined, started: StartedHere, hostId: string | undefined, id: string): Pick<SubThreadRow, "branchOriginSeq" | "subThreadStartedAt" | "placeUnknown"> {
  if (row) return { branchOriginSeq: row.branchOriginSeq, subThreadStartedAt: row.subThreadStartedAt };
  const branchOriginSeq = started.get(subThreadKey(hostId, id));
  return { placeUnknown: true, ...(branchOriginSeq === undefined ? {} : { branchOriginSeq }) };
}

/** The live sub-threads of one thread on its own machine, most recently used first. */
export function subThreadTargets<T extends SubThreadRow>(
  rows: readonly T[], hostId: string | undefined, parentId: string,
): SubThreadTarget[] {
  const used = (row: T) => row.activeAt ?? row.updatedAt ?? 0;
  const seen = new Set<string>();
  const live = rows.filter((row) => {
    if ((row.hostId || "local") !== (hostId || "local") || cleanParentId(row.id, row.parentId) !== parentId) return false;
    if (row.archived || row.trashedAt || seen.has(row.id)) return false;
    seen.add(row.id);
    return true;
  });
  return live.sort((a, b) => used(b) - used(a)).map((row) => ({
    id: row.id, title: row.title, ...(used(row) ? { usedAt: used(row) } : {}),
    ...(row.branchOriginSeq !== undefined ? { branchOriginSeq: row.branchOriginSeq } : {}),
    ...(row.subThreadStartedAt ? { startedAt: row.subThreadStartedAt } : {}),
    ...(row.placeUnknown ? { placeUnknown: true } : {}),
  }));
}

/** The parent of thread `id`, or undefined for a top-level thread. */
export function parentThread(rows: readonly SubThreadRow[], hostId: string | undefined, id: string, parentId: unknown): ParentThread | undefined {
  const parent = cleanParentId(id, parentId);
  if (!parent) return undefined;
  const row = rows.find((item) => item.id === parent && (item.hostId || "local") === (hostId || "local"));
  return { id: parent, ...(row ? { title: row.title } : {}), open: Boolean(row && !row.trashedAt) };
}

/**
 * The message a stable `originSeq` names. Messages saved before it was kept go by their position. In a chat that
 * took in history from another computer, a message from there can carry the same number as one said here. A
 * sub-thread starts from an agent's reply, so that is the one meant, and of two the one said here.
 */
export function messageAtOrigin<T extends Pick<Message, "seq" | "originSeq" | "origin"> & Partial<Pick<Message, "speaker">>>(messages: readonly T[], originSeq: number): T | undefined {
  const named = messages.filter((message) => (message.originSeq ?? message.seq) === originSeq);
  const replies = named.filter((message) => message.speaker?.kind === "bot");
  const meant = replies.length ? replies : named;
  return meant.find((message) => !message.origin) ?? meant[0];
}

/** Where a sub-thread's link goes in its parent: `after` a message, by `seq`, or `first`, above them all. */
export interface PlacedSubThreads { first: SubThreadTarget[]; after: Map<number, SubThreadTarget[]> }

/**
 * Put each sub-thread under the reply it was started from. One started from the menu, or whose reply was
 * reverted away, goes after the last message that was there when it was started. With no time either, it
 * goes first. One its machine hasn't listed yet goes under its reply or waits. Several in one place are oldest first, so a link never moves when its thread is used.
 */
export function placeSubThreads(messages: readonly Pick<Message, "seq" | "originSeq" | "origin" | "speaker" | "at">[], targets: readonly SubThreadTarget[]): PlacedSubThreads {
  const placed: PlacedSubThreads = { first: [], after: new Map() };
  // One not listed yet was only just started.
  const when = (target: SubThreadTarget) => target.startedAt ?? (target.placeUnknown ? Infinity : 0);
  const oldest = [...targets].sort((a, b) => when(a) - when(b) || (a.id < b.id ? -1 : 1));
  for (const target of oldest) {
    const reply = target.branchOriginSeq === undefined ? undefined : messageAtOrigin(messages, target.branchOriginSeq);
    if (target.placeUnknown && reply?.speaker.kind !== "bot") continue;
    const started = target.startedAt;
    const at = reply?.speaker.kind === "bot" ? reply
      : started === undefined ? undefined
      : messages.filter((message) => typeof message.at === "number" && message.at <= started).at(-1);
    if (!at) { placed.first.push(target); continue; }
    const row = placed.after.get(at.seq);
    if (row) row.push(target);
    else placed.after.set(at.seq, [target]);
  }
  return placed;
}

/** The message reference that opens the parent at the reply a sub-thread was started from. */
export const originRef = (originSeq: number | null | undefined): string | null => typeof originSeq === "number" ? `origin:${originSeq}` : null;

/** The `originSeq` in such a reference; null for any other kind. */
export function parseOriginRef(ref: string | null): number | null {
  const match = ref === null ? null : /^origin:(\d+)$/.exec(ref);
  return match ? Number(match[1]) : null;
}

/**
 * Resolve an `apex-thread://<roomId>#<ref>` fragment to a message `seq`.
 * Handles `origin:<n>` (sub-thread `↰` links), `seq:<n>`, and `clientMessageId` citations.
 */
export function resolveThreadCitationSeq<
  T extends Pick<Message, "seq" | "originSeq" | "origin"> & Partial<Pick<Message, "speaker" | "clientMessageId">>,
>(messages: readonly T[], ref: string | null): { seq: number | null; isOrigin: boolean } {
  if (!ref) return { seq: null, isOrigin: false };
  const origin = parseOriginRef(ref);
  if (origin !== null) {
    return { seq: messageAtOrigin(messages, origin)?.seq ?? null, isOrigin: true };
  }
  const seqMatch = /^seq:(\d+)$/.exec(ref);
  if (seqMatch) {
    const target = Number(seqMatch[1]);
    return { seq: messages.find((message) => message.seq === target)?.seq ?? null, isOrigin: false };
  }
  const matched = messages.find((message) => message.clientMessageId === ref);
  return { seq: matched?.seq ?? null, isOrigin: false };
}

export interface SubThreadLinkable {
  id: string;
  hostId?: string;
  parentId?: string;
}

export interface SubThreadGroup<T extends SubThreadLinkable> {
  root: T;
  children: T[];
}

export interface SubThreadProjection<T extends SubThreadLinkable> {
  /** Top-level roots with their direct children in original relative order. */
  groups: SubThreadGroup<T>[];
  /** Children whose parent is absent from `rows` (filtered/paged out or missing). */
  orphans: T[];
  /** Number of top-level roots (`!row.parentId`). */
  topLevelCount: number;
}

export interface SubThreadCitation {
  targetHostId?: string;
  targetId: string;
  targetTitle: string;
  citedCount: number;
  latestCitedAt?: number;
  citedMessageIds?: string[];
  partial?: boolean;
}

export interface SubThreadDeletePreview {
  parentId: string;
  title: string;
  count: number;
  memberIds: string[];
  token: string;
}

/** Normalize an optional `parentId`: reject blank strings and self-references. */
export function cleanParentId(id: string, parentId: unknown): string | undefined {
  if (typeof parentId !== "string") return undefined;
  const trimmed = parentId.trim();
  if (!trimmed || trimmed === id || trimmed.length > 160) return undefined;
  return trimmed;
}

/** Stable host-scoped key used for lookup and local fold state. */
export function subThreadKey(hostId: string | undefined, id: string): string {
  return `${hostId || "local"}:${id}`;
}

/** True when `row` is explicitly linked as a child sub-thread. */
export function isSubThread(row: Pick<SubThreadLinkable, "id" | "parentId"> | null | undefined): boolean {
  return Boolean(row && cleanParentId(row.id, row.parentId));
}

/** Project thread counts include top-level threads only (`!row.parentId`). */
export function topLevelThreadCount<T extends SubThreadLinkable>(rows: readonly T[]): number {
  let count = 0;
  for (const row of rows) {
    if (!cleanParentId(row.id, row.parentId)) {
      count += 1;
    }
  }
  return count;
}

/**
 * Group direct children under their host-scoped root in O(n) passes.
 * Preserves the caller's ordering for roots and independently for siblings.
 */
export function projectSubThreads<T extends SubThreadLinkable>(
  rows: readonly T[],
): SubThreadProjection<T> {
  const rootByKey = new Map<string, T>();
  const childrenByParent = new Map<string, T[]>();
  const roots: T[] = [];
  const candidates: T[] = [];

  for (const row of rows) {
    const parentId = cleanParentId(row.id, row.parentId);
    if (!parentId) {
      roots.push(row);
      rootByKey.set(subThreadKey(row.hostId, row.id), row);
    } else {
      candidates.push(row);
    }
  }

  const orphans: T[] = [];
  for (const child of candidates) {
    const parentId = cleanParentId(child.id, child.parentId);
    if (!parentId) continue;
    const pKey = subThreadKey(child.hostId, parentId);
    if (rootByKey.has(pKey)) {
      const list = childrenByParent.get(pKey);
      if (list) list.push(child);
      else childrenByParent.set(pKey, [child]);
    } else {
      orphans.push(child);
    }
  }

  const groups: SubThreadGroup<T>[] = roots.map((root) => ({
    root,
    children: childrenByParent.get(subThreadKey(root.hostId, root.id)) ?? [],
  }));

  return {
    groups,
    orphans,
    topLevelCount: roots.length,
  };
}

/** Confirmation wording for deleting a thread and its direct sub-threads. */
export function formatDeleteFamilyTitle(title: string, childCount: number): string {
  if (childCount <= 0) return `Delete ${title}?`;
  return `Delete ${title} and ${childCount} sub-thread${childCount === 1 ? "" : "s"}?`;
}

/** Compact cited answer source line: `↳ Token reuse test · 2 messages · 10:42 AM`. */
export function formatSubThreadCitation(citation: SubThreadCitation): string {
  const count = Math.max(0, citation.citedCount);
  const parts = [
    citation.targetTitle.trim() || "Linked thread",
    `${count} message${count === 1 ? "" : "s"}`,
  ];
  if (typeof citation.latestCitedAt === "number" && Number.isFinite(citation.latestCitedAt) && citation.latestCitedAt > 0) {
    try {
      parts.push(
        new Date(citation.latestCitedAt).toLocaleTimeString([], {
          hour: "numeric",
          minute: "2-digit",
        }),
      );
    } catch {
      // Leave timestamp out if locale formatting fails.
    }
  }
  return parts.join(" · ");
}

/** Read locally saved collapsed-parent keys safely. */
export function readSubThreadFolds(storageKey = "apex:sub-thread-folds"): Set<string> {
  try {
    const raw = typeof localStorage !== "undefined" ? localStorage.getItem(storageKey) : null;
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? new Set(parsed.filter((v): v is string => typeof v === "string")) : new Set();
  } catch {
    return new Set();
  }
}

/** Persist collapsed-parent keys locally. */
export function writeSubThreadFolds(folds: ReadonlySet<string>, storageKey = "apex:sub-thread-folds"): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(storageKey, JSON.stringify(Array.from(folds)));
    }
  } catch {
    // Ignore storage quota/privacy failures.
  }
}

export interface ParsedThreadCitationLink {
  roomId: string;
  messageRef: string | null;
}

/** True when `target` is an internal linked-thread citation URI (`apex-thread://...`). */
export function isThreadCitationUrl(target: string): boolean {
  return /^apex-thread:\/\//i.test(target.trim());
}

/**
 * Parse a validated internal thread citation URI (`apex-thread://<roomId>` or
 * `apex-thread://<roomId>#<messageRef>`). Rejects empty, path-like, or malformed IDs.
 */
export function parseThreadCitationLink(target: string): ParsedThreadCitationLink | null {
  const trimmed = target.trim();
  if (!isThreadCitationUrl(trimmed)) return null;
  const rest = trimmed.slice("apex-thread://".length);
  const hash = rest.indexOf("#");
  const rawRoom = (hash >= 0 ? rest.slice(0, hash) : rest).trim();
  const rawRef = hash >= 0 ? rest.slice(hash + 1).trim() : "";
  let roomId: string;
  try {
    roomId = decodeURIComponent(rawRoom);
  } catch {
    return null;
  }
  if (!roomId || roomId.length > 160 || /[/\\\0]|\.\./.test(roomId)) return null;
  let messageRef: string | null = null;
  if (rawRef) {
    try {
      const decoded = decodeURIComponent(rawRef).trim();
      if (decoded && decoded.length <= 200) messageRef = decoded;
    } catch {
      return null;
    }
  }
  return { roomId, messageRef };
}

/**
 * True when `targetRoomId` is a live, directly linked parent or child of
 * `sourceRoomId` on the same host (`sourceHostId`). Prevents cross-host,
 * sibling, trashed, or forged citation jumps.
 */
export function canNavigateThreadCitation<T extends SubThreadLinkable & { trashedAt?: number | null }>(
  sourceHostId: string,
  sourceRoomId: string,
  targetRoomId: string,
  rows: readonly T[],
): boolean {
  if (!sourceRoomId || !targetRoomId || sourceRoomId === targetRoomId) return false;
  const host = sourceHostId || "local";
  let source: T | undefined;
  let target: T | undefined;
  for (const row of rows) {
    if ((row.hostId || "local") !== host) continue;
    if (row.id === sourceRoomId) source = row;
    else if (row.id === targetRoomId) target = row;
  }
  if (!source || !target) return false;
  if (source.trashedAt || target.trashedAt) return false;
  const sourceParent = cleanParentId(source.id, source.parentId);
  const targetParent = cleanParentId(target.id, target.parentId);
  return (sourceParent === target.id && !targetParent) || (targetParent === source.id && !sourceParent);
}
