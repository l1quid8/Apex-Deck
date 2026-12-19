# ApexDriver: every visible word is a target (2026-12-18, revised after review, built)

## Problem

ApexDriver can only act on what macOS accessibility lists for one window. When an app or page draws
text that the list leaves out (custom-drawn apps, canvas, games, video overlays, a web widget, an
Electron app whose page tree is off), the model has nothing to pick and says it can't find it. Each
such case has been fixed one app at a time. Owner, 2026-12-18: "I don't want to be forced to fix bugs
for every different site/app/program/system setting. We need something that works unified."

Fixed separately in the same PR (not part of this plan): the wrong window (full-screen Brave strips
gave 0 elements), Apex Deck refused as a target, Electron/Chromium page trees never switched on in the
Driver path, and (Host) "search for X" giving the model no value to type.

## Goal

Any readable text in the bound window becomes a clickable element for every model, including the
text-only Flash profile. The wire contract, the model prompt, `ADAPTER_VERSION` and `SCHEMA_VERSION`
stay the same, so no paid re-qualification is needed. Nothing new leaves the Mac: text items carry
on-screen text, as AX labels already do. The frame itself is never sent (`ALLOW_IMAGE = false`).
The activity log records counts and timings only, never recognized text.

## Design (Swift helper only)

### Observe

1. **Frame.** When capture is running (Screen Recording granted), `observe` freezes one frame every
   step, not only for `ax+image`, and runs the existing coherence check (AX read, frame, AX re-read).
   Recognized text is added only when that check passes. Otherwise the observation is exactly
   today's AX-only one: an incoherent frame never withholds the AX elements in `ax` mode.
2. **Recognize.** `LiveTextRecognizer` (SpikeApp): Vision `VNRecognizeTextRequest`, `.accurate`,
   `usesLanguageCorrection = false`, automatic language detection, candidates with confidence ≥ 0.5.
   Budget 700 ms; on timeout or error, no text items. Vision's first call in a process loads its
   models (once measured at over 10 s), so each session warms it up off its own queue. Measured on a
   fixture: about 70–80 ms for a whole 1920×1080 or 3840×2160 frame, about 25 ms for one line.
   Practice builds keep their exact accessibility projection (no text items).
3. **Map (pure, SpikeCore).** Vision boxes (normalized, origin bottom-left) become global top-left
   points through the frozen sample's own window frame.
4. **Filter (pure, SpikeCore `LiveTextMerge`), before anything is published.** Drop a line when:
   - its box is not inside the window frame;
   - its box intersects an Island rect (`exempt`, passed to `observe` now, as it is to `revalidate`);
   - its box intersects any secure text field's frame (any overlap, not only the centre);
   - an AX node already in the projection covers it: the node's frame contains the line's centre and
     the node's cleaned label or value contains the line text, or the reverse (case- and
     whitespace-insensitive);
   - it has fewer than 2 characters or no letter or digit.
   At most 120 lines, in reading order. AX nodes keep priority: text items only fill what is left of
   `maxElements` (400).
5. **Back each line with a real element in the bound window.** `AXUIElementCopyElementAtPosition` on
   the bound app at the line's centre. Dropped when there is no element, its role is protected or
   secure, its frame does not contain the centre, or walking `AXParent` (at most 32 levels) does not
   reach the bound window itself (`CFEqual` with the target's `AXWindow`). One shared budget for all
   lines (300 ms); lines past it are dropped.
6. **Projection.** Each surviving line is a `LiveNode` with role `AXStaticText`, label = the text,
   value `nil`, enabled, frame = the line's box, and actions `["AXPress"]`, so the builder emits
   `press` through its normal mapping. The node carries private metadata (`LiveRecognized`: point =
   the line's centre, box, normalized text, plus the backing element's role, frame and signature).
   The builder writes the wire element from the visible fields and the `LiveEntry` from the backing
   element's own role, frame and signature, with `recognized` attached. Nothing private reaches the
   wire, and recognized nodes are never part of the coherence comparison (they are merged after it).

### Act

7. **Revalidate** (`LiveVerifier.revalidateRecognized`, pure): same backing handle, role, enabled
   state and signature; backing frame unchanged; the point inside the window and inside the backing
   frame; the box and the point clear of every Island rect. Resolves to the recognized point, not the
   backing element's centre. Then, in `LiveHelperBackend.revalidate`:
   - the existing hit-test at that point (the backing element or a descendant must be under it);
   - **text re-check**: a fresh frame from the stream (newer than the revalidate call, waiting at most
     150 ms), cropped to the line's box plus a small margin, recognized again; the normalized text
     must equal the observed text, else `content_changed`. A scroll that swaps the title under an
     unchanged container is refused here. No fresh frame: `capture_unavailable`.
8. **Click and scroll** use the resolved point, as today.
9. **Typing into a recognized item** (`type_text` with a ref): never `AXFocused` on the backing
   element (it may be a container). Always click the recognized point, then require the app's
   focused element to be editable (a text role, or settable value or selected text) and not
   protected or secure before any key is posted; otherwise refuse `not_a_text_field`. That click is
   input: from then on a failure is reported as delivered/uncertain, never as `not_delivered`
   (applies to the existing AX click-to-focus path too).
10. **Recognized items and the other acts:** `replace_field` works only when the backing element is
    itself an editable text field (the existing role check; for example the placeholder "Search"
    backed by its own search field). Dials are refused (`not_allowed`).

## Why not screenshots plus click-anywhere first

That needs an image-capable model, a new verb, a prompt and schema bump, and a paid
re-qualification. Text recognition gives text-only Flash the same reach for anything with words on
it, which covers most of the requests that have failed (titles, menus, tabs, search boxes, settings
rows). Pixels plus a `click_at` verb for icons and canvases stays as phase 2, behind the owner's OK
for the re-qualification spend.

## Tests

- SpikeCore: box mapping; `LiveTextMerge` (outside window, Island overlap, secure overlap, AX
  duplicate, noise, cap and order, room left under `maxElements`); builder with a recognized node
  (wire shows `AXStaticText`/`press`/line box and nothing private; entry has the backing role, frame,
  signature and `recognized`); `revalidateRecognized` (same, moved, element changed, role/signature
  changed, point left the backing frame, Island over the box, point outside the window).
- SpikeApp: recognizer on rendered titles (light, dark, region of interest, pixel buffer, timeout,
  timing). Real window (`LiveFixtureTests.testDrawnWordsBecomeItems`, run by Preview's window step):
  words drawn with nothing in the accessibility tree become a pressable `AXStaticText`, pass the
  fresh re-check, and are refused under the Island and as a dial. Typing into a recognized item and
  real clicks are checked in the installed Preview (no pointer or key input in tests).
- Existing Live/Electron/backend/session tests stay green; practice projections unchanged.

## Risks

- Slower steps: about 0.3–0.7 s for recognition plus up to 0.3 s for backing lookups. Measure on the
  real Mac; drop to `.fast` if over budget.
- Look-alike text, for example a title repeated in a sidebar: the model already has to `ask` when
  two items match.
- Auto-rotating content (carousels) between the re-check and the click: the window is about 100 ms;
  the real-input latch and `ActionCheck` still apply.
