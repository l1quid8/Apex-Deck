# ApexDriver: click anywhere on the screenshot

Status: plan, 2026-12-19. Builds on bf872ac26 (Asstra's window screenshots).

## Problem

The model can only act on refs from the accessibility list (plus OCR words since d4c0365a). A thumbnail
with no words, an icon, a canvas, or any control the app doesn't expose is out of reach, so every new
app needs its own fix. bf872ac26 lets the model *see* the window but it still has to answer with a ref.

## Change

The model may answer `click`, `scroll` or `type_text` with `"at":[x,y]` instead of `"ref"`: a pixel in
the screenshot it was shown (same space as `image_size` and element `frame`s). Exactly one of `ref`/`at`.
Refs stay: they are a hint that helps the model aim, and the only option when no screenshot was sent.

### Wire contract (apex-core `computer_live.rs` + Swift twin `LiveProposal.swift` + shared fixtures)

- New `Spot { Ref(String), At([u32;2]) }`. `Verb::Click { target: Spot }`, `Verb::Scroll { target: Spot, .. }`,
  `Verb::TypeText { target: Option<Spot>, .. }`. `replace_field`, `wait`, `ask`, `finish` keep refs only.
- Schema: `click` requires one of `ref`/`at`; same for `scroll`; `type_text` optional either.
- `SYSTEM_TEXT`: "When a screenshot is attached you may target a spot with `at` [x,y] in screenshot pixels
  when no listed element is the thing you need (an icon, picture, video thumbnail or anything unlisted).
  Prefer a ref when one matches. Never use `at` without a screenshot." Remove "never invent ... coordinates".
- `ADAPTER_VERSION` 6→7, `SCHEMA_VERSION` 3→4. This voids every qualification: one paid re-test.

### Screenshots: automatic, model-agnostic (replaces the Venice-only switch in bf872ac26)

- No menu switch (the person removed per-agent image switches before; image ability is decided
  automatically). Remove the `venice_screenshots` capability, menu item and `screenshots::eligible`'s
  hard-coded Venice route.
- Qualification gains a vision part: Asstra's synthetic 4x4 grid, but the model must `click` with `at`
  inside the blue cell (random cell, answer only in pixels). Pass ⇒ the qualification record stores
  `vision: true`. Text-only models still qualify and just never get screenshots or `at`.
- A step sends a screenshot iff the profile's record says `vision` and the helper says the image is safe
  (Asstra's `imageSafe`: no secure field, page tree read, fresh one-shot capture of the bound window only,
  AX coherence before/after). The consent sheet says pictures of that window, and of the other windows on the same
  display (planned tasks only), go to the model.
- Keep Asstra's `Gate` revocation idea for Stop/decide-off cancelling an in-flight image request.

### Host (`decision.rs`)

- `at` is accepted only when this view's prompt carried a screenshot and `x < w && y < h` of `image_size`;
  otherwise `model_error` (no act).
- Shelf/approval text: "Click here?" with the cursor overlay at the spot (the existing point cue gets the
  pixel). Autopilot unchanged.
- `act_json` forwards `at`. Budget, supervised gating, fence, receipts unchanged.
- A `stale` receipt for an `at` act (the pixels changed) re-observes and re-plans instead of ending the
  goal, within the existing step limit.

### Helper (`LiveHelperBackend`)

On `driver/act` with `at`, `revalidateAt(view, at)` replaces `revalidate(ref)`:
1. Bound window alive and unmoved; the view is the last observed one and had a frozen screenshot.
2. `global = windowFrame.origin + at / scale` (scale from that view's `FrozenSample`). Inside the window,
   clear of every Island exempt rect.
3. System-wide AX hit test (`AXUIElementCreateSystemWide`) at `global`: the element must belong to the
   target pid and the bound window (`belongs`). This also refuses a notification banner, PiP or any other
   app's floating window over the spot (the gap noted at 53409049).
4. Element under the spot is not protected (`Policy.protectedRole`) and not secure.
5. Pixel re-check: capture a 32x32 pt patch around `global` now and compare with the same patch of the
   view's frozen image (downsampled grayscale, mean abs diff). Over threshold ⇒ `content_changed` (stale).
6. Build a synthetic `LiveEntry` backed by that element with `recognized` = the spot, store it as
   `resolved` under pseudo-ref `@x,y`, so `deliver`'s click/scroll/typeText paths run unchanged: same
   `goingOut` last check before every press, same `prepareTyping` editable-focus check after a focusing
   click, same receipts.
7. At the press itself `beforePost` repeats the system-wide hit test (cheap, 0.1 s AX timeout).

### Not in this change

Drag, right click, double click; skipping unchanged frames, smaller images, several steps per look
(speed); the 10-minute session cap.

## Tests

- Rust + Swift decoders accept/reject the same `at` documents (shared fixture file).
- Host: `at` without a screenshot is refused; `at` outside `image_size` is refused; stale `at` re-plans.
- Qualification: vision pass stores `vision`, text-only pass doesn't; images never sent without `vision`.
- Helper: hit test owned by another pid refuses; secure element refuses; changed patch refuses; unchanged
  patch passes; Island rect refuses.
- Real window (LiveFixture): a drawn-only target with no AX element and no text is clicked by `at`.
- Paid: one Venice qualification run of the person's DeepSeek V4.1 Flash 1214 profile.

## Amendments after plan review (2026-12-19, second agent)

1. `captureRegion` rounds width/height (it truncated; `LiveGeometry` rounds and throws `bad_geometry`,
   failing ~40% of window sizes). Map `at` with `table.geometry.globalPoint(imageX:imageY:...)`, not by hand.
2. Pixel ownership is CGWindowList z-order, not the system-wide AX hit test (the full-screen cursor overlay
   is in our pid and is shown before `beforePost`; the target may be behind other windows until `deliver`
   raises it). Extend `Input.guardSelfApproval`'s front-to-back walk: after focus, the first window at the
   point (skipping our overlay) must be the bound `windowID`. Runs right before every press. The pid-rooted
   AX hit test (as in `backing`) stays for belongs/protected/secure, failing closed on timeout.
3. Refusal reasons travel to the Host. Only `content_changed` on an `at` act re-plans, at most twice per
   goal; every other refusal ends the goal as today.
4. `LiveAct` gains `at`; `revalidateAt` stores the synthetic entry in `resolved` and `deliver` uses it
   (no table lookup for `@x,y`).
5. A withheld image (secure field, sheet) falls back to a text-only step instead of ending the goal, and
   OCR words still run when the image is unsafe. `Gate` is keyed by the profile, not Venice.
6. Vision test: 1280x800 image, ~32 px target at a random spot, 3 trials, all must land inside. Runs last;
   any failure (including HTTP 4xx) records `vision: false` without failing the text qualification.
7. Pixel re-check: 8x8 grayscale downsample, generous threshold, one retry after 150 ms. The view's
   `FrozenSample` is kept on the backend and cleared in `releaseTarget`/next observe.
8. `QualRecord.vision` with `#[serde(default)]`; `resolve_profile` and the post-capture re-check read it.
9. Autopilot keeps `at` (the person asked for full access without per-action ⌘↵); mouse movement,
   double-Esc, Stop and Emergency Cutoff still stop it.
