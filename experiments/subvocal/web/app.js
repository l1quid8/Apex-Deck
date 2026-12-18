import { camera, setupCamera, stop, watchPrompt } from './camera.js'
import { evaluate, features, shapeFeatures, minimum, modes, modeNames, normalize, predict, revise, takeVector, vocabulary, SHAPE_LENGTH } from './model.js'
import { setupCoach } from './coach.js'
import { qualityIssue } from './quality.js'
import { practiceRound } from './practice.js'
import { lessons, nextPrompt } from './calibration.js'
import { openStudio, read, write } from './store.js'

const $ = id => document.getElementById(id)
const say = message => { $('notice').textContent = message }
const tabs = [...document.querySelectorAll('nav button')]
const starters = lessons[0].slice(1)
const phrases = new Set(starters)
let state, pending, busy = false, tab = 'train', phrase = starters[0], test = false, mode = 'combined'
let playback, stale = false
const channel = new BroadcastChannel('subvocal-studio')
channel.onmessage = () => {
  stale = true
  $('coach').close()
  if (state) {
    stop()
    discard()
    $('editor').close()
    $('workspace').hidden = true
  }
  say('The library changed in another tab. Reload to use the latest version.')
}

function element(tag, text, className) {
  const node = document.createElement(tag)
  node.textContent = text
  if (className) node.className = className
  return node
}

// The viewfinder illustration is a stack of interpolated lip contours.
for (let i = 0; i <= 12; i++) {
  const curve = document.createElementNS('http://www.w3.org/2000/svg', 'path')
  const y = i/12
  curve.setAttribute('d', `M55 93 C118 ${93-42*y} 128 ${86-58*y} 170 ${83-28*y} C212 ${86-58*y} 222 ${93-42*y} 285 93 C225 ${103+66*y} 115 ${103+66*y} 55 93Z`)
  curve.setAttribute('opacity', String(.4+y*.6))
  $('contours').append(curve)
}

const latest = () => state.models.at(-1)
const count = (label, split) => state.samples.filter(row => row.label === label && row.test === split).length
const name = label => label[0].toUpperCase() + label.slice(1)
const metadata = row => (row.test ? 'Test' : 'Training') + ' · ' + (row.frames/25).toFixed(1) + ' s · ' + row.fps + ' fps'
  + (row.shapeVector ? ' · image + lip contours' : ' · image only')
function guide(label) {
  phrase = label
  test = countsFor(label,false) >= minimum && countsFor(label,true) === 0
}

// A take without lip contours can train the image-only model but not the
// shape or combined models. Say so plainly instead of silently skipping it.
const usable = (row, which = mode) => which === 'shape' ? !!row.shapeVector
  : which === 'combined' ? !!(row.shapeVector && row.vector) : !!row.vector
const countsFor = (label, split, which = mode) =>
  state.samples.filter(row => row.label === label && row.test === split && usable(row, which)).length

let guided = true, session
const packs = $('lesson-select')
for (const [title] of lessons) packs.add(new Option(title))
let practice
const coached = () => packs.selectedIndex === lessons.length
const selectedLabels = () => coached() ? practice.labels : lessons[packs.selectedIndex].slice(1)
function progress() {
  return coached() ? practice.progress(countsFor) : nextPrompt(selectedLabels(), countsFor)
}

const openCoach = setupCoach(labels => {
  if (busy || stale || session || pending || tab !== 'train') return
  practice = {...practiceRound(labels, countsFor), mode}
  packs.options[lessons.length] = new Option('Coach practice')
  packs.selectedIndex = lessons.length
  guided = true
  $('consent').checked = false
  say('Practice set ready. Review the prompt and allow saving to begin.')
  render()
})
$('open-coach').onclick = () => {
  if (busy || stale || session || pending || camera().recording || tab !== 'train') return
  stop()
  $('consent').checked = false
  controls()
  openCoach(state, mode)
}

function trainedFor(labels) {
  return latest() && (latest().mode ?? 'image') === mode &&
    labels.every(label => latest().labels.includes(label))
}

function showSession() {
  const {done, total, next} = progress()
  $('tally').textContent = done + ' of ' + total + ' saved'
  $('meter').max = total
  $('meter').value = done
  $('purpose').textContent = !next ? 'All takes saved' : next.test ? 'Test take · held out of training'
    : 'Training take ' + next.number + ' of ' + (next.target ?? minimum)
  $('prompt').textContent = next ? name(next.label) : 'Session complete'
  $('permission').hidden = !!session || !next
  $('begin').hidden = !!session || !next
  $('cancel').hidden = !session
  const trained = trainedFor(selectedLabels())
  $('try-model').hidden = !!next || busy || !trained
  if (session) return
  delete $('cue').dataset.state
  $('cue').textContent = next
    ? 'Wait for “Mouth now”, then silently mouth the phrase once. Pause between takes. Training starts after the last take.'
    : busy ? 'Training in this browser…'
    : trained ? 'Try your phrases in Dictate or pick another set above.'
    : 'Use Train model below to train on your saved phrases with ' + modeNames[mode] + '.'
}

function cue(phase, reason) {
  const node = $('cue')
  if (node.dataset.state === phase && !reason) return
  node.dataset.state = phase
  const message = {
    settle: (reason ? reason + ' ' : '') + 'Hold still until the cue.',
    ready: 'Mouth now, then relax your lips.',
    recording: 'Recording… Pause when finished.',
    saving: 'Saving this take…'
  }[phase]
  if (node.textContent !== message) node.textContent = message
}

function endSession() {
  session?.abort()
  session = null
  $('consent').checked = false
  if (!stale) render()
}

function listen(reason) {
  const current = session
  const {next} = progress()
  cue('settle', reason)
  watchPrompt(cue, clip => {
    if (session !== current || stale) return
    const issue = qualityIssue(clip)
    if (issue) return listen(issue)
    let vector, shapeVector
    try {
      vector = features(clip.pixels)
      shapeVector = shapeFeatures(clip.shapes, clip.frames)
    } catch (error) {
      listen(error.message)
      return
    }
    cue('saving')
    action(async () => {
      try {
        const row = { id: crypto.randomUUID(), created: Date.now(), label: next.label, test: next.test,
          vector, shapeVector, frames: clip.frames, fps: clip.fps }
        await commit({...state, samples:[...state.samples, row]}, {
          id:row.id, pixels:clip.pixels, shapes:clip.shapes, signal:current.signal
        })
        phrases.add(row.label)
        if (session !== current || stale) return
        guide(row.label)
        if (progress().next) {
          render()
          listen('Saved.')
        } else {
          stop('All takes saved. The camera is off.')
          await trainModel()
        }
      } catch (error) {
        if (error.name === 'AbortError' || stale) return
        if (session === current) stop('Calibration stopped.')
        throw error
      }
    })
  }, endSession)
}

$('consent').onchange = controls
packs.onchange = () => {
  $('consent').checked = false
  render()
}
$('begin').onclick = () => {
  if (busy || session || stale || !guided || tab !== 'train' || !$('consent').checked || !progress().next) return
  session = new AbortController()
  say('')
  render()
  listen()
}
$('cancel').onclick = () => stop('Calibration stopped. Saved takes are available in Dataset.')
$('try-model').onclick = () => tabs.find(button => button.dataset.tab === 'dictate').click()
for (const id of ['guided','manual']) $(id).onclick = () => {
  if (busy || session || pending || camera().recording) return
  guided = id === 'guided'
  $('consent').checked = false
  if (guided) stop()
  render()
}

function controls() {
  const {ready, recording} = camera()
  const locked = !!pending || busy || recording || !!session
  packs.disabled = $('consent').disabled = $('try-model').disabled = locked
  $('begin').disabled = locked || !$('consent').checked || $('enable').disabled
  $('record').disabled = !recording && (!ready || locked || (tab === 'dictate' && !latest()))
  $('record').classList.toggle('recording', recording)
  $('record').textContent = recording ? 'Finish' : tab === 'train' ? 'Record take' : 'Start phrase'
  for (const button of document.querySelectorAll('#lesson button, .switch button, #mode button')) button.disabled = locked
  $('fit').disabled = locked || vocabulary(state.samples, mode).length < 2
  $('new').disabled = locked
  $('save').disabled = $('discard').disabled = $('clear').disabled = busy || recording
  for (const button of tabs) button.disabled = busy
}

function render() {
  for (const button of tabs) {
    const active = button.dataset.tab === tab
    if (active) button.setAttribute('aria-current', 'page')
    else button.removeAttribute('aria-current')
    $(button.dataset.tab).hidden = !active
  }
  $('capture').hidden = !['train','dictate'].includes(tab)
  $('lesson').hidden = tab !== 'train'
  $('settings-title').textContent = guided ? 'Training settings' : 'Phrase list'
  const automatic = tab === 'train' && guided
  $('method').hidden = tab !== 'train'
  $('guided').setAttribute('aria-pressed', String(guided))
  $('manual').setAttribute('aria-pressed', String(!guided))
  $('camera-controls').hidden = automatic
  $('single').hidden = $('queue').hidden = $('custom').hidden = automatic
  $('session').hidden = !automatic
  if (automatic) showSession()
  $('title').textContent = automatic ? 'Guided calibration' : tab === 'train' ? 'Teach a phrase' : 'Recognize a phrase'
  $('version').textContent = latest() ? 'Personal model v' + latest().version : 'No model trained'
  $('review').hidden = !pending
  if (tab === 'train') {
    const ready = vocabulary(state.samples, mode)
    const n = countsFor(phrase, test)
    const missingLips = mode !== 'image'
      ? (count(phrase, false) + count(phrase, true)) - (countsFor(phrase, false) + countsFor(phrase, true))
      : 0
    $('phrase').textContent = name(phrase)
    $('step').textContent = test ? 'Test take ' + (n+1) : 'Take ' + (n+1) + (n < minimum ? ' of ' + minimum : '')
    $('training').setAttribute('aria-pressed', String(!test))
    $('testing').setAttribute('aria-pressed', String(test))
    for (const button of document.querySelectorAll('#mode button')) {
      button.setAttribute('aria-pressed', String(button.dataset.mode === mode))
    }
    $('mode-note').textContent = mode === 'combined'
      ? 'Trains on mouth imagery and lip contours together. Only takes with both inputs count; older image-only takes count only for Image only.'
      : mode === 'image'
        ? 'Trains on mouth imagery alone, including older takes recorded before lip tracking.'
        : 'Trains on lip-contour geometry alone, without mouth imagery.'
    $('instruction').textContent = test
      ? 'Mouth it again without sound. This recording is reserved for testing and will never train the model.'
      : n >= minimum ? 'Training takes complete. Add more examples or select Test to measure recognition.'
      : 'Silently mouth the phrase above. Record three training takes, then a fresh test take.'
    if (pending) $('instruction').textContent = 'Replay the crop to check that the whole phrase is visible.'
    $('counts').textContent = 'Saved here · ' + countsFor(phrase,false) + ' training · ' + countsFor(phrase,true) + ' test'
      + (missingLips > 0 ? ' · ' + missingLips + ' older image-only' : '')
    $('progress').textContent = guided && coached()
      ? 'Coach practice · ' + selectedLabels().join(' · ') + '. Saved test takes are always held out of training.'
      : guided
      ? 'Each set has two phrases. For each phrase, three takes train the model and one tests it. Switch to Manual to record your own phrases.'
      : ready.length < 2
      ? 'Start with two phrases. Each needs three training takes with the selected input. Add a separate test take for each to measure accuracy.'
      : ready.length + ' phrases ready. Training uses only phrases with at least three training takes.'
    $('queue').replaceChildren(...[...phrases].map(label => {
      const button = element('button',name(label))
      button.setAttribute('aria-pressed',String(label === phrase))
      button.append(element('small',countsFor(label,false) + ' training · ' + countsFor(label,true) + ' test'))
      button.onclick = () => { guide(label); render(); window.scrollTo(0,0) }
      return button
    }))
  } else if (tab === 'dictate') {
    $('known').textContent = latest() ? 'Recognizes only these phrases · ' + latest().labels.join(' · ') +
      '. Other movements can still produce a wrong match. Input: ' + (modeNames[latest().mode] || modeNames.image) + '.' : 'Train a model with at least two phrases first.'
  } else if (tab === 'dataset') library()
  else benchmarks()
  controls()
}

function play(id, pixels) {
  clearInterval(playback)
  const ctx = $(id).getContext('2d')
  const frame = ctx.createImageData(88,88)
  let i = 0
  function draw() {
    for (let j = 0; j < frame.data.length; j += 4) {
      frame.data[j] = frame.data[j+1] = frame.data[j+2] = pixels[i++]
      frame.data[j+3] = 255
    }
    ctx.putImageData(frame,0,0)
    if (i >= pixels.length) clearInterval(playback)
  }
  playback = setInterval(draw,40)
  draw()
}

function discard() {
  pending = null
  clearInterval(playback)
  $('label').value = ''
  $('result').textContent = $('stats').textContent = ''
  $('preview').width = 88
  $('review').hidden = true
  controls()
}

function review({ pixels, shapes, frames, fps, finished }) {
  let vector, shapeVector, imageError, shapeError
  try { vector = features(pixels) } catch (error) { imageError = error }
  try { shapeVector = shapes ? shapeFeatures(shapes, frames) : null } catch (error) { shapeError = error }
  const dictating = tab === 'dictate'
  const model = latest()
  const which = dictating ? (model?.mode || 'image') : mode
  const ready = which === 'image' ? !!vector : which === 'shape' ? !!shapeVector : !!(vector && shapeVector)
  if (!ready) {
    const error = which === 'image' ? imageError : shapeError || imageError
    $('detail').textContent = error?.message || 'Record a longer take.'
    return
  }
  let guess = phrase
  if (dictating) guess = predict(model, takeVector({vector, shapeVector}, which))
  pending = { pixels, shapes: shapeVector ? shapes : null, shapeVector, fps, vector, test: !dictating && test, frames: pixels.length/(88*88) }
  $('label').value = guess
  $('result').textContent = dictating ? (guess ? 'Check the match' : 'Uncertain · no text added') : 'Review your take'
  $('stats').textContent = metadata(pending)
  if (dictating) {
    $('timing').textContent = Math.round(performance.now()-finished) + ' ms after Finish'
    if (guess) {
      const field = $('transcript')
      field.value += (field.value ? '\n' : '') + name(guess)
      field.scrollTop = field.scrollHeight
    }
  }
  $('save').textContent = pending.test ? 'Save test take' : 'Save training take'
  $('detail').textContent = 'Check the crop and label. Discard to try again without saving.'
  play('preview', pixels)
  render()
  $('review').scrollIntoView({block:'nearest'})
}

async function action(fn) {
  if (busy || stale) return
  busy = true
  controls()
  try {
    await fn()
  } catch (error) {
    if ($('editor').open) $('editor').close()
    say(error.name === 'QuotaExceededError' ? 'Storage full. Free browser space and retry. Your take has not been saved.' : error.message)
  } finally {
    busy = false
    if (!stale) render()
  }
}

// `pixels` is the mouth-crop buffer and `shapes` the optional lip-shape buffer.
// Both are stored out of line from the catalog by store.js.
async function commit(next, buffers) {
  state = await write(next, buffers)
  channel.postMessage(state.revision)
}

$('save').onclick = () => action(async () => {
  const label = normalize($('label').value)
  if (!label) throw Error('Enter the phrase you mouthed before saving.')
  const {pixels, shapes, ...take} = pending
  const row = {...take, id: crypto.randomUUID(), label, created: Date.now()}
  await commit({...state, samples: [...state.samples, row]}, {id: row.id, pixels, shapes})
  phrases.add(label)
  discard()
  if (tab === 'train') {
    const done = countsFor(label,false) >= minimum && countsFor(label,true) > 0
    guide(done ? [...phrases].find(p => countsFor(p,false) < minimum || !countsFor(p,true)) ?? label : label)
  }
  $('detail').textContent = 'Saved locally. Record another take when ready.'
  window.scrollTo(0,0)
  say(row.test ? 'Saved for testing only.' : latest() ? 'Training take saved. Train again to include it.' : 'Training take saved.')
})
$('discard').onclick = () => { discard(); $('detail').textContent = 'Take discarded. Ready for another.' }
$('play').onclick = () => play('preview',pending.pixels)
$('clear').onclick = () => { $('transcript').value = ''; discard() }
$('training').onclick = () => { test = false; render() }
$('testing').onclick = () => { test = true; render() }
for (const button of document.querySelectorAll('#mode button')) button.onclick = () => {
  if (busy || session || pending || camera().recording || !modes.includes(button.dataset.mode)) return
  $('consent').checked = false
  mode = button.dataset.mode
  if (practice && practice.mode !== mode) {
    practice = {...practiceRound(practice.labels, countsFor), mode}
  }
  guide(phrase)
  render()
}
$('custom').onsubmit = event => {
  event.preventDefault()
  const label = normalize($('new').value)
  if (!label || busy || session || pending || camera().recording) return
  phrases.add(label)
  guide(label)
  $('new').value = ''
  render()
  window.scrollTo(0,0)
}

function fit() {
  return new Promise((resolve,reject) => {
    const worker = new Worker('/worker.js',{type:'module'})
    worker.onmessage = ({data}) => {
      worker.terminate()
      if (data.error) reject(Error(data.error))
      else resolve(data.model)
    }
    worker.onerror = () => { worker.terminate(); reject(Error('Training failed. Your saved takes are unchanged.')) }
    // `shapes` already live in their own store, so the catalog rows sent to the
    // worker only carry `vector` and `shapeVector`.
    worker.postMessage({ samples: state.samples.filter(row => !row.test), mode })
  })
}

$('fit').onclick = () => action(trainModel)
async function trainModel() {
  say('Training in this browser…')
  const model = await fit()
  if (stale) return
  model.version = state.version + 1
  model.mode = model.mode || 'image'
  await commit({...state, models:[...state.models,model],version:model.version})
  const {correct,trials} = evaluate(model,state.samples)
  window.scrollTo(0,0)
  say('Model v' + model.version + ' (' + (modeNames[model.mode] || modeNames.image) + ') trained on ' + model.ids.length + ' takes. ' +
    (trials.length ? correct + '/' + trials.length + ' test takes matched. ' : 'No test takes yet. ') + 'Try Dictate or open Benchmarks.')
}

function library() {
  const rows = state.samples
  const withContours = rows.filter(row => row.shapeVector).length
  $('total').textContent = rows.length + ' saved takes · ' + (rows.reduce((n,row) => n+row.frames*88*88,0)/1e6).toFixed(1) + ' MB of mouth crops'
    + (withContours ? ' · ' + withContours + ' with lip contours' : '')
  $('export').disabled = !rows.length
  $('library').replaceChildren(...rows.slice().reverse().map(row => {
    const item = element('div','','item')
    const title = element('strong',name(row.label))
    title.append(element('small',metadata(row) + ' · ' + new Date(row.created).toLocaleString()))
    const button = element('button','Review')
    button.onclick = () => action(() => edit(row))
    item.append(title,button)
    return item
  }))
}

async function edit(row) {
  const pixels = await read(row.id)
  if (!pixels || stale) throw Error('Reload to see the latest library.')
  const affected = state.models.filter(model => model.ids.includes(row.id)).length
  $('impact').textContent = affected ? 'Editing or deleting this take also removes ' + affected + ' model version(s) trained on it.' : 'The take stays in its original training or test group.'
  $('meta').textContent = metadata(row)
  $('revision').value = row.label
  $('editor').showModal()
  $('replay').onclick = () => play('saved',pixels)
  play('saved',pixels)
  const change = label => action(async () => {
    await commit(revise(state,row.id,label), label ? undefined : {deleteId: row.id})
    if (label) phrases.add(label)
    if (!starters.includes(row.label) && !state.samples.some(s => s.label === row.label)) phrases.delete(row.label)
    guide(phrases.has(phrase) ? phrase : starters[0])
    $('editor').close()
    $('scores').replaceChildren()
    say(label ? 'Label updated.' : 'Take deleted.')
  })
  $('update').onclick = () => {
    const label = normalize($('revision').value)
    if (!label) return $('revision').focus()
    if (label === row.label) return $('editor').close()
    if (!affected || confirm('Update the label and remove the affected models?')) change(label)
  }
  $('remove').onclick = () => {
    if (confirm('Delete this take and any models trained on it? This cannot be undone.')) change()
  }
}
$('close').onclick = () => $('editor').close()
$('editor').onclose = () => {
  clearInterval(playback)
  $('saved').width = 88
  $('revision').value = ''
  $('replay').onclick = $('remove').onclick = $('update').onclick = null
}

// Stream one JSON line per example into a local Blob. No external services.
$('export').onclick = () => action(async () => {
  if (!confirm('Download a private, unencrypted file with your mouth crops and labels?')) return
  const base64 = bytes => {
    let binary = ''
    for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i,i+8192))
    return btoa(binary)
  }
  const parts = []
  for (const sample of state.samples) {
    const {vector, shapeVector, shapes: inlineShapes, ...row} = sample
    const pixels = await read(row.id)
    if (!pixels || stale) throw Error('Library changed during export. Reload and try again.')
    const payload = {...row, gray88x88_25fps: base64(pixels)}
    if (shapeVector) {
      // Takes saved before contours moved out of the catalog kept them inline.
      const stored = await read(row.id + ':shapes')
      const shapes = stored && stored.length === row.frames * SHAPE_LENGTH ? stored : inlineShapes
      if (!shapes || shapes.length !== row.frames * SHAPE_LENGTH) throw Error('Lip contours for a saved take are missing. Reload and try again.')
      const bytes = new Uint8Array(shapes.length*4)
      const view = new DataView(bytes.buffer)
      for (let i = 0; i < shapes.length; i++) view.setFloat32(i*4, shapes[i], true)
      payload.lip_shapes_float32_25fps = base64(bytes)
    }
    parts.push(new Blob([JSON.stringify(payload)+'\n']))
  }
  const link = document.createElement('a')
  link.download = 'subvocal-takes-' + Date.now() + '.jsonl'
  link.href = URL.createObjectURL(new Blob(parts,{type:'application/x-ndjson'}))
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href),60000)
})

function benchmarks() {
  $('scores').replaceChildren()
  if (!latest()) $('scores').textContent = 'Train a personal model to start comparing versions.'
  for (const model of state.models.slice().reverse()) {
    const {trials,correct} = evaluate(model,state.samples)
    const panel = element('details','')
    panel.open = model === latest()
    const score = trials.length ? correct + '/' + trials.length + ' matched (' + Math.round(100*correct/trials.length) + '%)' : 'No test takes'
    panel.append(element('summary','Model v' + model.version + ' · ' + score))
    panel.append(element('p',model.ids.length + ' training takes · ' + (modeNames[model.mode] || modeNames.image) + ' · ' + model.labels.join(' · ')))
    const missing = model.labels.filter(label => !trials.some(t => t.expected === label))
    if (missing.length) panel.append(element('p','Untested · ' + missing.join(' · ')))
    for (const trial of trials) {
      const line = element('div','','item')
      line.append(element('span',trial.expected),element('strong',trial.actual === trial.expected ? 'Matched' : trial.actual ? 'Predicted “' + trial.actual + '”' : 'Uncertain'))
      panel.append(line)
    }
    $('scores').append(panel)
  }
}

for (const button of tabs) button.onclick = () => {
  if (tab === button.dataset.tab) return
  if ((pending || camera().recording) && !confirm('Discard the unsaved take and switch tabs?')) return
  $('consent').checked = false
  if (session || (guided && button.dataset.tab === 'train') || camera().recording || ['dataset','benchmarks'].includes(button.dataset.tab)) stop()
  discard()
  tab = button.dataset.tab
  say('')
  render()
}

try {
  // Legacy inline lip-shape buffers are migrated out of the catalog by
  // openStudio(), so state.samples only ever carry small metadata here.
  state = await openStudio()
  for (const row of state.samples) phrases.add(row.label)
  // Open training in the mode the newest model used, so retraining builds on
  // the same input rather than silently switching. A fresh library starts
  // with both inputs; an old all-image library stays on imagery.
  const savedMode = latest()?.mode
  if (modes.includes(savedMode)) mode = savedMode
  else mode = state.samples.length && !state.samples.some(row => row.shapeVector) ? 'image' : 'combined'
  guide([...phrases].find(label => countsFor(label,false) < minimum || !countsFor(label,true)) ?? starters[0])
  // A reload may have interrupted the worker after the final save. Surface
  // those completed phrases for training before moving to an incomplete set.
  const unfinished = lessons.findIndex(([, ...labels]) =>
    !nextPrompt(labels, countsFor).next && !trainedFor(labels))
  const upcoming = lessons.findIndex(([, ...labels]) => nextPrompt(labels, countsFor).next)
  packs.selectedIndex = unfinished >= 0 ? unfinished : Math.max(0, upcoming)
  $('consent').checked = false
  setupCamera(review,controls)
  function leave() {
    $('consent').checked = false
    stop()
    discard()
    $('editor').close()
  }
  addEventListener('pagehide',() => { $('coach').close(); leave() })
  document.addEventListener('visibilitychange',() => { if (document.hidden) leave() })
  if (!stale) {
    render()
    say('')
    $('workspace').hidden = false
  }
} catch (error) {
  say('Cannot open the local library. Enable site storage and reload. ' + error.message)
}
