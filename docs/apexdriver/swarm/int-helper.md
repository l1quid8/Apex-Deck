# int-helper · helper-tier integration report

Branch `swarm/p24-int-helper`. Merge order h5, h4, h3, h1, h7, h8, h6, all with `git merge --no-ff`.

## Merged lanes (with any missing work)
All seven lanes merged: h5, h4, h3, h1, h7, h8, h6. Each had commits and a report.
- `status.txt` shows h7 exited 1, but its commit `6f7203a94` (AXDial, DialPolicy, tests, report) was complete and builds and tests clean.
- h6 shipped Live without a real backend (`LiveUnwiredBackend`), so Live could not work until this integration. That is now fixed (see Stubs removed).
- The real backend has never run against a live window, Screen Recording or an active tap. Only the pure parts and the session are unit-tested (see Known gaps).

## Conflicts resolved
None. Every merge was clean, because §4 file ownership was disjoint. h1's `Server.swift` hunk (the `ActionCheck.run(` call) and h6's hunks (`driver.receive`, `onHuman`) did not overlap.

## Stubs removed
- `SWARM-STUB(h5)` in `LiveSession.act`: the inline proposal check is gone. `act` now uses:
  - `LiveBinding.decode`,
  - the strict `LiveProposal.decode`,
  - `LivePolicy.check`,
  - the shared `LiveActionLedger` (256 IDs).
  The `ApexDriver(args)` second check stays. The old receipt details are preserved where they still make sense: `bad_proposal`, `bad_value`, `verb_not_allowed`, `action_replayed`, `fence_closed`, `cue_pending`, `binding_mismatch`, `view_mismatch`.
- `SWARM-STUB(h3,h4)`: new `SpikeApp/LiveHelperBackend.swift` is the real `LiveBackend`. `Server.start` installs it through `driver.backendFactory`. The `LiveUnwiredBackend` default stays, as a fail-closed default for a bare `DriverRegistry` (tests).
  - **`bindTarget`**:
    - Chooses the window with the pure `LiveTargetChoice`: the front-most visible layer-0 window whose owner is allowed. The Driver's own surfaces are skipped. Apex Deck (`dev.apexdeck.`), the six OS security surfaces, a missing bundle ID and a malformed bundle ID are refused. Refused means `target_unavailable`; the search never continues behind them.
    - Finds the AX window by window number.
    - Starts `LiveCapture`. AX-only still works if capture fails.
    - Creates a per-reservation `Latch` and registers it with `ActivityTap`.
  - **`observe`**:
    - Reads AX through `LiveProjector`.
    - Takes `freeze()` for `ax+image`, then re-reads AX and runs `LiveVerifier.coherence` with `CFEqual`.
    - Notes scene changes (`geometry`, `identity`, `axStructure`).
    - Returns `withheld` as `target_gone`, `occluded`, `capture_unavailable`, `modal_inserted` or `incoherent`.
    - Installs the latest-view-only `ViewTable` and encodes §3.2 JSON.
  - **`revalidate`**: window identity and frame, then `LiveVerifier.revalidate` with the Island rects as the exempt area. It also refuses protected and secure fields, and runs an AX hit-test: the click point must land on the element or a descendant.
  - **`deliver`**:
    - Foreground only.
    - `ActionCheck.run(background:false)` with an `AXChangeWatch` wake, `Input.click` / `Input.scroll` on `.foreground`, and the reservation's latch.
    - `replace_field` uses AX focus and select-all, then `ApexDriver.replace` with `Input.postForegroundText`. It never sends Return.
    - Errors before any input are `LiveNotDelivered` (zero effects); anything inside the act phase is `uncertain`.
- `SWARM-STUB(h3)` in `LiveProjector`: the `FrozenImageSource` protocol is deleted. The projector takes `FrozenSample` directly (h3 kept it in SpikeCore).
- `SWARM-STUB(h7)`: `driver/dial` now calls `AXDial` through the backend. One open dial; `begin`, `set`, `end` and `revert` return `{value, min, max}`; `DialRefusal` codes map to wire error codes. `abortDial()` runs on fence close, takeover, tap loss and shutdown.
- `grep -rn SWARM-STUB computer-helper` is now empty.

Changes beyond the stub removal:
- **Approval is bound to the key capture.** The helper only minted `driver/confirmed`; `driver/act` never checked it, so the fence alone gated effects. `LiveSession` now records an approval only in `finishApproval`, after ⌘ and Return are up. An effect act must carry that exact `action_id`. Any effect attempt spends the approval, whether it succeeds or is refused. Fence close, takeover, tap loss, a new cue and shutdown void it. Otherwise the act is `refused/not_approved` with zero effects. This enforces §2 "Speech can never approve" and "One effect per approval" inside the helper.
- `driver/fence` accepts an optional exact `intent_revision`. When present, the five-field binding check is exact; otherwise h6's high-water behaviour remains.
- `LiveBackend.revalidate` gained `exempt: [CGRect]`. `abortDial()` and `close()` were added (default no-ops).
- `Package.swift`: `exclude: ["Fixtures"]` on `SpikeCoreTests`, which silences the unhandled-file warning for h5's fixture copy. No new dependencies.
- `LiveFixture/scripts/run.sh` now wraps the binary in an ad-hoc-signed `.app` (bundle ID `test.apexdriver.livefixture`). A bare SwiftPM binary has no bundle ID, so `driver/target` would always refuse it. `bash -n` passes; it has not been run.
- Tests: `LiveSessionTests` updated for the new backend signature and the approval flow, plus 10 new tests. New `LiveHelperBackendTests` has 5 tests (target choice, refusals, fail-closed before bind).

## Deviations kept and why
- **h6 §3.3 cue: a bare ⌘ `flagsChanged` is not a takeover while a cue is pending or an approval is releasing.** Kept. ⌘↵ cannot be pressed without ⌘ arriving first, so the literal rule would make every approval a takeover.
- **h6: intent revision.** The contract says the helper rechecks all five binding fields, but the fence carries no intent. Resolved by the optional `intent_revision` on `driver/fence` (exact check when the host sends it; high-water mark otherwise). The final integrator and r3 should make the host send it.
- **h6: takeover latch clears on the next `driver/observe`; `driver/observe` while a cue is pending is `not_allowed`.** Kept. The host already sends a fresh observation on `continue`, and §3.3 says no observe while a cue is pending.
- **h1: `AXChangeWatch` and the Server hunk are not wrapped in the preview guard**, and the hunk also touches the `act:` closure. Kept. The fix applies to existing UCU actions and the plain build must still compile.
- **h3: `FrozenSample` lives in SpikeCore; `noteWindow(frame:visible:)` is an extra method.** Kept; used by the backend.
- **h4: `ViewTable` stores `LiveEntry{handle, role, frame}`; extra `revalidate` codes (`target_gone`, `element_changed`, `role_changed`, `disabled`, `moved`, `outside_window`, `island_area`).** Kept. The session reports every revalidate failure as `stale / revalidate_failed`.
- **h5 error-code choices where §3.1 is silent** (empty input is `incomplete`, trailing second `{` is `multiple_proposals`, `inspect` with both ref and crop is `bad_value`, and so on). Kept; parity with Rust is a cross-tier item.
- **h7: `bad_value` and `not_open` dial codes, and `no_bounds` for sliders without explicit min/max.** Kept; the backend maps them to wire errors.
- **`driver/target` owner rule.** The contract says "front-most window whose owner is allowed". I implemented it as: skip the Driver's own surfaces, but refuse (rather than look behind) when the first other window's owner is Apex Deck, a security surface or has no valid bundle ID. This fails closed. The host will see `target_unavailable` instead of silently driving a hidden window.
- **h8: bundle ID.** The contract has no rule, and the fixture needed one to be targetable (see above).

## Cross-tier items for the final integrator
1. **r3 (host) must follow the approval flow exactly:** `driver/cue {action_id, pending:true}` → wait for `driver/confirmed {approved:true}` for that same `action_id` → `driver/fence open:true` (same `planning_generation`) → `driver/act` with that `action_id`. The helper now refuses any effect act that was not preceded by its own ⌘↵ capture. r3's fake helper does not model this, so it must be checked end to end.
2. **r3 should send `intent_revision` in every `driver/fence`** so the helper checks intent exactly. Also send a fence close and a fresh `driver/observe` after `continue` (h6 request), and pass `planning_generation` in every fence.
3. **r3 error and receipt vocabulary from the helper.** RPC errors: `target_unavailable`, `stale`, `not_allowed`, `too_large`, `capture_unavailable`, `tap_unavailable`, `no_bounds`, `element_stale`, `bad_value`, `not_open`. Refused or stale receipt `detail` values: `not_approved`, `cue_pending`, `fence_closed`, `action_replayed`, `binding_mismatch`, `view_mismatch`, `revalidate_failed`, `bad_proposal`, `bad_value`, `verb_not_allowed`, `not_allowed`, plus short codes from the backend (`moved`, `occluded`, `protected_field`, `field_*`, …). Its `driver/act` handling must treat `refused` and `stale` as zero effects, and `uncertain` as suspend, with no retry.
4. **Fixture parity.** `computer-helper/spike/Tests/SpikeCoreTests/Fixtures/proposals.json` (94 cases) must be diffed against r1's `docs/apexdriver/fixtures/proposals.json`, and the Rust and Swift decoders must agree on the codes h5 chose (listed in `h5.md`, "Contract deviations"). h5's tests embed the fixture as a literal; if the final integrator wants a byte-identical file, one of the two must be regenerated.
5. **The helper re-serializes the `proposal` object it parsed from the line.** Duplicate-key detection therefore happens only on the host's decode. The helper's own decoder still catches everything else.
6. **`driver/observe` ignores `crop`.** It is validated but not applied. Host or app code must not rely on it.
7. **No app-tier changes are needed from this tier.** The app only needs to send `island_rects` (already in C3).

## Gate results
Run from the worktree root:
- `swift build --package-path computer-helper/spike -Xswiftc -DAPEXDRIVER_PREVIEW`: Build complete.
- `swift build --package-path computer-helper/spike`: Build complete.
- `swift test --package-path computer-helper/spike -Xswiftc -DAPEXDRIVER_PREVIEW`: exit 0. SpikeCoreTests: 249 executed, 0 failures. SpikeAppTests: 191 executed, 7 skipped, 0 failures. Total 440, 0 failures. The 7 skips are the existing opt-in live and benchmark tests (`BaselineBenchmark`, `NativeLive`, `RunningAppIdentity`, `SafariWebAppIdentity`, `TypingBenchmark`, `WebTypingBenchmark`).
- `swift build --package-path computer-helper/fixtures/LiveFixture`: Build complete.
- No test failed on this branch, so no base-commit comparison (`tmp-base-helper`) was needed.
- `LiveSessionTests` (46) and `DriverRegistryTests` ran three times in a row with no failures. One order-dependent race in an h6 test (a takeover notification landing after the next request's `before` count) was made deterministic with a `drain()`.

## Known gaps
- **Nothing here has run against a real window.** Untested: SCK capture, AX walk, `AXChangeWatch`, the active key tap, the hit-test, foreground click/scroll, `replace_field` through real key events, and the AX dial against the fixture slider and size field. The lane `VERIFY-LIVE` lists in `h1`, `h3`, `h4`, `h6`, `h7`, `h8` still apply. `LiveFixture` has never been launched.
- `driver/observe` ignores `crop`. `ax` detail does one AX read (the coherence re-read and the `modal_inserted` check only run for `ax+image`).
- A takeover with an open dial but a closed fence, no cue and no act is not detected (the takeover rule only fires in those three states). Onset (fence close), takeover during act/cue, tap loss and stop all abort the dial. After an abort the dial is closed, so an app `revert` returns `not_open` rather than restoring the original value.
- The dial staleness check compares role, frame and identity of the stored `AXUIElement` handle. It does not re-walk the tree to re-resolve the ref, so identity is trivially equal.
- Voiding approval on every `fence open:false` means a harmless closed-fence `island_rects` update between ⌘↵ and the act forces a new cue.
- Window geometry can go stale between `noteWindow` calls in `LiveCapture`; the backend refreshes it on every `ax+image` observe from CGWindowList bounds.
- Non-preview tests were not run (the gate only builds that configuration); the non-preview build compiles.
