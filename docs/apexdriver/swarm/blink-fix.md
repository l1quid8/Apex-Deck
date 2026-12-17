# blink-fix: per-pixel range over recent stream frames (ApexDriver Live only)

Branch `swarm/p24-blink`, based on `swarm/p24-int-helper`.

## Problem
On the 40-trial `b03_blink` bench, a click that changes nothing beside a patch flipping light/dark every
100 ms (about 3 % of the window) was reported "changed" in 7 of 20 no-change trials (Phase 0: 11 of 19).
`ActionCheck.run` built its `ambient` mask from two one-shot thumbnails 0.12 s apart. When both landed in
the same blink phase nothing was masked, and `Persistence` could not help because a blink keeps hitting.

## What changed (all under `computer-helper/spike/`)
- `SpikeCore/ChangeEnvelope.swift` (new, pure): `ChangeEvidence.Envelope` folds same-size greyscale
  thumbnails with capture time. Per-pixel min/max over frames within 1.5 s of the reference time, plus the
  newest frame however old (a static window may hold one old frame; it is still current). A size change
  resets it; frames older than the newest are ignored; at most 16 frames kept.
  - `differs(_:)`: a pixel moved only if more than 12 below its own min or above its own max; changed when
    moved pixels exceed 0.3 % of all pixels. A size mismatch is a change, as in `pixelsDiffer`.
  - `movingShare`: share of pixels whose max - min > 12. Above `Envelope.maxMovingShare` (20 %) the check
    answers "couldn't check".
- `SpikeCore/ThumbnailGrid.swift` (new): the one grid (96 wide, height from aspect clamped 8...192) and
  the one greyscale draw. `WindowScreenshot.thumbnail` and `LiveCapture` both use it.
- `SpikeCore/ActionCheck.swift`: `run` gains `envelope: (() -> Envelope?)? = nil` and
  `streamAfter: ((Double) -> Frame?)? = nil`. With a usable envelope (one frame or more, same pixel count as
  the baseline thumbnail), the envelope range replaces `before.pixels` + `ambientMask` and the
  `wait(0.12)` probe is skipped. `Persistence` is unchanged. A too-busy range sets both views' pixels to nil,
  so `changed` is nil (`change_not_checked`) unless accessibility changed. With `envelope` nil, or unusable,
  nothing runs differently (the existing tests pass unmodified).
- After-samples (when `streamAfter` is given): the newest stream frame captured after the instant just
  before `act()` ran. A frame not newer than that stamp is never used. No new frame inside the existing 1 s
  budget means the window did not repaint, which is `no_visible_change`. Each poll judges the newest frame,
  the window's current look (a lone repaint is not lost). With no `streamAfter`, one-shot after-samples are
  judged against the envelope.
- `SpikeApp/LiveCapture.swift` (Live only): on each `.complete` frame the CVPixelBuffer is scaled on the
  Core Image side to the 96-wide grid (Lanczos, GPU-side, only a tiny image is read back), turned to
  greyscale by `ThumbnailGrid.greyscale`, then folded into the envelope under the lock. The scaling happens
  before the lock is taken; the lock only guards the bookkeeping. No full frame is retained for this, nothing
  goes to disk or logs, no queue. Stopped/failed streams clear the envelope. New: `envelopeSnapshot()` (O(1)
  value copy, nil unless the stream is live/idle and has a frame) and `latestFrame(after:)`.
- `SpikeApp/LiveHelperBackend.deliver`: passes both from the bound `LiveCapture` when capture started;
  otherwise nil, so it falls back to one-shot behaviour. `Server.checked` (UCU MCP path) is untouched.

## Tests
New file `Tests/SpikeCoreTests/ChangeEnvelopeTests.swift` (23 tests; seeded SplitMix64):
- 100 ms flip over 3 % of a 96x64 thumbnail, 1,000 random phases, 10 fps frames with +/-20 ms jitter for
  1.5 s, 5 after-frames each at random phases: 0 "changed" of 5,000.
- 530 ms caret (1x6 px, and a taller 1x25 px region that alone exceeds the 0.3 % limit), 1,000 phases each: 0.
- 1 s clock tick (4x4 digit region), 1,000 offsets: 0.
- Real 1 % change outside the blink: changed. Change inside the blink region to a grey outside both
  blink values (above and below): changed. A blink value it already had: not changed.
- Static window with one frame 10 s old: usable, no false change, real change changed.
- movingShare 25 % too busy, 10 % fine. Size change resets. Bounded to 16 frames.
- `ActionCheck.run` with injected envelope: blinking stream and blinking one-shot after-samples never
  "changed" (300 phases each), no 0.12 s probe; real change caught; no new frame is no change; stale frame
  ignored; busy window nil; accessibility change still wins; nil or mismatched envelope behaves as before.

Results (`cd computer-helper/spike && swift build && swift test`, debug):
- SpikeCoreTests: 272 tests, 0 failures (249 existing + 23 new, existing ones unmodified).
- SpikeAppTests: 127 tests, 0 failures, 7 skipped (those 7 are existing skips).
- With `-Xswiftc -DAPEXDRIVER_PREVIEW` (`--scratch-path` separate): `swift build` OK (LiveCapture,
  LiveHelperBackend compile), SpikeAppTests 191 tests, 0 failures, 7 skipped.
- No pre-existing failure was hit, so none needed proving on `swarm/p24-int-helper`.

## Unverified
- No real window has run this. No real SCStream frames were folded; the Core Image scaling path, its
  timing in the capture callback and the memory behaviour are compile-checked only.
- Stream pixels come from Core Image Lanczos then CGContext greyscale; one-shot pixels come from SCK's own
  scale then the same greyscale. Same grid, but not proven byte-equal. This is fine for the envelope (all
  its samples are stream-vs-stream) but would matter if the two sources were ever mixed.
- Frame time is receipt time (`systemUptime`), not the sample's presentation timestamp. A frame captured
  just before the input but delivered after it can pass as an after-sample; it shows the old window, which
  only reads as "unchanged".
- The 1 s "no new frame" rule assumes SCStream delivers a complete frame for every repaint at up to 10 fps.
- The bench number (7 of 20) was not re-measured. The b03_blink bench needs a real window.
- Known limits: a changing region over 0.3 % of the window that shows a value outside its recent range
  reads "changed" (such as a clock bigger than a few digits); a real change to a grey between a blinking
  region's two values is missed; frames from before a `prepare` step (such as focusing a field) are in the
  range.
- The UCU MCP path is deliberately unchanged and still reads about 35 % false "changed" on the blink bench.
