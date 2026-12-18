import { FaceDetector, FilesetResolver } from './vision_bundle.mjs'
import { alignment, crop, sample } from './core.js'

const $ = id => document.getElementById(id)
const video = $('video'), guide = $('guide'), record = $('record')
const canvas = document.createElement('canvas')
canvas.width = canvas.height = 88
const ctx = canvas.getContext('2d', { willReadFrequently: true })
let active, onTake, onChange
export const camera = () => ({ ready: !!active?.transform, recording: !!active?.phrase })

function status(message) {
  if ($('status').textContent !== message) $('status').textContent = message
}

export function stop(reason) {
  const s = active
  active = null
  if (s) {
    clearTimeout(s.phrase?.timer)
    clearTimeout(s.timeout)
    if (s.callback !== undefined) video.cancelVideoFrameCallback(s.callback)
    s.reader?.cancel().catch(() => {})
    s.stream?.getTracks().forEach(track => track.stop())
    s.detector?.close()
    s.phrase = null
  }
  video.srcObject = null
  $('timing').textContent = ''
  canvas.width = 88
  guide.hidden = $('stop').hidden = true
  $('idle').hidden = $('enable').hidden = false
  $('detail').textContent = reason || 'Face the camera in even light. Your microphone stays off.'
  status('Camera off')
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
  if (p.frames.length < 12 || finished - p.frames.at(-1).received > 350 || seconds < .6 || fps < 10 || p.lost) {
    $('detail').textContent = 'Too little clear video. Keep one face in view and try again for 2–5 seconds.'
    return
  }
  $('detail').textContent = ''
  onTake({ pixels: sample(p.frames), fps, finished })
}

record.onclick = () => {
  const s = active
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
    s.detections = s.transform = null
    if (s.phrase) s.phrase.lost = true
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
    const p = s.phrase
    if (!p) {
      const message = s.transform ? 'Ready' : detections.length > 1 ? 'One face only' : 'Move closer · Face camera'
      if (message !== $('status').textContent) {
        status(message)
        onChange()
      }
      if (!s.prompted) {
        $('detail').textContent = 'Keep your head steady. Start and end with your mouth at rest.'
        s.prompted = true
        clearTimeout(s.timeout)
      }
      return
    }
    if (received < p.started) return
    const elapsed = received - p.started
    $('timing').textContent = (Math.max(0, elapsed)/1000).toFixed(1) + ' / 6.0 s'
    const last = p.frames.at(-1)
    const stalled = received - (last?.received ?? p.started) > 350 || (last && time - last.time > 350)
    if (detections.length > 1 || stalled) p.lost = true
    if (!s.transform || p.lost) {
      status('Tracking lost')
      if (p.lost) finish(s)
      return
    }
    status('Recording')
    p.frames.push({ time, received, pixels: crop(ctx, source, s.transform) })
  } catch {
    stop('Face tracking failed. Restart the camera in a supported desktop browser.')
  }
}

async function enable() {
  const s = active = { last: -Infinity }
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
    s.timeout = setTimeout(() => stop('Tracker or camera timed out. Check your connection and retry.'), 45000)
    await video.play()
    if (active !== s) return
    status('Finding face…')
    $('idle').hidden = true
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

export function setupCamera(take, change) {
  onTake = take
  onChange = change
  $('stop').onclick = () => stop()
  $('enable').onclick = enable
  if (navigator.mediaDevices?.getUserMedia && video.requestVideoFrameCallback) $('enable').disabled = false
  else $('detail').textContent = 'Use a current browser with camera support over HTTPS.'
}
