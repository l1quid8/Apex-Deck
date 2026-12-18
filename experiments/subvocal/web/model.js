// Closed vocabulary. Each example is one whole utterance, never a single frame.
export const minimum = 3
export const normalize = text => text.trim().replace(/\s+/g, ' ').toLowerCase()
const cells = 10 * 6
const steps = 12

// Pool the central 60 x 36 region and normalize lighting per frame. Keep both
// shape and movement relative to this take's mean. No corpus statistics.
export function features(pixels) {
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

  // Ignore leading and trailing idle time with two frames of context.
  const threshold = Math.max(.035, .18*Math.max(...change))
  const start = Math.max(0,change.findIndex(x => x > threshold)-2)
  const end = Math.min(frames,change.findLastIndex(x => x > threshold)+3)
  const length = end-start >= steps ? end-start : frames
  const offset = length === frames ? 0 : start
  const trajectory = new Float32Array(steps * cells)
  for (let t = 0; t < length; t++) {
    const bin = Math.floor(t*steps/length)
    const size = Math.ceil((bin+1)*length/steps) - Math.ceil(bin*length/steps)
    for (let i = 0; i < cells; i++) trajectory[bin*cells+i] += normalized[(offset+t)*cells+i]/size
  }
  const vector = new Float32Array(trajectory.length*2)
  let motion = 0
  for (let i = 0; i < cells; i++) {
    let mean = 0
    for (let j = i; j < trajectory.length; j += cells) mean += trajectory[j]/steps
    for (let j = i; j < trajectory.length; j += cells) {
      const delta = trajectory[j]-mean
      vector[j] = delta
      vector[j+trajectory.length] = .12*trajectory[j]
      motion += delta*delta
    }
  }
  if (motion / trajectory.length < .0025) throw Error('Too little movement. Try again with clear mouth movements.')
  const norm = Math.sqrt(vector.reduce((sum, x) => sum+x*x, 0))
  return vector.map(x => x/norm)
}

export function vocabulary(samples) {
  const counts = new Map()
  for (const row of samples) {
    if (!row.test) counts.set(row.label, (counts.get(row.label) || 0) + 1)
  }
  return [...counts.keys()].filter(label => counts.get(label) >= minimum)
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
export function train(samples) {
  const labels = vocabulary(samples)
  if (labels.length < 2) throw Error('Complete three training takes for each of two phrases.')
  const rows = samples.filter(row => !row.test && labels.includes(row.label))
  const counts = labels.map(label => rows.filter(row => row.label === label).length)
  const weights = labels.map(() => new Float32Array(rows[0].vector.length))
  const gradients = weights.map(w => new Float32Array(w.length))
  for (let epoch = 0; epoch < 60; epoch++) {
    for (const g of gradients) g.fill(0)
    for (const {label, vector} of rows) {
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
  return { labels, weights, ids: rows.map(row => row.id) }
}

export function predict(model, vector) {
  const scores = probabilities(model.weights, vector)
  const [first, second] = scores.map((_,i) => i).sort((a,b) => scores[b]-scores[a])
  // A heuristic abstention, not a calibrated probability of correctness.
  return scores[first] - scores[second] < .15 ? '' : model.labels[first]
}

export function evaluate(model, samples) {
  const trials = samples.filter(row => row.test).map(row => ({
    id: row.id, expected: row.label, actual: predict(model, row.vector)
  }))
  return { trials, correct: trials.filter(t => t.expected === t.actual).length }
}

export function revise(state, id, label) {
  const samples = state.samples.flatMap(row => row.id !== id ? [row] : label ? [{ ...row, label }] : [])
  const models = state.models.filter(model => !model.ids.includes(id))
  return { ...state, samples, models }
}
