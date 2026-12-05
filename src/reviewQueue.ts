import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "./backend";
import { LOCAL_HOST_NAME } from "./hostFacts.ts";
import { triageQueue, type TriageQueue } from "./triageApi.ts";

/** `blocked` names a machine that cannot serve Code Review until something about it changes. */
interface Snapshot { queue?: TriageQueue; error?: string; blocked?: string }
interface Entry {
  snapshot: Snapshot;
  listeners: Set<() => void>;
  lastRead: number;
  pending?: Promise<void>;
}
const hosts = new WeakMap<Backend, Map<string, Entry>>();
const empty: Snapshot = {};
function entry(backend: Backend, cwd: string) {
  let projects = hosts.get(backend);
  if (!projects) {
    hosts.set(backend, projects = new Map());
    watchReconnect(backend, projects);
  }
  let item = projects.get(cwd);
  if (!item) projects.set(cwd, item = { snapshot: empty, listeners: new Set(), lastRead: 0 });
  return item;
}

// A sidebar can mount many projects together. Limit concurrent Host/GitHub reads.
let active = 0;
const waiting: Array<() => void> = [];
async function read(backend: Backend, cwd: string, item: Entry) {
  if (active >= 2) await new Promise<void>(resolve => waiting.push(resolve));
  else active++;
  try {
    if (!item.listeners.size) return;
    item.lastRead = Date.now();
    const queue = await triageQueue(backend, cwd);
    item.snapshot = { queue };
  } catch (error) {
    const text = String(error);
    // A refusal about the machine itself makes any earlier queue no longer evidence.
    const blocked = machineBlocksReview(text, backend.host?.name ?? LOCAL_HOST_NAME);
    item.snapshot = blocked ? { error: blocked, blocked } : { queue: item.snapshot.queue, error: text };
  } finally {
    const next = waiting.shift();
    if (next) next(); else active--;
    for (const listener of item.listeners) listener();
  }
}
/** Only watched projects are read; the hook below is the usual watcher. */
export function subscribeReview(backend: Backend, cwd: string, listener: () => void) {
  const item = entry(backend, cwd);
  item.listeners.add(listener);
  return () => { item.listeners.delete(listener); };
}
export function reviewSnapshot(backend: Backend, cwd: string): Snapshot {
  return hosts.get(backend)?.get(cwd)?.snapshot ?? empty;
}
export function refreshReview(backend: Backend, cwd: string) {
  const item = entry(backend, cwd);
  if (item.pending) return item.pending;
  item.pending = read(backend, cwd, item).finally(() => { item.pending = undefined; });
  return item.pending;
}
/** Refresh when the cached queue is older than `maxAgeMs`, deduplicating any read already in flight. */
export function refreshReviewIfStale(backend: Backend, cwd: string, maxAgeMs: number) {
  const item = entry(backend, cwd);
  if (typeof document !== "undefined" && document.hidden) return;
  if (Date.now() - item.lastRead < maxAgeMs) return;
  return refreshReview(backend, cwd);
}
/** A read already in flight may have sampled GitHub before the action completed. */
export async function refreshAfterReview(backend: Backend, cwd: string) {
  await entry(backend, cwd).pending;
  await refreshReview(backend, cwd);
}
export function useReviewQueue(backend: Backend | null, cwd: string, interval = 120000) {
  const item = backend && cwd ? entry(backend, cwd) : null;
  const snapshot = useSyncExternalStore(listener => backend && cwd ? subscribeReview(backend, cwd, listener) : () => {},
    () => item?.snapshot ?? empty);
  useEffect(() => {
    if (!backend || !item) return;
    const fetch = () => {
      if (!document.hidden && Date.now() - item.lastRead >= interval) void refreshReview(backend, cwd);
    };
    fetch();
    const timer = window.setInterval(fetch, interval);
    document.addEventListener("visibilitychange", fetch);
    window.addEventListener("focus", fetch);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", fetch); window.removeEventListener("focus", fetch); };
  }, [backend, cwd, interval, item]);
  return snapshot;
}
function count(queue?: TriageQueue) {
  return queue && !queue.truncated ? queue.items.filter(pr => pr.needsAttention).length : undefined;
}
export function useReviewAttention(backend: Backend | null, cwd: string) {
  const snapshot = useReviewQueue(backend, cwd);
  return snapshot.error ? undefined : count(snapshot.queue);
}
export function getCachedReviewQueue(backend: Backend, cwd: string) {
  const snapshot = hosts.get(backend)?.get(cwd)?.snapshot;
  return snapshot?.error ? undefined : snapshot?.queue;
}
export function getReviewAttention(backend: Backend | null, cwd: string) {
  return count(backend ? getCachedReviewQueue(backend, cwd) : undefined);
}

/**
 * A refusal that no retry on this connection can fix, in words naming the machine.
 * A host built before Code Review refuses the command by name. An SSH
 * connection carries no app receipt, so the host asks for pairing; hosts from
 * before that wording give the generic receipt refusal.
 */
export function machineBlocksReview(error: string, machine: string): string | undefined {
  if (/unknown variant `project_triage_/.test(error)) return `${machine} needs an Apex Deck update to use Code Review.`;
  if (/Code Review needs this machine paired|protected provenance receipt from the installed Apex UI is required/.test(error)) {
    return `Pair ${machine} to use Code Review. Its SSH connection can't prove the Apex Deck app is asking.`;
  }
}

/**
 * A machine that comes back may have been updated or restarted. Forget why it
 * was blocked and read again now, rather than at the next two-minute tick.
 */
function watchReconnect(backend: Backend, projects: Map<string, Entry>) {
  const connection = backend.host?.connection;
  if (!connection) return;
  let connected = connection.get().status.kind === "connected";
  connection.subscribe(() => {
    const now = connection.get().status.kind === "connected";
    const resumed = now && !connected;
    connected = now;
    if (!resumed) return;
    for (const [cwd, item] of projects) {
      item.lastRead = 0;
      if (item.snapshot.blocked) {
        item.snapshot = empty;
        for (const listener of item.listeners) listener();
      }
      if (item.listeners.size) void refreshAfterReview(backend, cwd);
    }
  });
}

/** Only a confirmed repository mismatch disables entry. Transient GitHub errors can be retried in the pane. */
export function reviewUnavailable(backend: Backend | null, cwd: string): string | undefined {
  if (!backend) return "Reconnect this project's machine to open Code Review.";
  const snapshot = hosts.get(backend)?.get(cwd)?.snapshot;
  if (snapshot?.blocked) return snapshot.blocked;
  const error = snapshot?.error;
  if (error && /not a git repository|no such remote ['"]origin['"]|Origin must name a GitHub repository/i.test(error)) {
    return "Code Review requires a GitHub repository with an origin remote.";
  }
}
