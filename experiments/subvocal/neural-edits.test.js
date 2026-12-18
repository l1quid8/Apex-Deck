import assert from 'node:assert/strict'
import { test } from 'node:test'
import { neuralEditQueue } from './web/neural-edits.js'

function memoryStorage() {
  const map = new Map()
  return {
    getItem: key => map.has(key) ? map.get(key) : null,
    setItem: (key, value) => map.set(key, String(value)),
    removeItem: key => map.delete(key)
  }
}

test('an edit the trainer accepts is not left in the queue', async () => {
  const storage = memoryStorage()
  const sent = []
  const queue = neuralEditQueue(storage, async (id, label) => { sent.push([id, label]); return { models: [] } })
  const out = await queue.push('take-1', null)
  assert.equal(out.ok, true)
  assert.deepEqual(sent, [['take-1', null]])
  assert.equal(queue.size, 0)
  assert.equal(storage.getItem('subvocal:neural-pending'), null)
})

test('a busy trainer is retried, then the edit is kept and reported as not delivered', async () => {
  const storage = memoryStorage()
  let calls = 0
  let up = false
  const queue = neuralEditQueue(storage, async () => {
    calls++
    if (!up) throw Error('Neural operation timed out')
    return { models: [] }
  }, { retryDelays: [1, 1] })
  const out = await queue.push('take-2', 'open the door')
  assert.equal(out.ok, false)
  assert.equal(calls, 3, 'one try plus two retries')
  assert.equal(queue.size, 1)

  // A reload sees the same pending edit.
  const reloaded = neuralEditQueue(storage, async (id, label) => {
    assert.deepEqual([id, label], ['take-2', 'open the door'])
    return { models: [] }
  }, { retryDelays: [] })
  assert.equal(reloaded.size, 1)
  assert.deepEqual(await reloaded.flush(), { reply: { models: [] }, remaining: 0 })
  assert.equal(storage.getItem('subvocal:neural-pending'), null)

  up = true
  assert.equal((await queue.flush()).remaining, 0)
})

test('a later delete replaces an undelivered relabel of the same take', async () => {
  const storage = memoryStorage()
  let fail = true
  const sent = []
  const queue = neuralEditQueue(storage, async (id, label) => {
    if (fail) throw Error('busy')
    sent.push([id, label])
    return {}
  }, { retryDelays: [] })
  await queue.push('take-3', 'scroll down')
  await queue.push('take-3', null)
  fail = false
  await queue.flush()
  assert.deepEqual(sent, [['take-3', null]])
})

test('corrupt or unsafe stored entries are ignored', () => {
  const storage = memoryStorage()
  storage.setItem('subvocal:neural-pending', JSON.stringify({ 'ok-id': 'hi', '../etc': null, bad: 5 }))
  const queue = neuralEditQueue(storage, async () => ({}))
  assert.equal(queue.size, 1)
  assert.equal(queue.has('ok-id'), true)
  storage.setItem('subvocal:neural-pending', '{not json')
  assert.equal(neuralEditQueue(storage, async () => ({})).size, 0)
})

test('an older edit being retried never lands after a newer edit of the same take', async () => {
  const storage = memoryStorage()
  storage.setItem('subvocal:neural-pending', JSON.stringify({ 'take-1': 'old label' }))
  const sent = []
  let failNext = true
  const queue = neuralEditQueue(storage, async (id, label) => {
    if (failNext) { failNext = false; throw Error('busy') }
    sent.push([id, label])
    return { label }
  }, { retryDelays: [30] })
  // Page load: the stored edit fails once and waits to retry.
  const flushing = queue.flush()
  await new Promise(resolve => setTimeout(resolve, 5))
  // You relabel the same take while that retry is waiting.
  const pushed = await queue.push('take-1', 'new label')
  const flushed = await flushing
  assert.equal(pushed.ok, true)
  assert.equal(flushed.remaining, 0)
  assert.equal(sent.at(-1)[1], 'new label', 'the trainer must end with the newest label')
  assert.ok(!sent.some(([, label]) => label === 'old label'), 'the stale label is never sent')
  assert.equal(queue.size, 0)
})

test('an edit made while an older one is in flight is still delivered', async () => {
  const storage = memoryStorage()
  const sent = []
  let release
  const gate = new Promise(resolve => { release = resolve })
  const queue = neuralEditQueue(storage, async (id, label) => {
    sent.push(label)
    if (label === 'first') await gate
    return {}
  }, { retryDelays: [] })
  const first = queue.push('take-4', 'first')
  while (!sent.length) await new Promise(resolve => setTimeout(resolve, 1))
  const second = queue.push('take-4', 'second')
  release()
  assert.equal((await first).ok, true)
  assert.equal((await second).ok, true)
  assert.deepEqual(sent, ['first', 'second'])
  assert.equal(queue.size, 0)
})
