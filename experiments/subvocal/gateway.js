import { timingSafeEqual } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { coachPrompt, parseLesson } from './web/coach-protocol.js'

const MODEL_RE = /^[a-z0-9._:/-]{1,120}$/i

async function bounded(stream, limit) {
  const chunks = []
  let bytes = 0
  for await (const chunk of stream) {
    if ((bytes += chunk.length) > limit) throw Error('Too large')
    chunks.push(chunk)
  }
  return JSON.parse(Buffer.concat(chunks).toString())
}

function readKey(env) {
  if (env.SUBVOCAL_GATEWAY_KEY) return env.SUBVOCAL_GATEWAY_KEY.trim()
  if (env.SUBVOCAL_GATEWAY_KEY_FILE) {
    try { return readFileSync(env.SUBVOCAL_GATEWAY_KEY_FILE, 'utf8').trim() }
    catch { return '' }
  }
  return ''
}

export function coachGateway(env) {
  const key = readKey(env)
  const port = Number(env.SUBVOCAL_GATEWAY_PORT)
  const url = URL.parse(env.SUBVOCAL_ORIGIN)
  if (!url || url.origin !== env.SUBVOCAL_ORIGIN ||
    !(url.protocol === 'https:' || (url.protocol === 'http:' && ['127.0.0.1','localhost'].includes(url.hostname))) ||
    !Number.isInteger(port) || port < 1 || port > 65535 || !key) return

  // When SUBVOCAL_COACH_CODE is configured, enforce explicit bearer session
  // auth (used by strict tests or shared machines). When omitted, rely on
  // strict same-origin CSRF checks so the user picks a gateway agent and
  // trains with zero manual password friction.
  const hasCode = Object.hasOwn(env, 'SUBVOCAL_COACH_CODE') && env.SUBVOCAL_COACH_CODE !== undefined && env.SUBVOCAL_COACH_CODE !== ''
  const code = hasCode ? env.SUBVOCAL_COACH_CODE : null
  if (hasCode && (key === code || !/^[!-~]{32,256}$/.test(code))) return

  const rawModels = (env.SUBVOCAL_MODELS || '').trim()
  const dynamicModels = !rawModels || rawModels === '*'
  const staticModels = dynamicModels ? [] : [...new Set(rawModels.split(',').map(s => s.trim()).filter(Boolean))]
  if (!dynamicModels && (staticModels.length === 0 || staticModels.length > 32 || !staticModels.every(m => MODEL_RE.test(m)))) return

  const expected = code ? Buffer.from('Bearer ' + code) : null
  const limitPerMinute = code ? 6 : 12
  const expires = code ? Date.now() + 12 * 60 * 60 * 1000 : Infinity
  let active = false, calls = []
  let cachedModels = null, cachedAt = 0

  async function resolveModels(signal) {
    if (!dynamicModels) return staticModels
    if (cachedModels && Date.now() - cachedAt < 30_000) return cachedModels
    const res = await fetch('http://127.0.0.1:' + port + '/v1/models', {
      method: 'GET',
      redirect: 'error',
      signal: AbortSignal.any([...(signal ? [signal] : []), AbortSignal.timeout(8000)]),
      headers: { Authorization: 'Bearer ' + key }
    })
    if (!res.ok) {
      await res.body?.cancel()
      throw Error('Gateway models unavailable')
    }
    const payload = await bounded(res.body, 2 * 1024 * 1024)
    const ids = [...new Set((payload?.data || [])
      .map(entry => typeof entry?.id === 'string' ? entry.id.trim() : '')
      .filter(id => MODEL_RE.test(id)))].slice(0, 2048)
    cachedModels = ids
    cachedAt = Date.now()
    return ids
  }

  async function handle(req, res) {
    const finish = (status, value) => {
      res.writeHead(status, {
        'Content-Type': 'application/json',
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
        'Cross-Origin-Resource-Policy': 'same-origin'
      })
      res.end(JSON.stringify(value))
    }
    if (req.headers.host !== url.host || Date.now() >= expires) return finish(403)
    if (req.url === '/coach/models' && req.method === 'GET') {
      try {
        const models = await resolveModels()
        return finish(200, { models })
      } catch {
        return finish(502, { models: [], error: 'Deck model gateway unreachable' })
      }
    }
    if (req.url !== '/coach' || req.method !== 'POST') return finish(404)
    if (req.headers.origin !== url.origin) return finish(403)
    const fetchSite = req.headers['sec-fetch-site']
    if (fetchSite && fetchSite !== 'same-origin') return finish(403)
    if (expected) {
      const auth = Buffer.from(req.headers.authorization || '')
      if (auth.length !== expected.length || !timingSafeEqual(auth, expected)) return finish(403)
    }
    const bytes = Number(req.headers['content-length'])
    if (req.headers['content-type'] !== 'application/json' || !Number.isInteger(bytes) ||
      bytes < 1 || bytes > 8192) return finish(400)
    let model, content
    try {
      const allowed = await resolveModels()
      const { model: id, ...data } = await bounded(req, 8192)
      if (!allowed.includes(id)) return finish(400)
      model = id
      content = coachPrompt(data)
    } catch { return finish(400) }
    calls = calls.filter(time => Date.now() - time < 60000)
    if (active || calls.length >= limitPerMinute) return finish(429)
    calls.push(Date.now())
    active = true
    const controller = new AbortController()
    res.once('close', () => controller.abort())
    try {
      const result = await fetch('http://127.0.0.1:' + port + '/v1/chat/completions', {
        method: 'POST', redirect: 'error',
        signal: AbortSignal.any([controller.signal, AbortSignal.timeout(60000)]),
        headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + key },
        body: JSON.stringify({ model, stream: false, messages: [{ role: 'user', content }] })
      })
      if (!result.ok) {
        await result.body?.cancel()
        return finish(502)
      }
      const reply = await bounded(result.body, 65536)
      const text = reply?.choices?.[0]?.message?.content
      finish(200, parseLesson(text))
    } catch { finish(502) }
    finally { active = false }
  }

  handle.meta = async () => {
    try {
      const models = await resolveModels()
      return { live: true, requiresCode: !!expected, models }
    } catch {
      return { live: false, requiresCode: !!expected, models: [], error: 'Deck model gateway unreachable' }
    }
  }
  handle.origin = url.origin
  handle.host = url.host
  return handle
}
