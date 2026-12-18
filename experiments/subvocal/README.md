# Subvocal Studio

A standalone camera-only personal silent lipreading studio. Pick an agent from Deck's local Model Gateway, choose a lip-movement sensitivity (**Minor**, **Medium**, or **Full**), and click **Start training**: Studio automatically gets subtle-speech drills from your chosen agent, captures synchronized `88×88` mouth crops + `46`-point independent lip contours, and trains **SubvocalNet** (a from-scratch PyTorch MPS dual-stream CNN + BiGRU sequence model) locally on your Mac. The retired English ONNX recognizer and its runtime are not used.

## From-scratch PyTorch MPS backend (`neural/`)

When a local Python environment with `torch` and `numpy` is available (via `SUBVOCAL_PYTHON`, `./.venv/bin/python`, or `~/Library/Application Support/ApexDeckPreviews/subvocal-venv/bin/python`), `server.js` runs a persistent local stdin/stdout worker (`neural/service.py`) with zero extra network ports:

- **Architecture (`SubvocalNet-DualStream-BiGRU`):**
  - **Visual stream:** 4-layer GroupNorm+SiLU 2D CNN over `[normalized_crop, 4× frame_velocity, 3× resting_delta]` to surface subtle micro-movements and inner-lip shadow shifts.
  - **Geometric lip stream:** 46 head-normalized lip landmarks augmented with centered coordinates, `8×` resting-baseline deltas, `12×` velocity, and `12×` acceleration through a residual temporal Conv1d encoder.
  - **Sequence backbone:** 2-layer Bidirectional GRU + masked attention pooling + temperature-scaled cosine classifier head with uncertainty abstention.
- **Local storage (`SUBVOCAL_DATA_DIR`):** Raw crops, lip contours, and PyTorch checkpoints (`v1.pt`, `v2.pt`, …) stay strictly on local disk. Editing or deleting a take in **Dataset** removes any checkpoint trained on it.
- **Worker health:** Requests are answered one at a time. If the request the worker is working on passes its deadline (180 s for training, 60 s for Benchmarks, 15–30 s for saving, editing or checking a take), Studio stops that worker and starts a fresh one on the next request, so later requests never wait behind a stuck run. A request that times out while still queued just gives up without stopping the work ahead of it. While the worker is busy, `/api/status` answers from the last known state. The worker's error output is always read, keeping only the last 4 KB for error messages, so heavy Torch warnings cannot fill the pipe and freeze it.
- **Dataset edits:** Relabelling or deleting a take updates your browser library first, then the trainer, with two retries. If the trainer still can't be reached, Studio says so, keeps the change in a local queue that survives a reload, retries it on the next page load, and refuses to train until every queued change has reached the trainer. The trainer never learns from a take you relabelled or deleted.
- **Fallback:** Set `SUBVOCAL_NEURAL=0` (or run without a Python venv) to fall back to the built-in browser linear classifier for lightweight CI runs.

## Zero-friction Deck Model Gateway coaching

Configure `SUBVOCAL_ORIGIN`, `SUBVOCAL_GATEWAY_PORT` (Deck's local loopback gateway, e.g. `8787`), and `SUBVOCAL_GATEWAY_KEY_FILE` (a `0600` local token file) or `SUBVOCAL_GATEWAY_KEY`:

- Studio discovers the configured agents from Deck's `GET /v1/models` (cached for 30 seconds) and only allows calls to models in that list.
- `SUBVOCAL_MODELS` is optional. Leave it unset to allow every discovered model; set comma-separated IDs to restrict the list.
- Leave `SUBVOCAL_COACH_CODE` unset to use strict same-origin CSRF checks (`Host`, `Origin`, `Sec-Fetch-Site: same-origin`, `Content-Type: application/json`) with zero manual password prompts — simply pick an agent in **Train** and click **Start training**.
- Set `SUBVOCAL_COACH_CODE` (32–256 printable ASCII chars) when explicit bearer session codes are required.
- Only sensitive-screened text drills and aggregate evaluation observations ever reach the gateway agent. Camera frames, lip coordinates, and neural weights stay local.

## Run

Use Node 22+ and a current desktop Chrome. From this directory run

```sh
npm ci --ignore-scripts
npm run assets
npm test
npm start
```

The setup downloads and verifies the face landmark model and stages MediaPipe locally. The Studio server listens on loopback port 8811 (override with PORT). Use loopback on the same device or a private HTTPS proxy. Keep the same browser profile and exact origin, including port, for every session.

## Guided calibration

1. In **Train**, choose a prompt set. Each has two phrases. A fresh library starts with “Move the window” and “Stop right there”. The counter uses existing takes compatible with the selected input. On reload Studio opens the first incomplete set, unless a complete set still needs training. In that case select **Train model** to recover. Use the menu to return to another set.
2. Check the session permission for local automatic saving and select **Start calibration**. Allow the camera. Hold still until **Mouth now**, silently mouth the phrase once, then relax your lips. Wait for the next cue, even when the same phrase repeats. No recording controls are needed.
3. Studio saves three training takes per phrase and one separate test take. After completing the set, the camera shuts off and the training worker fits all eligible phrases. Use **Try Dictate** to test the new version. Choose another set to expand the vocabulary.
4. **Stop calibration**, switching tabs, hiding the page or losing the camera ends the session. Completed saves remain local. Resuming requires fresh consent. The camera also shuts off after 30 seconds without a completed take on a prompt.

The detector compares the opening and width of the lips over a short window and keeps up to 340 ms of pre-roll. **Minor** (the default) and **Medium** measure movement against your resting mouth; **Full** uses fixed thresholds. Before the cue it waits for rest: 650 ms on Minor, 750 ms on Medium, 850 ms on Full. A take ends after this much stillness: 560 ms on Minor, 620 ms on Medium, 700 ms on Full. Press **Space** to start and finish a take by hand when your movements are too faint to trigger it. Interrupted tracking, inadequate movement, a second face or a take exceeding six seconds resets the prompt. The cues are experimental. The detector cannot verify the words you mouthed, and unrelated movements or a long pause can produce a mislabeled or incomplete take. Review saved examples in **Dataset**.

## Practice coach

Open **Train → Practice coach**. **Foundation** rotates short commands. **Personal** extracts up to four phrases from commands you paste, one per line, or from short instructions marked `[User]:`, `User:` or `You:` in a pasted Deck excerpt. Leave out sensitive details. Studio never reads your Deck history. The input clears when the dialog closes. **Adaptive** compares the last two model versions against the same current test recordings and prioritizes confused phrases, incomplete training and uncertain matches. These are phrase-level observations. They cannot diagnose a single word, and repeatedly consulting these tests makes them practice feedback. Use fresh recordings for an independent final evaluation.

Review the set and select **Use in calibration**. Allow saving separately before starting. New phrases need three training takes and one test. A completed phrase gets one additional training take and one fresh test. Extreme underexposure and overexposure trigger a retry. Pause and resume in the same tab to keep the practice goals. Replacing the set, changing training input or reloading resets those goals. Saved recordings stay in the library. Corrected labels you explicitly save in Dictate count toward training and can appear in Adaptive.

### Ask a Deck agent

Open **Ask a Deck agent** to inspect the exact text. Copy it into a Deck chat, then paste the JSON answer into Studio and choose **Review reply**. Alternatively use **Send to agent** with a configured gateway. The selected provider may process the shared phrases and generate charges. Only Adaptive includes the local evaluation summary and observations, which can mention additional phrases. Neither path includes frames, contours, model weights, clip IDs or original chat excerpts. A reply must contain two to four distinct phrases and a short tip. Review suggestions before applying them.

**Send to agent** and **Start training** use the gateway settings in *Zero-friction Deck Model Gateway coaching* above. Without them, the copy-and-paste path still works. Do not put credentials in source, command arguments, logs or the browser.

- `SUBVOCAL_ORIGIN` is the exact browser origin without a trailing slash, such as `http://127.0.0.1:8811`. A private HTTPS proxy must preserve the original Host and Origin.
- Discovered model IDs are visible to Studio visitors. These are model calls with a coaching prompt, without a bot’s thread history.
- With `SUBVOCAL_COACH_CODE` set, the direct route closes after 12 hours or when the process stops, and the limit drops to six calls per minute.

The adapter sends one bounded text request to the loopback gateway, with no redirect, a 60-second timeout, one request in flight and at most 12 per minute per process (six with a coach code). It never sends a prompt on page load, during recording or during inference. Closing a pending request cannot undo a provider call already sent. Run `node coach-smoke.js` to exercise the UI with a mock gateway and no webcam or real model usage.

## Manual recording and evaluation

Select **Manual** to enter custom phrases, record extra takes or review each clip before saving.

1. In **Train**, enable video, face the camera in even light and wait for Ready. Select a starter phrase or add your own. Choose phrases that look different when mouthed. Unsaved custom prompts are session-only.
2. Click **Record take**, silently mouth the prompt once with a little rest on either side, then **Finish** within six seconds. Inspect the cropped playback and label before saving. Discard a poor crop.
3. Save three training takes, then one fresh test take. Studio advances to the next prompt. Repeat for a second phrase. The Training and Test controls let you add more recordings independently.
4. **Train model** creates a version from every phrase with at least three training takes. Pick **Image + lip contours**, **Image only** or **Lip contours only** above the phrase list first; the newest model's input is selected automatically next time. In **Dictate**, record a learned phrase. Accepted guesses append to editable text. Correct the label under the playback and explicitly save if you want to teach the next version. Editing the text field alone never trains the model. Retrain to include new examples.
5. **Benchmarks** reruns each version on exactly the current test takes, including misses for unknown labels and abstentions. The raw counts measure whole-phrase matches. Add independent test takes from another session and in different lighting. Replaying training clips as tests gives misleading results. Two test takes only check the workflow.
6. **Dataset** supports playback, label correction, deletion and export. Editing or deleting a training example removes every model trained on it. The newest remaining model is used. Test takes never become training examples. Editing a test label or deleting a test take changes the evaluation set for every version.

## Privacy and storage

- The default server allows only specific GET and HEAD requests. Configured coaching adds a model list and an authenticated POST for reviewed text. Camera processing, training and predictions stay local. Only the camera preview is mirrored. The app never requests audio or saves full video.
- Stop cancels active capture. Hiding the page also releases the camera and discards unsaved takes. Manual Save or a guided session with automatic saving enabled stores the label, mouth pixels and lip-contour shapes in IndexedDB, with the large pixel and shape buffers kept out of the catalog record. Model weights and the IDs used to train each version stay there too. Anyone with your browser profile can see this data.
- Browser storage can be evicted or cleared. Use **Export takes** for a private, unencrypted copy. Each JSONL line contains one example: label, test flag, tracked fps, frame count, timestamp and fields for retraining. `gray88x88_25fps` is base64, contiguous 8-bit grayscale, row-major. Takes recorded with lip tracking also include `lip_shapes_float32_25fps`: base64, little-endian float32, 92 values per 25 Hz frame, stored as 46 (x, y) pairs in head-normalized units (upper outer loop 11 points, lower outer loop 11, mouth corners 2, inner lip line 22). Derived feature vectors are omitted. The file is intended for external training. Studio does not import backups. Deleting site data does not delete downloaded files.

## Model and limits

MediaPipe Face Landmarker tracks a single face. The preview overlay follows the upper lip in green, the lower lip in blue, the inner lip line in dashed gold and the mouth corners in dotted orange, all mirrored to match the preview. Four tracked points align the 88×88 grayscale mouth crop, which is sampled on the camera clock (preview frame timestamps on fallback) at 25 Hz. Lip geometry is measured separately from imagery in a head-aligned frame: origin midway between the eyes, x across the face, y toward the chin, scaled by eye-to-chin distance, so head position, distance and tilt mostly cancel out. Each frame stores the upper and lower lip loops, mouth corners and inner lip line.

Image features pool a 10×6 central patch with per-frame contrast normalization. Contour features pool the synchronized lip shapes and their motion with the same idle trimming and 12 temporal bins. Both normalize per take. Choose **Image + lip contours** (the default for new libraries), **Image only**, or **Lip contours only** before clicking **Train model**; compare the versions on identical test takes in **Benchmarks**. Takes recorded before lip tracking have no contours, so they count only for **Image only**; an explicit contour selection never silently falls back to imagery. Models saved before lip contours existed are treated as **Image only** when rescored. A worker fits class-balanced, L2-regularized multinomial logistic regression from zero. No pretrained speech weights are used.

Takes saved before lip tracking remain usable for **Image only** training and scoring. The contour modes skip those old takes during training, and count them as misses when evaluating test takes. This is whole-phrase classification. It cannot spell new sentences or infer arbitrary words. Low-motion clips are rejected and a small gap between the top two scores yields an uncertain result. Motion and abstention thresholds are experimental. Different articulation, lighting or timing can cause misses. Unknown movements can still produce false matches. No live silent-speech accuracy is claimed.

## Reproduce the smoke test

Supply two different local, silent face clips of about 2–4 seconds. A fresh headless Chrome context substitutes canvas streams for a webcam. It deliberately replays clips with arbitrary labels for workflow verification only. It checks capture, tracked lip contour paths, discard, combined and single-input training, test separation, persistence, transcript, export of pixels and lip shapes, relabeling, deletion and network isolation. Set PREVIEW_FALLBACK=1 to exercise the preview callback path.

```sh
node smoke.js /absolute/path/a.mp4 /absolute/path/b.mp4
node guided-smoke.js /absolute/path/a.mp4 /absolute/path/b.mp4
```

The guided test plays the clips when cued and checks consent, cancellation, progress after reload, automatic advancement, test exclusion by sample ID, worker training and camera release. Use clips with clearly visible lip movements and stable faces.

The tracker uses [MediaPipe Face Landmarker](https://developers.google.com/edge/api/mediapipe/js/tasks-vision.facelandmarker). The four alignment reference points are means from [Auto-AVSR](https://github.com/mpc001/auto_avsr)'s MediaPipe 20words mean face (Imperial College London, Apache-2.0).
