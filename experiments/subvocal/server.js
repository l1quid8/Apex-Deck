import { coachGateway } from './gateway.js'
import { neuralBackend } from './neural.js'
import { createServer } from 'node:http'
import { createReadStream, statSync } from 'node:fs'
import { extname } from 'node:path'

const types = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript',
  '.mjs': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json' }
const routes = new Map()
const coach = coachGateway(process.env)
const neural = neuralBackend(process.env)

for (const name of ['index.html', 'app.js', 'style.css', 'worker.js', 'core.js', 'model.js', 'camera.js', 'calibration.js', 'store.js', 'landmarks.js',
  'coach.js', 'coach-protocol.js', 'coach-report.js', 'curriculum.js', 'coach.css', 'quality.js', 'practice.js', 'neural-edits.js']) {
  routes.set(name === 'index.html' ? '/' : '/' + name, 'web/' + name)
}
for (const name of ['face_landmarker.task', 'vision_bundle.mjs', 'vision_wasm_internal.js', 'vision_wasm_internal.wasm']) {
  routes.set('/' + name, 'dist/' + name)
}
for (const path of routes.values()) statSync(new URL(path, import.meta.url))

const server = createServer((req, res) => {
  if (req.url === '/api/status' && req.method === 'GET') {
    if (coach?.host && req.headers.host !== coach.host) {
      res.writeHead(403).end()
      return
    }
    Promise.all([
      coach ? coach.meta() : Promise.resolve({ live: false, requiresCode: false, models: [] }),
      neural.status()
    ]).then(([coachStatus, neuralStatus]) => {
      res.writeHead(200, {
        'Content-Type': 'application/json',
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
        'Cross-Origin-Resource-Policy': 'same-origin'
      })
      res.end(JSON.stringify({ coach: coachStatus, neural: neuralStatus }))
    }).catch(() => res.destroy())
    return
  }
  if (coach && (req.url === '/coach' || req.url === '/coach/models')) {
    coach(req, res).catch(() => res.destroy())
    return
  }
  if (neural.handle && req.url?.startsWith('/api/neural/')) {
    neural.handle(req, res).catch(() => res.destroy())
    return
  }
  const file = routes.get(req.url)
  if (!file || !['GET', 'HEAD'].includes(req.method)) return res.writeHead(404).end()
  res.writeHead(200, {
    'Content-Type': types[extname(file)] || 'application/octet-stream',
    'Cache-Control': file.startsWith('dist/') ? 'private, max-age=86400' : 'no-store',
    'Cross-Origin-Opener-Policy': 'same-origin',
    'Cross-Origin-Embedder-Policy': 'require-corp',
    'Permissions-Policy': 'camera=(self), microphone=()',
    'Content-Security-Policy': "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'",
    'X-Content-Type-Options': 'nosniff'
  })
  if (req.method === 'HEAD') return res.end()
  const stream = createReadStream(new URL(file, import.meta.url))
  res.on('close', () => stream.destroy())
  stream.on('error', () => res.destroy()).pipe(res)
})

const shutdown = () => {
  neural.close()
  server.close(() => process.exit(0))
}
process.on('SIGTERM', shutdown)
process.on('SIGINT', shutdown)

server.listen(Number(process.env.PORT || 8811), '127.0.0.1')
