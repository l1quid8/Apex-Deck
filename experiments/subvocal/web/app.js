import { FaceDetector, FilesetResolver } from './vision_bundle.mjs'
import { alignment, crop, sample } from './core.js'

const $ = id => document.getElementById(id)
const video = $('video'), guide = $('guide'), record = $('record'), transcript = $('transcript')
const canvas = document.createElement('canvas')
canvas.width = canvas.height = 88
const ctx = canvas.getContext('2d', { willReadFrequently: true })
let active, nextId = 0

function status(message, state = '') {
  $('status').textContent = message
  $('status').parentNode.className = 'status-pill ' + state
}

function stop(reason) {
  const s = active
  active = null
  if (s) {
    clearTimeout(s.phrase?.timer)
    clearTimeout(s.timeout)
    if (s.callback !== undefined) video.cancelVideoFrameCallback(s.callback)
    s.reader?.cancel().catch(() => {})
    s.stream?.getTracks().forEach(track => track.stop())
    s.worker?.terminate()
    s.detector?.close()
    s.phrase = null
  }
  video.srcObject = null
  canvas.width = 88
  guide.hidden = $('draft').hidden = true
  $('draft').textContent = ''
  record.querySelector('span').textContent = 'Start phrase'
  record.disabled = $('stop').disabled = true
  $('enable').disabled = false
  $('detail').textContent = reason || 'Camera stopped. Enable it again to start a new phrase.'
  status(reason ? 'Session stopped' : 'Camera off', reason ? 'is-error' : '')
}

function recognize(s, final) {
  const p = s.phrase
  if (s.busy) return // A pending final takes precedence when the worker returns.
  const pixels = sample(p.frames)
  s.busy = true
  s.timeout = setTimeout(() => stop('Recognition timed out. Try a shorter phrase.'), 60000)
  s.worker.postMessage({ id: p.id, pixels, final }, [pixels.buffer])
}

function result(s, data) {
  if (active !== s) return
  if (data.error) return stop(data.error)
  if (data.ready) {
    s.ready = true
    return
  }
  clearTimeout(s.timeout)
  s.busy = false
  const p = s.phrase
  if (!p || data.id !== p.id) return
  if (!data.final) {
    if (p.finished) return recognize(s, true)
    $('draft').hidden = !data.text
    if (data.text) {
      $('draft').textContent = 'Draft · ' + data.text
    }
    return
  }
  if (data.text) {
    transcript.value += (transcript.value && !transcript.value.endsWith('\n') ? '\n' : '') + data.text
    transcript.scrollTop = transcript.scrollHeight
  }
  const latency = Math.round(performance.now() - p.finished)
  $('timing').textContent = p.stats + ' · ' + latency + ' ms after finish'
  resetPhrase(s, data.text ? 'Check the words against what you mouthed. Start another phrase when ready.'
    : 'No words decoded. Try a longer phrase with clear mouth movement.')
}

function resetPhrase(s, message) {
  s.phrase = null
  $('detail').textContent = message
  $('draft').hidden = true
  $('draft').textContent = ''
  record.querySelector('span').textContent = 'Start phrase'
}

function finish(s) {
  const p = s.phrase
  clearTimeout(p.timer)
  p.finished = performance.now()
  record.disabled = true
  const seconds = (p.finished - p.started)/1000
  const fps = seconds > 0 ? Math.round(p.frames.length/seconds) : 0
  p.stats = seconds.toFixed(1) + ' s · ' + fps + ' tracked fps' + (fps < 20 ? ' (low)' : '')
  $('timing').textContent = p.stats
  if (p.frames.length < 12 || p.finished - p.frames.at(-1).received > 350 || seconds < .6 || fps < 8 || p.lost) {
    return resetPhrase(s, 'Too little clear video. Keep one face in view and try a 2–5 second phrase.')
  }
  status('Decoding…', 'is-busy')
  $('detail').textContent = 'Processing the phrase on this device. Stop camera cancels the result.'
  record.querySelector('span').textContent = 'Decoding…'
  recognize(s, true)
}

record.onclick = () => {
  const s = active
  if (s.phrase) return finish(s)
  s.phrase = { id: ++nextId, started: performance.now(), frames: [], nextDraft: 1200,
    timer: setTimeout(() => finish(s), 6000) }
  record.querySelector('span').textContent = 'Finish'
  $('detail').textContent = 'Mouth your phrase, then press Finish. Capture ends after six seconds.'
  status('Reading lips…', 'is-busy')
}

// Capture independently of display refresh. Only the media clock determines
// which crops reach the model. UI timers use performance.now() throughout.
async function capture(s) {
  try {
    const track = s.stream.getVideoTracks()[0]
    s.reader = new MediaStreamTrackProcessor({ track, maxBufferSize: 3 }).readable.getReader()
  } catch {
    const preview = (now, metadata) => {
      if (active !== s) return
      s.callback = video.requestVideoFrameCallback(preview)
      frame(s, video, metadata.mediaTime * 1000, now)
    }
    s.callback = video.requestVideoFrameCallback(preview)
    return
  }
  try {
    while (active === s) {
      const { done, value } = await s.reader.read()
      if (done) break
      try {
        if (active === s) frame(s, value, value.timestamp / 1000, performance.now())
      } finally {
        value.close()
      }
    }
  } catch {
    // A stopped session can reject an outstanding read.
  } finally {
    if (active === s) stop('Camera stream interrupted. Restart the camera.')
    s.reader.releaseLock()
  }
}

function frame(s, source, time, received) {
  // Camera timestamps can restart when a device changes format.
  if (time < s.last) {
    s.detections = s.transform = null
    if (s.phrase && !s.phrase.finished) s.phrase.lost = true
  } else if (time - s.last < 18) return
  s.last = time
  try {
    // Track at ~12 Hz. Keep sampling mouth crops on every delivered video frame.
    if (!s.detections || time - s.detectedAt >= 80) {
      s.detections = s.detector.detect(source).detections
      s.detectedAt = time
    }
    const detections = s.detections
    const w = source.displayWidth ?? video.videoWidth
    const h = source.displayHeight ?? video.videoHeight
    const points = detections.length === 1 && detections[0].keypoints.slice(0,4).map(k => [k.x*w,k.y*h])
    const valid = points && points.every(([x,y]) => x>0 && x<w && y>0 && y<h)
      && points[1][0] - points[0][0] >= 36
    s.transform = valid ? alignment(points, s.transform) : null
    guide.hidden = !s.transform
    if (s.transform) {
      const scale = Math.max(video.clientWidth/w, video.clientHeight/h)
      guide.style.left = video.clientWidth/2 - (points[3][0]-w/2)*scale + 'px'
      guide.style.top = video.clientHeight/2 + (points[3][1]-h/2)*scale + 'px'
      guide.style.width = 1.55*(points[1][0]-points[0][0])*scale + 'px'
    }
    if (!s.ready) return
    const p = s.phrase
    if (!p) {
      record.disabled = !s.transform || s.busy
      const message = s.busy ? 'Discarding phrase…' : s.transform ? 'Ready'
        : detections.length > 1 ? 'One face only' : 'Move closer · Face camera'
      if ($('status').textContent !== message) status(message, s.busy ? 'is-busy' : s.transform ? 'is-live' : '')
      if (!s.prompted) {
        $('detail').textContent = 'Press Start phrase, mouth a sentence and press Finish within six seconds.'
        s.prompted = true
        clearTimeout(s.timeout)
      }
      return
    }
    if (p.finished || received < p.started) return
    const elapsed = received - p.started
    $('timing').textContent = (Math.max(0, elapsed)/1000).toFixed(1) + ' / 6.0 s'
    const last = p.frames.at(-1)
    const stalled = received - (last?.received ?? p.started) > 350 || (last && time - last.time > 350)
    if (detections.length > 1 || stalled) p.lost = true
    if (!s.transform || p.lost) {
      status('Tracking lost', 'is-error')
      if (p.lost) finish(s)
      return
    }
    if ($('status').textContent !== 'Reading lips…') status('Reading lips…', 'is-busy')
    p.frames.push({ time, received, pixels: crop(ctx, source, s.transform) })
    if (p.frames.length >= elapsed * .018 && elapsed >= p.nextDraft && elapsed < 4600 && !s.busy) {
      p.nextDraft = elapsed + 1300
      recognize(s, false)
    }
  } catch {
    stop('Face tracking failed. Restart the camera in a supported desktop browser.')
  }
}

async function enable() {
  const s = active = { last: -Infinity }
  $('enable').disabled = true
  $('stop').disabled = false
  status('Requesting camera…', 'is-busy')
  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: false, video: { width: { ideal: 640 }, height: { ideal: 480 },
        facingMode: 'user', frameRate: { ideal: 25 } }
    })
    if (active !== s) return stream.getTracks().forEach(track => track.stop())
    s.stream = stream
    video.srcObject = stream
    stream.getVideoTracks()[0].onended = () => {
      if (active === s) stop('Camera disconnected. Reconnect it and try again.')
    }
    s.timeout = setTimeout(() => stop('Model or camera timed out. Check your connection and retry.'), 240000)
    await video.play()
    if (active !== s) return
    status('Loading model…', 'is-busy')
    $('detail').textContent = 'Preparing the English model in this browser. First download is about 230 MB.'
    s.worker = new Worker('./worker.js', { type: 'module' })
    s.worker.onmessage = e => result(s, e.data)
    s.worker.onerror = () => { if (active === s) stop('Could not start recognition. Try desktop Chrome.') }
    const vision = await FilesetResolver.forVisionTasks(location.origin)
    if (active !== s) return
    const detector = await FaceDetector.createFromOptions(vision, {
      baseOptions: { modelAssetPath: '/face.tflite' }, minDetectionConfidence: .5
    })
    if (active !== s) return detector.close()
    s.detector = detector
    void capture(s)
  } catch (error) {
    if (active !== s) return
    stop(error.name === 'NotAllowedError' ? 'Allow camera access in site settings, then try again.'
      : s.stream ? 'Unable to start face tracking. Try desktop Chrome.' : 'Check your camera connection and access settings.')
  }
}

$('clear').onclick = () => {
  transcript.value = ''
  const s = active
  if (!s?.phrase) return
  // Drop the phrase identity so even a final already running cannot restore text.
  clearTimeout(s.phrase.timer)
  record.disabled = true
  $('timing').textContent = 'Phrase discarded'
  resetPhrase(s, 'Transcript cleared. Start a new phrase when ready.')
}
$('stop').onclick = () => stop()
$('enable').onclick = enable
addEventListener('pagehide', () => stop())
document.addEventListener('visibilitychange', () => { if (document.hidden && active) stop() })
if (navigator.mediaDevices?.getUserMedia && video.requestVideoFrameCallback) $('enable').disabled = false
else $('detail').textContent = 'Open this page over HTTPS in a current desktop browser with camera support.'
