import { test } from 'node:test'
import assert from 'node:assert/strict'
import { alignment, sample } from './web/core.js'

test('alignment centers the mouth without reflecting the face', () => {
  const face = [[102,94], [156,94], [129,136], [129,158]]
  const [a,b,c,d,e,f] = alignment(face).matrix
  assert.equal(Math.round(129*a + 158*c + e), 44)
  assert.equal(Math.round(129*b + 158*d + f), 44)
  assert(a > .99 && d > .99 && Math.abs(c) < .02)
  assert.equal(alignment(Array(4).fill([0,0])), null)
})

test('sampling uses timestamps and caps at six seconds', () => {
  const frame = time => ({time, pixels: Uint8Array.of(time)})
  const data = sample([0,30,60,90,120].map(frame))
  assert.deepEqual([0,1,2,3].map(i => data[i*88*88]), [0,30,90,120])
  assert.equal(sample([frame(0),frame(10000)]).length, 150*88*88)
})

import { features, normalize, train, predict, evaluate, revise } from './web/model.js'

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
const rows = ['x','y'].flatMap(label => [0,1,2,3].map(i => ({
  id:label+i, label, test:i === 3, vector:features(clip(label,i+4,5*i))
})))

test('feature extractor rejects static input and short clips, normalizes timing and lighting', () => {
  assert.throws(() => features(new Uint8Array(88*88*25)),/movement/)
  assert.throws(() => features(new Uint8Array(88*88*10)),/longer/)
  const reference = features(clip('x'))
  assert(features(clip('x',6,12)).every((v,i) => Math.abs(v-reference[i]) < 1e-6))
  assert.equal(normalize('  Remind   Me '),'remind me')
})

test('minimum takes are enforced and test features cannot affect weights', () => {
  assert.throws(() => train(rows.slice(1)), /three/)
  const model = train(rows)
  assert.equal(model.ids.length,6)
  assert.deepEqual(train(rows.filter(row => !row.test)),model)
  assert.equal(evaluate(model,rows).correct,2)
  assert.equal(predict(model,new Float32Array(1440)),'')
})

test('changing a training example removes only dependent models, test edits rescore', () => {
  const model = train(rows)
  const newer = train([...rows,{ ...rows[0], id:'extra' }])
  const state = { samples:[...rows,{ ...rows[0],id:'extra' }],models:[model,newer] }
  assert.deepEqual(revise(state,'extra').models,[model])
  assert.equal(revise(state,'x0','other').models.length,0)
  const updated = revise(state,'x3','other')
  assert.equal(updated.models.length,2)
  assert.equal(evaluate(model,updated.samples).correct,1)
  assert.equal(evaluate(model,revise(state,'y3').samples).trials.length,1)
})
