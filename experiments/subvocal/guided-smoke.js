// A fresh Chrome profile, simulated camera, real MediaPipe and IndexedDB.
// Play silent face clips in response to the cue without using recording controls.
import { chromium } from 'playwright-core'
import assert from 'node:assert/strict'

const [first, second, url = 'http://127.0.0.1:8811'] = process.argv.slice(2)
assert(first && second, 'Supply paths to two silent face clips')
const browser = await chromium.launch({channel:'chrome', headless:true})
const page = await browser.newPage()
const errors = []
page.on('pageerror', e => errors.push(e.message))
page.on('request', req => {
  if (req.method() !== 'GET' || new URL(req.url()).origin !== new URL(url).origin) errors.push(req.url())
})
const click = id => page.click('#' + id, {timeout:5000})
const ready = () => page.waitForSelector('#cue[data-state=ready]', {timeout:12000})
const start = async () => {
  assert(await page.isDisabled('#begin'))
  assert(!await page.isChecked('#consent'))
  await click('consent')
  await click('begin')
  await ready()
}
const off = async () => {
  await page.waitForFunction(() => window.track.readyState === 'ended')
  assert(!await page.isChecked('#consent'))
}
try {
  for (const [i,path] of [first,second].entries()) {
    await page.route('**/clip' + i + '.mp4', route => route.fulfill({path,contentType:'video/mp4'}))
  }
  await page.addInitScript(fallback => {
    if (fallback) delete window.MediaStreamTrackProcessor
    navigator.mediaDevices.getUserMedia = async constraints => {
      if (constraints.audio !== false) throw Error('Unexpected audio')
      const clips = await Promise.all([0,1].map(i => new Promise((resolve,reject) => {
        const clip = document.createElement('video')
        clip.muted = true
        clip.onloadeddata = () => resolve(clip)
        clip.onerror = reject
        clip.src = '/clip' + i + '.mp4'
      })))
      let clip = clips[0]
      const canvas = document.createElement('canvas')
      canvas.width = clip.videoWidth
      canvas.height = clip.videoHeight
      const ctx = canvas.getContext('2d')
      const stream = canvas.captureStream(25)
      const track = window.track = stream.getVideoTracks()[0]
      window.mouth = async index => {
        clip = clips[index]
        clip.currentTime = 0
        await clip.play()
      }
      const timer = setInterval(() => {
        if (track.readyState === 'ended') return clearInterval(timer)
        ctx.drawImage(clip,0,0,canvas.width,canvas.height)
      },40)
      return stream
    }
  }, !!process.env.PREVIEW_FALLBACK)
  await page.goto(url)
  await page.waitForSelector('#session')
  // Abort an outstanding write before IndexedDB handles its first request.
  const aborted = await page.evaluate(async () => {
    const {write,read} = await import('/store.js')
    const controller = new AbortController()
    const pending = write({revision:0, samples:[], models:[], version:0},
      {signal:controller.signal, id:'aborted', pixels:new Uint8Array(1), shapes:new Float32Array(1)})
    controller.abort()
    const result = await pending.catch(e => e.name)
    const keys = await Promise.all(['catalog','revision','aborted','aborted:shapes'].map(read))
    return result === 'AbortError' && keys.every(value => value === undefined)
  })
  assert(aborted)
  await start()
  await page.waitForTimeout(900)
  assert.equal(await page.textContent('#tally'),'0 of 8 saved')
  assert(await page.isDisabled('#manual'))
  await page.evaluate(() => window.mouth(0))
  await page.waitForSelector('#cue[data-state=recording]', {timeout:5000})
  await click('cancel')
  await off()
  assert.equal(await page.textContent('#tally'),'0 of 8 saved')
  await start()
  for (let i = 0; i < 8; i++) {
    await ready()
    const prompt = await page.textContent('#prompt')
    assert.equal(prompt, i < 4 ? 'Move the window' : 'Stop right there')
    assert.equal((await page.textContent('#purpose')).startsWith('Test'), i % 4 === 3)
    for (let attempt = 0; ; attempt++) {
      await page.evaluate(index => window.mouth(index), i < 4 ? 0 : 1)
      try {
        await page.waitForFunction(n => document.querySelector('#meter').value === n,i+1,{timeout:7500})
        break
      } catch (error) {
        if (attempt || !await page.isVisible('#cancel')) throw error
        await ready()
        assert.equal(await page.textContent('#prompt'),prompt)
        assert.equal(await page.textContent('#tally'),i + ' of 8 saved')
        console.log('Retrying interrupted take', i + 1)
      }
    }
    console.log(prompt,await page.textContent('#tally'))
    if (!i) {
      await page.click('[data-tab=dictate]')
      await off()
      await page.reload()
      await page.waitForSelector('#session')
      assert.equal(await page.textContent('#tally'),'1 of 8 saved')
      await start()
    }
  }
  await off()
  await page.waitForSelector('#try-model',{timeout:6000})
  assert.match(await page.textContent('#notice'), /trained on 6 takes.*\/2 test takes/)
  await page.click('[data-mode=shape]')
  assert(await page.isHidden('#try-model'))
  assert.match(await page.textContent('#cue'), /Train model.*Lip contours only/)
  await page.click('[data-mode=combined]')
  await click('try-model')
  assert.match(await page.textContent('#known'), /move the window.*stop right there/)
  await page.reload()
  await page.waitForSelector('#session')
  assert.equal(await page.inputValue('#lesson-select'),'Windows')
  const {samples,models} = await page.evaluate(async () => (await import('/store.js')).read('catalog'))
  assert.equal(samples.length,8)
  assert.equal(models.length,1)
  assert.deepEqual(models[0].ids.slice().sort(),samples.filter(s => !s.test).map(s => s.id).sort())
  assert(samples.every(s => s.shapeVector && s.vector))
  // A completed set must remain trainable when the coach recommends it.
  await click('open-coach')
  await page.click('[data-focus=adaptive]')
  await click('coach-use')
  assert.equal(await page.textContent('#tally'), '0 of 4 saved')
  assert.equal(await page.isChecked('#consent'), false)
  assert.match(await page.textContent('#purpose'), /Training take 4 of 4/)
  await start()
  for (let i = 0; i < 4; i++) {
    await ready()
    const prompt = await page.textContent('#prompt')
    assert.equal((await page.textContent('#purpose')).startsWith('Test'), i % 2 === 1)
    await page.evaluate(index => window.mouth(index), prompt === 'Move the window' ? 0 : 1)
    await page.waitForFunction(n => document.querySelector('#meter').value === n, i+1, {timeout:8500})
  }
  await off()
  await page.waitForSelector('#try-model', {timeout:6000})
  const coached = await page.evaluate(async () => (await import('/store.js')).read('catalog'))
  assert.equal(coached.samples.length,12)
  assert.equal(coached.models.length,2)
  assert.deepEqual(coached.models[1].ids.slice().sort(), coached.samples.filter(s => !s.test).map(s => s.id).sort())
  console.log('Passed adaptive practice with separate fresh test takes and retraining.')
  // Simulate a reload after saving all takes but before storing the model.
  await page.evaluate(async () => {
    const {read,write} = await import('/store.js')
    await write({...await read('catalog'), models:[], version:0})
  })
  await page.reload()
  await page.waitForSelector('#session')
  assert.equal(await page.inputValue('#lesson-select'),'First phrases')
  assert.match(await page.textContent('#cue'),/Train model/)
  assert(await page.isHidden('#try-model'))
  assert.deepEqual(errors,[])
  console.log('Passed guided capture, opt-in, stop, resume, held-out split, automatic training and persistence.')
} catch (error) {
  console.error(errors,await page.locator('body').innerText())
  throw error
} finally { await browser.close() }
