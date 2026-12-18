import { minimum } from './model.js'

export const lessons = [
  ['First phrases', 'move the window', 'stop right there'],
  ['Windows', 'open the left window', 'bring that window forward'],
  ['Editing', 'move that button higher', 'make the text bigger'],
  ['Navigation', 'go back one page', 'scroll to the bottom'],
  ['Review', 'show me the changes', 'try that again']
]

export const sensitivities = ['subtle', 'medium', 'full']
export const sensitivityNames = {
  subtle: 'Minor / subtle',
  medium: 'Medium',
  full: 'Full'
}

const PROFILES = {
  // Minor silent lip movements: tracks tiny deviations from the resting mouth
  // baseline (including lip compression where inner gap barely opens).
  subtle: {
    inner: 0.0055, outer: 0.0075, width: 0.010, lip: 0.005,
    settleMs: 650, onsetHoldMs: 20, quietEndMs: 560, minActiveFrames: 2, minActiveMs: 180,
    useBaseline: true
  },
  // Medium silent articulation: balanced between gentle mouthing and noise rejection.
  medium: {
    inner: 0.010, outer: 0.013, width: 0.018, lip: 0.009,
    settleMs: 750, onsetHoldMs: 30, quietEndMs: 620, minActiveFrames: 3, minActiveMs: 280,
    useBaseline: true
  },
  // Full articulation: original stricter thresholds (default when createGate()
  // is called with no options, preserving existing unit test behavior).
  full: {
    inner: 0.016, outer: 0.020, width: 0.030, lip: Infinity,
    settleMs: 850, onsetHoldMs: 35, quietEndMs: 700, minActiveFrames: 4, minActiveMs: 420,
    useBaseline: false
  }
}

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

// Inner opening, outer opening, mouth width, upper-lip height and lower-lip
// height, in eye-to-chin units. Returns normalized motion ratio (>= 1 means active).
function motionRatio(a, b, profile) {
  if (!a || !b) return 0
  let ratio = Math.max(
    Math.abs(a[0] - b[0]) / profile.inner,
    Math.abs(a[1] - b[1]) / profile.outer,
    Math.abs(a[2] - b[2]) / profile.width
  )
  if (Number.isFinite(profile.lip) && a.length >= 5 && b.length >= 5) {
    ratio = Math.max(
      ratio,
      Math.abs(a[3] - b[3]) / profile.lip,
      Math.abs(a[4] - b[4]) / profile.lip
    )
  }
  return ratio
}

// One gate per prompt. Only fresh single-face detections enter the buffer.
// Both clocks must be continuous. Only media time determines clip boundaries.
export function createGate(options = {}) {
  const key = sensitivities.includes(options?.sensitivity) ? options.sensitivity : 'full'
  const profile = PROFILES[key]
  let frames = [], quietSince, onset, lastMotion, activeFrames = 0
  let phase = 'settle', baseline = null, baselineSum = null, baselineCount = 0
  let manualActive = false

  function retry(reason) {
    frames = []
    quietSince = onset = lastMotion = undefined
    activeFrames = 0
    baseline = baselineSum = null
    baselineCount = 0
    manualActive = false
    phase = 'settle'
    return { phase, reason, level: 0 }
  }

  function complete(force = false) {
    if (frames.length < 10) return retry('Too few clear frames.')
    const duration = frames.at(-1).time - frames[0].time
    if (duration <= 0) return retry('Too few clear frames.')
    const fps = Math.round((frames.length - 1) * 1000 / duration)
    if (!force && (activeFrames < profile.minActiveFrames || (lastMotion ?? 0) - (onset ?? 0) < profile.minActiveMs)) {
      return retry('Too little movement.')
    }
    if (frames.length < 10 || fps < 6) return retry('Too few clear frames.')
    const take = frames
    retry()
    return { phase: 'complete', frames: take, fps, level: 0 }
  }

  function push(frame) {
    if (!frame) return retry('Keep one face in view.')
    const { time, received, measures } = frame
    const prev = frames.at(-1)
    if (prev && (time <= prev.time || time - prev.time > 350 || received - prev.received > 350)) {
      return retry('Video interrupted.')
    }
    const ref = prev ? (frames.find(f => time - f.time <= 180) ?? prev).measures : null
    let ratio = ref ? motionRatio(ref, measures, profile) : 0
    if (profile.useBaseline && baseline && phase !== 'settle') {
      ratio = Math.max(ratio, motionRatio(baseline, measures, profile) * 0.9)
    }
    const motion = ratio > 1
    const level = Math.min(1, ratio / 1.6)

    frames.push(frame)
    if (phase !== 'recording') {
      while (frames.length > 1 && time - frames[0].time > 340) frames.shift()
    }
    if (phase === 'settle') {
      if (motion || quietSince === undefined) {
        quietSince = time
        baselineSum = Float32Array.from(measures)
        baselineCount = 1
      } else if (baselineSum && measures.length === baselineSum.length) {
        for (let i = 0; i < measures.length; i++) baselineSum[i] += measures[i]
        baselineCount++
      }
      if (time - quietSince >= profile.settleMs) {
        if (baselineSum && baselineCount > 0) {
          baseline = Float32Array.from(baselineSum, v => v / baselineCount)
        }
        phase = 'ready'
      }
    } else if (phase === 'ready') {
      if (manualActive || motion) {
        onset ??= time
        if (manualActive || time - onset >= profile.onsetHoldMs) {
          phase = 'recording'
          lastMotion = time
          activeFrames = 1
        }
      } else {
        onset = undefined
        // Gently track slow head/jaw posture drift while resting
        if (profile.useBaseline && baseline && measures.length === baseline.length) {
          for (let i = 0; i < measures.length; i++) baseline[i] = baseline[i] * 0.92 + measures[i] * 0.08
        }
      }
    } else {
      const duration = time - frames[0].time
      if (duration > 5960) return manualActive ? complete(true) : retry('Take too long. Try a shorter pause between words.')
      if (motion) {
        lastMotion = time
        activeFrames++
      }
      if (!manualActive && time - lastMotion >= profile.quietEndMs) {
        return complete(false)
      }
    }
    return { phase, level }
  }

  function trigger() {
    if (phase === 'ready' || phase === 'settle') {
      manualActive = true
      const now = frames.at(-1)?.time ?? 0
      onset = now
      lastMotion = now
      activeFrames = profile.minActiveFrames
      phase = 'recording'
      return { phase, level: 1 }
    }
    if (phase === 'recording') {
      manualActive = false
      return complete(true)
    }
    return { phase, level: 0 }
  }

  return { push, trigger }
}
