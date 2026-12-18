// Use a local, audio-free face video as a simulated camera. Never open a device.
import { chromium } from 'playwright-core'
import assert from 'node:assert/strict'
const [file, url = 'http://127.0.0.1:8811'] = process.argv.slice(2)
assert(file, 'Supply an absolute path to a short silent MP4')
const browser = await chromium.launch({ channel: 'chrome', headless: true })
try {
  const page = await browser.newPage()
  page.on('pageerror', e => console.log(e.message))
  page.on('console', msg => { if (msg.type() === 'error') console.log(msg.text().slice(0,300)) })
  const requests = []
  page.on('request', req => requests.push([req.method(), req.url()]))
  await page.route('**/fixture.mp4', route => route.fulfill({ path: file, contentType: 'video/mp4' }))
  await page.addInitScript(fallback => {
    if (fallback) {
      delete window.MediaStreamTrackProcessor
    } else {
      // Inspect frames returned to the app, including the last read during Stop.
      window.testFrames = []
      const Processor = window.MediaStreamTrackProcessor
      window.MediaStreamTrackProcessor = class extends Processor {
        constructor(options) {
          super(options)
          window.testStream = this.readable
          const reader = this.readable.getReader()
          const read = reader.read.bind(reader)
          reader.read = async () => {
            const result = await read()
            if (!result.done) window.testFrames.push(result.value)
            return result
          }
          return { readable: { getReader: () => reader } }
        }
      }
    }
    navigator.mediaDevices.getUserMedia = async options => {
      if (options.audio !== false) throw Error('Unexpected audio')
      const clip = document.createElement('video')
      clip.src = '/fixture.mp4'
      clip.muted = true
      await new Promise((resolve, reject) => { clip.onloadeddata = resolve; clip.onerror = reject })
      const canvas = document.createElement('canvas')
      canvas.width = clip.videoWidth
      canvas.height = clip.videoHeight
      const ctx = canvas.getContext('2d')
      const stream = canvas.captureStream(25)
      window.testTrack = stream.getVideoTracks()[0]
      const id = setInterval(() => {
        if (window.testTrack.readyState === 'ended') return clearInterval(id)
        ctx.drawImage(clip, 0, 0)
      }, 40)
      const button = document.getElementById('record')
      button.addEventListener('click', () => clip.play(), { once: true })
      clip.onended = () => button.click()
      return stream
    }
  }, !!process.env.PREVIEW_FALLBACK)
  await page.goto(url)
  // A shifted crop must never contain pixels from the previous frame.
  const edges = await page.evaluate(async () => {
    const { crop } = await import('/core.js')
    const source = document.createElement('canvas')
    source.width = source.height = source.videoWidth = source.videoHeight = 88
    const paint = source.getContext('2d')
    paint.fillStyle = 'white'
    paint.fillRect(0, 0, 88, 88)
    const ctx = source.cloneNode().getContext('2d')
    const shifted = x => crop(ctx, source, { matrix: [1, 0, 0, 1, x, 0] })
    shifted(10)
    const pixels = shifted(-10)
    return [pixels[0], pixels[87]]
  })
  assert.deepEqual(edges, [255, 0])
  const click = id => page.locator('#' + id).click({timeout: 10000})
  const read = id => page.locator('#' + id).textContent()
  await click('enable')
  await page.waitForFunction(() => !document.querySelector('#record').disabled || !document.querySelector('#enable').disabled, null, {timeout: 150000})
    .catch(() => {})
  console.log(await read('status'), await read('detail'))
  assert.equal(await read('status'), 'Ready')
  await click('record')
  await page.waitForFunction(() => document.querySelector('#timing').textContent.includes('ms after finish')
    || !document.querySelector('#enable').disabled || document.querySelector('#detail').textContent.startsWith('Too little'), null, {timeout: 125000})
  const text = await page.inputValue('#transcript')
  console.log(await read('timing'), await read('detail'), 'Decoded:', text)
  if (await page.isEnabled('#stop')) await click('stop')
  assert.equal(await page.evaluate(() => window.testTrack.readyState), 'ended')
  if (!process.env.PREVIEW_FALLBACK) {
    assert(await page.evaluate(() => window.testFrames.length > 0 &&
      window.testFrames.every(frame => frame.codedWidth === 0)))
    assert.equal(await page.evaluate(() => window.testStream.locked), false)
  }
  await click('clear')
  assert.equal(await page.inputValue('#transcript'), '')
  assert(requests.every(([method, address]) => method === 'GET' && new URL(address).origin === new URL(url).origin))
  console.log('All requests same-origin GET. Camera released. Transcript cleared.')
  assert(text.length > 0)
  if (process.env.EXPECTED_TEXT) assert.equal(text, process.env.EXPECTED_TEXT.toUpperCase())
} finally {
  await browser.close()
}
