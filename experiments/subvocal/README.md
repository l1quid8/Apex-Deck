# Subvocal camera lab

A standalone English lipreading experiment for noncommercial research. This uses a pretrained visual model. It has no connection to ApexDriver, Deck permissions or agent actions.

## Run

Use Node 22+ and desktop Chrome. From this directory run

```sh
npm ci --ignore-scripts
npm run assets
npm test
npm start
```

The asset step downloads and verifies the weights and tokens, then copies runtime files into ignored `dist/`. The server listens on loopback port 8811 (override with `PORT`). Use loopback on the same device or a private HTTPS proxy. Keep this out of public previews and commercial builds.

Click **Enable camera** and allow video access. On first use the browser downloads about 230 MB. Face the camera in good light, wait for **Ready**, then select **Start phrase**. Silently mouth a short English sentence. Select **Finish** or wait six seconds. Check the editable transcript, tracked frame rate and time from Finish to text. **Stop camera** cancels pending recognition and releases the camera. Hiding the tab also stops it. **Clear** empties the field and discards the current phrase while leaving the camera on. Stop the camera and clear the field before leaving a shared device.

## Scope and limits

- The server serves an allowlist of static assets. MediaPipe and ONNX Runtime Web run in the browser. Only the preview is mirrored. No audio is requested. No media or text is sent to a service or saved by the app.
- Where supported, the lab reads video frames directly from the camera track with a three-frame buffer. Other browsers use preview callbacks. Both paths sample by source timestamp so a delayed callback does not stretch the mouth movement. The displayed rate counts tracked frames per second of wall time.
- BlazeFace finds eyes, nose and mouth. The app smooths the alignment, collects 88×88 grayscale mouth crops, samples at 25 Hz and runs greedy CTC decoding in a worker. A low capture rate, missing face or large head turn can spoil a phrase.
- When capture keeps up, the worker can re-decode a prefix for a provisional draft. Only a final result appends text. This is phrase-based inference. There is no automatic speech boundary detection, guaranteed real-time output, personalization or confidence filter. Stillness and unrelated movements may produce false words.
- To measure quality, prepare ten unseen sentences, mouth each once and compare the raw output before editing. Track substitutions, deletions and insertions divided by reference words, plus missed phrases and time after Finish. Check a few silent still-face trials separately. A muted recording of voiced speech does not measure silent articulation accuracy.

## Reproduce the smoke test

With the server running, supply a short, locally available silent face clip. The script substitutes a canvas stream for the webcam in a separate headless Chrome instance. It checks for a nonempty result, frame and camera release, clearing and same-origin GET requests. Set `EXPECTED_TEXT` to the reference transcript to require an exact match (uppercased). Without it the smoke test can pass with wrong words. Use `PREVIEW_FALLBACK=1` to exercise the preview callback path.

```sh
node smoke.js /absolute/path/to/silent.mp4
```

The initial test used GRID speaker 1, clip bbaf2n, with audio removed. The [source alignment](https://huggingface.co/datasets/wissemkarous/lipreading/blob/main/Data/data/alignments/s1/bbaf2n.align) reads “bin blue at f two now”. No fixture or model is committed.

## Attribution

- [Auto-AVSR](https://github.com/mpc001/auto_avsr), Ma et al., ICASSP 2023. The four reference points are means from the upstream MediaPipe 20words mean face (Imperial College London, Apache-2.0).
- [English int8 ONNX export and token vocabulary](https://huggingface.co/eschmechel/auto-avsr-lrs3-vsr-int8-onnx). The model card specifies **research and non-commercial use only** for the pretrained LRS3 weights.
- [MediaPipe Face Detector](https://ai.google.dev/edge/mediapipe/solutions/vision/face_detector) and [ONNX Runtime Web](https://onnxruntime.ai/).
