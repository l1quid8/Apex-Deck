// End-to-end Chrome test for zero-friction Model Gateway coaching + from-scratch
// PyTorch MPS SubvocalNet training, adaptive round advancement, benchmarks & dictate.
import { chromium } from 'playwright-core'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { once } from 'node:events'
import { mkdtempSync, rmSync } from 'node:fs'
import net from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const [clipPath] = process.argv.slice(2)
assert(clipPath, 'Supply path to a silent face MP4 clip')

const KEY = 'apx_sk_fake_smoke_key_0000000000000000000000'
const freePort = async () => {
  const s = net.createServer()
  s.listen(0, '127.0.0.1')
  await once(s, 'listening')
  const { port } = s.address()
  await new Promise(resolve => s.close(resolve))
  return port
}

const dataDir = mkdtempSync(join(tmpdir(), 'subvocal-e2e-'))
const gatewayCalls = []
let roundNum = 0
const upstream = createServer(async (req, res) => {
  const chunks = []
  for await (const c of req) chunks.push(c)
  const raw = Buffer.concat(chunks).toString('utf8')
  const body = raw ? JSON.parse(raw) : null
  gatewayCalls.push({ method: req.method, url: req.url, auth: req.headers.authorization, body })
  res.writeHead(200, { 'Content-Type': 'application/json' })
  if (req.url === '/v1/models') {
    res.end(JSON.stringify({ data: [{ id: 'codex/gpt-6-luna' }, { id: 'claude/sonnet' }] }))
    return
  }
  roundNum++
  const lesson = roundNum === 1
    ? { phrases: ['move left gently', 'scroll down now'], tip: 'Use soft, natural lip closure on move and scroll.' }
    : { phrases: ['zoom in slightly', 'close that tab'], tip: 'Round your lips lightly on zoom and close.' }
  res.end(JSON.stringify({ choices: [{ message: { content: JSON.stringify(lesson) } }] }))
})
upstream.listen(0, '127.0.0.1')
await once(upstream, 'listening')
const upstreamPort = upstream.address().port
const appPort = await freePort()
const origin = `http://127.0.0.1:${appPort}`

const env = {
  ...process.env,
  PORT: String(appPort),
  SUBVOCAL_ORIGIN: origin,
  SUBVOCAL_GATEWAY_PORT: String(upstreamPort),
  SUBVOCAL_GATEWAY_KEY: KEY,
  SUBVOCAL_DATA_DIR: dataDir
}
delete env.SUBVOCAL_COACH_CODE
delete env.SUBVOCAL_MODELS
delete env.SUBVOCAL_NEURAL

const server = spawn(process.execPath, ['server.js'], { cwd: new URL('.', import.meta.url), env, stdio: ['ignore', 'pipe', 'pipe'] })
let serverErr = ''
server.stderr.on('data', d => serverErr += d)
const browser = await chromium.launch({ channel: 'chrome', headless: true })
const page = await browser.newPage({ viewport: { width: 1200, height: 900 } })
const errors = []
page.on('pageerror', e => errors.push(e.message))
page.on('request', req => {
  if (new URL(req.url()).origin !== origin) errors.push('External request: ' + req.url())
})

try {
  // Wait for server + neural backend ready
  for (let i = 0; i < 100; i++) {
    try {
      const r = await fetch(`${origin}/api/status`)
      if (r.ok) {
        const s = await r.json()
        if (s.coach?.live && s.neural?.available) break
      }
    } catch {}
    await delay(150)
  }

  await page.route('**/clip.mp4', route => route.fulfill({ path: clipPath, contentType: 'video/mp4' }))
  await page.addInitScript(() => {
    navigator.mediaDevices.getUserMedia = async constraints => {
      if (constraints.audio !== false) throw Error('Unexpected audio')
      const clip = document.createElement('video')
      clip.muted = true
      await new Promise((resolve, reject) => {
        clip.onloadeddata = resolve
        clip.onerror = reject
        clip.src = '/clip.mp4'
      })
      const canvas = document.createElement('canvas')
      canvas.width = clip.videoWidth
      canvas.height = clip.videoHeight
      const ctx = canvas.getContext('2d')
      const stream = canvas.captureStream(25)
      const track = window.track = stream.getVideoTracks()[0]
      window.mouth = async () => {
        clip.currentTime = 0
        await clip.play()
      }
      const timer = setInterval(() => {
        if (track.readyState === 'ended') return clearInterval(timer)
        ctx.drawImage(clip, 0, 0, canvas.width, canvas.height)
      }, 40)
      return stream
    }
  })

  await page.goto(origin)
  await page.waitForFunction(() => !document.querySelector('#workspace').hidden, null, { timeout: 10000 })

  // Verify inline Model Gateway agent picker populated automatically with zero code/JSON UI
  const options = await page.locator('#agent-select option').allTextContents()
  assert.deepEqual(options, ['codex/gpt-6-luna', 'claude/sonnet', 'Built-in sets (no agent)'])
  assert.match(await page.textContent('#gateway-pill'), /^Gateway live/)
  assert.match(await page.textContent('#engine-label'), /SubvocalNet/)
  assert.equal(await page.getAttribute('#sensitivity button[data-sensitivity=subtle]', 'aria-pressed'), 'true')

  // Pick claude/sonnet, allow local saving, and click Start training ONCE (no Generate button!)
  await page.selectOption('#agent-select', 'claude/sonnet')
  await page.click('#consent')
  await page.click('#begin')

  // Agent automatically delivers Round 1 phrases & coaching tip
  await page.waitForSelector('#cue[data-state=ready]', { timeout: 15000 })
  assert.equal(await page.textContent('#prompt'), 'Move left gently')
  assert.match(await page.textContent('#agent-tip'), /claude\/sonnet: Use soft, natural lip closure/)

  // Record all 8 takes of Round 1 (6 train + 2 test)
  for (let i = 0; i < 8; i++) {
    await page.waitForSelector('#cue[data-state=ready]', { timeout: 15000 })
    const expectedPrompt = i < 4 ? 'Move left gently' : 'Scroll down now'
    assert.equal(await page.textContent('#prompt'), expectedPrompt)
    for (let attempt = 0; ; attempt++) {
      await page.evaluate(() => window.mouth())
      try {
        if (i < 7) {
          await page.waitForFunction(n => document.querySelector('#meter').value === n, i + 1, { timeout: 8000 })
        } else {
          // Final take triggers automatic SubvocalNet MPS training AND automatic Round 2 from gateway agent!
          await page.waitForFunction(() => document.querySelector('#prompt').textContent === 'Zoom in slightly', null, { timeout: 30000 })
        }
        break
      } catch (err) {
        if (attempt >= 2) throw err
        await page.waitForSelector('#cue[data-state=ready]', { timeout: 10000 })
      }
    }
  }

  // Confirm neural v1 trained on MPS and Round 2 started automatically without clicking Generate!
  assert.match(await page.textContent('#notice'), /SubvocalNet v1.*trained on 6 takes.*\/2 test takes matched/)
  assert.match(await page.textContent('#version'), /SubvocalNet v1/)
  assert.equal(await page.textContent('#prompt'), 'Zoom in slightly')
  assert.match(await page.textContent('#agent-tip'), /Round your lips lightly/)

  // Verify the gateway received 1 GET /v1/models + 2 POST /v1/chat/completions for claude/sonnet with no pixel/weight data
  const chatCalls = gatewayCalls.filter(c => c.url === '/v1/chat/completions')
  assert.equal(chatCalls.length, 2)
  assert.equal(chatCalls[0].body.model, 'claude/sonnet')
  assert.equal(chatCalls[1].body.model, 'claude/sonnet')
  assert.match(chatCalls[1].body.messages[0].content, /"mode":"adaptive"/)
  assert.equal(JSON.stringify(chatCalls).includes('pixels'), false)

  // Stop training and inspect Benchmarks
  await page.click('#cancel')
  await page.waitForFunction(() => window.track.readyState === 'ended')
  await page.click('[data-tab=benchmarks]')
  await page.waitForSelector('#scores details', { timeout: 10000 })
  assert.match(await page.textContent('#scores'), /SubvocalNet v1/)

  assert.deepEqual(errors, [], 'No page errors or external requests')
  console.log('Passed full zero-friction gateway coach + from-scratch PyTorch MPS SubvocalNet end-to-end Chrome flow.')
} finally {
  await browser.close()
  server.kill()
  await once(server, 'exit').catch(() => {})
  upstream.close()
  rmSync(dataDir, { recursive: true, force: true })
  if (serverErr.trim()) console.error(serverErr)
}
