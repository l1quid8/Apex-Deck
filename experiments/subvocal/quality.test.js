import test from 'node:test'
import assert from 'node:assert/strict'
import { qualityIssue } from './web/quality.js'

const frameSize = 88 * 88
const clip = (value, frames = 12) => ({ pixels: new Uint8Array(frames * frameSize).fill(value), frames, fps: 25, shapes: null })

test('accepts ordinary grayscale imagery without making assumptions about skin tone', () => {
  const pixels = new Uint8Array(12 * frameSize)
  for (let i = 0; i < pixels.length; i++) pixels[i] = i % 2 ? 42 : 190
  assert.equal(qualityIssue({ pixels, frames: 12, fps: 25, shapes: null }), '')
})

test('flags only persistently near-black or near-white imagery', () => {
  assert.match(qualityIssue(clip(2)), /Too dark/)
  assert.match(qualityIssue(clip(253)), /Too bright/)
  assert.equal(qualityIssue(clip(20)), '')
  assert.equal(qualityIssue(clip(244)), '')
})

test('does not reject a few extreme frames in an otherwise usable take', () => {
  const { pixels, frames, fps, shapes } = clip(120, 10)
  pixels.fill(0, 0, frameSize)
  assert.equal(qualityIssue({ pixels, frames, fps, shapes }), '')
})

test('reports unusable or malformed pixel buffers', () => {
  assert.match(qualityIssue({ pixels: new Uint8Array(), frames: 0 }), /Could not read/)
  assert.match(qualityIssue({ pixels: new Uint8Array(20), frames: 1 }), /Could not read/)
  const pixels = new Array(frameSize).fill(120)
  pixels[3] = Number.NaN
  assert.match(qualityIssue({ pixels, frames: 1 }), /Could not read/)
})
