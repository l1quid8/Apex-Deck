import { minimum } from './model.js'

export const lessons = [
  ['First phrases', 'move the window', 'stop right there'],
  ['Windows', 'open the left window', 'bring that window forward'],
  ['Editing', 'move that button higher', 'make the text bigger'],
  ['Navigation', 'go back one page', 'scroll to the bottom'],
  ['Review', 'show me the changes', 'try that again']
]

// Derive progress from usable examples, including manual takes. Never turn
// surplus training examples into tests or change a stored take's assignment.
export function nextPrompt(labels, count) {
  const total = labels.length * (minimum + 1)
  let done = 0, next
  for (const label of labels) {
    const train = Math.min(minimum, count(label, false))
    const held = Math.min(1, count(label, true))
    done += train + held
    if (train < minimum) next ??= { label, test: false, number: train + 1 }
    else if (!held) next ??= { label, test: true, number: 1 }
  }
  return { done, total, next }
}

// Inner opening, outer opening and width, in eye-to-chin units. Compare
// over a short interval so the gate works across different camera rates.
function moving(a, b) {
  return Math.abs(a[0]-b[0]) > .016 || Math.abs(a[1]-b[1]) > .02 || Math.abs(a[2]-b[2]) > .03
}

// One gate per prompt. Only fresh single-face detections enter the buffer.
// Both clocks must be continuous. Only media time determines clip boundaries.
export function createGate() {
  let frames = [], quietSince, onset, lastMotion, activeFrames = 0
  let phase = 'settle'
  function retry(reason) {
    frames = []
    quietSince = onset = lastMotion = undefined
    activeFrames = 0
    phase = 'settle'
    return { phase, reason }
  }
  function push(frame) {
    if (!frame) return retry('Keep one face in view.')
    const { time, received, measures } = frame
    const prev = frames.at(-1)
    if (prev && (time <= prev.time || time - prev.time > 350 || received - prev.received > 350)) {
      return retry('Video interrupted.')
    }
    const motion = prev && moving((frames.find(f => time - f.time <= 180) ?? prev).measures, measures)
    frames.push(frame)
    if (phase !== 'recording') {
      while (frames.length > 1 && time - frames[0].time > 340) frames.shift()
    }
    if (phase === 'settle') {
      if (motion || quietSince === undefined) quietSince = time
      if (time - quietSince >= 850) phase = 'ready'
    } else if (phase === 'ready') {
      if (motion) {
        onset ??= time
        if (time - onset >= 35) {
          phase = 'recording'
          lastMotion = time
          activeFrames = 1
        }
      } else onset = undefined
    } else {
      const duration = time - frames[0].time
      if (duration > 5960) return retry('Take too long. Try a shorter pause between words.')
      if (motion) {
        lastMotion = time
        activeFrames++
      }
      if (time - lastMotion >= 700) {
        const fps = Math.round((frames.length - 1)*1000/duration)
        if (activeFrames < 4 || lastMotion - onset < 420) return retry('Too little movement.')
        if (frames.length < 10 || fps < 6) return retry('Too few clear frames.')
        const take = frames
        retry()
        return { phase: 'complete', frames: take, fps }
      }
    }
    return { phase }
  }
  return { push }
}
