import { timingSafeEqual } from 'node:crypto'
import { coachPrompt, parseLesson } from './web/coach-protocol.js'

async function bounded(stream, limit) {
  const chunks = []
  let bytes = 0
  for await (const chunk of stream) {
    if ((bytes += chunk.length) > limit) throw Error('Too large')
    chunks.push(chunk)
  }
  return JSON.parse(Buffer.concat(chunks).toString())
}

export function coachGateway(env) {
  const code = env.SUBVOCAL_COACH_CODE, key = env.SUBVOCAL_GATEWAY_KEY
  const port = Number(env.SUBVOCAL_GATEWAY_PORT)
  const models = [...new Set((env.SUBVOCAL_MODELS || '').split(',').map(s => s.trim()))]
  const url = URL.parse(env.SUBVOCAL_ORIGIN)
  if (!url || url.origin !== env.SUBVOCAL_ORIGIN ||
    !(url.protocol === 'https:' || (url.protocol === 'http:' && ['127.0.0.1','localhost'].includes(url.hostname))) ||
    !Number.isInteger(port) || port < 1 || port > 65535 ||
    !key || !code || key === code || !/^[!-~]{32,256}$/.test(code) ||
    models.length > 12 || !models.every(m => /^[a-z0-9._/-]{1,100}$/i.test(m))) return
  const expected = Buffer.from('Bearer ' + code)
  let active = false, calls = []
  const expires = Date.now() + 12 * 60 * 60 * 1000

  return async function handle(req, res) {
    const finish = (status, value) => {
      res.writeHead(status, {'Content-Type':'application/json', 'Cache-Control':'no-store',
        'X-Content-Type-Options':'nosniff', 'Cross-Origin-Resource-Policy':'same-origin'})
      res.end(JSON.stringify(value))
    }
    if (req.headers.host !== url.host || Date.now() >= expires) return finish(403)
    if (req.url === '/coach/models' && req.method === 'GET') return finish(200,{models})
    if (req.url !== '/coach' || req.method !== 'POST') return finish(404)
    const auth = Buffer.from(req.headers.authorization || '')
    if (req.headers.origin !== url.origin || auth.length !== expected.length ||
      !timingSafeEqual(auth, expected)) return finish(403)
    const bytes = Number(req.headers['content-length'])
    if (req.headers['content-type'] !== 'application/json' || !Number.isInteger(bytes) ||
      bytes < 1 || bytes > 8192) return finish(400)
    let model, content
    try {
      const {model: id, ...data} = await bounded(req,8192)
      if (!models.includes(id)) return finish(400)
      model = id
      content = coachPrompt(data)
    } catch { return finish(400) }
    calls = calls.filter(time => Date.now() - time < 60000)
    if (active || calls.length >= 6) return finish(429)
    calls.push(Date.now())
    active = true
    const controller = new AbortController()
    res.once('close', () => controller.abort())
    try {
      const result = await fetch('http://127.0.0.1:' + port + '/v1/chat/completions', {
        method:'POST', redirect:'error',
        signal:AbortSignal.any([controller.signal, AbortSignal.timeout(45000)]),
        headers:{'Content-Type':'application/json', Authorization:'Bearer ' + key},
        body:JSON.stringify({model, stream:false, messages:[{role:'user',content}]})
      })
      if (!result.ok) {
        await result.body?.cancel()
        return finish(502)
      }
      const reply = await bounded(result.body,32768)
      finish(200,parseLesson(reply.choices[0].message.content))
    } catch { finish(502) }
    finally { active = false }
  }
}
