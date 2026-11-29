// Each open editor owns one journal. A Web Lock releases on renderer destruction
// as well as normal unmount, so another window can recover an abandoned journal.
export type Draft = {
  files: Record<string, string>;
  base: Record<string, string | null>;
};
type Entry = {
  scope: string;
  writer: string;
  revision: string;
  /** Increased under the exclusive writer lease. Older journals have only at. */
  sequence?: number;
  at: number;
  draft: Draft;
};
const store = "drafts";
const prefix = "apex-design-pending:";
const scopePrefix = (scope: string) => prefix + JSON.stringify(scope) + "/";
const rowKey = (scope: string, writer: string) => scopePrefix(scope) + writer;
let opening: Promise<IDBDatabase> | undefined;
function database() {
  return (opening ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("apex-design-drafts", 1);
    request.onupgradeneeded = () =>
      request.result.createObjectStore(store).createIndex("scope", "scope");
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => {
      opening = undefined;
      reject(request.error);
    };
  }));
}

async function rows(db: IDBDatabase | null, scope: string) {
  const entries = new Map<string, Entry>();
  if (db) {
    const saved = await new Promise<Entry[]>((resolve, reject) => {
      const request = db
        .transaction(store)
        .objectStore(store)
        .index("scope")
        .getAll(scope);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    for (const row of saved) entries.set(row.writer, row);
  }
  // A window may have closed before its last IndexedDB transaction committed.
  // Conversely, a quota failure may leave an older write-ahead copy behind.
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i);
    if (!key?.startsWith(scopePrefix(scope))) continue;
    const raw = localStorage.getItem(key);
    if (!raw) continue;
    try {
      const row: Entry = JSON.parse(raw);
      if (row.scope !== scope || !row.draft?.files || !row.draft.base) continue;
      const saved = entries.get(row.writer);
      // A tie favors the synchronous copy. Legacy records only had timestamps.
      if (!saved || (row.sequence ?? 0) > (saved.sequence ?? 0) ||
          ((row.sequence ?? 0) === (saved.sequence ?? 0) && row.at >= saved.at))
        entries.set(row.writer, row);
    } catch {
      /* Recover other drafts even if this entry is corrupt. */
    }
  }
  return [...entries.values()]
    .filter((row) => Object.keys(row.draft.files).length)
    .sort((a, b) => b.at - a.at);
}

function lease(name: string) {
  return new Promise<(() => void) | null>((resolve, reject) => {
    void navigator.locks
      .request(name, { ifAvailable: true }, (lock) => {
        if (!lock) {
          resolve(null);
          return;
        }
        return new Promise<void>((release) => resolve(release));
      })
      .catch(reject);
  });
}

export async function openDraftJournal(
  scope: string,
  cancelled: () => boolean,
) {
  const db = await database().catch(() => null);
  const candidates = await rows(db, scope);
  const newWriter = crypto.randomUUID();
  for (const writer of [...candidates.map((row) => row.writer), newWriter]) {
    if (cancelled()) return;
    const key = rowKey(scope, writer);
    const unlock = await lease(key);
    if (!unlock) continue;
    let released = false;
    const release = () => {
      released = true;
      unlock();
    };
    try {
      // Read again under the lock: a previous owner may have saved, or written
      // a later revision, between enumeration and acquiring this lease.
      const row =
        writer === newWriter
          ? undefined
          : (await rows(db, scope)).find((entry) => entry.writer === writer);
      if (cancelled() || (writer !== newWriter && !row)) {
        release();
        continue;
      }
      const walKey = key;
      let sequence = row?.sequence ?? 0;
      async function hasOtherDrafts() {
        const entries = await rows(db, scope);
        const locks = await navigator.locks.query();
        const held = new Set(locks.held?.map((lock) => lock.name));
        return entries.some(
          (entry) =>
            entry.writer !== writer &&
            Object.keys(entry.draft.files).length > 0 &&
            !held.has(rowKey(scope, entry.writer)),
        );
      }
      function write(draft: Draft): Promise<void> {
        const entry: Entry = {
          scope,
          writer,
          revision: crypto.randomUUID(),
          sequence: ++sequence,
          at: Date.now(),
          draft,
        };
        let staged = false;
        let previousRevision: string | undefined;
        try {
          previousRevision = JSON.parse(
            localStorage.getItem(walKey) ?? "null",
          )?.revision;
          localStorage.setItem(walKey, JSON.stringify(entry));
          staged = true;
        } catch {
          /* IndexedDB has a larger quota. */
        }
        if (!db)
          return staged
            ? Promise.resolve()
            : Promise.reject(new Error("Draft storage unavailable"));
        return new Promise((resolve, reject) => {
          const tx = db.transaction(store, "readwrite", {
            durability: "strict",
          });
          const bucket = tx.objectStore(store);
          // If even the clear could not replace the WAL, retain its ordered
          // tombstone in IndexedDB so a closed window cannot resurrect it.
          if (Object.keys(draft.files).length || !staged) bucket.put(entry, key);
          else bucket.delete(key);
          tx.oncomplete = () => {
            // A newer keystroke may already have its own pending transaction.
            if (
              !released &&
              JSON.parse(localStorage.getItem(walKey) ?? "null")?.revision ===
                (staged ? entry.revision : previousRevision)
            )
              localStorage.removeItem(walKey);
            resolve();
          };
          tx.onabort = () => (staged ? resolve() : reject(tx.error));
        });
      }
      return { draft: row?.draft, write, release, hasOtherDrafts };
    } catch (error) {
      release();
      throw error;
    }
  }
}
