import { minimum } from './model.js'

// Freeze the goals for this set. Already complete labels need a fresh
// training example and a separate test. Partial labels finish their first set.
export function practiceRound(labels, count) {
  const goals = labels.map(label => {
    const train = count(label, false), test = count(label, true)
    const extra = train >= minimum && test > 0
    return {label, train:extra ? train + 1 : minimum, test:extra ? test + 1 : 1,
      startTrain:train, startTest:test}
  })
  function progress(current) {
    let next, done = 0, total = 0
    for (const goal of goals) {
      const train = current(goal.label, false), test = current(goal.label, true)
      const missing = Math.max(0,goal.train-train) + Math.max(0,goal.test-test)
      const planned = Math.max(0,goal.train-goal.startTrain) + Math.max(0,goal.test-goal.startTest)
      total += Math.max(missing, planned)
      done += Math.max(0,planned-missing)
      if (train < goal.train) next ??= {label:goal.label, test:false, number:train+1, target:goal.train}
      else if (test < goal.test) next ??= {label:goal.label, test:true}
    }
    return {done,total,next}
  }
  return {labels,progress}
}
