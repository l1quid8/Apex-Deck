// Closed vocabulary. Each example is one whole utterance, never a single frame.
// Two synchronized inputs describe a take: the mouth imagery (88x88 grayscale
// crops at 25 Hz) and the lip-contour geometry (normalized landmark shapes at
// the same 25 Hz clock). Models can train on imagery only, geometry only or
// both, so the three can be compared on the same held-out test takes.
export const minimum = 3
export const normalize = text => text.trim().replace(/\s+/g, ' ').toLowerCase()
export const modes = ['combined', 'image', 'shape']
export const modeNames = { combined: 'Image + lip contours', image: 'Image only', shape: 'Lip contours only' }
const cells = 10 * 6
const steps = 12
// Landmark shape per sampled frame, from landmarks.js: upper outer loop
// (11 points), lower outer loop (11), the two mouth corners (2) and inner lip
// line (22), each stored as an (x, y) pair.
export const SHAPE_LENGTH = (11 + 11 + 2 + 22) * 2

// Shared temporal layout for both feature kinds: trim idle time at the ends
// with two frames of context, average the active window into `steps` equal
// bins, then keep both the shape relative to the take mean and the raw curve.
function pool(values, frames, dimension, change, minimumMotion, floor = .035) {
  const threshold = Math.max(floor, .18*Math.max(...change))
  const start = Math.max(0, change.findIndex(x => x > threshold)-2)
  const end = Math.min(frames, change.findLastIndex(x => x > threshold)+3)
  const length = end-start >= steps ? end-start : frames
  const offset = length === frames ? 0 : start
  const trajectory = new Float32Array(steps * dimension)
  for (let t = 0; t < length; t++) {
    const bin = Math.floor(t*steps/length)
    const size = Math.ceil((bin+1)*length/steps) - Math.ceil(bin*length/steps)
    for (let i = 0; i < dimension; i++) trajectory[bin*dimension+i] += values[(offset+t)*dimension+i]/size
  }
  const vector = new Float32Array(trajectory.length*2)
  let motion = 0
  for (let i = 0; i < dimension; i++) {
    let mean = 0
    for (let j = i; j < trajectory.length; j += dimension) mean += trajectory[j]/steps
    for (let j = i; j < trajectory.length; j += dimension) {
      const delta = trajectory[j]-mean
      vector[j] = delta
      vector[j+trajectory.length] = .12*trajectory[j]
      motion += delta*delta
    }
  }
  if (motion / trajectory.length < minimumMotion) return null
  const norm = Math.sqrt(vector.reduce((sum, x) => sum+x*x, 0))
  return norm > 0 ? vector.map(x => x/norm) : null
}

// Pool the central 60 x 36 region and normalize lighting per frame. Keep both
// shape and movement relative to this take's mean. No corpus statistics.
export function features(pixels, options = {}) {
  const frames = pixels.length / (88 * 88)
  if (!Number.isInteger(frames) || frames < steps) throw Error('Record a longer take.')
  const normalized = new Float32Array(frames * cells)
  const change = new Float32Array(frames)
  const patch = new Float32Array(cells)
  for (let t = 0; t < frames; t++) {
    let sum = 0, squares = 0
    for (let i = 0; i < cells; i++) {
      const start = t*88*88 + (26 + Math.floor(i/10)*6)*88 + 14 + (i%10)*6
      let value = 0
      for (let y = 0; y < 6; y++) {
        for (let x = 0; x < 6; x++) value += pixels[start + y*88 + x]
      }
      value /= 36
      patch[i] = value
      sum += value
      squares += value*value
    }
    const mean = sum / cells
    const spread = Math.sqrt(Math.max(64, squares/cells - mean*mean))
    for (let i = 0; i < cells; i++) {
      const index = t*cells+i
      normalized[index] = (patch[i]-mean)/spread
      if (t) change[t] += Math.abs(normalized[index]-normalized[index-cells])/cells
    }
  }
  const subtle = options?.sensitivity === 'subtle' || options?.sensitivity === 'medium'
  const minMotion = options?.sensitivity === 'subtle' ? .00025 : options?.sensitivity === 'medium' ? .0008 : .0025
  const floor = subtle ? .012 : .035
  const vector = pool(normalized, frames, cells, change, minMotion, floor)
  if (!vector) throw Error('Too little movement. Try again with clear mouth movements.')
  return vector
}

// Landmark shapes sampled on the same 25 Hz clock as the pixels: `shapes` is
// either `frames` consecutive Float32Arrays from landmarks.js (each
// SHAPE_LENGTH values) or one flat Float32Array holding all frames in order.
// Shape and motion are normalized per take and per point.
export function shapeFeatures(shapes, frames, options = {}) {
  if (!shapes || frames < steps) throw Error('Record a longer take.')
  const flat = shapes instanceof Float32Array
  const length = flat ? frames * SHAPE_LENGTH : frames
  if (shapes.length !== length || (!flat && !shapes.every(row => row?.length === SHAPE_LENGTH))) {
    throw Error('Record a longer take.')
  }
  const value = (t, i) => flat ? shapes[t*SHAPE_LENGTH+i] : shapes[t][i]
  const change = new Float32Array(frames)
  for (let t = 1; t < frames; t++) {
    let sum = 0
    for (let i = 0; i < SHAPE_LENGTH; i++) sum += Math.abs(value(t, i) - value(t-1, i))
    change[t] = sum / SHAPE_LENGTH
  }
  const values = new Float32Array(frames * SHAPE_LENGTH)
  for (let t = 0; t < frames; t++) {
    for (let i = 0; i < SHAPE_LENGTH; i++) values[t*SHAPE_LENGTH+i] = value(t, i)
  }
  // Landmark changes per frame are much smaller than brightness changes, so
  // use a lower motion floor and acceptance threshold for contour features.
  const minMotion = options?.sensitivity === 'subtle' ? 2e-7 : options?.sensitivity === 'medium' ? 5e-6 : .00002
  const floor = options?.sensitivity === 'subtle' ? .0001 : options?.sensitivity === 'medium' ? .0004 : .0008
  const vector = pool(values, frames, SHAPE_LENGTH, change, minMotion, floor)
  if (!vector) throw Error('Too little lip movement. Try again with clear mouth movements.')
  return vector
}

// One take's model input for a mode. Unknown modes fall back to whatever
// inputs the take actually has, so old image-only takes stay usable.
export function takeVector(row, mode = 'combined') {
  const hasShape = !!row.shapeVector
  const effective = mode === 'shape' && !hasShape ? 'image'
    : mode === 'image' || !hasShape ? 'image'
    : mode === 'shape' ? 'shape'
    : row.shapeVector && row.vector ? 'combined' : 'image'
  if (effective === 'image') return row.vector
  if (effective === 'shape') return row.shapeVector
  const both = new Float32Array(row.vector.length + row.shapeVector.length)
  both.set(row.vector, 0)
  // Scale geometry so the two kinds contribute comparably to the initial fit.
  both.set(row.shapeVector, row.vector.length)
  const norm = Math.sqrt(both.reduce((sum, x) => sum+x*x, 0))
  return both.map(x => x/norm)
}

// Only 'image' stays 'image'. An explicit 'combined' selection never silently
// downgrades: if the library cannot train that input, the Train tab says so
// and disables the button instead of training a different kind of model.
export function effectiveMode(samples, mode = 'combined') {
  return mode
}

export function vocabulary(samples, mode = 'combined') {
  const use = effectiveMode(samples, mode)
  const counts = new Map()
  for (const row of samples) {
    if (row.test) continue
    const kind = kindOf(row, use)
    if (kind !== use) continue
    counts.set(row.label, (counts.get(row.label) || 0) + 1)
  }
  return [...counts.keys()].filter(label => counts.get(label) >= minimum)
}

function kindOf(row, mode) {
  if (mode === 'image') return row.vector ? 'image' : 'missing'
  if (mode === 'shape') return row.shapeVector ? 'shape' : 'missing'
  return row.shapeVector && row.vector ? 'combined' : 'missing'
}

function probabilities(weights, vector) {
  const scores = weights.map(w => {
    let sum = 0
    for (let i = 0; i < vector.length; i++) sum += w[i]*vector[i]
    return sum
  })
  const max = Math.max(...scores)
  const exp = scores.map(value => Math.exp(value-max))
  const total = exp.reduce((a,b) => a+b, 0)
  return exp.map(x => x/total)
}

// Fit L2-regularized multinomial logistic regression from zero. Class-balanced
// gradients prevent a frequently corrected phrase from dominating the loss.
// `mode` selects which synchronized inputs the model sees: 'combined',
// 'image' or 'shape'. In the contour modes a take without lip contours
// (recorded before tracking existed) is skipped; the image mode keeps it.
export function train(samples, mode = 'combined') {
  const use = effectiveMode(samples, mode)
  const labels = vocabulary(samples, mode)
  if (labels.length < 2) throw Error(use === 'shape'
    ? 'Complete three lip-contour training takes for each of two phrases.'
    : use === 'combined'
      ? 'Complete three training takes with both mouth imagery and lip contours for each of two phrases. Image-only takes count only for Image only.'
      : 'Complete three training takes for each of two phrases.')
  // In a contour mode the input dimensions must match across every take, so
  // old takes without contours are left out of the fit rather than padded.
  const rows = samples.filter(row => !row.test && labels.includes(row.label) &&
    (use === 'image' ? !!row.vector : use === 'shape' ? !!row.shapeVector : !!row.vector && !!row.shapeVector))
  if (!rows.length) throw Error('No usable training takes for this input.')
  const inputs = rows.map(row => takeVector(row, use))
  const counts = labels.map(label => rows.filter(row => row.label === label).length)
  const weights = labels.map(() => new Float32Array(inputs[0].length))
  const gradients = weights.map(w => new Float32Array(w.length))
  for (let epoch = 0; epoch < 60; epoch++) {
    for (const g of gradients) g.fill(0)
    for (let r = 0; r < rows.length; r++) {
      const {label} = rows[r]
      const vector = inputs[r]
      const y = labels.indexOf(label)
      const probs = probabilities(weights, vector)
      gradients.forEach((g, k) => {
        const error = (probs[k] - Number(y === k)) / counts[y]
        for (let i = 0; i < g.length; i++) g[i] += error*vector[i]
      })
    }
    weights.forEach((w, k) => {
      for (let i = 0; i < w.length; i++) w[i] -= .8*(gradients[k][i] + .015*w[i])
    })
  }
  return { labels, weights, ids: rows.map(row => row.id), mode: use }
}

export function predict(model, vector) {
  if (!vector || !model?.weights?.length || vector.length !== model.weights[0].length) return ''
  const scores = probabilities(model.weights, vector)
  const [first, second] = scores.map((_,i) => i).sort((a,b) => scores[b]-scores[a])
  // A heuristic abstention, not a calibrated probability of correctness.
  return scores[first] - scores[second] < .15 ? '' : model.labels[first]
}

export function evaluate(model, samples) {
  // Models trained before lip contours existed have no `mode` field.
  const mode = model.mode || 'image'
  const trials = []
  for (const row of samples) {
    if (!row.test) continue
    const vector = takeVector(row, mode)
    // A take without the model's input kind cannot be recognized: count it as a miss.
    const usable = mode === 'shape' ? !!row.shapeVector
      : mode === 'image' ? !!row.vector
      : !!row.vector && !!row.shapeVector
    trials.push({ id: row.id, expected: row.label, actual: usable ? predict(model, vector) : '' })
  }
  return { trials, correct: trials.filter(t => t.expected === t.actual).length }
}

export function revise(state, id, label) {
  const samples = state.samples.flatMap(row => row.id !== id ? [row] : label ? [{ ...row, label }] : [])
  const models = state.models.filter(model => !model.ids.includes(id))
  return { ...state, samples, models }
}
