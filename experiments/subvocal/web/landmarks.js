import { SHAPE_LENGTH } from './model.js'

// MediaPipe Face Landmarker (468-point face mesh) mouth geometry.
// Landmark indices: 61/291 inner mouth corners, 0/17 outer lip centres,
// 13/14 inner lip centres (13 upper, 14 lower), 33/263 outer eye corners,
// 152 chin tip.
// The landmarks are normalized into a head-aligned frame: origin between the
// eyes, +x across the face, +y toward the chin, scaled by eye-to-chin length.
// Head position, distance and tilt therefore cancel out and mostly lip
// articulation remains.
export const upperLoop = [61, 185, 40, 39, 37, 0, 267, 269, 270, 409, 291]
export const lowerLoop = [291, 375, 321, 405, 314, 17, 84, 181, 91, 146, 61]
// The inner lip line, top then bottom, and the two mouth corners.
// The inner lip line is one continuous ring: the upper inner edge runs from the
// left corner to the right corner, the lower inner edge returns to the left
// corner. Both sub-lists share their endpoints (78 and 308).
// `innerUpper`/`innerLower` follow the MediaPipe 468-point mesh, where
// landmark 13 is the upper inner lip centre and 14 the lower inner lip centre.
// Every consecutive pair below is a real mesh edge; a wrong neighbour spikes
// across the mouth instead of outlining a lip.
export const innerUpper = [78, 191, 80, 81, 82, 13, 312, 311, 310, 415, 308]
export const innerLower = [308, 324, 318, 402, 317, 14, 87, 178, 88, 95, 78]
export const innerLoop = [...innerUpper, ...innerLower]
export const cornerLoop = [61, 291]

// The first lip-contour build listed the inner lip ring differently (13/14
// swapped and edges interleaved). Shapes saved by that build are reordered to
// the current canonical layout during migration so old and new takes agree.
const legacyInnerOrder = [78, 95, 88, 178, 87, 14, 317, 402, 318, 324, 308, 78, 191, 80, 81, 82, 13, 312, 311, 310, 415, 308]
const innerStart = (upperLoop.length + lowerLoop.length + cornerLoop.length) * 2
const legacyInnerSource = innerLoop.map(i => legacyInnerOrder.indexOf(i))
export function reorderLegacyShape(shape) {
  if (!shape || shape.length % SHAPE_LENGTH) return shape
  const out = new Float32Array(shape.length)
  for (let base = 0; base < shape.length; base += SHAPE_LENGTH) {
    for (let i = 0; i < innerStart; i++) out[base + i] = shape[base + i]
    for (let k = 0; k < innerLoop.length; k++) {
      const src = base + innerStart + 2 * legacyInnerSource[k]
      out[base + innerStart + 2 * k] = shape[src]
      out[base + innerStart + 2 * k + 1] = shape[src + 1]
    }
  }
  return out
}

// Each shape holds SHAPE_LENGTH values: upper loop, lower loop, the two
// mouth corners and the inner lip line, as (x, y) pairs. `measures` holds
// the inner lip gap, outer lip gap, mouth width, upper-lip height and
// lower-lip height.
// `points` is the landmark array. MediaPipe returns coordinates normalized
// to the frame (0..1). `floor` is the smallest usable eye spacing in those
// same units: a face below about 3% of the frame side is too small to read.
// Returns { shape, measures } or null when the mouth cannot be measured
// reliably (eyes too close, mouth corner geometry implausible, a value out
// of range).
export function mouthShape(points, floor = 0.03) {
  if (!points || points.length < 468) return null
  const p = i => points[i]
  for (const i of [33, 263, 10, 152, 61, 291, 0, 17, 13, 14]) if (!p(i)) return null
  const eyeDistance = Math.hypot(p(263).x - p(33).x, p(263).y - p(33).y)
  if (!(eyeDistance > floor)) return null
  // Head frame: origin halfway between the eyes, +y along the nose toward the
  // chin, +x across the face (sign chosen so the corner order is stable).
  const midX = (p(33).x + p(263).x) / 2, midY = (p(33).y + p(263).y) / 2
  const downX = p(152).x - midX, downY = p(152).y - midY
  const down = Math.hypot(downX, downY)
  if (!(down > eyeDistance)) return null
  const vyX = downX / down, vyY = downY / down
  const eyeX = (p(263).x - p(33).x) / eyeDistance, eyeY = (p(263).y - p(33).y) / eyeDistance
  // Choose the across-face axis so the eye line stays mostly along +x.
  let vxX = -vyY, vxY = vyX
  if (eyeX * vxX + eyeY * vxY < 0) { vxX = -vxX; vxY = -vxY }
  // Scale: distance from eye line to chin tip. This is bigger than the eye
  // spacing, so a landmark just has to stay within a couple of scales.
  const scale = down
  const normalize = q => {
    const dx = q.x - midX, dy = q.y - midY
    return [(dx * vxX + dy * vxY) / scale, (dx * vyX + dy * vyY) / scale]
  }
  const [c1x, c1y] = normalize(p(61))
  const [c2x, c2y] = normalize(p(291))
  if (![c1x, c1y, c2x, c2y].every(Number.isFinite)) return null
  const width = Math.hypot(c2x - c1x, c2y - c1y)
  if (!(width > 0.1 && width < 0.9)) return null
  const shape = new Float32Array(SHAPE_LENGTH)
  let o = 0
  for (const loop of [upperLoop, lowerLoop, cornerLoop, innerLoop]) {
    for (const i of loop) {
      const raw = p(i)
      if (!raw) return null
      const [x, y] = normalize(raw)
      if (!(Math.abs(x) < 2 && Math.abs(y) < 2)) return null
      shape[o++] = x
      shape[o++] = y
    }
  }
  const [u0x, u0y] = normalize(p(0)), [d0x, d0y] = normalize(p(17))
  const [i13x, i13y] = normalize(p(13)), [i14x, i14y] = normalize(p(14))
  // Inner lip gap, outer lip gap, mouth width, upper-lip height (outer centre
  // to inner centre of the upper lip), lower-lip height.
  const measures = Float32Array.from([
    Math.hypot(i13x - i14x, i13y - i14y),
    Math.hypot(d0x - u0x, d0y - u0y),
    width,
    Math.hypot(u0x - i13x, u0y - i13y),
    Math.hypot(i14x - d0x, i14y - d0y)
  ])
  if (!measures.every(Number.isFinite)) return null
  return { shape, measures }
}

// Smoothly average a shape with the previous smoothed shape. `alpha` is the
// weight of the new frame (1 = no smoothing).
export function smoothShape(previous, next, alpha = .45) {
  if (!previous || previous.length !== next.length) return Float32Array.from(next)
  const out = new Float32Array(next.length)
  for (let i = 0; i < next.length; i++) out[i] = previous[i] + alpha * (next[i] - previous[i])
  return out
}
