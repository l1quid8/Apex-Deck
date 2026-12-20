/**
 * Shared pure helpers for explicit one-level sub-threads across desktop and phone.
 *
 * Guarantees:
 * - Linear-pass indexing by host + id (no transcript reads, no recursive walks).
 * - Strictly one level deep (cycles and depth > 1 are flattened safely without losing rows).
 * - Top-level-only project thread counts (`!row.parentId`).
 * - Never fabricates a parent or elevates an unresolved dangling child to a counted root.
 */

export const SUB_THREADS_CAPABILITY = "sub_threads_v1";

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
