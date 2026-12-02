import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "./backend";
import { LOCAL_HOST_NAME } from "./hostFacts";
import { triageQueue, type TriageQueue } from "./triageApi";

/** `outdated` names the machine whose host predates Code Review. */
interface Snapshot { queue?: TriageQueue; error?: string; outdated?: string }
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
  if (!projects) hosts.set(backend, projects = new Map());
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
    const queue = await triageQueue(backend, cwd);
    item.snapshot = { queue };
  } catch (error) {
    const text = String(error);
    // A host built before Code Review refuses the command by name. Its old
    // queue, if any, came from another build and is no longer evidence.
    if (hostLacksCodeReview(text)) {
      const outdated = `${backend.host?.name ?? LOCAL_HOST_NAME} needs an Apex Deck update to use Code Review.`;
      item.snapshot = { error: outdated, outdated };
    } else item.snapshot = { queue: item.snapshot.queue, error: text };
  } finally {
    const next = waiting.shift();
    if (next) next(); else active--;
    for (const listener of item.listeners) listener();
  }
}
export function refreshReview(backend: Backend, cwd: string) {
  const item = entry(backend, cwd);
  if (item.pending) return item.pending;
  item.lastRead = Date.now();
  item.pending = read(backend, cwd, item).finally(() => { item.pending = undefined; });
  return item.pending;
}
/** A read already in flight may have sampled GitHub before the action completed. */
export async function refreshAfterReview(backend: Backend, cwd: string) {
  await entry(backend, cwd).pending;
  await refreshReview(backend, cwd);
}
export function useReviewQueue(backend: Backend | null, cwd: string, interval = 120000) {
  const item = backend && cwd ? entry(backend, cwd) : null;
  const snapshot = useSyncExternalStore(listener => {
    item?.listeners.add(listener);
    return () => { item?.listeners.delete(listener); };
  }, () => item?.snapshot ?? empty);
  useEffect(() => {
    if (!backend || !item) return;
    const fetch = () => {
      if (!document.hidden && Date.now() - item.lastRead >= interval) void refreshReview(backend, cwd);
    };
    fetch();
    const timer = window.setInterval(fetch, interval);
    document.addEventListener("visibilitychange", fetch);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", fetch); };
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

export function hostLacksCodeReview(error: string) {
  return /unknown variant `project_triage_/.test(error);
}

/** Only a confirmed repository mismatch disables entry. Transient GitHub errors can be retried in the pane. */
export function reviewUnavailable(backend: Backend | null, cwd: string): string | undefined {
  if (!backend) return "Reconnect this project's machine to open Code Review.";
  const snapshot = hosts.get(backend)?.get(cwd)?.snapshot;
  if (snapshot?.outdated) return snapshot.outdated;
  const error = snapshot?.error;
  if (error && /not a git repository|no such remote ['"]origin['"]|Origin must name a GitHub repository/i.test(error)) {
    return "Code Review requires a GitHub repository with an origin remote.";
  }
}
