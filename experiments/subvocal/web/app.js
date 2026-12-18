import { camera, setupCamera, stop, triggerPrompt, watchPrompt } from './camera.js'
import { evaluate, features, shapeFeatures, minimum, modes, modeNames, normalize, predict, revise, takeVector, vocabulary, SHAPE_LENGTH } from './model.js'
import { setupCoach } from './coach.js'
import { coachReport } from './coach-report.js'
import { coachPrompt, parseLesson } from './coach-protocol.js'
import { curriculum, sensitive } from './curriculum.js'
import { qualityIssue } from './quality.js'
import { practiceRound } from './practice.js'
import { lessons, nextPrompt, sensitivities } from './calibration.js'
import { openStudio, read, write } from './store.js'
import { neuralEditQueue } from './neural-edits.js'

const $ = id => document.getElementById(id)
const say = message => { $('notice').textContent = message }
const tabs = [...document.querySelectorAll('nav button')]
const starters = lessons[0].slice(1)
const phrases = new Set(starters)
let state, pending, busy = false, tab = 'train', phrase = starters[0], test = false, mode = 'combined'
let sensitivity = sensitivities.includes(localStorage.getItem('subvocal:sensitivity'))
  ? localStorage.getItem('subvocal:sensitivity') : 'subtle'
let playback, stale = false
let backend = { coach: { live: false, requiresCode: false, models: [] }, neural: { available: false, device: '', models: [] } }
let neuralEvals = {}
let coachRound = 0
const syncedNeuralIds = new Set()
const neuralEdits = neuralEditQueue(localStorage, async (id, label) => {
  const res = await fetch('/api/neural/samples/update', {
    method: 'POST', redirect: 'error',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ id, label })
  })
  const out = await res.json().catch(() => ({}))
  if (!res.ok) throw Error(out.error || 'The local trainer did not accept the change.')
  if (Array.isArray(out.models)) backend.neural.models = out.models
  return out
})
const unsyncedEdits = count => count === 1
  ? '1 label change or deletion has not reached the local trainer yet.'
  : `${count} label changes or deletions have not reached the local trainer yet.`
const unsyncedEditsMessage = count => unsyncedEdits(count) + ' Studio will retry before the next training run.'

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

function toBase64(bytes) {
  let binary = ''
  for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192))
  return btoa(binary)
}

function shapesToBase64(shapes) {
  if (!shapes) return null
  const bytes = new Uint8Array(shapes.length * 4)
  const view = new DataView(bytes.buffer)
  for (let i = 0; i < shapes.length; i++) view.setFloat32(i * 4, shapes[i], true)
  return toBase64(bytes)
}

// The viewfinder illustration is a stack of interpolated lip contours.
for (let i = 0; i <= 12; i++) {
  const curve = document.createElementNS('http://www.w3.org/2000/svg', 'path')
  const y = i / 12
  curve.setAttribute('d', `M55 93 C118 ${93 - 42 * y} 128 ${86 - 58 * y} 170 ${83 - 28 * y} C212 ${86 - 58 * y} 222 ${93 - 42 * y} 285 93 C225 ${103 + 66 * y} 115 ${103 + 66 * y} 55 93Z`)
  curve.setAttribute('opacity', String(.4 + y * .6))
  $('contours').append(curve)
}

const latestNeural = () => backend.neural.available ? backend.neural.models.at(-1) : null
const latestBrowser = () => state?.models?.at(-1) || null
const latest = () => latestNeural() || latestBrowser()
const count = (label, split) => state.samples.filter(row => row.label === label && row.test === split).length
const name = label => label[0].toUpperCase() + label.slice(1)
const metadata = row => (row.test ? 'Test' : 'Training') + ' · ' + (row.frames / 25).toFixed(1) + ' s · ' + row.fps + ' fps'
  + (row.shapeVector ? ' · image + lip contours' : ' · image only')

function guide(label) {
  phrase = label
  test = countsFor(label, false) >= minimum && countsFor(label, true) === 0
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
const agentSelect = $('agent-select')
let practice
const selectedAgent = () => backend.coach.live && !backend.coach.requiresCode ? agentSelect.value : ''
const coached = () => packs.selectedIndex === lessons.length && !!practice
const selectedLabels = () => coached() ? practice.labels : lessons[Math.max(0, packs.selectedIndex)].slice(1)

function progress() {
  return coached() ? practice.progress(countsFor) : nextPrompt(selectedLabels(), countsFor)
}

async function syncNeuralTake(row, pixels, shapes) {
  if (!backend.neural.available || !pixels) return
  const payload = {
    id: row.id,
    label: row.label,
    test: !!row.test,
    frames: row.frames,
    fps: row.fps || 25,
    sensitivity,
    created: row.created || Date.now(),
    pixels: toBase64(pixels),
    shapes: shapesToBase64(shapes)
  }
  const res = await fetch('/api/neural/samples', {
    method: 'POST', redirect: 'error',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload)
  })
  if (!res.ok) {
    const err = await res.json().catch(() => ({}))
    throw Error(err.error || 'Could not save take to local neural store.')
  }
  syncedNeuralIds.add(row.id)
}

async function syncMissingNeuralTakes() {
  if (!backend.neural.available) return
  for (const row of state.samples) {
    if (syncedNeuralIds.has(row.id)) continue
    const pixels = await read(row.id)
    if (!pixels) continue
    const shapes = row.shapeVector ? await read(row.id + ':shapes') : null
    await syncNeuralTake(row, pixels, shapes)
  }
}

function buildNeuralObservations() {
  const neuralModel = latestNeural()
  if (!neuralModel) return null
  const evalData = neuralEvals[String(neuralModel.version)]
  const trials = evalData?.trials || []
  const correct = evalData?.correct || 0
  const focus = new Set()
  const observations = []
  const summary = trials.length
    ? `SubvocalNet v${neuralModel.version} (${modeNames[neuralModel.mode]}, ${neuralModel.device.toUpperCase()}) matched ${correct}/${trials.length} held-out test takes.`
    : `SubvocalNet v${neuralModel.version} (${modeNames[neuralModel.mode]}) has no held-out test takes yet.`
  const pairs = new Map(), uncertain = new Set()
  for (const t of trials) {
    if (sensitive.test(t.expected) || sensitive.test(t.actual || '')) continue
    if (!t.actual) uncertain.add(t.expected)
    else if (t.expected !== t.actual) {
      const k = JSON.stringify([t.expected, t.actual])
      pairs.set(k, (pairs.get(k) || 0) + 1)
    }
  }
  const top = [...pairs].sort((a, b) => b[1] - a[1])[0]
  if (top) {
    const [exp, act] = JSON.parse(top[0])
    focus.add(exp).add(act)
    observations.push(`Most frequent confusion · "${exp}" was read as "${act}" on ${top[1]} test take${top[1] === 1 ? '' : 's'}.`)
  }
  if (uncertain.size) {
    for (const label of uncertain) focus.add(label)
    observations.push(`Uncertain subtle matches: ${[...uncertain].slice(0, 3).join(', ')}.`)
  }
  return { summary: summary.slice(0, 300), focus: [...focus], observations: observations.slice(0, 4).map(s => s.slice(0, 300)) }
}

async function fetchAgentRound(agent, signal) {
  const knownLabels = [...new Set(state.samples.map(row => row.label))].filter(l => !sensitive.test(l))
  const neuralReport = buildNeuralObservations()
  const baseReport = neuralReport || coachReport(state, mode)
  const useAdaptive = knownLabels.length >= 2 && (baseReport.focus.length > 0 || !!latest())
  const coachMode = useAdaptive ? 'adaptive' : 'foundation'
  const seed = curriculum({
    mode: coachMode,
    phrases: knownLabels,
    focus: baseReport.focus,
    round: coachRound
  })
  const fallbackPhrases = seed.length >= 2 ? seed : starters
  const observations = coachMode === 'adaptive'
    ? [baseReport.summary.slice(0, 300), ...baseReport.observations].slice(0, 5)
    : [`Round ${coachRound + 1}. Focus on minor/medium silent lip movements.`]
  const body = { model: agent, mode: coachMode, phrases: fallbackPhrases, observations }
  // Validate locally before transmitting so private-looking text never leaves.
  coachPrompt({ mode: body.mode, phrases: body.phrases, observations: body.observations })
  const res = await fetch('/coach', {
    method: 'POST', redirect: 'error', signal,
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body)
  })
  if (!res.ok) throw Error('Gateway agent returned ' + res.status)
  return parseLesson(await res.text())
}

function installCoachRound(phrasesList, tip, agent) {
  practice = { ...practiceRound(phrasesList, countsFor), mode, tip: tip || '', agent: agent || '', round: ++coachRound }
  const label = agent ? `Agent (${agent}) · Round ${coachRound}` : 'Coach practice'
  packs.options[lessons.length] = new Option(label)
  packs.selectedIndex = lessons.length
}

const openCoach = setupCoach(labels => {
  if (busy || stale || session || pending || tab !== 'train') return
  installCoachRound(labels, '', '')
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
  const model = latest()
  return model && (model.mode ?? 'image') === mode &&
    labels.every(label => model.labels.includes(label))
}

function showSession() {
  const agent = selectedAgent()
  const { done, total, next } = progress()
  packs.hidden = !!agent && !coached()
  $('tally').textContent = (agent && !coached()) ? 'Ready · agent will supply drills' : done + ' of ' + total + ' saved'
  $('meter').max = Math.max(1, total)
  $('meter').value = (agent && !coached()) ? 0 : done
  if (agent && !coached() && !session) {
    $('purpose').textContent = 'AI Coach · ' + agent
    $('prompt').textContent = 'Ready to train'
  } else {
    $('purpose').textContent = !next ? 'Round complete' : next.test ? 'Test take · held out of training'
      : 'Training take ' + next.number + ' of ' + (next.target ?? minimum)
    $('prompt').textContent = next ? name(next.label) : 'Session complete'
  }
  const tip = coached() ? practice.tip : ''
  $('agent-tip').hidden = !tip
  $('agent-tip').textContent = tip ? (practice.agent ? practice.agent + ': ' : '') + tip : ''
  const canStart = !!next || !!agent
  $('permission').hidden = !!session || !canStart
  $('begin').hidden = !!session || !canStart
  $('begin').textContent = agent ? 'Start training' : 'Start calibration'
  $('session-controls').hidden = !session
  $('cancel').hidden = !session
  $('motion-meter').hidden = !session
  const trained = trainedFor(selectedLabels())
  $('try-model').hidden = !!session || (!!next && !agent) || busy || !latest() || (!agent && !trained)
  if (session) return
  delete $('cue').dataset.state
  $('cue').textContent = agent
    ? `Choose your agent above and click Start training. ${agent} automatically generates subtle lip-movement drills and adapts after every neural update.`
    : next
      ? 'Wait for “Mouth now”, then silently mouth the phrase once. Pause between takes. Training starts after the last take.'
      : busy ? 'Training personal model…'
      : trained ? 'Try your phrases in Dictate or pick another set above.'
      : 'Use Train model below to train on your saved phrases with ' + modeNames[mode] + '.'
}

function cue(phase, reason, level = 0) {
  const node = $('cue')
  $('motion-fill').style.width = Math.round(Math.max(0, Math.min(1, level)) * 100) + '%'
  if (node.dataset.state === phase && !reason) return
  node.dataset.state = phase
  const message = {
    loading: reason || 'Asking coach agent for your next drill…',
    training: reason || 'Training SubvocalNet on your Mac…',
    settle: (reason ? reason + ' ' : '') + 'Relax your lips briefly…',
    ready: 'Mouth now (minor/medium movement), then relax — or press Space.',
    recording: 'Recording… Relax lips when done (or press Space).',
    saving: 'Saving take locally…'
  }[phase]
  if (message && node.textContent !== message) node.textContent = message
}

function endSession() {
  session?.abort()
  session = null
  $('consent').checked = false
  $('motion-fill').style.width = '0%'
  if (!stale) render()
}

async function advanceAgentRound(current, agent) {
  cue('loading', `Asking ${agent} for your next subtle-speech drill…`, 0)
  try {
    const lesson = await fetchAgentRound(agent, current.signal)
    if (session !== current || stale || current.signal.aborted) return false
    installCoachRound(lesson.phrases, lesson.tip, agent)
    render()
    return true
  } catch (error) {
    if (error.name === 'AbortError' || session !== current || stale) return false
    // Fall back to local curriculum cleanly if the gateway agent hiccups.
    const known = [...new Set(state.samples.map(r => r.label))]
    const report = buildNeuralObservations() || coachReport(state, mode)
    const local = curriculum({ mode: known.length >= 2 ? 'adaptive' : 'foundation', phrases: known, focus: report.focus, round: coachRound })
    installCoachRound(local.length >= 2 ? local : starters, 'Gateway agent busy — using local subtle-speech drill for this round.', '')
    render()
    return true
  }
}

function listen(reason) {
  const current = session
  const { next } = progress()
  if (!next) return
  cue('settle', reason, 0)
  watchPrompt(cue, clip => {
    if (session !== current || stale) return
    const issue = qualityIssue(clip)
    if (issue) return listen(issue)
    let vector, shapeVector
    try {
      vector = features(clip.pixels, { sensitivity })
      shapeVector = shapeFeatures(clip.shapes, clip.frames, { sensitivity })
    } catch (error) {
      listen(error.message)
      return
    }
    cue('saving', '', 0)
    action(async () => {
      try {
        const row = {
          id: crypto.randomUUID(), created: Date.now(), label: next.label, test: next.test,
          vector, shapeVector, frames: clip.frames, fps: clip.fps
        }
        await commit({ ...state, samples: [...state.samples, row] }, {
          id: row.id, pixels: clip.pixels, shapes: clip.shapes, signal: current.signal
        })
        if (backend.neural.available) {
          await syncNeuralTake(row, clip.pixels, clip.shapes).catch(() => {})
        }
        phrases.add(row.label)
        if (session !== current || stale) return
        guide(row.label)
        if (progress().next) {
          render()
          listen('Saved.')
        } else {
          const agent = selectedAgent()
          if (!agent) {
            stop('All takes saved. The camera is off.')
            await trainModel()
          } else {
            cue('training', backend.neural.available
              ? `Training SubvocalNet on ${backend.neural.device.toUpperCase()}…`
              : 'Training model…', 0)
            await trainModel()
            if (session !== current || stale || current.signal.aborted) return
            const ok = await advanceAgentRound(current, agent)
            if (ok && session === current && !stale) listen('New drill ready.')
          }
        }
      } catch (error) {
        if (error.name === 'AbortError' || stale) return
        if (session === current) stop('Training stopped.')
        throw error
      }
    })
  }, endSession, { sensitivity })
}

$('consent').onchange = controls
packs.onchange = () => {
  $('consent').checked = false
  render()
}
agentSelect.onchange = () => {
  localStorage.setItem('subvocal:agent', agentSelect.value)
  if (!agentSelect.value && coached() && practice.agent) {
    practice = null
    packs.selectedIndex = 0
  }
  render()
}
for (const button of document.querySelectorAll('#sensitivity button')) {
  button.onclick = () => {
    if (busy || session || pending || camera().recording) return
    sensitivity = button.dataset.sensitivity
    localStorage.setItem('subvocal:sensitivity', sensitivity)
    render()
  }
}

$('begin').onclick = () => {
  const agent = selectedAgent()
  if (busy || session || stale || !guided || tab !== 'train' || !$('consent').checked) return
  if (!agent && !progress().next) return
  const current = session = new AbortController()
  say('')
  render()
  if (agent && (!coached() || practice.agent !== agent || !progress().next)) {
    void (async () => {
      const ok = await advanceAgentRound(current, agent)
      if (ok && session === current && !stale) listen()
    })()
  } else {
    listen()
  }
}
$('cancel').onclick = () => {
  const hadSession = !!session
  stop('Training stopped. Saved takes and models stay on your Mac.')
  if (hadSession && session) endSession()
}
$('tap-take').onclick = () => triggerPrompt()
document.addEventListener('keydown', event => {
  if (event.code !== 'Space' || !session || event.repeat) return
  const tag = document.activeElement?.tagName
  if (['INPUT', 'TEXTAREA', 'SELECT', 'BUTTON'].includes(tag)) return
  event.preventDefault()
  triggerPrompt()
})
$('try-model').onclick = () => tabs.find(button => button.dataset.tab === 'dictate').click()
for (const id of ['guided', 'manual']) $(id).onclick = () => {
  if (busy || session || pending || camera().recording) return
  guided = id === 'guided'
  $('consent').checked = false
  if (guided) stop()
  render()
}

function controls() {
  const { ready, recording } = camera()
  const locked = !!pending || busy || recording || !!session
  packs.disabled = agentSelect.disabled = $('consent').disabled = $('try-model').disabled = locked
  $('begin').disabled = locked || !$('consent').checked || $('enable').disabled
  $('record').disabled = !recording && (!ready || locked || (tab === 'dictate' && !latest()))
  $('record').classList.toggle('recording', recording)
  $('record').textContent = recording ? 'Finish' : tab === 'train' ? 'Record take' : 'Start phrase'
  for (const button of document.querySelectorAll('#lesson button, .switch button, #mode button, #sensitivity button')) button.disabled = locked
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
  $('capture').hidden = !['train', 'dictate'].includes(tab)
  $('lesson').hidden = tab !== 'train'
  $('settings-title').textContent = guided ? 'Training settings' : 'Phrase list'
  const automatic = tab === 'train' && guided
  $('method').hidden = tab !== 'train'
  $('guided').setAttribute('aria-pressed', String(guided))
  $('manual').setAttribute('aria-pressed', String(!guided))
  $('camera-controls').hidden = automatic
  $('single').hidden = $('queue').hidden = $('custom').hidden = automatic
  $('session').hidden = !automatic
  for (const button of document.querySelectorAll('#sensitivity button')) {
    button.setAttribute('aria-pressed', String(button.dataset.sensitivity === sensitivity))
  }
  if (automatic) showSession()
  $('title').textContent = automatic ? 'Subvocal training' : tab === 'train' ? 'Teach a phrase' : 'Recognize a phrase'
  const topModel = latest()
  $('version').textContent = topModel
    ? (topModel.engine === 'neural'
      ? `SubvocalNet v${topModel.version} · ${(topModel.device || 'cpu').toUpperCase()}`
      : 'Personal model v' + topModel.version)
    : (backend.neural.available ? `Ready · PyTorch ${(backend.neural.device || 'cpu').toUpperCase()}` : 'No model trained')
  $('review').hidden = !pending
  if (tab === 'train') {
    const ready = vocabulary(state.samples, mode)
    const n = countsFor(phrase, test)
    const missingLips = mode !== 'image'
      ? (count(phrase, false) + count(phrase, true)) - (countsFor(phrase, false) + countsFor(phrase, true))
      : 0
    $('phrase').textContent = name(phrase)
    $('step').textContent = test ? 'Test take ' + (n + 1) : 'Take ' + (n + 1) + (n < minimum ? ' of ' + minimum : '')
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
    $('counts').textContent = 'Saved here · ' + countsFor(phrase, false) + ' training · ' + countsFor(phrase, true) + ' test'
      + (missingLips > 0 ? ' · ' + missingLips + ' older image-only' : '')
    $('progress').textContent = guided && coached()
      ? 'Active coach drill · ' + selectedLabels().join(' · ') + '. Held-out test takes never train the model.'
      : guided
      ? 'Each phrase records three training takes and one held-out test take, then trains your local from-scratch Subvocal model.'
      : ready.length < 2
      ? 'Start with two phrases. Each needs three training takes with the selected input. Add a separate test take for each to measure accuracy.'
      : ready.length + ' phrases ready. Training uses only phrases with at least three training takes.'
    $('queue').replaceChildren(...[...phrases].map(label => {
      const button = element('button', name(label))
      button.setAttribute('aria-pressed', String(label === phrase))
      button.append(element('small', countsFor(label, false) + ' training · ' + countsFor(label, true) + ' test'))
      button.onclick = () => { guide(label); render(); window.scrollTo(0, 0) }
      return button
    }))
  } else if (tab === 'dictate') {
    const model = latest()
    $('known').textContent = model
      ? (model.engine === 'neural' ? `SubvocalNet (${(model.device || 'cpu').toUpperCase()}) · ` : '') +
        'Trained vocabulary · ' + model.labels.join(' · ') +
        '. Input: ' + (modeNames[model.mode] || modeNames.image) + '.'
      : 'Train a model with at least two phrases first.'
  } else if (tab === 'dataset') library()
  else void benchmarks()
  controls()
}

function play(id, pixels) {
  clearInterval(playback)
  const ctx = $(id).getContext('2d')
  const frame = ctx.createImageData(88, 88)
  let i = 0
  function draw() {
    for (let j = 0; j < frame.data.length; j += 4) {
      frame.data[j] = frame.data[j + 1] = frame.data[j + 2] = pixels[i++]
      frame.data[j + 3] = 255
    }
    ctx.putImageData(frame, 0, 0)
    if (i >= pixels.length) clearInterval(playback)
  }
  playback = setInterval(draw, 40)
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

async function review({ pixels, shapes, frames, fps, finished }) {
  let vector, shapeVector, imageError, shapeError
  try { vector = features(pixels, { sensitivity }) } catch (error) { imageError = error }
  try { shapeVector = shapes ? shapeFeatures(shapes, frames, { sensitivity }) : null } catch (error) { shapeError = error }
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
  let timingNote = Math.round(performance.now() - finished) + ' ms after Finish'
  if (dictating) {
    if (model?.engine === 'neural') {
      try {
        const res = await fetch('/api/neural/predict', {
          method: 'POST', redirect: 'error',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            version: model.version,
            frames,
            pixels: toBase64(pixels),
            shapes: shapesToBase64(shapes)
          })
        })
        if (!res.ok) throw Error('Neural inference failed')
        const out = await res.json()
        guess = out.label || ''
        const pct = Math.round((out.confidence || 0) * 100)
        timingNote = `${out.latencyMs} ms · ${(out.device || 'cpu').toUpperCase()} · ${pct}%`
      } catch {
        guess = latestBrowser() ? predict(latestBrowser(), takeVector({ vector, shapeVector }, latestBrowser().mode || 'image')) : ''
      }
    } else {
      guess = predict(model, takeVector({ vector, shapeVector }, which))
    }
  }
  if (stale) return
  pending = { pixels, shapes: shapeVector ? shapes : null, shapeVector, fps, vector, test: !dictating && test, frames: pixels.length / (88 * 88) }
  $('label').value = guess
  $('result').textContent = dictating ? (guess ? 'Check the match' : 'Uncertain · no text added') : 'Review your take'
  $('stats').textContent = metadata(pending)
  if (dictating) {
    $('timing').textContent = timingNote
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
  $('review').scrollIntoView({ block: 'nearest' })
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
  const { pixels, shapes, ...take } = pending
  const row = { ...take, id: crypto.randomUUID(), label, created: Date.now() }
  await commit({ ...state, samples: [...state.samples, row] }, { id: row.id, pixels, shapes })
  if (backend.neural.available) {
    await syncNeuralTake(row, pixels, shapes).catch(() => {})
  }
  phrases.add(label)
  discard()
  if (tab === 'train') {
    const done = countsFor(label, false) >= minimum && countsFor(label, true) > 0
    guide(done ? [...phrases].find(p => countsFor(p, false) < minimum || !countsFor(p, true)) ?? label : label)
  }
  $('detail').textContent = 'Saved locally. Record another take when ready.'
  window.scrollTo(0, 0)
  say(row.test ? 'Saved for testing only.' : latest() ? 'Training take saved. Train again to include it.' : 'Training take saved.')
})
$('discard').onclick = () => { discard(); $('detail').textContent = 'Take discarded. Ready for another.' }
$('play').onclick = () => play('preview', pending.pixels)
$('clear').onclick = () => { $('transcript').value = ''; discard() }
$('training').onclick = () => { test = false; render() }
$('testing').onclick = () => { test = true; render() }
for (const button of document.querySelectorAll('#mode button')) button.onclick = () => {
  if (busy || session || pending || camera().recording || !modes.includes(button.dataset.mode)) return
  $('consent').checked = false
  mode = button.dataset.mode
  if (practice && practice.mode !== mode) {
    practice = { ...practiceRound(practice.labels, countsFor), mode, tip: practice.tip, agent: practice.agent, round: practice.round }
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
  window.scrollTo(0, 0)
}

function fit() {
  return new Promise((resolve, reject) => {
    const worker = new Worker('/worker.js', { type: 'module' })
    worker.onmessage = ({ data }) => {
      worker.terminate()
      if (data.error) reject(Error(data.error))
      else resolve(data.model)
    }
    worker.onerror = () => { worker.terminate(); reject(Error('Training failed. Your saved takes are unchanged.')) }
    worker.postMessage({ samples: state.samples.filter(row => !row.test), mode })
  })
}

$('fit').onclick = () => action(trainModel)
async function trainModel() {
  if (backend.neural.available) {
    say(`Syncing takes and training SubvocalNet from scratch on ${(backend.neural.device || 'cpu').toUpperCase()}…`)
    // The trainer must not learn from takes you relabelled or deleted.
    const { remaining } = await neuralEdits.flush()
    if (remaining) throw Error(`Training paused: ${unsyncedEdits(remaining)} Try again in a moment.`)
    await syncMissingNeuralTakes()
    const res = await fetch('/api/neural/train', {
      method: 'POST', redirect: 'error',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ mode })
    })
    const payload = await res.json().catch(() => ({}))
    if (!res.ok) throw Error(payload.error || 'Neural training failed.')
    if (stale) return
    const { model, evaluation } = payload
    backend.neural.models = [...backend.neural.models.filter(m => m.version !== model.version), model]
    backend.neural.version = model.version
    neuralEvals[String(model.version)] = evaluation
    const secs = (model.durationMs / 1000).toFixed(1)
    const { correct, trials } = evaluation
    if (!session) window.scrollTo(0, 0)
    say(`SubvocalNet v${model.version} (${modeNames[model.mode]} · ${model.device.toUpperCase()}) trained on ${model.ids.length} takes in ${secs} s (loss ${model.finalLoss}). ` +
      (trials.length ? `${correct}/${trials.length} test takes matched. ` : 'No test takes yet. ') + 'Try Dictate or open Benchmarks.')
    return
  }

  say('Training in this browser…')
  const model = await fit()
  if (stale) return
  model.version = state.version + 1
  model.mode = model.mode || 'image'
  await commit({ ...state, models: [...state.models, model], version: model.version })
  const { correct, trials } = evaluate(model, state.samples)
  window.scrollTo(0, 0)
  say('Model v' + model.version + ' (' + (modeNames[model.mode] || modeNames.image) + ') trained on ' + model.ids.length + ' takes. ' +
    (trials.length ? correct + '/' + trials.length + ' test takes matched. ' : 'No test takes yet. ') + 'Try Dictate or open Benchmarks.')
}

function library() {
  const rows = state.samples
  const withContours = rows.filter(row => row.shapeVector).length
  $('total').textContent = rows.length + ' saved takes · ' + (rows.reduce((n, row) => n + row.frames * 88 * 88, 0) / 1e6).toFixed(1) + ' MB of mouth crops'
    + (withContours ? ' · ' + withContours + ' with lip contours' : '')
  $('export').disabled = !rows.length
  $('library').replaceChildren(...rows.slice().reverse().map(row => {
    const item = element('div', '', 'item')
    const title = element('strong', name(row.label))
    title.append(element('small', metadata(row) + ' · ' + new Date(row.created).toLocaleString()))
    const button = element('button', 'Review')
    button.onclick = () => action(() => edit(row))
    item.append(title, button)
    return item
  }))
}

async function edit(row) {
  const pixels = await read(row.id)
  if (!pixels || stale) throw Error('Reload to see the latest library.')
  const affectedBrowser = state.models.filter(model => model.ids.includes(row.id)).length
  const affectedNeural = backend.neural.models.filter(model => model.ids?.includes(row.id)).length
  const affected = affectedBrowser + affectedNeural
  $('impact').textContent = affected ? 'Editing or deleting this take also removes ' + affected + ' model version(s) trained on it.' : 'The take stays in its original training or test group.'
  $('meta').textContent = metadata(row)
  $('revision').value = row.label
  $('editor').showModal()
  $('replay').onclick = () => play('saved', pixels)
  play('saved', pixels)
  const change = label => action(async () => {
    await commit(revise(state, row.id, label), label ? undefined : { deleteId: row.id })
    let delivered = true
    if (backend.neural.available) {
      delivered = (await neuralEdits.push(row.id, label ?? null)).ok
      if (!label) syncedNeuralIds.delete(row.id)
    }
    if (label) phrases.add(label)
    if (!starters.includes(row.label) && !state.samples.some(s => s.label === row.label)) phrases.delete(row.label)
    guide(phrases.has(phrase) ? phrase : starters[0])
    $('editor').close()
    $('scores').replaceChildren()
    const done = label ? 'Label updated in your library.' : 'Take deleted from your library.'
    say(delivered || !neuralEdits.size ? (label ? 'Label updated.' : 'Take deleted.') : done + ' ' + unsyncedEditsMessage(neuralEdits.size))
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
  const parts = []
  for (const sample of state.samples) {
    const { vector, shapeVector, shapes: inlineShapes, ...row } = sample
    const pixels = await read(row.id)
    if (!pixels || stale) throw Error('Library changed during export. Reload and try again.')
    const payload = { ...row, gray88x88_25fps: toBase64(pixels) }
    if (shapeVector) {
      const stored = await read(row.id + ':shapes')
      const shapes = stored && stored.length === row.frames * SHAPE_LENGTH ? stored : inlineShapes
      if (!shapes || shapes.length !== row.frames * SHAPE_LENGTH) throw Error('Lip contours for a saved take are missing. Reload and try again.')
      payload.lip_shapes_float32_25fps = shapesToBase64(shapes)
    }
    parts.push(new Blob([JSON.stringify(payload) + '\n']))
  }
  const link = document.createElement('a')
  link.download = 'subvocal-takes-' + Date.now() + '.jsonl'
  link.href = URL.createObjectURL(new Blob(parts, { type: 'application/x-ndjson' }))
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 60000)
})

function renderBenchmarkCard(title, detailsText, labels, trials, correct, open) {
  const panel = element('details', '')
  panel.open = open
  const score = trials.length ? correct + '/' + trials.length + ' matched (' + Math.round(100 * correct / trials.length) + '%)' : 'No test takes'
  panel.append(element('summary', title + ' · ' + score))
  panel.append(element('p', detailsText))
  const missing = labels.filter(label => !trials.some(t => t.expected === label))
  if (missing.length) panel.append(element('p', 'Untested · ' + missing.join(' · ')))
  for (const trial of trials) {
    const line = element('div', '', 'item')
    const conf = typeof trial.confidence === 'number' && trial.confidence > 0 ? ` (${Math.round(trial.confidence * 100)}%)` : ''
    line.append(
      element('span', trial.expected),
      element('strong', trial.actual === trial.expected ? 'Matched' + conf : trial.actual ? 'Predicted “' + trial.actual + '”' + conf : 'Uncertain')
    )
    panel.append(line)
  }
  $('scores').append(panel)
}

async function benchmarks() {
  $('scores').replaceChildren()
  if (backend.neural.available && backend.neural.models.length) {
    try {
      const res = await fetch('/api/neural/evaluate', { redirect: 'error' })
      if (res.ok) {
        const data = await res.json()
        backend.neural.models = data.models || backend.neural.models
        neuralEvals = data.evaluations || neuralEvals
      }
    } catch {}
  }
  if (tab !== 'benchmarks') return
  $('scores').replaceChildren()
  if (!latest()) {
    $('scores').textContent = 'Train a personal model to start comparing versions.'
    return
  }
  const top = latest()
  for (const model of (backend.neural.models || []).slice().reverse()) {
    const ev = neuralEvals[String(model.version)] || { trials: [], correct: 0 }
    const detail = `${model.ids.length} training takes · ${modeNames[model.mode] || model.mode} · SubvocalNet (${(model.device || 'cpu').toUpperCase()}, ${model.epochs} epochs, loss ${model.finalLoss}) · ${model.labels.join(' · ')}`
    renderBenchmarkCard(`SubvocalNet v${model.version}`, detail, model.labels, ev.trials, ev.correct, model === top)
  }
  for (const model of state.models.slice().reverse()) {
    const { trials, correct } = evaluate(model, state.samples)
    const detail = `${model.ids.length} training takes · ${modeNames[model.mode] || modeNames.image} · Browser linear · ${model.labels.join(' · ')}`
    renderBenchmarkCard(`Model v${model.version}`, detail, model.labels, trials, correct, model === top)
  }
}

for (const button of tabs) button.onclick = () => {
  if (tab === button.dataset.tab) return
  if ((pending || camera().recording) && !confirm('Discard the unsaved take and switch tabs?')) return
  $('consent').checked = false
  if (session || (guided && button.dataset.tab === 'train') || camera().recording || ['dataset', 'benchmarks'].includes(button.dataset.tab)) stop()
  discard()
  tab = button.dataset.tab
  say('')
  render()
}

function populateAgents() {
  agentSelect.replaceChildren()
  const pill = $('gateway-pill')
  if (backend.coach.live && !backend.coach.requiresCode && backend.coach.models.length) {
    if (backend.coach.models.length > 12) {
      const groups = new Map()
      for (const id of backend.coach.models) {
        const provider = id.includes('/') ? id.split('/')[0] : 'gateway'
        if (!groups.has(provider)) groups.set(provider, [])
        groups.get(provider).push(id)
      }
      for (const [provider, ids] of groups) {
        const group = document.createElement('optgroup')
        group.label = provider
        for (const id of ids) group.append(new Option(id, id))
        agentSelect.append(group)
      }
    } else {
      for (const id of backend.coach.models) agentSelect.add(new Option(id, id))
    }
    agentSelect.add(new Option('Built-in sets (no agent)', ''))
    const saved = localStorage.getItem('subvocal:agent')
    if (saved !== null && [...agentSelect.options].some(o => o.value === saved)) {
      agentSelect.value = saved
    } else {
      agentSelect.selectedIndex = 0
    }
    pill.hidden = false
    pill.classList.remove('off')
    pill.textContent = `Gateway live · ${backend.coach.models.length} models`
  } else {
    agentSelect.add(new Option('Built-in sets (offline)', ''))
    agentSelect.value = ''
    pill.hidden = false
    pill.classList.add('off')
    pill.textContent = backend.coach.live ? 'Code mode' : 'Gateway off'
  }
  $('engine-label').textContent = backend.neural.available
    ? `Local · SubvocalNet (${(backend.neural.device || 'cpu').toUpperCase()})`
    : 'Local recordings'
}

try {
  const [loadedState, statusRes] = await Promise.all([
    openStudio(),
    fetch('/api/status', { redirect: 'error' }).then(r => r.ok ? r.json() : null).catch(() => null)
  ])
  state = loadedState
  if (statusRes) {
    backend = {
      coach: statusRes.coach || backend.coach,
      neural: { models: [], ...(statusRes.neural || {}) }
    }
  }
  populateAgents()
  if (backend.neural.available && neuralEdits.size) {
    neuralEdits.flush().then(({ remaining }) => {
      if (remaining && !stale) say(unsyncedEditsMessage(remaining))
      else if (!stale) render()
    })
  }
  for (const row of state.samples) phrases.add(row.label)
  const savedMode = latest()?.mode
  if (modes.includes(savedMode)) mode = savedMode
  else mode = state.samples.length && !state.samples.some(row => row.shapeVector) ? 'image' : 'combined'
  guide([...phrases].find(label => countsFor(label, false) < minimum || !countsFor(label, true)) ?? starters[0])
  const unfinished = lessons.findIndex(([, ...labels]) =>
    !nextPrompt(labels, countsFor).next && !trainedFor(labels))
  const upcoming = lessons.findIndex(([, ...labels]) => nextPrompt(labels, countsFor).next)
  packs.selectedIndex = unfinished >= 0 ? unfinished : Math.max(0, upcoming)
  $('consent').checked = false
  setupCamera(review, controls)
  function leave() {
    $('consent').checked = false
    stop()
    if (session) endSession()
    discard()
    $('editor').close()
  }
  addEventListener('pagehide', () => { $('coach').close(); leave() })
  document.addEventListener('visibilitychange', () => { if (document.hidden) leave() })
  if (!stale) {
    render()
    say('')
    $('workspace').hidden = false
  }
} catch (error) {
  say('Cannot open the local library. Enable site storage and reload. ' + error.message)
}
