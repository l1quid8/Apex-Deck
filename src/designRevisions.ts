// Device-local history is keyed by the same host, worktree and path as the editor.
export type Revision = {
  id: number;
  at: number;
  files: Record<string, string>;
};
let store: Promise<IDBDatabase> | undefined;
function openStore() {
  if (!store)
    store = new Promise<IDBDatabase>((resolve, reject) => {
      const req = indexedDB.open("apex-design-revisions", 1);
      req.onupgradeneeded = () => req.result.createObjectStore("designs");
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => {
        store = undefined;
        reject(req.error);
      };
    });
  return store;
}
export async function readRevisions(key: string): Promise<Revision[]> {
  const db = await openStore();
  return new Promise((resolve, reject) => {
    const req = db.transaction("designs").objectStore("designs").get(key);
    req.onsuccess = () => resolve(req.result ?? []);
    req.onerror = () => reject(req.error);
  });
}
export async function recordRevision(
  key: string,
  files: Record<string, string>,
) {
  const db = await openStore();
  await new Promise<void>((resolve, reject) => {
    const tx = db.transaction("designs", "readwrite");
    const bucket = tx.objectStore("designs");
    const req = bucket.get(key);
    req.onsuccess = () => {
      const rows: Revision[] = req.result ?? [];
      const previous = rows.at(-1);
      const names = Object.keys(files);
      if (
        previous &&
        Object.keys(previous.files).length === names.length &&
        names.every((file) => previous.files[file] === files[file])
      )
        return;
      rows.push({ id: (previous?.id ?? 0) + 1, at: Date.now(), files });
      let bytes = 0;
      let start = rows.length;
      for (let i = rows.length - 1; i >= 0 && rows.length - i <= 20; i--) {
        bytes += Object.values(rows[i].files).reduce(
          (n, s) => n + s.length * 2,
          0,
        );
        if (i !== rows.length - 1 && bytes > 64 * 1024 * 1024) break;
        start = i;
      }
      bucket.put(rows.slice(start), key);
    };
    tx.oncomplete = () => resolve();
    tx.onabort = () =>
      reject(tx.error ?? new Error("Could not record design revision."));
  });
}
