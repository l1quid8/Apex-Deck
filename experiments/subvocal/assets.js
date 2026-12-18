// Only the face tracker is downloaded. Speech weights are trained locally.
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
await asset('face.tflite', 'b4578f35940bf5a1a655214a1cce5cab13eba73c1297cd78e1a04c2380b0152f',
  'https://storage.googleapis.com/mediapipe-models/face_detector/blaze_face_short_range/float16/1/blaze_face_short_range.tflite')
for (const file of ['vision_bundle.mjs', 'wasm/vision_wasm_internal.js', 'wasm/vision_wasm_internal.wasm']) {
  await copyFile(local('node_modules/@mediapipe/tasks-vision/' + file), local('dist/' + file.split('/').pop()))
}
