# int-app · App tier integration (a1–a5)

## Merged lanes
Merged with `--no-ff` in order a1, a2, a3, a4, a5. All five had commits. Status file said a2 and a5 exited 1 (crashed), but both had a complete commit and report, so nothing is missing from them. No lane lost work.
- a1 mic capture, audio gate, entitlements, packaging strings
- a2 VAD, stop spotter, on-device speech route
- a3 SteeringController
- a4 cloud voice routes
- a5 C3 client, events, Island phases, confirm cue, By Feel words, menus, VoiceCoordinator

## Conflicts resolved
No textual merge conflicts (file ownership held; every lane's `spec-review.md` was identical). Compile-level conflicts only: duplicate C4 types and a `Sendable` conformance that had to live in `VoiceActivity`'s own file (`struct VoiceActivity: Sendable`).

## Stubs removed
- SWARM-STUB(a1) in `VoiceActivity.swift` (a2), `SteeringController.swift` (a3), `CloudVoiceRoute.swift` (a4): deleted, all now use a1's `VoiceTypes.swift`.
- SWARM-STUB(a2) `VoiceActivity` in `CloudVoiceRoute.swift`: deleted; `extension VoiceActivity: CloudVAD` binds to a2's real type.
- SWARM-STUB(a3) `SteeringOutputStub` in `VoiceCoordinator.swift`: replaced by the real `SteeringOutput`; `.phase` is ignored on the mic side (the host drives Island phase).
- SWARM-STUB(a1/a2/a4) `VoiceEngine`: the protocol stays (as the seam) and the real implementation is new `LiveVoiceEngine.swift`: `MicSession` -> `AudioGate` -> `LocalSpeechRoute` -> `SteeringController`, ordered `AsyncStream` hop to the main actor, epoch re-synced from the gate on every event. Assigned in `AppDelegate.applicationDidFinishLaunching`.
- Wiring added in `IslandController`: mute/unmute acknowledgement -> `voice.setMuted`, text open/submit/dismiss -> `textBegan/textEnded` (V08), host `takeover` -> `voice.tookOver()`. Mute also calls `route.resetUtterance` (a4 request). Speech authorization is requested by the engine before the local route starts (a2 request).
- `grep SWARM-STUB apex-driver scripts` is empty.
- New tests: `LiveVoiceEngineTests.swift` (8, with fake route and fake mic).

## Deviations kept and why
1. **a5 `dial_op`.** §3.4's dial has `op` as the sub-op, but `op` is already the verb key (`"op":"dial"`). Truly impossible to keep both. Kept `dial_op` (`begin|set|end|revert`). Host (r3) must read `dial_op`; the spec text should be amended.
2. a5: `consent` always carries `voice`; `profile` only when set and <=128 bytes (matches §3.4 "missing => off").
3. a5: local `invalidInput` no longer ends the session. Kept; safer.
4. a5: dial reply `value/min/max` accepted, not read. Kept; the view owns its drag position.
5. a3: hard stop latches until `reset()` (done in `LiveVoiceEngine.start`). Text mode = mute with saved preference. Kept; both are stricter.
6. a2: `LocalSpeechRoute.start` emits `routeLost` and throws on unavailable on-device speech; the engine treats a throw as the single failure notice. Extra `LocalSpeechRouteTests.swift` kept.
7. a4: injected `spotStop` closure and repeatable `.hardStop` (steering latches, so harmless). Gemini has no buffer-clear message (documented, drops events locally). Kept.
8. a1: unmute does not bump the epoch (only mute does). Kept per spec wording.

## Cross-tier items for the final integrator
- r3 must read `dial_op` (above), accept `island_rects` from state `reserved`, reply to `goal/onset/continue/dial/island_rects` echoing `seq`, and keep the `profiles` reply to one line <=16 KiB. (`swarm/p24-r3` had no usable files when read, so this is unchecked.)
- **`voice_token` client is not wired.** No `voice_token` op in `RuntimeSession`. `VoiceEngineParts.makeCloudRoute` is nil, so cloud voice refuses (`cloudUnavailable`, "Voice isn't available") instead of falling back to local. There is also no provider (openai|gemini) choice in the menu. Needs host reply shape from r3/r4 (`{token, expires_at, model}`, with or without `state`) before it can be built.
- The 50 ms onset reply (§3.4): `onset` shares the serial command queue in `RuntimeSession` and could wait behind a slow reply (<=2 s). A fast path may be needed after a live check.
- Signing: confirm the signed ApexDriver (hardened runtime plus the audio-input entitlement) still passes the helper's `authenticApp`. Not testable here (needs a real identity).
- Capability menu state mirrors acknowledged ops only; capabilities are enabled at menu choice, before voice can run.

## Gate results
- `swift build --package-path apex-driver -Xswiftc -DAPEXDRIVER_PREVIEW`: Build complete, no warnings.
- `swift build --package-path apex-driver` (no define): Build complete.
- `swift test --package-path apex-driver -Xswiftc -DAPEXDRIVER_PREVIEW`: Swift Testing 192 tests in 21 suites passed; XCTest 11 tests, 0 failures (AudioGateTests).
- `node --test tests/package-mac.test.mjs tests/package-mac-upgrade.test.mjs`: 49 pass, 0 fail.
- `bash -n apex-driver/scripts/build-preview.sh`: ok.
- No pre-existing failures; no base worktree was needed.

## Known gaps
- Cloud voice end to end (see above). `CloudVoiceRoute` is built and tested against fakes only.
- Real OS paths have no automated tests: mic permission and tap, `SFSpeechRecognizer` on-device, config-change restart, lock notification, `URLSessionWebSocketTask`. All provider wire names are `VERIFY-LIVE`.
- By Feel drag release-outside, Option peek, Esc monitor and `island_rects` coordinate conversion unverified in a real panel.
- VAD thresholds untuned on real microphones.
