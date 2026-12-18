import { FaceLandmarker, FilesetResolver } from './vision_bundle.mjs'
import { alignment, crop } from './core.js'
import { mouthShape, smoothShape, upperLoop, lowerLoop, innerUpper, innerLower, innerOutline, cornerLoop } from './landmarks.js'
import { createGate } from './calibration.js'
import { SHAPE_LENGTH } from './model.js'

const $ = id => document.getElementById(id)
const video = $('video'), guide = $('guide'), record = $('record')
const canvas = document.createElement('canvas')
canvas.width = canvas.height = 88
const ctx = canvas.getContext('2d', { willReadFrequently: true })

// Landmark indices for the reference face used by core.js alignment. The
// alignment expects eye centres (Auto-AVSR's 20words_mean_face.npy), so take
// the midpoint of each eye's corner pair rather than the outer corners, which
// would zoom the mouth crop out by about 30%.
const eyeLeft = [33, 133], eyeRight = [263, 362], nose = 1, mouthCenter = 13
const average = (face, pair) => ({ x: (face[pair[0]].x + face[pair[1]].x)/2, y: (face[pair[0]].y + face[pair[1]].y)/2 })
const alignPoints = face => [eyeLeft, eyeRight, nose, mouthCenter].map(k =>
  Array.isArray(k) ? average(face, k) : face[k])

let active, onTake, onChange
export const camera = () => ({ ready: !!(active?.transform && active?.shape), recording: !!active?.phrase })

function status(message) {
  if ($('status').textContent !== message) $('status').textContent = message
}

export function stop(reason) {
  const s = active
  active = null
  if (s) {
    clearTimeout(s.phrase?.timer)
    clearTimeout(s.timeout)
    clearTimeout(s.auto?.timeout)
    if (s.callback !== undefined) video.cancelVideoFrameCallback(s.callback)
    s.reader?.cancel().catch(() => {})
    s.stream?.getTracks().forEach(track => track.stop())
    s.landmarker?.close()
    s.phrase = null
  }
  video.srcObject = null
  $('timing').textContent = ''
  canvas.width = 88
  guide.hidden = true
  for (const id of ['contour-path', 'contour-path-lower', 'contour-path-inner', 'corner-path']) $(id).setAttribute('d', '')
  $('stop').hidden = true
  $('idle').hidden = $('enable').hidden = false
  $('detail').textContent = reason || 'Face the camera in even light. Your microphone stays off.'
  status('Camera off')
  s?.auto?.onStop()
  onChange()
}

function finish(s) {
  if (active !== s || !s.phrase) return
  const p = s.phrase
  s.phrase = null
  clearTimeout(p.timer)
  canvas.width = 88
  const finished = performance.now()
  const seconds = (finished - p.started)/1000
  const fps = seconds > 0 ? Math.round(p.frames.length/seconds) : 0
  $('timing').textContent = seconds.toFixed(1) + ' s · ' + fps + ' fps'
  onChange()
  // Face Landmarker is heavier than the old detector; accept slower cameras
  // as long as the mouth was tracked continuously for long enough to resample.
  if (p.frames.length < 10 || finished - p.frames.at(-1).received > 350 || seconds < .6 || fps < 6 || p.lost) {
    $('detail').textContent = 'Too little clear video. Keep one face in view and try again for 2–5 seconds.'
    return
  }
  $('detail').textContent = ''
  // Resample both inputs on one 25 Hz clock so pixel frame i and shape frame
  // i always describe the same instant. Shapes come from the same detected
  // frame; missing detections are filled from the previous track.
  const { pixels, shapes, frames } = sampleTake(p.frames)
  onTake({ pixels, shapes, frames, fps, finished, lips: p.frames.filter(f => f.shape).length })
}

// Nearest captured frame on the model's 25 Hz clock, regardless of webcam fps.
// Pixels are 88x88 gray rows; shapes are SHAPE_LENGTH floats per sampled frame.
function sampleTake(frames) {
  const count = Math.min(150, 1 + Math.round((frames.at(-1).time - frames[0].time)/40))
  const pixels = new Uint8Array(count*88*88)
  const shapes = new Float32Array(count*SHAPE_LENGTH)
  let j = 0
  let used = 0
  for (let i = 0; i < count; i++) {
    const target = frames[0].time + i*40
    while (j+1 < frames.length && (frames[j].time + frames[j+1].time)/2 <= target) j++
    pixels.set(frames[j].pixels, i*88*88)
    if (frames[j].shape) {
      shapes.set(frames[j].shape, i*SHAPE_LENGTH)
      used++
    } else if (i) shapes.set(shapes.subarray((i-1)*SHAPE_LENGTH, i*SHAPE_LENGTH), i*SHAPE_LENGTH)
  }
  return { pixels, shapes, frames: count, lips: used }
}

// Stop observing between prompts, including while IndexedDB is saving.
// A fresh gate ensures pre-roll never carries over to another label or split.
export function watchPrompt(onCue, onComplete, onStop, options = {}) {
  if (!active) void enable()
  const s = active
  if (!s || s.phrase) return onStop()
  const gate = createGate({ sensitivity: options.sensitivity || 'subtle' })
  clearTimeout(s.auto?.timeout)
  const auto = s.auto = { onStop, push, trigger }
  auto.timeout = setTimeout(() => {
    if (active === s && s.auto === auto) stop('Calibration timed out. Start again to resume.')
  }, 45000)
  function finishResult(result) {
    if (result.phase !== 'complete') {
      onCue(result.phase, result.reason, result.level)
      return
    }
    clearTimeout(auto.timeout)
    auto.push = null
    auto.trigger = null
    onComplete({ ...sampleTake(result.frames), fps: result.fps })
  }
  function push(frame) {
    finishResult(gate.push(frame))
  }
  function trigger() {
    finishResult(gate.trigger())
  }
}

export function triggerPrompt() {
  active?.auto?.trigger?.()
}

record.onclick = () => {
  const s = active
  if (!s || s.auto) return
  if (s.phrase) return finish(s)
  s.phrase = { started: performance.now(), frames: [], timer: setTimeout(() => finish(s), 6000) }
  $('detail').textContent = 'Mouth the phrase silently. Press Finish within six seconds.'
  status('Recording')
  onChange()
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
  if (!Number.isFinite(time)) return
  if (time < s.last) {
    s.detections = s.transform = s.shape = null
    s.detectedAt = -Infinity
    if (s.phrase) s.phrase.lost = true
    s.auto?.push?.(null)
  } else if (time - s.last < 18) return
  s.last = time
  try {
    // Track every delivered frame (25 Hz on a typical webcam) so the lip
    // contours stay in step with the mouth crops, but never more often than
    // every 30 ms. Face Landmarker runs on the raw camera frame; only the
    // preview is mirrored.
    if (s.landmarker && time - s.detectedAt >= 30) {
      // MediaPipe rejects a timestamp that does not strictly increase, even by
      // a millisecond, so always step past the previous one. The video's own
      // media clock drives the sampling interval above; the wall clock only
      // needs to move forward.
      const stamp = Math.max((s.timestamp ?? -1) + 1, Math.round(performance.now()))
      try {
        const result = s.landmarker.detectForVideo(source, stamp)
        s.timestamp = stamp
        s.misses = 0
        s.detections = result.faceLandmarks ?? []
      } catch (error) {
        // One unreadable frame should not end the session unless it repeats.
        s.misses = (s.misses || 0) + 1
        if (s.misses > 8) throw error
        s.detections = []
      }
      s.detectedAt = time
    }
    const landmarks = s.detections || []
    const w = source.displayWidth ?? video.videoWidth
    const h = source.displayHeight ?? video.videoHeight
    const face = landmarks.length === 1 ? landmarks[0] : null
    const points = face ? alignPoints(face).map(k => [k.x*w, k.y*h]) : null
    const valid = points && points.every(([x,y]) => x>0 && x<w && y>0 && y<h)
      && points[1][0] - points[0][0] >= 36
    s.transform = valid ? alignment(points, s.transform) : null
    const measured = face ? mouthShape(face, 0.03) : null
    // Smooth the contours over time, but only while a single face stays in view.
    s.shape = measured ? smoothShape(s.shape, measured.shape) : null
    guide.hidden = !s.transform || !s.shape
    const vw = video.clientWidth, vh = video.clientHeight
    if (s.transform && s.shape && vw > 0 && vh > 0) {
      // The preview is mirrored and uses object-fit: cover, so map each
      // normalized landmark into the visible part of the frame, flip it to
      // match the preview, then place it in the 0-100 overlay viewBox.
      const cover = Math.max(vw/w, vh/h)
      const spanX = w*cover/vw*100, spanY = h*cover/vh*100
      const map = k => [
        Math.round((50 + (.5 - k.x)*spanX)*100)/100,
        Math.round((50 + (k.y - .5)*spanY)*100)/100
      ]
      // Each lip is drawn as a closed ring: the outer edge is listed from the
      // left corner toward the right, then the matching inner edge is traced
      // back so no straight chord crosses the mouth. The inner lip opening is
      // one continuous closed loop. The corner pair stays an open line.
      const line = (loop, close) => loop.map((i, j) => (j ? 'L' : 'M') + map(face[i]).join(' ')).join(' ') + (close ? 'Z' : '')
      const ring = (outer, inner) => [...outer, ...inner.slice().reverse()]
      $('contour-path').setAttribute('d', line(ring(upperLoop, innerUpper), true))
      $('contour-path-lower').setAttribute('d', line(ring(lowerLoop, innerLower), true))
      $('contour-path-inner').setAttribute('d', line(innerOutline.slice(0, -1), true))
      $('corner-path').setAttribute('d', line(cornerLoop, false))
      const xs = [], ys = []
      for (const i of [...upperLoop, ...lowerLoop]) {
        const [x, y] = map(face[i])
        xs.push(x*vw/100); ys.push(y*vh/100)
      }
      const left = Math.min(...xs), right = Math.max(...xs), top = Math.min(...ys), bottom = Math.max(...ys)
      guide.style.left = (left + right)/2 + 'px'
      guide.style.top = (top + bottom)/2 + 'px'
      guide.style.width = Math.max(1, right - left) + 'px'
      guide.style.height = Math.max(1, bottom - top) + 'px'
    } else if (!s.transform || !s.shape) {
      for (const id of ['contour-path', 'contour-path-lower', 'contour-path-inner', 'corner-path']) $(id).setAttribute('d', '')
    }
    const p = s.phrase
    if (!p) {
      const message = s.transform && s.shape ? 'Ready'
        : landmarks.length > 1 ? 'One face only' : 'Move closer · Face camera'
      if (message !== $('status').textContent) {
        status(message)
        onChange()
      }
      if (!s.prompted) {
        $('detail').textContent = 'Keep your head steady. Start and end with your mouth at rest.'
        s.prompted = true
        clearTimeout(s.timeout)
      }
      if (s.auto?.push && time === s.detectedAt) {
        s.auto.push(s.transform && s.shape ? {
          time, received, measures: measured.measures, shape: s.shape, pixels: crop(ctx, source, s.transform)
        } : null)
      }
      return
    }
    if (received < p.started) return
    const elapsed = received - p.started
    $('timing').textContent = (Math.max(0, elapsed)/1000).toFixed(1) + ' / 6.0 s'
    const last = p.frames.at(-1)
    const stalled = received - (last?.received ?? p.started) > 350 || (last && time - last.time > 350)
    if (landmarks.length > 1 || stalled) p.lost = true
    if (!s.transform || !s.shape || p.lost) {
      status('Tracking lost')
      if (p.lost) finish(s)
      return
    }
    status('Recording')
    p.frames.push({ time, received, pixels: crop(ctx, source, s.transform), shape: s.shape ? Float32Array.from(s.shape) : null })
  } catch {
    stop('Face tracking failed. Restart the camera in a supported desktop browser.')
  }
}

async function enable() {
  const s = active = { last: -Infinity, detectedAt: -Infinity }
  $('enable').hidden = true
  $('stop').hidden = false
  status('Requesting camera…')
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
    s.timeout = setTimeout(() => stop('Tracker or camera timed out. Check your connection and retry.'), 60000)
    await video.play()
    if (active !== s) return
    status('Finding face…')
    $('idle').hidden = true
    const vision = await FilesetResolver.forVisionTasks(location.origin)
    if (active !== s) return
    const landmarker = await FaceLandmarker.createFromOptions(vision, {
      // Two faces keeps the "One face only" guard reachable: with one, the
      // landmarker would silently pick a face when someone else walks in.
      baseOptions: { modelAssetPath: '/face_landmarker.task' }, numFaces: 2, runningMode: 'VIDEO'
    })
    if (active !== s) return landmarker.close()
    s.landmarker = landmarker
    void capture(s)
  } catch (error) {
    if (active !== s) return
    stop(error.name === 'NotAllowedError' ? 'Allow camera access in site settings, then try again.'
      : s.stream ? 'Unable to start lip tracking. Try desktop Chrome.' : 'Check your camera connection and access settings.')
  }
}

export function setupCamera(take, change) {
  onTake = take
  onChange = change
  $('stop').onclick = () => stop()
  $('enable').onclick = enable
  if (navigator.mediaDevices?.getUserMedia && video.requestVideoFrameCallback) $('enable').disabled = false
  else $('detail').textContent = 'Use a current browser with camera support over HTTPS.'
}
