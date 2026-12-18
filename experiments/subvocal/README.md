# Subvocal Studio

A standalone camera-only personal phrase recognition experiment. Train a small model from scratch in a browser. The English ONNX recognizer and its runtime are retired. There is no connection to Deck, ApexDriver or any agent actions.

## Run

Use Node 22+ and a current desktop Chrome. From this directory run

```sh
npm ci --ignore-scripts
npm run assets
npm test
npm start
```

The setup downloads and verifies the face detector and stages MediaPipe locally. The static server listens on loopback port 8811 (override with PORT). Use loopback on the same device or a private HTTPS proxy. Keep the same browser profile and exact origin, including port, for every session.

## First session

1. In **Train**, enable video, face the camera in even light and wait for Ready. Select a starter phrase or add your own. Choose phrases that look different when mouthed. Unsaved custom prompts are session-only.
2. Click **Record take**, silently mouth the prompt once with a little rest on either side, then **Finish** within six seconds. Inspect the cropped playback and label before saving. Discard a poor crop.
3. Save three training takes, then one fresh test take. Studio advances to the next prompt. Repeat for a second phrase. The Training and Test controls let you add more recordings independently.
4. **Train model** creates a version from every phrase with at least three training takes. In **Dictate**, record a learned phrase. Accepted guesses append to editable text. Correct the label under the playback and explicitly save if you want to teach the next version. Editing the text field alone never trains the model. Retrain to include new examples.
5. **Benchmarks** reruns each version on exactly the current test takes, including misses for unknown labels and abstentions. The raw counts measure whole-phrase matches. Add independent test takes from another session and in different lighting. Replaying training clips as tests gives misleading results. Two test takes only check the workflow.
6. **Dataset** supports playback, label correction, deletion and export. Editing or deleting a training example removes every model trained on it. The newest remaining model is used. Test takes never become training examples. Editing a test label or deleting a test take changes the evaluation set for every version.

## Privacy and storage

- The server allows only specific GET and HEAD requests. All processing runs locally. Only the camera preview is mirrored. The app never requests audio, saves full video, uploads data or asks an external service for predictions.
- Stop cancels active capture. Hiding the page also releases the camera and discards unsaved takes. Save explicitly stores the label, mouth pixels, features, split and recording metadata in IndexedDB. Model weights and the IDs used to train each version stay there too. Anyone with your browser profile can see this data.
- Browser storage can be evicted or cleared. Use **Export takes** for a private, unencrypted copy. Each JSONL line contains one example, including label, test flag, tracked fps, frame count, timestamp and gray88x88_25fps (base64, contiguous 8-bit grayscale, row-major). The file is intended for external training. Studio does not import backups. Deleting site data does not delete downloaded files.

## Model and limits

BlazeFace tracks a single face. Camera-track timestamps (preview frame timestamps on fallback) drive sampling of aligned 88×88 grayscale mouth crops at 25 Hz. The classifier uses a pooled 10×6 central patch, per-frame contrast normalization, idle trimming, 12 temporal bins and motion relative to the take mean. Each vector is normalized independently. A worker fits class-balanced, L2-regularized multinomial logistic regression from zero. No pretrained speech weights are used.

This is whole-phrase classification. It cannot spell new sentences or infer arbitrary words. Low-motion clips are rejected and a small gap between the top two scores yields an uncertain result. These thresholds are experimental. Different articulation, lighting or timing can cause misses. Unknown movements can still produce false matches. No live silent-speech accuracy is claimed.

## Reproduce the smoke test

Supply two different local, silent face clips of about 2–4 seconds. A fresh headless Chrome context substitutes canvas streams for a webcam. It deliberately replays clips with arbitrary labels for workflow verification only. It checks capture, discard, training, test separation, persistence, transcript, export, relabeling, deletion and network isolation. Set PREVIEW_FALLBACK=1 to exercise the preview callback path.

```sh
node smoke.js /absolute/path/a.mp4 /absolute/path/b.mp4
```

The tracker uses [MediaPipe Face Detector](https://ai.google.dev/edge/mediapipe/solutions/vision/face_detector). The four alignment reference points are means from [Auto-AVSR](https://github.com/mpc001/auto_avsr)'s MediaPipe 20words mean face (Imperial College London, Apache-2.0).
