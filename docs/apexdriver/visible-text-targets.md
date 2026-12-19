# ApexDriver: every visible word is a target (plan, 2026-12-18)

## Problem

ApexDriver can only act on what macOS accessibility lists for one window. When an app or page draws
text that the list leaves out (custom-drawn apps, canvas, games, video overlays, a web widget, an
Electron app whose page tree is off), the model has nothing to pick and says it can't find it. Each
such case has been fixed one app at a time. Owner, 2026-12-18: "I don't want to be forced to fix bugs
for every different site/app/program/system setting. We need something that works unified."

Fixed separately in the same PR (not part of this plan): the wrong window (full-screen Brave strips
gave 0 elements), Apex Deck refused as a target, and Electron/Chromium page trees never switched on
in the Driver path.

## Goal

Any readable text in the bound window becomes a clickable element for every model, including the
text-only Flash profile. The wire contract, the model prompt, `ADAPTER_VERSION` and
`SCHEMA_VERSION` stay the same, so no paid re-qualification is needed. Nothing new leaves the Mac:
text items carry on-screen text, as AX labels already do. The frame itself is never sent (images
stay off, `ALLOW_IMAGE = false`).

## Design (Swift helper only)

1. **Frame.** `LiveHelperBackend.observe` freezes one frame from the bound window's stream every
   step when capture is running (Screen Recording granted), not only for `ax+image`. If capture is
   off, nothing changes: AX only.
2. **Recognize.** New `LiveTextRecognizer` (SpikeApp): Vision `VNRecognizeTextRequest`, `.accurate`,
   `usesLanguageCorrection = false`, automatic language detection. Keep top candidates with
   confidence ≥ 0.5. Budget about 700 ms. On timeout or error, return no text items and record a
   trace code.
3. **Map (pure, SpikeCore).** Vision boxes (normalized, origin bottom-left) become global points
   through the sample's window frame. Unit-tested.
4. **Merge (pure, SpikeCore `LiveTextMerge`).** Drop a recognized line when:
   - an allowed AX node's frame contains the line's centre and that node's cleaned label or value
     contains the line text, or the reverse (case- and whitespace-insensitive);
   - its centre lies in a secure text field;
   - it has fewer than 2 characters or no letter or digit.

   Keep at most 120 lines, in reading order. AX nodes keep priority. Text items only fill what is
   left of `maxElements` (400).
5. **Back each line with a real element.** At observe time, `AXUIElementCopyElementAtPosition` at
   the line's centre gives the element under the text. With no element, or a protected role, the
   line is dropped. Projected as role `AXStaticText`, label = the text (cleaned, 120 chars at most),
   value `null`, enabled, frame = the line's box, actions `["press"]`.
6. **Entry.** `LiveEntry` gains an optional `point`, the line's centre. For a text item, `handle`,
   `role`, `frame` and `signature` are the backing element's own, so `LiveVerifier.revalidate`
   compares like with like. `revalidate` uses `entry.point ?? centre`. It refuses `moved` when the
   backing element no longer contains the point, and checks the Island exempt rects against the
   point. `LiveHelperBackend.revalidate`'s hit-test then needs the element under the point to be the
   backing element or a descendant of it.
7. **Act.** Unchanged. `click`, `scroll` and `type_text` with a ref use the resolved point, so the
   real mouse clicks the text's centre. Typing into a search box shown as the word "Search" clicks
   it first, which focuses it.

## Why not screenshots plus click-anywhere first

That needs an image-capable model, a new verb, a prompt and schema bump, and a paid
re-qualification. Text recognition gives text-only Flash the same reach for anything with words on
it, which covers most of the requests that have failed (titles, menus, tabs, search boxes, settings
rows). Pixels plus a `click_at` verb for icons and canvases stays as phase 2, behind the owner's OK
for the re-qualification spend.

## Tests

- SpikeCore: `LiveTextMerge` dedupe (AX covers it, secure field, noise, cap and order); box mapping;
  `revalidate` with `point` (inside, moved, island); `build` with text nodes (role, `["press"]`,
  entry point).
- SpikeApp: recognizer on a fixture PNG (a rendered list of titles) finds the lines within budget.
- Existing 98 Live/Electron/backend tests stay green.

## Risks

- Slower steps: about 0.3–0.7 s for recognition. Measure on the real Mac; drop to `.fast` above the
  budget.
- Look-alike text, for example a title repeated in a sidebar: the model already has to `ask` when
  two items match.
- A page that scrolls between the observation and the act: the backing-element and hit-test checks
  refuse (`moved` / `occluded`), and the next observation is fresh.
