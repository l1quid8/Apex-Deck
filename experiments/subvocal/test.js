import { test } from 'node:test'
import assert from 'node:assert/strict'
import { alignment, decode, sample } from './web/core.js'

test('CTC joins pieces, collapses repeats and honors blank boundaries', () => {
  const tokens = ['<blank>', '<unk>', '▁GO', 'OD', '▁DAY', '<eos>']
  const scores = [0,2,2,3,0,4,0,4,5].flatMap(id => tokens.map((_, i) => i === id ? 0 : -10))
  assert.equal(decode(scores, tokens), 'GOOD DAY DAY')
  assert.equal(decode([0,-1,-2,-3,-4,-5], tokens), '')
})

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
