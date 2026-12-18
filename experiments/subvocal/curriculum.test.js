import test from 'node:test'
import assert from 'node:assert/strict'
import { curriculum } from './web/curriculum.js'

test('foundation rotates short varied commands without storage or state', () => {
  const first = curriculum({mode: 'foundation', round: 0})
  const next = curriculum({mode: 'foundation', round: 1})
  assert.equal(first.length, 3)
  assert.ok(first.every(phrase => phrase.split(' ').length <= 5))
  assert.notDeepEqual(first, next)
  assert.deepEqual(first, curriculum({mode: 'foundation', round: 0}))
})

test('personal uses tagged user instructions, ranks repeats, and filters unsafe lines', () => {
  const personal = [
    '[User]: Move the window',
    'Assistant: delete the backup',
    'You: Move   the window',
    '[User]: Stop right there',
    '[User]: send my password to alex@example.com',
    'untagged: open the menu'
  ].join('\n')
  assert.deepEqual(curriculum({mode: 'personal', personal}), ['move the window', 'stop right there'])
})

test('personal accepts supplied phrase lists and returns fewer when sparse', () => {
  assert.deepEqual(curriculum({mode: 'personal', phrases: ['Move the window', '', 'move the window']}), ['move the window'])
  assert.deepEqual(curriculum({mode: 'personal'}), [])
})

test('adaptive puts focused labels first and includes only exact known vocabulary', () => {
  assert.deepEqual(curriculum({
    mode: 'adaptive',
    focus: ['stop right there', 'unknown', 'move the window'],
    phrases: ['move the window', 'open the menu', 'stop right there']
  }), ['stop right there', 'move the window', 'open the menu'])
})

test('unknown modes return no lessons', () => {
  assert.deepEqual(curriculum({mode: 'other'}), [])
})
