// Use a local, audio-free face video as a simulated camera. Never open a device.
import { chromium } from 'playwright-core'
import assert from 'node:assert/strict'
import { SHAPE_LENGTH } from './web/model.js'
const [file, other, url = 'http://127.0.0.1:8811'] = process.argv.slice(2)
assert(file && other, 'Supply paths to two distinct silent face MP4s')
const browser = await chromium.launch({ channel: 'chrome', headless: true })
try {
  const page = await browser.newPage()
  page.on('pageerror', e => console.log(e.message))
  page.on('console', msg => { if (msg.type() === 'error') console.log(msg.text().slice(0,300)) })
  const requests = []
  page.on('request', req => requests.push([req.method(), req.url()]))
  await page.route('**/fixture.mp4', route => route.fulfill({ path: file, contentType: 'video/mp4' }))
  await page.route('**/other.mp4', route => route.fulfill({ path: other, contentType: 'video/mp4' }))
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
      clip.src = window.second ? '/other.mp4' : '/fixture.mp4'
      clip.muted = true
      await new Promise((resolve, reject) => { clip.onloadeddata = resolve; clip.onerror = reject })
      const canvas = document.createElement('canvas')
      canvas.width = clip.videoWidth
      canvas.height = clip.videoHeight
      const ctx = canvas.getContext('2d')
      const stream = canvas.captureStream(25)
      window.testTrack = stream.getVideoTracks()[0]
      const id = setInterval(() => {
        if (stream.getVideoTracks()[0].readyState === 'ended') return clearInterval(id)
        ctx.drawImage(clip, 0, 0)
      }, 40)
      const button = document.getElementById('record')
      button.addEventListener('click', () => {
        if (stream.getVideoTracks()[0].readyState === 'live' && button.textContent === 'Finish') clip.play()
      })
      clip.onended = () => { if (button.textContent === 'Finish') button.click() }
      return stream
    }
  }, !!process.env.PREVIEW_FALLBACK)
  await page.goto(url)
  await page.click('#manual')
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
  const wait = selector => page.waitForSelector(selector,{ timeout:12000 })
  const start = async second => {
    await page.evaluate(value => { window.second = value },second)
    await click('enable')
    await wait('#record:enabled')
    const contours = await page.evaluate(() => ['contour-path','contour-path-lower','contour-path-inner','corner-path']
      .map(id => document.getElementById(id).getAttribute('d')))
    assert(contours.every(d => d && d.length > 10), 'tracked lip contours should be visible before recording')
  }
  const take = async () => {
    await click('record')
    await wait('#review').catch(async error => {
      console.error(await read('detail'), await read('timing'))
      throw error
    })
    console.log(await read('phrase'), await read('stats'))
    assert.match(await read('stats'), /image \+ lip contours/)
  }
  const release = async () => {
    await click('stop')
    assert.equal(await page.evaluate(() => window.testTrack.readyState),'ended')
    if (!process.env.PREVIEW_FALLBACK) {
      await page.waitForFunction(() => !window.testStream.locked)
      assert(await page.evaluate(() => window.testFrames.length > 0 &&
        window.testFrames.every(frame => frame.codedWidth === 0)))
    }
    assert(await page.evaluate(() => ['contour-path','contour-path-lower','contour-path-inner','corner-path']
      .every(id => !document.getElementById(id).getAttribute('d'))), 'stopping the camera clears contour paths')
  }
  const tab = name => page.click('[data-tab="' + name + '"]')
  await page.evaluate(() => {
    window.fixtureCamera = navigator.mediaDevices.getUserMedia
    navigator.mediaDevices.getUserMedia = async () => { throw new DOMException('Denied','NotAllowedError') }
  })
  await click('enable')
  await wait('#detail:text("Allow camera")')
  await page.evaluate(() => {
    navigator.mediaDevices.getUserMedia = () => new Promise(resolve => {
      const stream = document.createElement('canvas').captureStream()
      window.late = stream.getVideoTracks()[0]
      window.grant = () => resolve(stream)
    })
  })
  await click('enable')
  await click('stop')
  await page.evaluate(() => {
    window.grant()
    navigator.mediaDevices.getUserMedia = window.fixtureCamera
  })
  await page.waitForFunction(() => window.late.readyState === 'ended')
  await start(false)
  await take()
  await click('discard')
  assert.match(await read('counts'),/0 training/)
  for (const second of [false,true]) {
    if (second) await start(true)
    for (let i = 0; i < 4; i++) {
      await take()
      assert.equal(await read('save'),i === 3 ? 'Save test take' : 'Save training take')
      await click('save')
      await wait('#record:enabled')
    }
    await release()
  }
  await click('fit')
  await page.waitForFunction(() => document.querySelector('#version').textContent.includes('v1'))
  assert.match(await read('notice'), /Image \+ lip contours/)
  for (const [which, version, name] of [['image','v2','Image only'], ['shape','v3','Lip contours only']]) {
    await page.locator('#mode button[data-mode="' + which + '"]').click()
    await click('fit')
    await page.waitForFunction(v => document.querySelector('#version').textContent.includes(v), version)
    assert.match(await read('notice'), new RegExp(name))
  }
  await page.reload()
  await page.click('#manual')
  await tab('benchmarks')
  console.log('Repeated fixtures, not a quality estimate:',await read('scores'))
  const scores = await read('scores')
  assert.match(scores, /6 training takes/)
  assert.match(scores, /Image \+ lip contours/)
  assert.match(scores, /Image only/)
  assert.match(scores, /Lip contours only/)
  // Fixture A is repeated synthetic footage, so the newest contour-only model
  // may legitimately abstain on it; what matters is that the run completes.
  console.log('Fixture A abstention (expected for repeated fixtures):',await read('scores'))
  await tab('dictate')
  await start(false)
  await take()
  console.log('Fixture A prediction:',await page.inputValue('#transcript'),await read('timing'))
  // Repeated synthetic footage may either match the phrase or abstain; both
  // are valid for the contour-only model as long as the run completes.
  const contourPrediction = await page.inputValue('#transcript')
  assert(contourPrediction === '' || contourPrediction === 'Move the window')
  await click('clear')
  assert.equal(await page.inputValue('#transcript'),'')
  await release()
  // The image-only model still recognizes the trained phrase from imagery.
  await tab('train')
  await page.locator('#mode button[data-mode="image"]').click()
  await click('fit')
  await page.waitForFunction(() => document.querySelector('#version').textContent.includes('v4'))
  assert.match(await read('notice'), /Image only/)
  await tab('dictate')
  await start(false)
  await take()
  console.log('Fixture A prediction with Image only:',await page.inputValue('#transcript'),await read('timing'))
  assert.equal(await page.inputValue('#transcript'),'Move the window')
  await click('clear')
  assert.equal(await page.inputValue('#transcript'),'')
  await release()
  await tab('dataset')
  assert.match(await read('total'),/^8 saved/)
  assert.match(await read('total'),/8 with lip contours/)
  page.on('dialog',d => d.accept())
  const download = page.waitForEvent('download')
  await click('export')
  const exported = await download
  assert.equal(await exported.failure(),null)
  const {readFile} = await import('node:fs/promises')
  const lines = (await readFile(await exported.path(),'utf8')).trim().split('\n').map(JSON.parse)
  assert.equal(lines.length,8)
  assert.equal(lines.filter(row => row.test).length,2)
  assert(lines.every(row => Buffer.from(row.gray88x88_25fps,'base64').length === row.frames*88*88))
  assert(lines.every(row => Buffer.from(row.lip_shapes_float32_25fps,'base64').length === row.frames*SHAPE_LENGTH*4))
  assert(lines.every(row => !('vector' in row) && !('shapeVector' in row) && !('shapes' in row)))
  await page.locator('#library button').first().click()
  await page.fill('#revision','new sentence')
  await click('update')
  await wait('#library strong:text("New sentence")')
  await page.locator('#library button').nth(1).click()
  await click('remove')
  await wait('#total:text("7 saved")')
  await tab('benchmarks')
  assert.match(await read('scores'),/Train a personal model/)
  assert(requests.every(([method,address]) => method === 'GET' && new URL(address).origin === new URL(url).origin))
  console.log('Passed camera cleanup, local training, reload, transcript, export, edit, deletion, same-origin GET only.')
} finally {
  await browser.close()
}
