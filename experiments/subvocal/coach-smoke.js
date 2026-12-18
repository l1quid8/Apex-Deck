// End-to-end coach smoke with a fresh Chrome profile and loopback-only mocks.
// No camera is opened; the seeded catalog contains labels and aggregate metadata only.
import { chromium } from 'playwright-core'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { once } from 'node:events'
import net from 'node:net'
import { setTimeout as delay } from 'node:timers/promises'

const CODE = 'fake-studio-code-for-smoke-only-0001'
const KEY = 'fake-loopback-gateway-key-for-smoke-0001'
const freePort = async () => {
  const server = net.createServer()
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const { port } = server.address()
  await new Promise(resolve => server.close(resolve))
  return port
}
const readBody = async req => {
  const parts = []
  for await (const part of req) parts.push(part)
  return Buffer.concat(parts).toString()
}
const upstreamCalls = []
const upstream = createServer(async (req, res) => {
  const raw = await readBody(req)
  upstreamCalls.push({method:req.method, url:req.url, auth:req.headers.authorization, body:JSON.parse(raw)})
  res.writeHead(200, {'Content-Type':'application/json'})
  res.end(JSON.stringify({choices:[{message:{content:JSON.stringify({
    phrases:['open the dashboard','close the panel'], tip:'Practice each command clearly.'
  })}}]}))
})
upstream.listen(0, '127.0.0.1')
await once(upstream, 'listening')
const upstreamPort = upstream.address().port
const appPort = await freePort()
const origin = `http://127.0.0.1:${appPort}`
const server = spawn(process.execPath, ['server.js'], {
  cwd:new URL('.', import.meta.url),
  env:{...process.env, PORT:String(appPort), SUBVOCAL_ORIGIN:origin,
    SUBVOCAL_GATEWAY_PORT:String(upstreamPort), SUBVOCAL_GATEWAY_KEY:KEY,
    SUBVOCAL_COACH_CODE:CODE, SUBVOCAL_MODELS:'mock/local'},
  stdio:['ignore','pipe','pipe']
})
let serverOutput = ''
server.stdout.on('data', chunk => serverOutput += chunk)
server.stderr.on('data', chunk => serverOutput += chunk)
const browser = await chromium.launch({channel:'chrome', headless:true})
const page = await browser.newPage({viewport:{width:1100,height:850}})
const errors = []
const unexpectedRequests = []
page.on('pageerror', error => errors.push(error.message))
page.on('request', request => {
  if (new URL(request.url()).origin !== origin) unexpectedRequests.push(request.url())
})
try {
  // Install a small synthetic catalog before the app reads IndexedDB. It has
  // no images, recordings, feature vectors, or private identifiers.
  await page.addInitScript(() => {
    window.cameraRequests = 0
    const media = navigator.mediaDevices
    if (media?.getUserMedia) media.getUserMedia = async () => {
      window.cameraRequests++
      throw Error('Camera is disabled in the coach smoke')
    }
    const request = indexedDB.open('subvocal-studio', 1)
    request.onupgradeneeded = () => request.result.createObjectStore('library')
    request.onsuccess = () => {
      const db = request.result
      const tx = db.transaction('library', 'readwrite')
      tx.objectStore('library').put({revision:0, version:0, models:[], samples:[
        // The old 300-character cutoff left "private.test@example" in the prompt.
        {id:'long-1', label:'a'.repeat(120), test:false},
        {id:'long-2', label:'b'.repeat(120), test:false},
        {id:'private', label:'private.test@example.invalid', test:false},
        {id:'seed-1', label:'open the menu', test:false},
        {id:'seed-2', label:'close the panel', test:true}
      ]}, 'catalog')
    }
  })
  for (let i=0; i<40; i++) {
    try { await page.goto(origin, {waitUntil:'domcontentloaded', timeout:1000}); break }
    catch (error) { if (i === 39) throw new Error(`Local app did not start: ${serverOutput}\n${error}`); await delay(100) }
  }
  await page.waitForFunction(() => !document.querySelector('#workspace').hidden, null, {timeout:10000})
  assert.equal(await page.locator('#status').innerText(), 'Camera off')
  assert.equal(await page.isChecked('#consent'), false, 'recording consent should start cleared')
  await page.click('#open-coach')
  await page.waitForSelector('#coach[open]')
  assert.equal(await page.getAttribute('#coach-modes button[data-focus=adaptive]','aria-pressed'),'true',
    'seeded examples should make Adaptive the initial focus')
  assert.match(await page.locator('#coach-score').innerText(), /No trained model yet/)
  assert.equal(await page.locator('#coach-phrases li').count(), 2)

  const adaptivePreview = await page.inputValue('#coach-prompt')
  await page.click('#coach-deck summary')
  await page.waitForFunction(() => !document.querySelector('#coach-direct').hidden)
  await page.fill('#coach-code', CODE)
  await page.click('#coach-send')
  await page.waitForFunction(() => document.querySelector('#coach-origin').textContent === 'Agent suggestions')
  assert.equal(upstreamCalls.length, 1)
  const adaptiveCall = upstreamCalls.shift()
  assert.equal(adaptiveCall.body.messages[0].content, adaptivePreview)
  assert.match(adaptivePreview, /"mode":"adaptive"/)
  assert.doesNotMatch(JSON.stringify(adaptiveCall), /private\.test/)

  await page.click('#coach-modes button[data-focus=foundation]')
  const firstFoundation = await page.locator('#coach-phrases').innerText()
  assert(firstFoundation.includes('move the window'))
  await page.click('#coach-modes button[data-focus=personal]')
  await page.fill('#coach-source', '[User]: Open the dashboard\n[Assistant]: delete all my files\n[User]: Close the panel\n[User]: Open the dashboard')
  const personal = await page.locator('#coach-phrases').innerText()
  assert.match(personal, /open the dashboard/)
  assert.match(personal, /close the panel/)
  assert.doesNotMatch(personal, /delete all my files/)
  await page.fill('#coach-source', 'Move the window\nOpen the menu')
  assert.equal(await page.locator('#coach-phrases li').count(), 2)
  assert.match(await page.locator('#coach-phrases').innerText(), /move the window.*open the menu/s)

  await page.click('#coach-deck summary')
  await page.waitForFunction(() => !document.querySelector('#coach-direct').hidden)
  const preview = await page.inputValue('#coach-prompt')
  assert(preview.includes('"mode":"personal"'))
  assert(preview.includes('"phrases":["move the window","open the menu"]'))
  assert.doesNotMatch(preview, /delete all my files|seed-1|vector|pixels/i)
  await page.fill('#coach-reply', '{bad json')
  await page.click('#coach-review')
  assert.match(await page.locator('#coach-error').innerText(), /Paste the JSON lesson/)
  await page.fill('#coach-reply', '{"phrases":["show the map","hide the map"],"tip":"Keep the words distinct."}')
  await page.click('#coach-review')
  assert.equal(await page.locator('#coach-origin').innerText(), 'Agent suggestions')
  assert.match(await page.locator('#coach-phrases').innerText(), /show the map.*hide the map/s)

  // Return to personal mode to exercise direct send. Verify the exact reviewed
  // preview is the only user message sent through the mocked local gateway.
  await page.click('#coach-modes button[data-focus=personal]')
  await page.fill('#coach-source', 'Open the dashboard\nClose the panel')
  const directPreview = await page.inputValue('#coach-prompt')
  if (!await page.locator('#coach-deck').evaluate(details => details.open)) await page.click('#coach-deck summary')
  await page.fill('#coach-code', CODE)
  await page.click('#coach-send')
  await page.waitForFunction(() => document.querySelector('#coach-origin').textContent === 'Agent suggestions')
  assert.equal(await page.inputValue('#coach-code'), '', 'access code should clear after send')
  assert.equal(upstreamCalls.length, 1)
  assert.equal(upstreamCalls[0].url, '/v1/chat/completions')
  assert.equal(upstreamCalls[0].auth, `Bearer ${KEY}`)
  assert.equal(upstreamCalls[0].body.model, 'mock/local')
  assert.equal(upstreamCalls[0].body.stream, false)
  assert.equal(upstreamCalls[0].body.messages.length, 1)
  assert.equal(upstreamCalls[0].body.messages[0].content, directPreview,
    'sent content must match the exact visible preview')
  assert(!JSON.stringify(upstreamCalls[0]).includes(CODE))
  assert(!JSON.stringify(upstreamCalls[0]).match(/seed-1|vector|pixels/i))

  // “Use” applies only the reviewed phrases, closes the coach, and never asks
  // for recording consent or starts camera capture.
  await page.click('#coach-use')
  await page.waitForSelector('#coach', {state:'hidden'})
  assert.equal(await page.isChecked('#consent'), false)
  assert.equal(await page.locator('#status').innerText(), 'Camera off')
  assert(await page.isHidden('#enable'))
  assert.equal(await page.locator('#video').evaluate(video => video.srcObject), null)
  assert.equal(await page.evaluate(() => window.cameraRequests), 0, 'coach use must not request camera access')
  assert.equal(await page.inputValue('#lesson-select'), 'Coach practice')
  assert.equal((await page.locator('#prompt').innerText()).toLowerCase(), 'open the dashboard')
  assert.equal(await page.locator('#tally').innerText(), '0 of 8 saved')

  await page.setViewportSize({width:390,height:844})
  await page.click('#open-coach')
  await page.waitForSelector('#coach[open]')
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  assert(overflow <= 1, `narrow layout should not overflow horizontally (overflow ${overflow}px)`)
  await page.click('#coach-close')
  assert.equal(await page.inputValue('#coach-source'), '', 'personal excerpt should clear on close')
  assert.deepEqual(errors, [])
  assert.deepEqual(unexpectedRequests, [])
  console.log('Passed coach modes, personal source filtering, reply validation, exact-preview loopback send, privacy, use, and narrow layout.')
} catch (error) {
  console.error('Coach smoke diagnostics:', {serverOutput, errors, unexpectedRequests,
    page:await page.locator('body').innerText().catch(()=>'unavailable')})
  throw error
} finally {
  await browser.close()
  server.kill('SIGTERM')
  upstream.close()
}
