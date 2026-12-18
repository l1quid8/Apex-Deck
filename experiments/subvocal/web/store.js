// Keep the large pixel and lip-shape buffers separate from the catalog.
// Browsing the catalog never pulls the entire video library into memory.
// A single transaction covers each edit.
import { reorderLegacyShape } from './landmarks.js'
import { shapeFeatures, SHAPE_LENGTH } from './model.js'
let db
const request = req => new Promise((resolve, reject) => {
  req.onsuccess = () => resolve(req.result)
  req.onerror = () => reject(req.error)
})

export async function openStudio() {
  const open = indexedDB.open('subvocal-studio', 1)
  open.onupgradeneeded = () => open.result.createObjectStore('library')
  db = await request(open)
  const catalog = await read('catalog') ?? { revision: 0, samples: [], models: [], version: 0 }
  return await migrateInlineShapes(catalog)
}

// Takes recorded before lip-shape buffers moved out of the catalog kept their
// shapes inline on the catalog row. Move each buffer to its own key, reorder
// its inner lip points to the corrected landmark order, recompute the derived
// contour features and strip the inline copy from the catalog in one
// transaction, so the next write cannot delete the only copy.
async function migrateInlineShapes(catalog) {
  const legacy = catalog.samples.filter(row => row.shapes)
  if (!legacy.length) return catalog
  const buffers = new Map()
  const samples = catalog.samples.map(row => {
    if (!row.shapes) return row
    const { shapes, ...rest } = row
    const reordered = reorderLegacyShape(shapes)
    buffers.set(row.id, reordered)
    try {
      rest.shapeVector = shapeFeatures(reordered, reordered.length / SHAPE_LENGTH)
    } catch {
      delete rest.shapeVector
    }
    return rest
  })
  return new Promise((resolve, reject) => {
    const tx = db.transaction('library', 'readwrite')
    const store = tx.objectStore('library')
    const current = store.get('revision')
    const revision = (catalog.revision ?? 0) + 1
    const updated = { ...catalog, revision, samples }
    tx.oncomplete = () => resolve(updated)
    tx.onabort = () => reject(tx.error || Error('Library changed in another tab. Reload before editing.'))
    current.onsuccess = () => {
      if ((current.result ?? 0) !== (catalog.revision ?? 0)) return tx.abort()
      for (const row of legacy) store.put(buffers.get(row.id), row.id + ':shapes')
      store.put(updated, 'catalog')
      store.put(revision, 'revision')
    }
  })
}

export function read(key) {
  return request(db.transaction('library').objectStore('library').get(key))
}

// Write the whole library atomically. `pixels` is the 88x88 mouth-crop buffer
// for the take being added; `shapes` is its optional flat lip-shape buffer
// (stored out-of-line so the catalog stays small). Passing `deleteId` removes
// that take and both of its buffers.
export function write(next, { id, pixels, shapes, deleteId } = {}) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction('library', 'readwrite')
    const store = tx.objectStore('library')
    const current = store.get('revision')
    const revision = next.revision + 1
    const updated = { ...next, revision }
    tx.oncomplete = () => resolve(updated)
    tx.onabort = () => reject(tx.error || Error('Library changed in another tab. Reload before editing.'))
    current.onsuccess = () => {
      if ((current.result ?? 0) !== next.revision) return tx.abort()
      if (deleteId) {
        store.delete(deleteId)
        store.delete(deleteId + ':shapes')
      }
      if (pixels) store.add(pixels, id)
      if (shapes) store.add(shapes, id + ':shapes')
      store.put(updated, 'catalog')
      store.put(revision, 'revision')
    }
  })
}
