// Only the face landmark model is downloaded. Speech weights are trained locally.
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { createHash } from 'node:crypto'

const local = path => new URL(path, import.meta.url)
await mkdir(local('dist/'), { recursive: true })
async function asset(name, sha, url) {
  const path = local('dist/' + name)
  const valid = bytes => createHash('sha256').update(bytes).digest('hex') === sha
  if (valid(await readFile(path).catch(() => ''))) return
  const response = await fetch(url)
  if (!response.ok) throw Error(name + ' download failed: ' + response.status)
  const bytes = new Uint8Array(await response.arrayBuffer())
  if (!valid(bytes)) throw Error('Digest mismatch for ' + name)
  await writeFile(path, bytes)
}
await asset('face_landmarker.task', '64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff',
  'https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task')
for (const file of ['vision_bundle.mjs', 'wasm/vision_wasm_internal.js', 'wasm/vision_wasm_internal.wasm']) {
  await copyFile(local('node_modules/@mediapipe/tasks-vision/' + file), local('dist/' + file.split('/').pop()))
}
