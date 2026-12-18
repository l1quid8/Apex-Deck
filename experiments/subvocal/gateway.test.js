import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'
import { after, before, test } from 'node:test'

const coachCode = 'dummy-coach-session-code-not-a-real-secret-2026'
const gatewayKey = 'dummy-upstream-gateway-key-not-a-real-secret'
const model = 'codex/gpt-6-luna'
const expected = { phrases: ['move the window', 'stop right there'], tip: 'Keep the final word clear.' }

async function freePort() {
  const server = createServer()
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const { port } = server.address()
  await new Promise(resolve => server.close(resolve))
  return port
}

function mockGateway() {
  const calls = []
  let releaseHeld
  let holdNext = false
  let enteredHold
  const server = createServer(async (req, res) => {
    const chunks = []
    for await (const chunk of req) chunks.push(chunk)
    const raw = Buffer.concat(chunks).toString('utf8')
    let body
    try { body = JSON.parse(raw) } catch { body = null }
    calls.push({ method: req.method, url: req.url, authorization: req.headers.authorization, body })
    if (holdNext) {
      holdNext = false
      enteredHold?.()
      await new Promise(resolve => { releaseHeld = resolve })
    }
    res.writeHead(200, { 'Content-Type': 'application/json' })
    res.end(JSON.stringify({ choices: [{ message: { content: JSON.stringify(expected) } }] }))
  })
  return {
    server,
    calls,
    hold() {
      holdNext = true
      return new Promise(resolve => { enteredHold = resolve })
    },
    release() { releaseHeld?.() },
  }
}

async function startApp({ configured = true, gatewayPort } = {}) {
  const port = await freePort()
  const origin = `http://127.0.0.1:${port}`
  const env = { ...process.env, PORT: String(port) }
  for (const key of ['SUBVOCAL_ORIGIN', 'SUBVOCAL_GATEWAY_PORT', 'SUBVOCAL_GATEWAY_KEY', 'SUBVOCAL_COACH_CODE', 'SUBVOCAL_MODELS']) delete env[key]
  if (configured) Object.assign(env, {
    SUBVOCAL_ORIGIN: origin,
    SUBVOCAL_GATEWAY_PORT: String(gatewayPort),
    SUBVOCAL_GATEWAY_KEY: gatewayKey,
    SUBVOCAL_COACH_CODE: coachCode,
    SUBVOCAL_MODELS: model,
  })
  const child = spawn(process.execPath, ['server.js'], { cwd: new URL('.', import.meta.url), env, stdio: 'ignore' })
  const url = `${origin}/coach`
  let ready = false
  for (let i = 0; i < 100; i++) {
    if (child.exitCode !== null) throw new Error(`server exited during startup with ${child.exitCode}`)
    try {
      const response = await fetch(`${origin}/coach/models`)
      if (response.status === 200 || response.status === 404) { ready = true; break }
    } catch {}
    await delay(50)
  }
  assert.ok(ready, 'Studio server should start and answer its coach route')
  return { child, origin, url, stop: () => new Promise(resolve => { child.once('exit', resolve); child.kill() }) }
}

function coachRequest(url, { origin, code = coachCode, body = {}, headers = {} } = {}) {
  return fetch(url, {
    method: 'POST',
    headers: {
      ...(origin === undefined ? {} : { Origin: origin }),
      'Content-Type': 'application/json',
      ...(code === null ? {} : { Authorization: `Bearer ${code}` }),
      ...headers,
    },
    body: JSON.stringify(body),
  })
}

const validBody = () => ({
  model,
  mode: 'foundation',
  phrases: ['move the window', 'stop right there'],
  observations: ['score 0.72', 'score 0.64'],
})

let gateway
let gatewayPort
let app

before(async () => {
  gateway = mockGateway()
  gateway.server.listen(0, '127.0.0.1')
  await once(gateway.server, 'listening')
  gatewayPort = gateway.server.address().port
  app = await startApp({ gatewayPort })
})

after(async () => {
  await app?.stop()
  gateway?.server.close()
})

test('configured model list is available without exposing gateway credentials', async () => {
  const response = await fetch(`${app.origin}/coach/models`)
  assert.equal(response.status, 200)
  assert.deepEqual(await response.json(), { models: [model] })
  assert.equal(gateway.calls.length, 0)
})

test('a valid coach request returns only a strictly parsed suggestion and uses the server key', async () => {
  const response = await coachRequest(app.url, { origin: app.origin, body: validBody() })
  assert.equal(response.status, 200)
  assert.deepEqual(await response.json(), expected)
  assert.equal(gateway.calls.length, 1)
  const call = gateway.calls[0]
  assert.equal(call.method, 'POST')
  assert.equal(call.url, '/v1/chat/completions')
  assert.equal(call.authorization, `Bearer ${gatewayKey}`)
  assert.ok(call.body && typeof call.body === 'object')
  assert.equal(JSON.stringify(call.body).includes(coachCode), false)
  assert.equal(JSON.stringify(call.body).includes(gatewayKey), false)
  assert.equal(JSON.stringify(call.body).includes('pixel'), false)
  assert.equal(JSON.stringify(call.body).includes('weight'), false)
})

test('disabled configuration returns 404 and never contacts a gateway', async () => {
  const disabled = await startApp({ configured: false })
  try {
    const response = await fetch(`${disabled.origin}/coach/models`)
    assert.equal(response.status, 404)
    const post = await coachRequest(disabled.url, { origin: disabled.origin, body: validBody() })
    assert.equal(post.status, 404)
  } finally {
    await disabled.stop()
  }
})

test('cross-origin, missing or wrong session authorization, and invalid bodies are rejected before gateway use', async () => {
  const beforeCalls = gateway.calls.length
  const cases = [
    { origin: 'https://evil.example', body: validBody() },
    { origin: null, body: validBody() },
    { origin: app.origin, code: null, body: validBody() },
    { origin: app.origin, code: 'wrong-code-not-the-session-secret', body: validBody() },
    { origin: app.origin, body: { ...validBody(), surprise: 'must not pass' } },
    { origin: app.origin, body: { ...validBody(), model: 'claude/opus' } },
    { origin: app.origin, body: { ...validBody(), mode: 'other' } },
    { origin: app.origin, body: { ...validBody(), phrases: ['one phrase'] } },
    { origin: app.origin, body: { ...validBody(), phrases: ['a', 'b', 'c', 'd', 'e'] } },
    { origin: app.origin, body: { ...validBody(), observations: ['a', 'b', 'c', 'd', 'e', 'f'] } },
    { origin: app.origin, body: { ...validBody(), observations: 'not an array' } },
  ]
  for (const request of cases) {
    const response = await coachRequest(app.url, request)
    assert.ok(!response.ok, `request should be rejected: ${JSON.stringify(request)}`)
  }
  const oversized = await fetch(app.url, {
    method: 'POST',
    headers: { Origin: app.origin, 'Content-Type': 'application/json', Authorization: `Bearer ${coachCode}` },
    body: 'x'.repeat(9_000),
  })
  assert.ok(!oversized.ok)
  assert.equal(gateway.calls.length, beforeCalls)
})

test('preflight and actual response do not grant wildcard cross-origin access', async () => {
  const options = await fetch(app.url, {
    method: 'OPTIONS',
    headers: { Origin: 'https://evil.example', 'Access-Control-Request-Method': 'POST' },
  })
  assert.ok(!options.ok)
  assert.notEqual(options.headers.get('access-control-allow-origin'), '*')
  const post = await coachRequest(app.url, { origin: app.origin, body: validBody() })
  assert.equal(post.status, 200)
  assert.notEqual(post.headers.get('access-control-allow-origin'), '*')
})

test('only one request is in flight and the sixth per minute is the last accepted', async () => {
  const inFlight = await startApp({ gatewayPort })
  try {
    const entered = gateway.hold()
    const first = coachRequest(inFlight.url, { origin: inFlight.origin, body: validBody() })
    await Promise.race([entered, delay(3000, null, {ref:false}).then(() => assert.fail('Gateway never received request'))])
    const second = await coachRequest(inFlight.url, { origin: inFlight.origin, body: validBody() })
    assert.ok(!second.ok, 'concurrent request should be rejected')
    gateway.release()
    assert.equal((await first).status, 200)
  } finally {
    gateway.release()
    await inFlight.stop()
  }

  const limited = await startApp({ gatewayPort })
  try {
    const initial = gateway.calls.length
    for (let i = 0; i < 6; i++) {
      const response = await coachRequest(limited.url, { origin: limited.origin, body: validBody() })
      assert.equal(response.status, 200, `request ${i + 1} should fit in the six-per-minute limit`)
    }
    const countAtLimit = gateway.calls.length
    assert.equal(countAtLimit, initial + 6)
    const seventh = await coachRequest(limited.url, { origin: limited.origin, body: validBody() })
    assert.ok(!seventh.ok, 'seventh request in the window should be rejected')
    assert.equal(gateway.calls.length, countAtLimit)
  } finally {
    await limited.stop()
  }
})
