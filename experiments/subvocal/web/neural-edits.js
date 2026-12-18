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

  // Sends for one take run one at a time, and every send (including each
  // retry) reads the newest pending label for that take. A slow or retried
  // older edit can therefore never land on the trainer after a newer one.
  const chains = {}
  function deliver(id) {
    const run = (chains[id] || Promise.resolve()).catch(() => {}).then(() => attempt(id))
    chains[id] = run
    run.catch(() => {}).finally(() => { if (chains[id] === run) delete chains[id] })
    return run
  }

  async function attempt(id) {
    for (let i = 0; ; i++) {
      // An earlier send for this take may already have delivered the newest edit.
      if (!Object.hasOwn(pending, id)) return null
      const label = pending[id]
      try {
        const reply = await send(id, label)
        // A newer edit may have arrived while this one was in flight; it is
        // queued behind us and will be sent next.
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
        return { ok: true, reply: await deliver(id) }
      } catch (error) {
        return { ok: false, error }
      }
    },
    // Retry everything still waiting. Resolves with the last trainer reply and
    // how many edits are still undelivered.
    async flush() {
      let reply = null
      for (const id of Object.keys(pending)) {
        try { reply = (await deliver(id)) ?? reply } catch { /* stays queued */ }
      }
      return { reply, remaining: Object.keys(pending).length }
    }
  }
}
