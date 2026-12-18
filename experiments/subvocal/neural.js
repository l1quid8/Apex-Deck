import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const SERVICE_PATH = fileURLToPath(new URL('./neural/service.py', import.meta.url))
const MAX_SAMPLE_BYTES = 18 * 1024 * 1024 // up to 150 frames * (88*88 + 92*4) base64 + JSON

function findPython(env) {
  if (env.SUBVOCAL_NEURAL === '0' || env.SUBVOCAL_NEURAL === 'off') return null
  const candidates = [
    env.SUBVOCAL_PYTHON,
    fileURLToPath(new URL('./.venv/bin/python', import.meta.url)),
    join(homedir(), 'Library/Application Support/ApexDeckPreviews/subvocal-venv/bin/python')
  ].filter(Boolean)
  return candidates.find(path => existsSync(path)) || null
}

async function readJson(stream, limit) {
  const chunks = []
  let bytes = 0
  for await (const chunk of stream) {
    if ((bytes += chunk.length) > limit) throw Error('Payload too large')
    chunks.push(chunk)
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'))
}

export function neuralBackend(env) {
  const python = findPython(env)
  if (!python) {
    return {
      available: false,
      status: async () => ({ available: false }),
      handle: null,
      close: () => {}
    }
  }

  const dataDir = env.SUBVOCAL_DATA_DIR || join(homedir(), 'Library/Application Support/dev.apexdeck.app/subvocal')
  const originUrl = env.SUBVOCAL_ORIGIN ? URL.parse(env.SUBVOCAL_ORIGIN) : null

  let child = null
  let readyPromise = null
  let reqSeq = 0
  let lastStatus = { available: false }
  const inflight = new Map()

  function failAll(reason) {
    for (const { reject, timer } of inflight.values()) {
      clearTimeout(timer)
      reject(Error(reason))
    }
    inflight.clear()
  }

  function ensureWorker() {
    if (readyPromise) return readyPromise
    readyPromise = new Promise((resolve, reject) => {
      const proc = spawn(python, ['-u', SERVICE_PATH], {
        env: { ...process.env, SUBVOCAL_DATA_DIR: dataDir, PYTORCH_ENABLE_MPS_FALLBACK: '1' },
        stdio: ['pipe', 'pipe', 'pipe']
      })
      child = proc
      const rl = createInterface({ input: proc.stdout })
      let settled = false
      const bootTimer = setTimeout(() => {
        if (!settled) {
          settled = true
          proc.kill()
          reject(Error('Neural trainer timed out during startup'))
        }
      }, 20_000)

      rl.on('line', line => {
        let msg
        try { msg = JSON.parse(line) } catch { return }
        if (msg.ready) {
          if (!settled) {
            settled = true
            clearTimeout(bootTimer)
            lastStatus = msg.status || { available: true }
            resolve(lastStatus)
          }
          return
        }
        const entry = inflight.get(msg.reqId)
        if (!entry) return
        inflight.delete(msg.reqId)
        clearTimeout(entry.timer)
        if (msg.ok) entry.resolve(msg.data)
        else entry.reject(Error(msg.error || 'Neural backend error'))
      })

      proc.on('exit', () => {
        if (child === proc) {
          child = null
          readyPromise = null
        }
        clearTimeout(bootTimer)
        if (!settled) {
          settled = true
          reject(Error('Neural trainer exited during startup'))
        }
        failAll('Neural trainer restarted')
      })

      proc.on('error', err => {
        if (!settled) {
          settled = true
          clearTimeout(bootTimer)
          reject(err)
        }
      })
    })
    return readyPromise
  }

  // Kick off warm startup in the background so MPS is ready before the first take.
  ensureWorker().catch(() => {})

  async function call(op, payload = {}, timeoutMs = 120_000) {
    await ensureWorker()
    if (!child?.stdin?.writable) throw Error('Neural worker unavailable')
    const reqId = ++reqSeq
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        inflight.delete(reqId)
        reject(Error('Neural operation timed out'))
      }, timeoutMs)
      inflight.set(reqId, { resolve, reject, timer })
      child.stdin.write(JSON.stringify({ reqId, op, payload }) + '\n')
    })
  }

  function sameOriginOk(req) {
    if (originUrl) {
      if (req.headers.host !== originUrl.host) return false
      if (req.method !== 'GET' && req.headers.origin !== originUrl.origin) return false
    } else if (req.method !== 'GET' && req.headers.origin) {
      const parsed = URL.parse(req.headers.origin)
      if (!parsed || parsed.host !== req.headers.host) return false
    }
    const fetchSite = req.headers['sec-fetch-site']
    if (fetchSite && fetchSite !== 'same-origin') return false
    return true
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
    if (!sameOriginOk(req)) return finish(403, { error: 'Forbidden' })
    try {
      if (req.url === '/api/neural/status' && req.method === 'GET') {
        return finish(200, await call('status', {}, 10_000))
      }
      if (req.url === '/api/neural/evaluate' && req.method === 'GET') {
        return finish(200, await call('evaluate_all', {}, 60_000))
      }
      if (req.method !== 'POST') return finish(404, { error: 'Not found' })
      if (req.headers['content-type'] !== 'application/json') return finish(400, { error: 'Expected JSON' })

      if (req.url === '/api/neural/samples') {
        const body = await readJson(req, MAX_SAMPLE_BYTES)
        return finish(200, await call('save_sample', body, 30_000))
      }
      if (req.url === '/api/neural/samples/update') {
        const body = await readJson(req, 8192)
        return finish(200, await call('update_sample', body, 15_000))
      }
      if (req.url === '/api/neural/train') {
        const body = await readJson(req, 4096)
        return finish(200, await call('train', body, 180_000))
      }
      if (req.url === '/api/neural/predict') {
        const body = await readJson(req, MAX_SAMPLE_BYTES)
        return finish(200, await call('predict', body, 30_000))
      }
      return finish(404, { error: 'Not found' })
    } catch (error) {
      return finish(400, { error: error.message || 'Neural request failed' })
    }
  }

  return {
    available: true,
    status: async () => {
      try {
        lastStatus = await call('status', {}, 10_000)
        return lastStatus
      } catch {
        return { available: false }
      }
    },
    handle,
    call,
    close: () => {
      failAll('Server shutting down')
      child?.kill()
      child = null
      readyPromise = null
    }
  }
}
