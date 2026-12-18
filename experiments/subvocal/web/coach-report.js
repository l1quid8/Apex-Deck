import { evaluate, minimum, modeNames } from './model.js'
import { sensitive } from './curriculum.js'

const version = model => Number.isFinite(model.version) ? 'v' + model.version : 'legacy model'
const available = (row, mode) => mode === 'image' ? !!row.vector
  : mode === 'shape' ? !!row.shapeVector : !!(row.vector && row.shapeVector)

// Score exactly the test rows Benchmarks uses. Keep unavailable inputs and
// out-of-vocabulary phrases out of the advice about articulation errors.
export function coachReport(state, mode = 'combined') {
  const samples = state?.samples ?? []
  const tests = samples.filter(row => row.test)
  const results = (state?.models ?? []).slice(-2).map(model => {
    const input = model.mode || 'image'
    const {trials, correct} = evaluate(model, tests)
    const usable = trials.filter((_, i) => available(tests[i], input))
    const missing = trials.length - usable.length
    const abstained = usable.filter(t => !t.actual).length
    const details = [trials.length - correct + ' missed']
    if (abstained) details.push(abstained + ' uncertain')
    if (missing) details.push(missing + ' missing required input')
    const name = version(model) + ' (' + modeNames[input] + ')'
    return {model, trials, correct, known:usable.filter(t => model.labels.includes(t.expected)),
      summary:trials.length ? name + ' matched ' + correct + '/' + trials.length +
        ' current test takes. ' + details.join(', ') + '.' : name + ' has no test takes yet.'}
  })
  const current = results.at(-1)
  const summary = current ? results.map(r => r.summary).join(' ')
    : 'No trained model yet. Start with at least two phrases.'
  // Score every take, but screen whole labels before composing bounded notes.
  // A truncated email or credential may no longer match the prompt filter.
  const focus = new Set(), observations = []
  if (results.length === 2 && tests.length) {
    const old = results[0]
    const delta = current.correct - old.correct
    const change = delta ? 'matched ' + Math.abs(delta) + (delta > 0 ? ' more' : ' fewer') : 'matched the same number'
    observations.push('On the same ' + tests.length + (tests.length === 1 ? ' current test take, ' : ' current test takes, ') + version(current.model) +
      ' ' + change + (delta ? ' than ' : ' as ') + version(old.model) + '.')
    const changes = new Map()
    current.trials.forEach(({expected,actual}, i) => {
      if (sensitive.test(expected)) return
      const gain = Number(actual === expected) - Number(old.trials[i].actual === expected)
      changes.set(expected,(changes.get(expected) || 0) + gain)
    })
    const changed = [...changes].filter(([,n]) => n).sort((a,b) => Math.abs(b[1])-Math.abs(a[1]))
    if (changed.length) observations.push('Phrase-level change in matches · ' +
      changed.slice(0,3).map(([label,n]) => label + (n > 0 ? ' +' : ' ') + n).join(', '))
  }

  const pairs = new Map(), uncertain = new Set()
  for (const {expected,actual} of current?.known ?? []) {
    if (sensitive.test(expected) || sensitive.test(actual)) continue
    if (!actual) uncertain.add(expected)
    else if (expected !== actual) {
      const key = JSON.stringify([expected,actual])
      pairs.set(key,(pairs.get(key) || 0) + 1)
    }
  }
  const top = [...pairs].sort((a,b) => b[1]-a[1])[0]
  if (top) {
    const [expected,actual] = JSON.parse(top[0])
    focus.add(expected).add(actual)
    observations.push('Most frequent confusion · “' + expected + '” was read as “' + actual + '” on ' +
      top[1] + (top[1] === 1 ? ' test take.' : ' test takes.'))
  }
  const counts = new Map()
  for (const row of samples) {
    if (sensitive.test(row.label)) continue
    const n = counts.get(row.label) ?? 0
    counts.set(row.label,n + Number(!row.test && available(row,mode)))
  }
  const incomplete = [...counts].filter(([,n]) => n < minimum).sort((a,b) => a[1]-b[1]).map(([label]) => label)
  for (const label of incomplete) focus.add(label)
  for (const label of uncertain) focus.add(label)
  if (incomplete.length) observations.push('Add training takes for ' + modeNames[mode] + ' · ' + incomplete.slice(0,3).join(', '))
  if (uncertain.size) observations.push('Uncertain matches for ' + [...uncertain].slice(0,3).join(', ') +
    '. Review the playback and correct dictation labels before saving.')
  return {summary, focus:[...focus], observations:observations.slice(0,4).map(text => text.slice(0,300))}
}
