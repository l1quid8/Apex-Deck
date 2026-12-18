const pixelsPerFrame = 88 * 88

// A deliberately conservative exposure check for the grayscale mouth crops.
// It looks only for nearly featureless black or white images; normal skin-tone
// variation and dark mouths do not cause a rejection.
export function qualityIssue({ pixels, frames } = {}) {
  if (!pixels || !Number.isInteger(frames) || frames < 1 || pixels.length !== frames * pixelsPerFrame) {
    return 'Could not read the video. Try recording again.'
  }

  let darkFrames = 0
  let brightFrames = 0
  for (let frame = 0; frame < frames; frame++) {
    const histogram = new Uint32Array(256)
    let sum = 0
    const offset = frame * pixelsPerFrame
    for (let i = 0; i < pixelsPerFrame; i++) {
      const value = pixels[offset + i]
      if (!Number.isFinite(value) || value < 0 || value > 255) {
        return 'Could not read the video. Try recording again.'
      }
      histogram[Math.round(value)]++
      sum += value
    }
    const mean = sum / pixelsPerFrame
    const percentile = target => {
      let count = 0
      for (let value = 0; value < 256; value++) {
        count += histogram[value]
        if (count >= target) return value
      }
      return 255
    }
    if (mean < 12 && percentile(pixelsPerFrame * .9) < 24) darkFrames++
    if (mean > 247 && percentile(pixelsPerFrame * .1) > 238) brightFrames++
  }

  // Require the problem to persist through most of the take. A few shadows,
  // highlights, or transition frames should not block calibration.
  if (darkFrames / frames >= .8) return 'Too dark to capture mouth detail. Add light and try again.'
  if (brightFrames / frames >= .8) return 'Too bright to capture mouth detail. Reduce direct light and try again.'
  return ''
}
