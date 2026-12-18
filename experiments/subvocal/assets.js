// Research-only assets. Keep weights outside the repository and Deck packages.
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { createHash } from 'node:crypto'

const local = path => new URL(path, import.meta.url)
await mkdir(local('dist/'), { recursive: true })
const base = 'https://huggingface.co/eschmechel/auto-avsr-lrs3-vsr-int8-onnx/resolve/9359b251b8d9b8e2d63bada99013bb92eee3b087/'
async function asset(name, sha, url = base + name) {
  const path = local('dist/' + name)
  const valid = bytes => createHash('sha256').update(bytes).digest('hex') === sha
  if (valid(await readFile(path).catch(() => ''))) return
  const response = await fetch(url)
  if (!response.ok) throw Error(name + ' download failed: ' + response.status)
  const bytes = new Uint8Array(await response.arrayBuffer())
  if (!valid(bytes)) throw Error('Digest mismatch for ' + name)
  await writeFile(path, bytes)
}
await asset('lipread_ctc.int8.onnx', 'da02d72ee472eb3d7d50f7dd309bfe81973acb4cac8bb770dd86aa97872f195b')
await asset('tokens.json', '97f0f20cfebadaf51f7cdb9e7a26835fa0fbd6a956701434e899a4f9934d979c')
await asset('face.tflite', 'b4578f35940bf5a1a655214a1cce5cab13eba73c1297cd78e1a04c2380b0152f',
  'https://storage.googleapis.com/mediapipe-models/face_detector/blaze_face_short_range/float16/1/blaze_face_short_range.tflite')
for (const file of ['ort.wasm.min.mjs', 'ort-wasm-simd-threaded.mjs', 'ort-wasm-simd-threaded.wasm']) {
  await copyFile(local('node_modules/onnxruntime-web/dist/' + file), local('dist/' + file))
}
for (const file of ['vision_bundle.mjs', 'wasm/vision_wasm_internal.js', 'wasm/vision_wasm_internal.wasm']) {
  await copyFile(local('node_modules/@mediapipe/tasks-vision/' + file), local('dist/' + file.split('/').pop()))
}
