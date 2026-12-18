import { curriculum } from './curriculum.js'
import { coachReport } from './coach-report.js'
import { coachPrompt, parseLesson } from './coach-protocol.js'

const $ = id => document.getElementById('coach-' + id)
const panel = document.getElementById('coach')
const modes = [...$('modes').querySelectorAll('button')]
const hints = {
  foundation:'Practice closing, rounding and opening your lips with short commands.',
  personal:'Use your own wording. Studio picks up to four commands and prioritizes repeats.',
  adaptive:'Practice confused pairs, uncertain matches and phrases that need more examples.'
}

function list(node, values) {
  node.replaceChildren(...values.map(text => {
    const item = document.createElement('li')
    item.textContent = text
    return item
  }))
}

export function setupCoach(apply) {
  let report, labels, mode, lesson, payload, request, fromAgent, round = 0

  function cancel() {
    request?.abort()
    request = null
    $('code').value = ''
    $('send').disabled = !payload
  }

  function suggest(agent) {
    cancel()
    $('reply').value = $('error').textContent = $('feedback').textContent = ''
    const personal = $('source').value
    const tagged = /^\s*(?:\[[^\]\n]+\]|[^\n:]{1,40}):/m.test(personal)
    const phrases = mode === 'personal' ? tagged ? [] : personal.split(/\r?\n/) : labels
    lesson = agent?.phrases ?? curriculum({mode, personal, phrases, focus:report.focus, round})
    fromAgent = !!agent
    $('origin').textContent = agent ? 'Agent suggestions' : 'Local suggestions'
    $('next').hidden = !agent && mode !== 'foundation'
    $('next').textContent = agent ? 'Use local set' : 'Another set'
    list($('phrases'), lesson)
    $('tip').textContent = agent?.tip || (lesson.length >= 2
      ? 'New phrases need three training takes and one test. Completed phrases get one extra training take and a fresh test.'
      : mode === 'personal' ? 'Add at least two short, distinct commands.' : 'Save takes for two phrases first, or try Foundation.')
    $('use').disabled = lesson.length < 2
    payload = null
    $('prompt').value = ''
    if (lesson.length >= 2) {
      const data = {mode, phrases:lesson, observations:mode === 'adaptive'
        ? [report.summary.slice(0,300), ...report.observations] : []}
      try {
        $('prompt').value = coachPrompt(data)
        payload = data
      } catch { $('feedback').textContent = 'Keep this set local. It may contain private details or unsupported text.' }
    }
    $('send').disabled = $('copy').disabled = !payload
    if (agent) {
      $('deck').open = false
      $('use').focus()
    }
  }

  function select(value) {
    mode = value
    for (const button of modes) button.setAttribute('aria-pressed', String(button.dataset.focus === mode))
    $('personal').hidden = mode !== 'personal'
    $('hint').textContent = hints[mode]
    suggest()
  }

  for (const button of modes) button.onclick = () => select(button.dataset.focus)
  $('source').oninput = () => suggest()
  $('next').onclick = () => {
    if (mode === 'foundation' && !fromAgent) round++
    suggest()
  }
  $('close').onclick = () => panel.close()
  $('use').onclick = () => {
    if (lesson.length < 2 || !panel.open) return
    apply(lesson)
    panel.close()
  }
  panel.onclose = () => {
    cancel()
    report = labels = payload = lesson = null
    $('reply').value = $('source').value = $('prompt').value = ''
    $('score').textContent = $('tip').textContent = ''
    $('phrases').replaceChildren()
    $('insights').replaceChildren()
    $('deck').open = false
  }
  let requiresCode = true
  $('deck').ontoggle = async () => {
    if (!$('deck').open) return cancel()
    $('direct').hidden = true
    try {
      const [modelsRes, statusRes] = await Promise.all([
        fetch('/coach/models', {redirect:'error'}),
        fetch('/api/status', {redirect:'error'}).catch(() => null)
      ])
      if (!modelsRes.ok) throw Error()
      const {models} = await modelsRes.json()
      const status = statusRes?.ok ? await statusRes.json() : null
      requiresCode = status?.coach ? !!status.coach.requiresCode : true
      $('code-wrap').hidden = !requiresCode
      $('model').replaceChildren(...models.map(id => new Option(id)))
      $('direct').hidden = false
      $('connect').textContent = requiresCode
        ? 'Enter the Studio code for this session. Never enter a Deck API key.'
        : 'Connected to Deck Model Gateway locally. Click Send to agent.'
    } catch {
      $('connect').textContent = 'Direct connection is off. Copy the message to a Deck chat and paste the reply below.'
    }
  }
  $('copy').onclick = async () => {
    $('prompt').select()
    try {
      await navigator.clipboard.writeText($('prompt').value)
      $('error').textContent = 'Copied. Paste the message into your Deck chat.'
    } catch { $('error').textContent = 'Copy the selected message with your keyboard.' }
  }
  $('review').onclick = () => {
    try { suggest(parseLesson($('reply').value)) }
    catch (error) { $('error').textContent = error.message }
  }
  $('send').onclick = async () => {
    if (!payload || request || !panel.open) return
    const code = $('code').value
    if (requiresCode && !code) {
      $('error').textContent = 'Enter your Studio access code first.'
      return
    }
    const current = request = new AbortController()
    $('code').value = ''
    $('send').disabled = true
    $('error').textContent = 'Waiting for a practice set…'
    try {
      const headers = {'Content-Type':'application/json'}
      if (requiresCode) headers.Authorization = 'Bearer ' + code
      const response = await fetch('/coach', {method:'POST', redirect:'error', signal:current.signal,
        headers, body:JSON.stringify({model:$('model').value,...payload})})
      if (!response.ok) throw Error()
      const result = parseLesson(await response.text())
      if (request === current && panel.open) suggest(result)
    } catch {
      if (request === current) $('error').textContent = requiresCode
        ? 'No lesson received. Check the code or use a Deck chat instead.'
        : 'No lesson received from the gateway agent. Try another model or use local suggestions.'
    } finally {
      if (request === current) cancel()
    }
  }

  return (state, input) => {
    report = coachReport(state, input)
    labels = [...new Set(state.samples.map(row => row.label))]
    $('score').textContent = report.summary
    list($('insights'), report.observations)
    select(report.focus.length && labels.length >= 2 ? 'adaptive' : 'foundation')
    panel.showModal()
  }
}
