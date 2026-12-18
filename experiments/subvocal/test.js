import { createGate, nextPrompt } from './web/calibration.js'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { alignment } from './web/core.js'
import {
  features, shapeFeatures, SHAPE_LENGTH, train, predict, evaluate, revise,
  vocabulary, takeVector, effectiveMode, normalize
} from './web/model.js'
import { mouthShape, smoothShape, innerLoop, innerOutline, innerUpper, innerLower, upperLoop, lowerLoop, cornerLoop } from './web/landmarks.js'

test('alignment centers the mouth without reflecting the face', () => {
  const face = [[102,94], [156,94], [129,136], [129,158]]
  const [a,b,c,d,e,f] = alignment(face).matrix
  assert.equal(Math.round(129*a + 158*c + e), 44)
  assert.equal(Math.round(129*b + 158*d + f), 44)
  assert(a > .99 && d > .99 && Math.abs(c) < .02)
  assert.equal(alignment(Array(4).fill([0,0])), null)
})

// A synthetic 468-point face: landmarks are placed by index only where the
// mouth contour reads them; everything else is filler far from the mouth.
// Units are "eye distance" (100 px) so the geometry reads like a real face:
// eyes at -0.5, mouth center at +0.25, chin at +0.9 in that frame.
function fakeFace({ width = 44, gap = 9, tilt = 0, ox = 320, oy = 240, scale = 100 } = {}) {
  const points = Array.from({ length: 478 }, () => ({ x: ox - 400, y: oy - 400 }))
  const put = (i, x, y) => {
    // Apply head tilt around the face center, then position and scale.
    const rx = x * Math.cos(tilt) - y * Math.sin(tilt)
    const ry = x * Math.sin(tilt) + y * Math.cos(tilt)
    points[i] = { x: ox + rx * scale, y: oy + ry * scale }
  }
  // Eyes: left (subject's right) at -0.35, right at +0.35, both at y = -0.5;
  // chin at y = +0.75. Everything in "eye distance" units.
  put(33, -0.5, -0.5)
  put(263, 0.5, -0.5)
  put(10, 0, -1.0)
  put(152, 0, 0.9)
  const half = width / 200
  const around = list => list.forEach((i, k) => {
    const t = k / list.length
    // Upper half of the loop bulges up, lower half bulges down.
    const upper = t < 0.5
    const u = Math.cos((upper ? t * 2 : (t - 0.5) * 2) * Math.PI)
    const v = Math.sin((upper ? t * 2 : (t - 0.5) * 2) * Math.PI)
    put(i, u * half, (upper ? -1 : 1) * v * (gap / 200) + 0.25)
  })
  // Outer lips, inner lips, corners.
  around(upperLoop)
  around(lowerLoop)
  put(61, -half, 0.25)
  put(291, half, 0.25)
  innerLoop.forEach((i, k) => {
    const t = k / innerLoop.length
    const upper = t < 0.5
    const u = Math.cos((upper ? t * 2 : (t - 0.5) * 2) * Math.PI)
    const v = Math.sin((upper ? t * 2 : (t - 0.5) * 2) * Math.PI)
    put(i, u * half * 0.8, (upper ? -0.4 : 1) * v * (gap / 300) + 0.25)
  })
  // MediaPipe's mesh has 13 at the upper inner lip centre and 14 at the lower.
  put(13, 0, 0.25 - (gap / 300))
  put(14, 0, 0.25 + (gap / 300))
  put(0, 0, 0.25 - (gap / 200))
  put(17, 0, 0.25 + (gap / 200))
  return points
}

function shapeOf(options) {
  const result = mouthShape(fakeFace(options))
  assert(result, 'shape should be measurable')
  return result.shape
}

test('mouth shape is independent of head position, distance and tilt', () => {
  const base = shapeOf({})
  assert.equal(base.length, SHAPE_LENGTH)
  for (const variant of [{ ox: 100, oy: 90 }, { scale: 220 }, { tilt: .35 }, { ox: 500, oy: 420, scale: 60, tilt: -.2 }]) {
    const other = shapeOf(variant)
    for (let i = 0; i < base.length; i++) {
      assert(Math.abs(base[i] - other[i]) < 2e-3, `component ${i} drifted by ${base[i] - other[i]} under ${JSON.stringify(variant)}`)
    }
  }
})

test('mouth shape sees the lips open wider and rejects unusable faces', () => {
  const closed = mouthShape(fakeFace({ gap: 4 }))
  const open = mouthShape(fakeFace({ gap: 26 }))
  assert(open.measures[0] > closed.measures[0] * 2, 'inner lip gap should widen')
  // Upper and lower lip height are measured to the inner centre of their own
  // lip (landmark 13 above, 14 below), so both stay positive and equal here.
  assert(closed.measures[3] > 0 && closed.measures[4] > 0, 'upper and lower lip heights stay positive')
  assert.equal(mouthShape(fakeFace({ width: 320 })), null, 'implausible mouth width')
  assert.equal(mouthShape(null), null)
  assert.equal(mouthShape(Array(100).fill({ x: 0, y: 0 })), null)
})

test('display inner lip contours follow mesh order while stored order stays frozen', async () => {
  // Landmark 13 (upper inner centre) sits above 14 (lower inner centre) on an
  // upright face, and the display inner edges follow the true mesh.
  assert(innerUpper[5] === 13 && innerLower[5] === 14)
  const face = fakeFace({})
  assert(face[13].y < face[14].y, 'landmark 13 is the upper inner lip centre')
  assert.equal(innerOutline.length, 22)
  // Storage order is frozen from the first lip-contour build: saved takes and
  // trained models are positional, so it must not be reordered.
  assert.deepEqual(innerLoop, [78, 95, 88, 178, 87, 14, 317, 402, 318, 324, 308, 78, 191, 80, 81, 82, 13, 312, 311, 310, 415, 308])
  // Every step along the outer and displayed inner lip contours must be a real
  // edge in MediaPipe's lip mesh; a wrong neighbour spikes across the mouth
  // instead of outlining a lip.
  const { FaceLandmarker } = await import('@mediapipe/tasks-vision')
  const edges = new Set(FaceLandmarker.FACE_LANDMARKS_LIPS.map(({ start, end }) =>
    Math.min(start, end) + '-' + Math.max(start, end)))
  const isEdge = (a, b) => a === b || edges.has(Math.min(a, b) + '-' + Math.max(a, b))
  for (const [name, list] of Object.entries({ upperLoop, lowerLoop, innerUpper, innerLower })) {
    for (let i = 1; i < list.length; i++) {
      assert(isEdge(list[i - 1], list[i]), name + ' has non-mesh step ' + list[i - 1] + '->' + list[i])
    }
  }
  // Inner edges run the same direction as the outer loops they pair with, so
  // the closed rings join only at the corners.
  assert.equal(innerUpper[0], innerLower.at(-1))
  assert.equal(innerUpper.at(-1), innerLower[0])
  assert.equal(upperLoop[0], 61)
  assert.equal(upperLoop.at(-1), 291)
  assert.equal(lowerLoop[0], 291)
  assert.equal(lowerLoop.at(-1), 61)
  // The displayed inner opening is one closed loop: closing from its last
  // point back to the first stays on a real mesh edge rather than crossing the
  // mouth.
  const opening = innerOutline.slice(0, -1)
  assert(opening.every((p, i) => i === 0 || isEdge(opening[i - 1], p)))
  assert(isEdge(opening.at(-1), opening[0]))
})

test('existing contour models keep their predictions after the landmark-order upgrade', () => {
  // Stored shapes follow the frozen inner-loop order. Verify mouthShape writes
  // each landmark into its expected slot by giving every inner landmark a
  // unique coordinate and recovering it after head normalization.
  const start = (upperLoop.length + lowerLoop.length + cornerLoop.length) * 2
  const face = fakeFace({})
  innerLoop.forEach((id, k) => { face[id] = { x: 320 + 0.05 * (k + 1), y: 190 + 0.05 * (k + 1) } })
  const shape = mouthShape(face).shape
  // fakeFace eyes: (270, 190) and (370, 190), chin (320, 330).
  const norm = q => [(q.x - 320) / 140, (q.y - 190) / 140]
  innerLoop.forEach((id, k) => {
    const [x, y] = norm(face[id])
    assert(Math.abs(shape[start + 2*k] - x) < 1e-6 && Math.abs(shape[start + 2*k + 1] - y) < 1e-6,
      'stored slot ' + k + ' should hold landmark ' + id)
  })

  // Train a contour model from mouthShape output in this frozen layout, then
  // verify it still separates opening from closing mouths on fresh takes.
  const clipOf = (opening, offset) => {
    const frames = 26
    const shapes = Array.from({ length: frames }, (_, t) => {
      const phase = Math.min(1, Math.max(0, (t - 4) / 18))
      const gap = (opening ? 4 + 22 * phase : 26 - 22 * phase) + offset
      return mouthShape(fakeFace({ gap, width: 44 + offset })).shape
    })
    return shapeFeatures(shapes, frames)
  }
  const takes = (prefix, test, offset) => ['open', 'close'].map((label, i) => ({
    id: prefix + label, label, test, shapeVector: clipOf(i === 0, offset)
  }))
  const library = [
    ...[0, 1, 2].flatMap(i => takes('train' + i + '-', false, i)),
    ...takes('test-', true, 3)
  ]
  const model = train(library, 'shape')
  const result = evaluate(model, library)
  assert.equal(result.trials.length, 2)
  assert.equal(result.correct, 2, 'saved contour model should still recognize open and close')
})

test('smoothing blends toward the new shape', () => {
  const a = Float32Array.from([0, 0, 0, 0])
  const b = Float32Array.from([10, 10, 10, 10])
  assert.deepEqual(Array.from(smoothShape(a, b, .25)), [2.5, 2.5, 2.5, 2.5])
  assert.deepEqual(Array.from(smoothShape(null, b)), [10, 10, 10, 10])
})

// Synthetic mouth crops: a dark vertical bar that widens over time.
function clip(axis, idle = 4, tint = 0) {
  const pixels = new Uint8Array(88*88*(24+idle*2)).fill(160+tint)
  for (let t = 0; t < 24; t++) {
    for (let y = 30; y < 56; y++) {
      for (let x = 20; x < 68; x++) {
        if ((axis === 'x' ? x : y) < 32+t) pixels[(t+idle)*88*88+y*88+x] = 40+tint
      }
    }
  }
  return pixels
}

// Synthetic lip shapes: 26 frames of a mouth opening in x or y.
function shapeClip(axis, idle = 4, frames = 24) {
  const count = frames + idle * 2
  const shapes = []
  for (let t = 0; t < count; t++) {
    const s = new Float32Array(SHAPE_LENGTH)
    for (let i = 0; i < SHAPE_LENGTH; i += 2) {
      const phase = Math.min(1, Math.max(0, (t - idle) / frames))
      s[i] = axis === 'x' ? -.1 + phase * .05 : (i % 4 === 0 ? -.05 : .05)
      s[i+1] = axis === 'y' ? -.05 + phase * .1 : (i % 4 === 0 ? -.03 : .03)
    }
    shapes.push(s)
  }
  return { shapes, frames: count }
}

const rows = ['x','y'].flatMap(label => [0,1,2,3].map(i => ({
  id:label+i, label, test:i === 3,
  vector:features(clip(label,i+4,5*i)),
  shapeVector:shapeFeatures(shapeClip(label,i+4).shapes, 24+(i+4)*2)
})))

test('image features reject static input and short clips, normalize timing and lighting', () => {
  assert.throws(() => features(new Uint8Array(88*88*25)),/movement/)
  assert.throws(() => features(new Uint8Array(88*88*10)),/longer/)
  const reference = features(clip('x'))
  assert(features(clip('x',6,12)).every((v,i) => Math.abs(v-reference[i]) < 1e-6))
  assert.equal(normalize('  Remind   Me '),'remind me')
})

test('lip contour features reject still lips and short clips', () => {
  const still = Array.from({ length: 26 }, () => new Float32Array(SHAPE_LENGTH).fill(.2))
  assert.throws(() => shapeFeatures(still, 26), /movement/)
  assert.throws(() => shapeFeatures(still.slice(0, 8), 8), /longer/)
  const vector = shapeFeatures(shapeClip('x').shapes, 32)
  assert.equal(vector.length, SHAPE_LENGTH * 12 * 2)
  const norm = Math.sqrt(vector.reduce((s, x) => s + x*x, 0))
  assert(Math.abs(norm - 1) < 1e-6)
  // The camera hands over one flat Float32Array of frames; both layouts must match.
  const clip = shapeClip('y', 3)
  const flat = new Float32Array(clip.frames * SHAPE_LENGTH)
  clip.shapes.forEach((row, t) => flat.set(row, t * SHAPE_LENGTH))
  assert.deepEqual(Array.from(shapeFeatures(flat, clip.frames)), Array.from(shapeFeatures(clip.shapes, clip.frames)))
  assert.throws(() => shapeFeatures(flat.subarray(1), clip.frames), /longer/)
})

test('old image-only takes still train the image model and are skipped by contour models', () => {
  const legacy = rows.map(({ shapeVector, ...row }) => row)
  // Selecting Image + lip contours on an all-image library is refused, not
  // silently downgraded to Image only.
  assert.equal(effectiveMode(legacy, 'combined'), 'combined')
  assert.deepEqual(vocabulary(legacy, 'combined'), [])
  assert.throws(() => train(legacy, 'combined'), /both mouth imagery and lip contours/)
  const image = train(legacy, 'image')
  assert.equal(image.mode, 'image')
  assert.equal(image.ids.length, 6)
  assert.equal(vocabulary(legacy, 'shape').length, 0)
  assert.throws(() => train(legacy, 'shape'), /lip-contour/)
  // Mixing old (image-only) and new takes: contour modes skip the old takes,
  // image mode keeps using them.
  const fresh = rows.map(row => ({ ...row, id: row.id + '-new' }))
  const mixed = [...legacy, ...fresh]
  assert.equal(effectiveMode(mixed, 'combined'), 'combined')
  assert.deepEqual(train(mixed).ids, fresh.filter(row => !row.test).map(row => row.id))
  assert.equal(train(mixed, 'image').ids.length, 12)
  // In combined mode, old image-only takes are excluded from the vocabulary too.
  const onlyOldForSecond = mixed.map(row => row.label === 'y' && row.shapeVector ? { ...row, shapeVector: undefined } : row)
  assert.deepEqual(vocabulary(onlyOldForSecond, 'combined'), ['x'])
})

test('combined, image and shape models train and are judged on their own input', () => {
  for (const mode of ['combined', 'image', 'shape']) {
    const model = train(rows, mode)
    assert.equal(model.mode, mode)
    assert.equal(model.ids.length, 6)
    const {correct, trials} = evaluate(model, rows)
    assert.equal(trials.length, 2)
    assert.equal(correct, 2, mode + ' should separate the synthetic clips')
    assert.deepEqual(train(rows.filter(row => !row.test), mode), model, mode + ' must ignore test takes')
  }
  const shape = train(rows, 'shape')
  // A take without contours cannot be judged by the contour model.
  const stripped = rows.map(({ shapeVector, ...row }) => row)
  assert.equal(evaluate(shape, stripped).correct, 0)
  assert.equal(evaluate(shape, stripped).trials.length, 2)
  // A model saved before lip contours (no `mode` field) was trained on imagery,
  // so it must be scored as Image only against both old and new test takes.
  const legacyModel = { ...train(rows, 'image') }
  delete legacyModel.mode
  for (const library of [rows, stripped]) {
    const result = evaluate(legacyModel, library)
    assert.equal(result.trials.length, 2)
    assert.equal(result.correct, 2, 'legacy model should still recognize every held-out test take')
  }
})

test('minimum takes are enforced and test features cannot affect weights', () => {
  assert.throws(() => train(rows.slice(1)), /three/)
  const model = train(rows)
  assert.equal(model.ids.length,6)
  assert.equal(predict(model,new Float32Array(1440)),'')
  assert.equal(predict(model,null),'')
})

test('take vectors select the model input and normalize', () => {
  const combined = takeVector(rows[0], 'combined')
  assert.equal(combined.length, rows[0].vector.length + SHAPE_LENGTH * 12 * 2)
  assert(Math.abs(Math.sqrt(combined.reduce((s, x) => s + x*x, 0)) - 1) < 1e-6)
  assert.equal(takeVector(rows[0], 'image'), rows[0].vector)
  assert.equal(takeVector(rows[0], 'shape'), rows[0].shapeVector)
  // Legacy take in shape mode falls back to its imagery.
  const { shapeVector, ...legacy } = rows[0]
  assert.equal(takeVector(legacy, 'shape'), legacy.vector)
})

test('changing a training example removes only dependent models, test edits rescore', () => {
  const model = train(rows)
  const newer = train(rows.map(row => ({ ...row, id: row.id + '-b' })))
  const state = { samples:[...rows,{ ...rows[0],id:'extra' }],models:[model,newer] }
  assert.deepEqual(revise(state,'extra').models,[model,newer])
  assert.equal(revise(state,'x0','other').models.length,1)
  const updated = revise(state,'x3','other')
  assert.equal(updated.models.length,2)
  assert.equal(evaluate(model,updated.samples).correct,1)
  assert.equal(evaluate(model,revise(state,'y3').samples).trials.length,1)
})

test('guided progress resumes only missing training and test slots', () => {
  const labels = ['move', 'stop']
  const rows = {move:[8,0], stop:[1,2]}
  const progress = () => nextPrompt(labels, (label, test) => rows[label][Number(test)])
  assert.deepEqual(progress(), {done:5,total:8,next:{label:'move',test:true,number:1}})
  rows.move[1]++
  assert.deepEqual(progress().next, {label:'stop',test:false,number:2})
  rows.stop[0] += 2
  assert.deepEqual(progress(), {done:8,total:8,next:undefined})
})

function cameraFeed(step = 40) {
  const gate = createGate()
  let time = 0
  function feed(ms, signal = () => 0) {
    const events = []
    for (let t = 0; t < ms; t += step) {
      events.push(gate.push({time,received:time,measures:[signal(t),.12,.30]}))
      time += step
    }
    return events
  }
  return {gate, feed, jump:ms => { time += ms }}
}
const talking = t => .055 + .05*Math.sin(t/68)

test('guided capture waits through jitter, retains pre-roll and requires sustained rest', () => {
  for (const step of [40,80,125]) {
    const {feed} = cameraFeed(step)
    const idle = feed(4000,t => .004*Math.cos(t))
    assert.equal(idle.at(-1).phase,'ready')
    assert(idle.every(e => !e.frames))
    assert.equal(feed(960,talking).at(-1).phase,'recording')
    assert.equal(feed(320).at(-1).phase,'recording')
    const results = [...feed(800,talking), ...feed(1500)]
    const saved = results.filter(e => e.frames)
    assert.equal(saved.length,1)
    assert(saved[0].frames[0].time < 4000)
    assert(saved[0].frames.at(-1).time > 6600)
    assert.equal(saved[0].fps,Math.round(1000/step))
    assert(feed(3000).every(e => !e.frames))
  }
})

test('guided capture rejects brief, interrupted and overlong motion without saving', () => {
  for (const fault of ['brief','face','gap','restart','long']) {
    const {feed, gate, jump} = cameraFeed()
    feed(1200)
    feed(fault === 'brief' ? 120 : 1000,talking)
    if (fault === 'face') assert.equal(gate.push(null).phase,'settle')
    if (fault === 'gap') jump(500)
    if (fault === 'restart') jump(-1900)
    if (fault === 'long') assert(feed(6000,talking).some(e => e.reason?.includes('too long')))
    const recovery = feed(2400)
    assert(recovery.every(e => !e.frames))
    assert.equal(recovery.at(-1).phase,'ready')
  }
})
