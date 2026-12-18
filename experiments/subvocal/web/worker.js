import * as ort from './ort.wasm.min.mjs'
import { decode } from './core.js'

async function load() {
  ort.env.wasm.numThreads = self.crossOriginIsolated ? Math.min(4, navigator.hardwareConcurrency || 2) : 1
  ort.env.wasm.wasmPaths = new URL('.', self.location.href).href
  const tokens = await (await fetch('/tokens.json')).json()
  const session = await ort.InferenceSession.create('/lipread_ctc.int8.onnx', { executionProviders: ['wasm'] })
  self.onmessage = async ({ data: { pixels, final, id } }) => {
    try {
      const input = Float32Array.from(pixels, value => (value/255 - .421)/.165)
      const video = new ort.Tensor('float32', input, [1,1,pixels.length/(88*88),88,88])
      const result = await session.run({ video })
      const text = decode(result.log_probs.data, tokens)
      result.log_probs.dispose()
      video.dispose()
      self.postMessage({ id, final, text })
    } catch {
      self.postMessage({ error: 'Recognition failed. Restart the camera or try a shorter phrase.' })
    }
  }
  self.postMessage({ ready: true })
}
load().catch(() => self.postMessage({ error: 'The English model could not load. Try Chrome on a desktop with enough free memory.' }))
