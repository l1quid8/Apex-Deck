import { train } from './model.js'

self.onmessage = ({ data }) => {
  try {
    self.postMessage({ model: train(data) })
  } catch (error) {
    self.postMessage({ error: error.message })
  }
}
