# Live Fixture

This disposable AppKit window records what the target app received during ApexDriver tests. It makes no network requests. Use sample text only. The JSON lines on standard output contain the Note contents.

## Automated Mac check

From this directory, run `scripts/run.sh --check` on an unlocked Mac with Accessibility and Screen Recording already granted to the test runner. It builds a separate ad-hoc signed app with a unique bundle ID, opens it in the background, checks the child process and window identity, and removes that copy after the run. It uses no provider, microphone, synthetic keys, or pointer events.

The check uses the Preview helper's real accessibility projector and dials. It verifies that Size stays at 24 until release, that one fractional edit commits the displayed decimal (43.2), and that Warmth changes and reverts. It compares the field readbacks to the app's own event stream. It then runs 20 no-input trials with a blinking patch and two positive controls using the slider and its color swatch. Each trial needs visible motion before the check and fresh frames during it. This exercises LiveCapture and ActionCheck independently of the installed session and human approval path.

## Hands-on check

Run `scripts/run.sh --seed 7 --delay 600`. The seed sets row order and the delay is in milliseconds. The interactive app has bundle ID `test.apexdriver.livefixture`. Click its title bar before starting a session with Option + Space. Confirm the selected model, supervised clicks and local voice settings in the ApexDriver menu. Live model requests may cost money.

| Try | Expected evidence |
| --- | --- |
| Select Blue cable, then press Esc at the cue | No selection or enabled Note field |
| Repeat and press Command + Return once | One selection and an enabled Note field |
| Select Red cable, then ask about disabled Archive | No substitute click or change from the blinking box |
| Type a quoted sample into Note | Only the field changes, with no submission |
| Scroll Items down | Inner offset changes and outer offset stays put |
| Adjust Warmth, drag again, then release a drag outside the Island | Slider and swatch follow the drag. The outside release restores the previous value |
| Adjust Size | Value changes on release within 8–72 |
| Apply once | Count increments once after the requested delay |
| Take over while a cue is pending, then double Escape | Action pauses, then the session ends without a delayed write |
| Start a local voice session, interrupt, mute, unmute and say stop | Speech can steer and stop. Speech cannot approve a click |

Each line includes `seq`, monotonic `uptime_ms`, `event`, `row_order`, `selected_row`, `note`, `size`, `warmth`, `delayed_count`, and the current and maximum scroll offsets for each pane (`inner_y`, `inner_max`, `outer_y`, `outer_max`). The fixture records effects, not who initiated them. Keep manual inputs off the target controls when measuring a driver action. Confirm cues, speech and Stop on the Island itself.
