// Label edits and deletions the local neural trainer has not confirmed yet.
//
// The browser library is the source of truth. When a take is relabelled or
// deleted there, the trainer must hear about it too, or it keeps training on a
// take you removed. If the trainer is busy or down, the edit stays in this queue
// (saved in localStorage so a reload keeps it) and is retried before training.

const KEY = 'subvocal:neural-pending'
const SAFE_ID = /^[A-Za-z0-9_-]{1,80}$/

function load(storage) {
  try {
    const raw = JSON.parse(storage.getItem(KEY) || '{}')
    const out = {}
    for (const [id, label] of Object.entries(raw || {})) {
      if (SAFE_ID.test(id) && (label === null || typeof label === 'string')) out[id] = label
    }
    return out
  } catch {
    return {}
  }
}

const wait = ms => new Promise(resolve => setTimeout(resolve, ms))

// send(id, label) applies one edit on the trainer (label null = delete) and
// resolves with the trainer's reply, or throws.
export function neuralEditQueue(storage, send, { retryDelays = [400, 1200] } = {}) {
  let pending = load(storage)
  const save = () => {
    if (Object.keys(pending).length) storage.setItem(KEY, JSON.stringify(pending))
    else storage.removeItem(KEY)
  }

  async function attempt(id) {
    const label = pending[id]
    for (let i = 0; ; i++) {
      try {
        const reply = await send(id, label)
        // A newer edit to the same take may have arrived while this one was in flight.
        if (pending[id] === label) {
          delete pending[id]
          save()
        }
        return reply
      } catch (error) {
        if (i >= retryDelays.length) throw error
        await wait(retryDelays[i])
      }
    }
  }

  return {
    get size() { return Object.keys(pending).length },
    has: id => Object.hasOwn(pending, id),
    // Record the edit first, then try to deliver it with retries.
    // Resolves { ok: true, reply } or { ok: false, error }; never throws.
    async push(id, label) {
      if (!SAFE_ID.test(id)) return { ok: false, error: Error('Invalid take id') }
      pending[id] = label ?? null
      save()
      try {
        return { ok: true, reply: await attempt(id) }
      } catch (error) {
        return { ok: false, error }
      }
    },
    // Retry everything still waiting. Resolves with the last trainer reply and
    // how many edits are still undelivered.
    async flush() {
      let reply = null
      for (const id of Object.keys(pending)) {
        try { reply = await attempt(id) } catch { /* stays queued */ }
      }
      return { reply, remaining: Object.keys(pending).length }
    }
  }
}
