# ApexDriver HUD target · By Feel

**Status:** Locked by Tyler on 2026-12-16. This replaces the floating panel in `docs/mockups/apexdriver-hud-v1/` as the HUD target for PR 1 and later work. Spec §09 and PR row 1 in §11 point here. Where this page and §09 disagree about how the HUD looks, this page wins. Safety, authority and Stop rules in §§06–09 still apply in full.

## The idea in one line

The Island lives in the menu bar around the camera notch. It speaks in plain sentences. In later phases, some words in that sentence can be dragged to adjust the real app. There are no numbers, no panels and no approve buttons.

## What PR 1 ships

PR 1 is the shell only. Nothing in it is draggable.

| Part | Behavior |
|---|---|
| Idle | Nothing on screen. No stub, chevron or Start button. Option+Space, the menu bar item, the Dock or the Deck launcher reveals it. |
| Wings, 32 pt | On a notched display, two wings flank the camera inside the menu bar. Read `NSScreen.auxiliaryTopLeftArea` and `auxiliaryTopRightArea` for the real camera gap. Keep each wing narrow (about 125 pt to start) so app menus and menu extras stay visible. Left wing: mic waveform (click to mute), target app name. Right wing: keyboard, Pause, Stop. |
| External display | When `safeAreaInsets.top == 0`, do not fake a notch. Draw the same view as a detached top-center pill about 8 pt below the bottom of the menu bar (`visibleFrame.maxY`), or 8 pt below the top edge when the menu bar is hidden, with a hairline border. Same view, one geometry branch. |
| Shelf, one row | An optional row of about 36–40 pt drops below the wings, then retracts back to 32 pt. It carries one thing at a time: a status sentence, a steering echo, a warning, a confirm cue, or the text field. |
| Words, not readouts | The shelf always uses plain sentences. Write "Moved the title a little higher", not `Y 175 px`. Do not show coordinates, pixel values, IDs, or other code-style output. |
| Text entry | The keyboard icon or Option+Space twice opens a borderless one-line field in the shelf. Enter sends and retracts. Esc retracts and keeps the draft. |
| Mute, Pause, Stop | Always visible in the wings while a session is live. Double Escape and spoken "stop" work without touching the Island. |
| Audio route | Visible in the 32 pt bar, never hidden in details. Teal waveform means speech stays on the Mac. Amber waveform with a small `Cloud` tag means mic audio is leaving the Mac. |
| Details | Clicking the app name shows target window, model and audio route in the shelf. Right-click opens settings, model choice and history in a native menu. |

### No approve buttons in the Island

The shelf is an alert and information layer. It never shows Allow or Deny buttons.

When a single action needs review, the shelf shows one line with a key cue, for example `Click "Export CSV" in Safari · ⌘↵ · Esc`. ⌘↵ approves once. Esc declines. While the cue is pending, ApexDriver captures and consumes exactly those two keys through the same session-scoped key capture that already handles Double Escape. They never reach the target app, where ⌘↵ often sends or submits. The Island does not become key for this, because taking focus can close the very popover the action is about. Capture ends the moment review ends, and every other key passes through untouched. This keeps V17: voice can stop, redirect or decline, but it cannot approve. Any change to V17 would need Tyler's explicit decision first.

The one-time session consent stays on the native consent sheet at session start, never in the Island. In Bounded mode (§10.B), routine in-scope actions skip per-action review, so the shelf stays informational.

### Focus

Build the Island as a nonactivating `NSPanel` at status-bar level. Exclude it from screen capture and helper targeting. It cannot become key during voice or working mode, so clicking Mute, Pause or Stop never takes focus from the target app or closes its popovers. It becomes key only when the user opens text entry. The confirm cue does not make it key; see the key capture rule above. Dispatch is suspended while typing, and on Enter or Esc it gives key focus back to the target before anything acts.

### Shelf message contract

Model each shelf message as structured text, not a rendered string:

```
ShelfMessage {
  kind: status | steer | warn | confirm | text
  spans: [ Text("Made it "), Adjustable(id, "a little warmer"), Text(".") ]
  cue?: "⌘↵ · Esc"
}
```

PR 1 renders `Adjustable` spans as ordinary text. The slot exists now so Phase 4 does not need to rewrite the Island.

## Phase 4: draggable words

A word becomes draggable only when ApexDriver has a real, reversible dial behind it. A dial is a value that the app lets us set again and again through Accessibility, such as a slider, a size or position field, or a color value. If there is no dial, the word stays plain text. We never show a fake preview of a change we have not made.

| Rule | Detail |
|---|---|
| Write rate | Coalesce writes to about 10–15 per second. For numeric text fields, write on release. Many apps add one undo step per AX write, and slow AX trees choke at 60 Hz. |
| Check during the drag | Read back `AXValue` on the pinned element only. Run full visual verification after release. If the element reference goes stale, abort the drag at once. |
| One control only | A drag can only write the value of the one bound control. It can never click or retarget anything else. It stays inside the session's limits. |
| Takeover exemption | A drag that starts inside the Island's panel is not physical takeover. The exemption ends when the drag ends. Pointer movement over the target app is takeover again right away. |
| See the original | Hold the app name in the Island, or hold Option, to flip the dial to the value it had when the drag started. Show a clear `Original` cue while held. Only offer this if no other edit has landed since that value was captured. Option peek works only while the user is inspecting or scrubbing a bound dial, or the session is paused. During active autonomous driving, Option is an unexpected physical key and counts as takeover under §06. Never bind it to holding the target window, because that input belongs to the app. |
| Voice nudges first | "A little higher… more… there" can work before drag scrubbing, using small bounded steps and the local "there" stop. This gives the By Feel experience in apps without a clean slider. |

Start with one app that exposes clean controls. Add others one at a time.

## Later, not promised for v1

- Depth-aware placement such as "behind the roof". It needs real knowledge of what is in the picture.
- Generated mini visuals in the shelf (before and after swatches, progress) beyond plain sentences. If added, they come from a fixed native component set with locally verified values. Model output never becomes an executable interface or an approval control.

## Verification hooks

- V04 covers the Island instead of a draggable panel: wings and shelf never steal focus or consume synthetic clicks, text entry is the only state where the Island becomes key, ⌘↵ and Esc during a confirm cue are consumed and never reach the target, and the external-display pill behaves the same.
- PR 1 adds a copy check: no shelf message in any fixture state contains a pixel value, coordinate or raw identifier.
- V17 is unchanged. The confirm cue accepts ⌘↵ only, never voice.

## Reference prototypes

These were browser mockups, now torn down. They are listed for history only.

- Asstra's By Feel prototype (shelf sentence as the control, live scrub, hold for original). The offline copy was saved to Tyler's Downloads as `ApexDriver-By-Feel.html`.
- Negron's notch wings with an alert layer and no approve buttons. This version introduced the external pill, Cloud tag and ⌘↵ cue.
