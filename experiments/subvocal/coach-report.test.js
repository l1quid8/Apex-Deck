import { test } from 'node:test'
import assert from 'node:assert/strict'
import { coachReport } from './web/coach-report.js'

const vector = Float32Array.from([1, 0])
const model = (version, labels = ['open', 'close'], weights = [[2, 0], [0, 2]], mode = 'image') => ({
  version, labels, weights: weights.map(row => Float32Array.from(row)), mode, ids: []
})
const row = (label, test, options = {}) => ({ label, test, vector: options.image === false ? undefined : options.vector || vector,
  shapeVector: options.shape === false ? undefined : vector })

test('empty and legacy states produce a useful report', () => {
  const empty = coachReport(null)
  assert.match(empty.summary, /No trained model/)
  assert.deepEqual(empty.focus, [])
  assert.deepEqual(empty.observations, [])

  const legacy = coachReport({ samples: [row('open', true)], models: [{ ...model(undefined), mode: undefined }] }, 'image')
  assert.match(legacy.summary, /legacy model \(Image only\)/)
  assert.match(legacy.summary, /1\/1 current test takes/)
})

test('both model versions score every current test recording and report model impact', () => {
  const state = {
    samples: [
      row('open', false), row('close', false),
      row('open', true, { vector: Float32Array.from([1, 0]) }),
      row('close', true, { vector: Float32Array.from([0, 1]) }),
      row('outside-vocabulary', true, { vector: Float32Array.from([1, 0]) }),
      row('open', true, { image: false })
    ],
    models: [
      model(1, ['open', 'close'], [[0, 2], [2, 0]]),
      model(2)
    ]
  }
  const report = coachReport(state, 'image')
  assert.match(report.summary, /v1 \(Image only\) matched 0\/4 current test takes/)
  assert.match(report.summary, /v2 \(Image only\) matched 2\/4 current test takes/)
  assert.match(report.summary, /1 missing required input/)
  assert(report.observations.some(text => /same 4 current test takes/.test(text)))
  assert(report.observations.some(text => /Phrase-level change/.test(text)))
  assert(report.focus.includes('open'))
})

test('unknown labels and unavailable inputs count as misses, not phrase confusions', () => {
  const state = {
    samples: [row('unseen phrase', true, { vector: Float32Array.from([0.5, 0.5]) }), row('open', true, { image: false })],
    models: [model(1)]
  }
  const report = coachReport(state, 'image')
  assert.match(report.summary, /0\/2 current test takes/)
  assert.match(report.summary, /2 missed/)
  assert.match(report.summary, /1 uncertain/)
  assert.match(report.summary, /1 missing required input/)
  assert(!report.observations.some(text => /confusion/.test(text)))
})

test('abstentions are reported and selected mode recommends undertrained labels', () => {
  const uncertainModel = model(3, ['open', 'close'], [[1, 0], [.9, .1]])
  const report = coachReport({
    samples: [row('open', true), row('open', false), row('close', false)],
    models: [uncertainModel]
  }, 'shape')
  assert.match(report.summary, /1 uncertain/)
  assert(report.focus.includes('open'))
  assert(report.observations.some(text => /Lip contours only/.test(text)))
  assert(report.observations.some(text => /correct dictation labels/.test(text)))
})

test('report output contains no sample/model identifiers and observations stay bounded', () => {
  const state = {
    samples: [{ ...row('open', true), id: 'private-id', pixels: new Uint8Array([1, 2, 3]) }],
    models: [{ ...model(7), ids: ['private-training-id'] }]
  }
  const report = coachReport(state)
  const serialized = JSON.stringify(report)
  assert(!serialized.includes('private-id'))
  assert(!serialized.includes('private-training-id'))
  assert(!serialized.includes('pixels'))
  assert(report.observations.length <= 4)
  assert(report.observations.every(text => text.length <= 300))
})

test('Adaptive filters complete labels before the 300-character observation limit can split an email', () => {
  const samples = ['a'.repeat(115), 'b'.repeat(115), 'private.test@example.invalid', 'open the menu']
    .map(label => row(label, false))
  const report = coachReport({samples})
  assert.doesNotMatch(report.observations.join(' '), /private\.test/)
  assert.match(report.observations.join(' '), /open the menu/)
  assert.doesNotMatch(JSON.stringify(report.focus), /private\.test/)
})

test('sensitive labels still count toward scores but stay out of changes, confusion and uncertainty', () => {
  const labels = ['open', 'private.test@example.invalid']
  const samples = [row('open', true), row(labels[1], true, {vector:Float32Array.of(0, 1)}),
    row(labels[1], true, {vector:Float32Array.of(1, 1)})]
  const report = coachReport({samples, models:[model(1, labels), model(2, labels, [[0, 2], [2, 0]])]})
  assert.match(report.summary, /matched 2\/3.*matched 0\/3.*1 uncertain/)
  assert.match(report.observations.join(' '), /open -1/)
  assert.doesNotMatch(JSON.stringify(report), /private\.test/)
})

test('a repeated confusion leads the next set, ahead of uncertain or incomplete labels', () => {
  const samples = [
    row('open', true, { vector: Float32Array.from([0,1]) }),
    row('open', true, { vector: Float32Array.from([0,1]) }),
    row('other', false),
    row('close', true, { image:false })
  ]
  const result = coachReport({samples, models:[model(1),model(2)]}, 'image')
  assert.deepEqual(result.focus.slice(0,2), ['open','close'])
  assert(result.observations.some(s => s.includes('“open” was read as “close” on 2 test takes')))
  assert(!result.observations.some(s => s.includes('Uncertain matches')))
})
