import assert from 'node:assert/strict'
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { neuralBackend } from './neural.js'

// A stand-in for the Python worker: same line protocol, no Torch.
// `hang` never answers (a stuck training run). `status` reports the worker's pid.
// With NOISY set, it writes 1 MB to stderr before saying it is ready, which
// blocks forever if nobody reads the pipe.
const FAKE_WORKER = `#!/usr/bin/env node
if (process.env.NOISY) {
  const line = 'UserWarning: '.padEnd(1023, 'x') + '\\n'
  for (let i = 0; i < 1024; i++) require('fs').writeSync(2, line) // blocks like Python does when the pipe is full
}
process.stdout.write(JSON.stringify({ ready: true, status: { available: true, pid: process.pid } }) + '\\n')
let buf = ''
process.stdin.setEncoding('utf8')
process.stdin.on('data', chunk => {
  buf += chunk
  let i
  while ((i = buf.indexOf('\\n')) >= 0) {
    const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1)
    if (msg.op === 'hang') continue
    process.stdout.write(JSON.stringify({ reqId: msg.reqId, ok: true, data: { pid: process.pid } }) + '\\n')
  }
})
`

function fakeEnv(extra = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'subvocal-worker-'))
  const python = join(dir, 'fake-python')
  writeFileSync(python, FAKE_WORKER)
  chmodSync(python, 0o755)
  return { dir, env: { SUBVOCAL_PYTHON: python, SUBVOCAL_DATA_DIR: dir, ...extra } }
}

test('a timed-out request restarts the worker so later requests do not queue behind it', async () => {
  const { dir, env } = fakeEnv()
  const backend = neuralBackend(env)
  try {
    const first = await backend.call('status', {}, 2_000)
    await assert.rejects(backend.call('hang', {}, 300), /timed out/)
    const second = await backend.call('status', {}, 2_000)
    assert.notEqual(second.pid, first.pid, 'a fresh worker should answer after the timeout')
  } finally {
    backend.close()
    rmSync(dir, { recursive: true, force: true })
  }
})

test('a queued request that times out does not kill the work ahead of it', async () => {
  const { dir, env } = fakeEnv()
  const backend = neuralBackend(env)
  try {
    const before = await backend.call('status', {}, 2_000)
    const slow = backend.call('hang', {}, 1_500)
    await new Promise(resolve => setTimeout(resolve, 50))
    // Status answers from the last known state instead of queueing behind the slow call.
    const status = await backend.status()
    assert.equal(status.busy, true)
    await assert.rejects(slow, /timed out/)
    const after = await backend.call('status', {}, 2_000)
    assert.notEqual(after.pid, before.pid)
  } finally {
    backend.close()
    rmSync(dir, { recursive: true, force: true })
  }
})

test('worker stderr is drained so heavy warnings cannot stall it', async () => {
  const { dir, env } = fakeEnv({ NOISY: '1' })
  const prev = process.env.NOISY
  process.env.NOISY = '1' // the worker inherits process.env
  const backend = neuralBackend(env, { bootTimeoutMs: 5_000 })
  try {
    const out = await backend.call('status', {}, 2_000)
    assert.ok(out.pid > 0)
  } finally {
    backend.close()
    if (prev === undefined) delete process.env.NOISY
    else process.env.NOISY = prev
    rmSync(dir, { recursive: true, force: true })
  }
})
