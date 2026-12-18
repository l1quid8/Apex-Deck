import assert from 'node:assert/strict'
import { test } from 'node:test'
import { coachPrompt, parseLesson } from './web/coach-protocol.js'
import { practiceRound } from './web/practice.js'

function counter(initial = {}) {
  const values = new Map(Object.entries(initial))
  const count = (label, test) => values.get(`${label}:${test ? 'test' : 'train'}`) || 0
  count.set = (label, test, value) => values.set(`${label}:${test ? 'test' : 'train'}`, value)
  return count
}

test('adaptive practice gives completed phrases a fresh train and held-out test goal', () => {
  const count = counter({ 'move the window:train': 3, 'move the window:test': 1,
    'stop right there:train': 2, 'stop right there:test': 0 })
  const round = practiceRound(['move the window', 'stop right there'], count)

  assert.deepEqual(round.progress(count), {
    done: 0, total: 4,
    next: { label: 'move the window', test: false, number: 4, target: 4 }
  })
  count.set('move the window', false, 4)
  count.set('move the window', true, 2)
  assert.deepEqual(round.progress(count).next,
    { label: 'stop right there', test: false, number: 3, target: 3 })
})

test('partial adaptive practice continues from its saved counts and survives a pause', () => {
  const count = counter({ 'move the window:train': 2, 'move the window:test': 0,
    'stop right there:train': 1, 'stop right there:test': 0 })
  const round = practiceRound(['move the window', 'stop right there'], count)
  assert.deepEqual(round.progress(count), {
    done: 0, total: 5,
    next: { label: 'move the window', test: false, number: 3, target: 3 }
  })

  // Pausing discards no saved takes; resuming this same set resumes its frozen goals.
  count.set('move the window', false, 3)
  assert.deepEqual(round.progress(count).next, { label: 'move the window', test: true })
  count.set('move the window', true, 1)
  assert.deepEqual(round.progress(count).next,
    { label: 'stop right there', test: false, number: 2, target: 3 })
})

test('a changed goal set is recalculated from current takes, while the old round stays frozen', () => {
  const count = counter({ 'move the window:train': 3, 'move the window:test': 1 })
  const first = practiceRound(['move the window'], count)
  count.set('move the window', false, 4)
  count.set('move the window', true, 2)

  const changed = practiceRound(['move the window', 'open the menu'], count)
  assert.deepEqual(first.progress(count).next, undefined)
  assert.deepEqual(changed.progress(count).next,
    { label: 'move the window', test: false, number: 5, target: 5 })
  assert.equal(changed.progress(count).total, 6)
})

test('protocol accepts only bounded coach fields and emits no unrelated state', () => {
  const data = { mode: 'adaptive', phrases: ['Move the window', 'Stop right there'], observations: ['One phrase remains uncertain.'] }
  const prompt = coachPrompt(data)
  assert.match(prompt, /"mode":"adaptive"/)
  assert.match(prompt, /"phrases":\["move the window","stop right there"\]/)
  assert.doesNotMatch(prompt, /sampleId|featureBuffer|apiKey|pixelData/i)

  for (const invalid of [
    { ...data, extra: 'private state' },
    { ...data, mode: 'unknown' },
    { ...data, phrases: ['only one'] },
    { ...data, phrases: ['same phrase', ' SAME   PHRASE '] },
    { ...data, observations: ['x'.repeat(301)] },
    { ...data, observations: ['contains\u0000control'] },
    { ...data, observations: Array(6).fill('bounded') }
  ]) assert.throws(() => coachPrompt(invalid))
})

test('agent lesson parser rejects malformed JSON, invalid fields and unsafe phrases', () => {
  const valid = '{"phrases":["Move the window","Stop right there"],"tip":"Keep the final word clear."}'
  assert.deepEqual(parseLesson(valid), {
    phrases: ['move the window', 'stop right there'], tip: 'Keep the final word clear.'
  })
  assert.deepEqual(parseLesson('```json\n' + valid + '\n```'), parseLesson(valid))

  for (const invalid of [
    '', 'not json', '{"phrases":["one"],"tip":"Try again."}',
    '{"phrases":["one","two"],"tip":"ok","debug":"leak"}',
    '{"phrases":["one","two"],"tip":42}',
    JSON.stringify({ phrases: ['one', 'two'], tip: 'x'.repeat(241) }),
    '{"phrases":["same"," SAME "],"tip":"Try again."}',
    JSON.stringify({ phrases: ['Move\nthis', 'Stop now'], tip: 'Try again.' }),
    'x'.repeat(4097)
  ]) assert.throws(() => parseLesson(invalid))
})

test('rejects sensitive phrases and adaptive summaries before preparing a share message', () => {
  const data = { mode:'adaptive', phrases:['open the window','close the window'], observations:[] }
  for (const text of ['email jane.doe@example.invalid','call 555 123 4567','check my API key']) {
    assert.throws(() => coachPrompt({...data,observations:[text]}), /private/)
    assert.throws(() => coachPrompt({...data,phrases:['open the menu',text]}), /private/)
  }
  assert.throws(() => parseLesson(JSON.stringify({
    phrases:['open the menu','this phrase has eight words and is long'], tip:'Practice.'
  })), /eight/)
})
