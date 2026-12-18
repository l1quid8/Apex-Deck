import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtempSync, rmSync, writeFileSync, chmodSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { test } from 'node:test'
import { createGate } from './web/calibration.js'
import { features, shapeFeatures, SHAPE_LENGTH } from './web/model.js'

async function freePort() {
  const server = createServer()
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const { port } = server.address()
  await new Promise(resolve => server.close(resolve))
  return port
}

test('subtle and medium sensitivity gates capture minor lip movements using resting baseline', () => {
  const frame = (time, inner, outer, width, lip = 0.04) => ({
    time, received: time,
    measures: Float32Array.from([inner, outer, width, lip, lip])
  })
  const subtle = createGate({ sensitivity: 'subtle' })
  // 700 ms resting baseline at 25 Hz
  let last
  for (let i = 0; i < 18; i++) last = subtle.push(frame(i * 40, 0.01, 0.04, 0.25, 0.04))
  assert.equal(last.phase, 'ready')

  // Minor lip movement: inner gap shifts only 0.007 (well below full's 0.016!)
  let sawRecording = false
  for (let i = 18; i < 28; i++) {
    last = subtle.push(frame(i * 40, 0.017, 0.048, 0.256, 0.045))
    if (last.phase === 'recording') sawRecording = true
  }
  assert.ok(sawRecording, 'subtle gate should trigger on minor 0.007 inner-lip shift')

  // Return to rest for 600 ms -> take completes
  let completed = null
  for (let i = 28; i < 46; i++) {
    last = subtle.push(frame(i * 40, 0.01, 0.04, 0.25, 0.04))
    if (last.phase === 'complete') { completed = last; break }
  }
  assert.ok(completed, 'subtle gate should complete cleanly after returning to rest')
  assert.ok(completed.frames.length >= 10)

  // Verify Spacebar manual trigger captures even minimal motion
  const manual = createGate({ sensitivity: 'subtle' })
  for (let i = 0; i < 18; i++) manual.push(frame(i * 40, 0.01, 0.04, 0.25))
  assert.equal(manual.trigger().phase, 'recording')
  for (let i = 18; i < 32; i++) manual.push(frame(i * 40, 0.011, 0.041, 0.251))
  const forced = manual.trigger()
  assert.equal(forced.phase, 'complete')
})

test('subtle sensitivity feature extraction accepts minor movement while still rejecting static clips', () => {
  const frames = 24
  // Static clip must still throw even in subtle mode
  assert.throws(() => features(new Uint8Array(88 * 88 * frames).fill(128), { sensitivity: 'subtle' }), /movement/)
  const stillShapes = Array.from({ length: frames }, () => new Float32Array(SHAPE_LENGTH).fill(0.1))
  assert.throws(() => shapeFeatures(stillShapes, frames, { sensitivity: 'subtle' }), /movement/)

  // Minor movement: 5-gray-level mouth patch shift and 0.003 landmark shift
  const pixels = new Uint8Array(88 * 88 * frames).fill(120)
  const shapes = []
  for (let t = 0; t < frames; t++) {
    const phase = t >= 6 && t <= 18 ? Math.sin(Math.PI * (t - 6) / 12) : 0
    for (let y = 34; y < 50; y++) {
      for (let x = 28; x < 60; x++) {
        pixels[t * 88 * 88 + y * 88 + x] = Math.round(120 - 12 * phase)
      }
    }
    const s = new Float32Array(SHAPE_LENGTH).fill(0.1)
    for (let i = 1; i < SHAPE_LENGTH; i += 2) s[i] += 0.004 * phase
    shapes.push(s)
  }
  const v = features(pixels, { sensitivity: 'subtle' })
  const sv = shapeFeatures(shapes, frames, { sensitivity: 'subtle' })
  assert.ok(v.length > 0 && sv.length > 0)
})

test('zero-friction gateway discovers Deck models dynamically and accepts same-origin requests without manual access code', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'subvocal-gw-'))
  const keyFile = join(dir, 'gateway-key')
  const key = 'apx_sk_dummy_test_key_00000000000000000000'
  writeFileSync(keyFile, key + '\n')
  chmodSync(keyFile, 0o600)

  const upstreamCalls = []
  const upstream = createServer(async (req, res) => {
    const chunks = []
    for await (const c of req) chunks.push(c)
    upstreamCalls.push({ method: req.method, url: req.url, auth: req.headers.authorization })
    res.writeHead(200, { 'Content-Type': 'application/json' })
    if (req.url === '/v1/models') {
      res.end(JSON.stringify({ data: [{ id: 'codex/gpt-6-luna' }, { id: 'claude/sonnet' }] }))
      return
    }
    res.end(JSON.stringify({
      choices: [{
        message: {
          content: JSON.stringify({
            phrases: ['pan left slightly', 'zoom in gently'],
            tip: 'Keep subtle lip rounding steady.'
          })
        }
      }]
    }))
  })
  upstream.listen(0, '127.0.0.1')
  await once(upstream, 'listening')
  const upstreamPort = upstream.address().port
  const port = await freePort()
  const origin = `http://127.0.0.1:${port}`
  const env = {
    ...process.env,
    PORT: String(port),
    SUBVOCAL_ORIGIN: origin,
    SUBVOCAL_GATEWAY_PORT: String(upstreamPort),
    SUBVOCAL_GATEWAY_KEY_FILE: keyFile,
    SUBVOCAL_NEURAL: '0'
  }
  for (const k of ['SUBVOCAL_COACH_CODE', 'SUBVOCAL_GATEWAY_KEY', 'SUBVOCAL_MODELS']) delete env[k]

  const child = spawn(process.execPath, ['server.js'], { cwd: new URL('.', import.meta.url), env, stdio: 'ignore' })
  try {
    let statusRes
    for (let i = 0; i < 60; i++) {
      try { statusRes = await fetch(`${origin}/api/status`); if (statusRes.ok) break } catch {}
      await delay(50)
    }
    assert.ok(statusRes?.ok)
    const status = await statusRes.json()
    assert.equal(status.coach.live, true)
    assert.equal(status.coach.requiresCode, false)
    assert.deepEqual(status.coach.models, ['codex/gpt-6-luna', 'claude/sonnet'])

    // Same-origin POST succeeds with NO Authorization header
    const ok = await fetch(`${origin}/coach`, {
      method: 'POST',
      headers: { Origin: origin, 'Content-Type': 'application/json', 'Sec-Fetch-Site': 'same-origin' },
      body: JSON.stringify({
        model: 'claude/sonnet',
        mode: 'foundation',
        phrases: ['move the window', 'stop right there'],
        observations: ['Round 1.']
      })
    })
    assert.equal(ok.status, 200)
    assert.deepEqual(await ok.json(), {
      phrases: ['pan left slightly', 'zoom in gently'],
      tip: 'Keep subtle lip rounding steady.'
    })

    // Cross-site request is rejected even without a code
    const badOrigin = await fetch(`${origin}/coach`, {
      method: 'POST',
      headers: { Origin: 'https://evil.example', 'Content-Type': 'application/json' },
      body: JSON.stringify({
        model: 'claude/sonnet',
        mode: 'foundation',
        phrases: ['move the window', 'stop right there'],
        observations: []
      })
    })
    assert.equal(badOrigin.status, 403)

    const badFetchSite = await fetch(`${origin}/coach`, {
      method: 'POST',
      headers: { Origin: origin, 'Content-Type': 'application/json', 'Sec-Fetch-Site': 'cross-site' },
      body: JSON.stringify({
        model: 'claude/sonnet',
        mode: 'foundation',
        phrases: ['move the window', 'stop right there'],
        observations: []
      })
    })
    assert.equal(badFetchSite.status, 403)
    assert.ok(upstreamCalls.every(c => c.auth === `Bearer ${key}`))
  } finally {
    child.kill()
    await once(child, 'exit').catch(() => {})
    upstream.close()
    rmSync(dir, { recursive: true, force: true })
  }
})

test('from-scratch PyTorch neural backend trains on minor lip movements, predicts, and purges invalidated models', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'subvocal-neural-'))
  const port = await freePort()
  const origin = `http://127.0.0.1:${port}`
  const env = { ...process.env, PORT: String(port), SUBVOCAL_ORIGIN: origin, SUBVOCAL_DATA_DIR: dir }
  delete env.SUBVOCAL_NEURAL

  const child = spawn(process.execPath, ['server.js'], { cwd: new URL('.', import.meta.url), env, stdio: 'ignore' })
  try {
    let status
    for (let i = 0; i < 120; i++) {
      try {
        const res = await fetch(`${origin}/api/status`)
        if (res.ok) {
          status = await res.json()
          if (status.neural?.available) break
        }
      } catch {}
      await delay(150)
    }
    if (!status?.neural?.available) {
      t.skip('PyTorch venv not installed on this runner')
      return
    }
    assert.equal(status.neural.architecture, 'SubvocalNet-DualStream-BiGRU')

    const makeTake = (id, label, isTest, pattern) => {
      const frames = 22
      const pixels = new Uint8Array(frames * 88 * 88)
      const shapes = new Float32Array(frames * SHAPE_LENGTH)
      for (let f = 0; f < frames; f++) {
        const envPhase = f >= 5 && f <= 16 ? Math.sin(Math.PI * (f - 5) / 11) : 0
        pixels.fill(120, f * 88 * 88, (f + 1) * 88 * 88)
        for (let y = 36; y < 50; y++) {
          for (let x = 28; x < 60; x++) {
            const delta = pattern === 0 ? -14 * envPhase : 14 * envPhase
            pixels[f * 88 * 88 + y * 88 + x] = Math.round(120 + delta)
          }
        }
        for (let i = 0; i < SHAPE_LENGTH; i++) {
          const base = (i / SHAPE_LENGTH - 0.5) * 0.3
          const shift = pattern === 0 ? -0.008 * envPhase : 0.008 * envPhase
          shapes[f * SHAPE_LENGTH + i] = base + shift
        }
      }
      const shpBytes = Buffer.from(shapes.buffer, shapes.byteOffset, shapes.byteLength)
      return {
        id, label, test: isTest, frames, fps: 25, sensitivity: 'subtle', created: Date.now(),
        pixels: Buffer.from(pixels).toString('base64'),
        shapes: shpBytes.toString('base64')
      }
    }

    const headers = { Origin: origin, 'Content-Type': 'application/json', 'Sec-Fetch-Site': 'same-origin' }
    const dataset = [
      makeTake('a1', 'move left', false, 0),
      makeTake('a2', 'move left', false, 0),
      makeTake('a3', 'move left', false, 0),
      makeTake('at', 'move left', true, 0),
      makeTake('b1', 'scroll down', false, 1),
      makeTake('b2', 'scroll down', false, 1),
      makeTake('b3', 'scroll down', false, 1),
      makeTake('bt', 'scroll down', true, 1),
    ]
    for (const sample of dataset) {
      const res = await fetch(`${origin}/api/neural/samples`, { method: 'POST', headers, body: JSON.stringify(sample) })
      assert.equal(res.status, 200)
    }

    const trainRes = await fetch(`${origin}/api/neural/train`, {
      method: 'POST', headers, body: JSON.stringify({ mode: 'combined', maxEpochs: 35 })
    })
    assert.equal(trainRes.status, 200)
    const trained = await trainRes.json()
    assert.equal(trained.model.version, 1)
    assert.equal(trained.model.engine, 'neural')
    assert.deepEqual(trained.model.labels, ['move left', 'scroll down'])
    assert.equal(trained.evaluation.trials.length, 2)
    assert.equal(trained.evaluation.correct, 2, 'SubvocalNet should recognize both held-out subtle test takes')

    // Live inference on a fresh minor-movement clip
    const fresh = makeTake('fresh', 'move left', true, 0)
    const predRes = await fetch(`${origin}/api/neural/predict`, {
      method: 'POST', headers,
      body: JSON.stringify({ version: 1, frames: fresh.frames, pixels: fresh.pixels, shapes: fresh.shapes })
    })
    assert.equal(predRes.status, 200)
    const pred = await predRes.json()
    assert.equal(pred.label, 'move left')
    assert.ok(pred.confidence > 0.7)

    // Deleting a training take must invalidate & remove v1
    const delRes = await fetch(`${origin}/api/neural/samples/update`, {
      method: 'POST', headers, body: JSON.stringify({ id: 'a1', label: null })
    })
    assert.equal(delRes.status, 200)
    const delData = await delRes.json()
    assert.deepEqual(delData.removedModels, [1])
    assert.deepEqual(delData.models, [])
  } finally {
    child.kill()
    await once(child, 'exit').catch(() => {})
    rmSync(dir, { recursive: true, force: true })
  }
})
