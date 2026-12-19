import { train } from './model.js'

self.onmessage = ({ data }) => {
  try {
    self.postMessage({ model: train(data.samples, data.mode) })
  } catch (error) {
    self.postMessage({ error: error.message })
  }
}
