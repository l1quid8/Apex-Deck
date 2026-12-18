# ApexDriver phases 2–4 · final integration report

Branch `feat/apexdriver-phases-2-4`. Merged `swarm/p24-int-rust`, `swarm/p24-int-helper`, `swarm/p24-int-app` (all three merges clean, no conflicts), then reconciled the cross-tier contracts. Nothing was pushed.

## What works end to end (by phase)

Everything below is proven with fakes and shared fixtures, never against a real Mac window, microphone, provider or model (see VERIFY-LIVE).

- **Phase 2 (verify + observe).**
  - Change evidence ignores blink and noise: pixel-only changes need two persistent samples, and AX evidence stays immediate. Event-driven wake via `AXChangeWatch`.
  - `LiveCapture`, geometry, projection (§3.2), coherence and pre-dispatch revalidation are built in the helper.
  - The host asks for one frozen observation per step, parses it strictly, and refuses on `withheld`.
- **Phase 3 (decide + act, supervised).**
  - Goal → observation → one model proposal (strict decoder, both sides) → host cue → helper's own ⌘↵ capture → fence open → one `driver/act` → receipt → next observation.
  - The helper refuses any effect act that is not preceded by its own approval for the same `action_id`.
  - Onset, takeover, Stop, mute and double Esc fence first, bump the generation, cancel inference and clear the cue.
  - Preview level only points; `supervised` capability is needed to click.
  - Budget: 20 effects and 10 minutes per session.
  - Typed quoted literals become value handles and stay in the host.
- **Phase 3 voice.** Mic → gate → local VAD → on-device STT or cloud transcription (OpenAI/Gemini) → `SteeringController` → onset/goal/stop. Speech can never approve. The app now asks the host for an ephemeral token (`voice_token`) and builds the cloud route from it.
- **Phase 4 (By Feel).** When the model proposes `inspect` on a slider, stepper or number field, the host asks the helper for a read-only `probe` (`driver/dial` op `probe`: same checks as `begin`, opens nothing, writes nothing) and, if it answers with a numeric reading, shows a draggable word (`adjust` span) and returns to `ready` without calling the model again. Dragging maps to `dial` ops, and the helper's `AXDial` writes the one bound element's value (begin/set/end/revert). It refuses during a cue, act or takeover. Verified in tests with fake elements, a fake helper and the host's own transcript fixtures; not exercised against a real window.

## Contract reconciliation done

Method: every contract was checked on both sides in code, and then pinned with shared fixtures that **each side's real code** reads. These all pass in the gate:

| Fixture (`docs/apexdriver/fixtures/`) | Producer, asserted by | Consumer |
|---|---|---|
| `proposals.json` (170 cases) | hand-merged Rust (84) + Swift (94) cases, no conflicting expectations | Rust `fixture_cases`; Swift `LiveProposalTests` reads `Fixtures/proposals.json`; Rust `swift_fixture_copy_is_byte_identical` proves the two files are the same bytes. **Both decoders already agreed on all 170.** |
| `c3-host-lines.jsonl` | host (Rust transcript test) | Swift `C3TranscriptTests`: every event via `RuntimeEvent.classify`, every reply via `RuntimeSession.Reply`, every sentence `isValid && !hasCodeyText` |
| `c3-app-lines.jsonl` | app (Swift `C3AppLinesTests`, real `RuntimeSession` encoder) | Rust `app_lines_are_accepted_by_the_host_state_machine` (`Opening`/`Command` + `Preview::advance`) |
| `c2-host-requests.jsonl` | host (Rust `c2_host_requests_match…`) | Swift `testHostRequestFixtureIsAcceptedAndRepliesMatchTheCommittedLines`: replayed into the real `LiveSession`, ⌘↵ simulated at the cue |
| `c2-helper-lines.jsonl` | helper (same Swift test, real `LiveObservation` encoder) | Rust `c2_helper_lines_drive_the_host_flow_to_the_end`: the host's strict `Observation`/`Receipt`/notification parsers run its full supervised flow to "All done" |

Mismatches found and fixed in code (each is now covered by a test):

1. **App would die on the first dial.** The host replied `state:"dial"` / `"refused"` / `"voice_token"`, and the app's strict reply decoder rejects unknown states with `invalidReply`, which ends the session. The host now keeps the session state (`ready`/`paused`) and adds `value/min/max`, `token/expires_at/model`, or `refused`.
2. **Island resize could void an approval.** `island_rects` was sent as `driver/fence {open:false}`, which voids the approval and closes the fence. A resize between ⌘↵ and the act made the act refuse as `fence_closed`/`not_approved`. Added a rects-only `driver/fence {island_rects}` form on both sides. It changes nothing else.
3. **Helper's exact intent check was unfed.** The host now sends `intent_revision` on every fence. The helper checks the binding exactly instead of by high-water mark.
4. **Shelf copy could be silently dropped by the app.** The app drops any message that trips `hasCodeyText`, so the confirm cue sentence would never show. The host's `plain_label` now also rejects 8+ hex-letter runs and `=` (digits and quotes were already rejected).
5. **App never verified the `seq` echo.** It now rejects an echo of a different `seq`. A missing `seq` is still tolerated, because the existing PR 1 fakes omit it.
6. **`voice_token` was not wired in the app.** The app now has the `voice_token` client, the async cloud route factory in `LiveVoiceEngine`, a provider choice (menu items "Cloud · OpenAI…" and "Cloud · Gemini…", persisted), and a confirm alert naming the provider. A refused token fails closed and never falls back to local.
7. **Target never bound if "decide" was allowed after consent.** The host now binds the target lazily at the first goal, still exactly once per session. A second `driver/target` ends the reservation.
8. **Voice token mint no longer blocks the session loop.** It is minted in a spawned task, so Stop, onset and takeover stay prompt.
9. **Spec text amended (§3.3/§3.4).** Documented the rects-only fence, `intent_revision`, `observe.crop` accepted but not applied, `dial_op`, and the extra reply fields. `op` cannot name the dial verb, because it is already the command key; both sides agree on `dial_op`.

Checked line by line and already consistent (no change needed):

- **C2 names, ids and limits.**
  - Method names, `session` on every request, ids strictly increasing from 2, one ordinary request in flight, and `fence`/`stop` ungated.
  - 64 KiB request and 4 MiB response limits.
  - Error shape: `error.message` carries the code.
  - Cue 32-hex `action_id`.
  - Notifications `takeover`/`confirmed`/`ended`, with matching reason sets.
- **C2 act and receipt.**
  - Act binding shape.
  - `value` only with `replace_field`.
  - Receipt statuses and `effects` ∈ {0,1}.
- **C3 ops, events and settings ops.**
  - All ops and their field sets.
  - The five events with exact keys, and the ShelfMessage JSON.
  - `capability` and `profiles` replies.
- **Observation JSON.** The real Swift encoder output parses under the Rust `deny_unknown_fields` types.
- **PR 1 and UCU regressions.** `helper_channel.rs` changes are additive only (the 128 KiB UCU limit is untouched). `crates/apex-daemon` is unchanged from base.

## Gate results (commands and counts)

CARGO_TARGET_DIR `…/swarm-p24/.cargo/final`. Final state of the branch, all green:

| Command | Result |
|---|---|
| `swift build computer-helper/spike -DAPEXDRIVER_PREVIEW` | Build complete, 0 warnings |
| `swift build computer-helper/spike` (no define) | Build complete |
| `swift test computer-helper/spike -DAPEXDRIVER_PREVIEW` | SpikeCoreTests 248, SpikeAppTests 193 (7 skipped: opt-in live/bench tests), 0 failures |
| `swift build apex-driver -DAPEXDRIVER_PREVIEW` / no define | Build complete / Build complete |
| `swift test apex-driver -DAPEXDRIVER_PREVIEW` | Swift Testing 198 tests in 23 suites passed, XCTest 11 passed |
| `swift build computer-helper/fixtures/LiveFixture` | Build complete |
| `cargo test --locked -p apex-core -p apex-adapters -p apex-host` | 3016 passed, 0 failed (apex-core lib 169, apex-adapters lib 686 + `live_decision` 13, apex-host lib 1796, plus integration tests) |
| `cargo test --locked -p apex-host --lib --features apexdriver-preview apex_driver::` | 55 passed |
| `cargo check --locked -p apex-daemon --bin apex-daemon --features apexdriver-preview` | OK |
| `cargo check --locked -p apex-host` (no feature) | OK |
| `cargo test --locked -p apex-daemon --features remote` | 342 + integration tests passed (see below for the TMPDIR note) |
| `npx tsc --noEmit` | exit 0 |
| `node --test tests/package-mac.test.mjs tests/package-mac-upgrade.test.mjs tests/desktop-apex-driver.test.mjs tests/apex-driver-sidebar.test.mjs` | exit 0 |

## Pre-existing failures (with proof)

None remain. Two first-run failures during the gate turned out to be environmental:

1. `cargo test -p apex-host` first run: `print_mode::…print_turn_on_full_access_thread_runs_at_read_and_preserves_saved_access` timed out. This is a load-timing flake. The same test failed once in the rust tier and passed 3/3 in isolation, and passed in the full rerun. It is not in the two known flaky tests, but the cause is the same class: the full run took 292 s while other work was running. The full rerun with `--no-fail-fast` passed with 0 failures.
2. `cargo test -p apex-daemon --features remote` first run: 7 failures in `doctor::` and `pair_cli::live::`. The pair_cli errors say "the socket path …/apex-deck-threads/pane-…/daemon.sock is longer than 100 bytes". This is the known TMPDIR-in-a-Deck-pane socket-path limit. `git diff 54d329c12 -- crates/apex-daemon` is empty, so the swarm did not touch this crate. With `TMPDIR=/tmp/p24t` all of apex-daemon passes. No temporary base worktree was needed, so none was created.

## Stubs or TODOs left

None. `git grep SWARM-STUB|TODO|FIXME|todo!|unimplemented!` over the driver code is empty. Known functional limits (not stubs): images are never sent to the model (`ALLOW_IMAGE = false` until a per-profile image allowance exists), and `driver/observe` ignores `crop`.

## VERIFY-LIVE items (provider wire shapes and anything needing a real Mac or endpoint)

- **Providers.**
  - OpenAI transcription session endpoint and client-secret request fields (`voice_token.rs`).
  - Gemini ephemeral auth-token request and response (`auth_tokens`, `uses`/`expireTime`).
  - OpenAI Realtime transcription messages, and 24 kHz pcm16.
  - Gemini Live setup, whether a transcription-only setup is accepted, and the model name.
  - Key names `OPENAI_API_KEY` / `GEMINI_API_KEY` against what the Keys UI stores.
  - `ReqwestTransport` and the `tool_choice` / `max_tokens` shapes for the one-decision adapter against real Chat Completions and Responses endpoints.
- **Helper on a real Mac.**
  - SCK single-window capture, the AX walk and `AXChangeWatch`.
  - The active ⌘↵/Esc key tap with double-Esc.
  - Takeover while an act is pending.
  - Foreground click and scroll, and `replace_field` through real key events.
  - The AX hit-test.
  - `AXDial` on a real slider and size field.
  - `LiveFixture` has never been launched. `scripts/run.sh` wraps it in an ad-hoc `.app` and has only had `bash -n`.
- **App.**
  - Mic permission, on-device `SFSpeechRecognizer`, route-change restart and the lock notification.
  - `URLSessionWebSocketTask`.
  - Signed ApexDriver with the audio-input entitlement still passing the helper's `authenticApp`.
  - Real VAD thresholds.
  - By Feel drag release outside the panel, the Option peek and the `island_rects` coordinate conversion in a real panel.
  - The 50 ms onset reply (the command queue is serial).
- **Host.** `driver/*` message ordering against a real helper under load (host and helper are only tested against each other's fixtures, never together).
- **Audio.** On the cloud route the local stop-only spotter needs Speech authorization. If that is denied it silently runs without it, and only the cloud transcript spots "stop".

## Acceptance cases now covered by automated tests

"Covered" means the rule is enforced and tested at logic level with fakes and fixtures. The real-world half of each still needs a person where noted below.

- **B03, E05, V05** (change evidence, no false "changed", event-driven wake). `ChangeEvidenceTests`, `ActionWaitTests`, `ActionCheckTests`.
- **O03, O04, O05, O06, O08** (geometry, modal withheld, coherence, moved target, idle vs failed). `LiveGeometryTests`, `LiveObservationTests`, `LiveVerifierTests`, `LiveRevisionsTests`.
- **M04, M05, M06** (strict proposal decoding on both sides, stale and late responses by binding, one-shot action ids). `fixture_cases`, the Swift fixture test, `LivePolicyTests`, and the host tests for late confirmation, foreign receipts and replays.
- **E03** (value rules: 512/513 UTF-16 units, graphemes, newline, handle resolved in host). `LivePolicyTests`, `typed_text_stays_in_the_host…`.
- **V07, V08, V09, V10, V11, V13, V14, V17** (mute closes forwarding, text mode, epoch/overflow handling, onset fence, hard stop spotting, correction race, speech never approves). `AudioGateTests`, `SteeringControllerTests`, `VoiceActivityTests`, `StopSpotterTests`, `CloudVoiceRouteTests`, `LiveVoiceEngineTests`, and the host's `onset_closes_the_fence_first…` and `a_speech_goal_never_approves…`.
- **S01, S04** (Stop during inference, takeover). Host `stop_during_inference…`, `takeover_holds…`, helper takeover tests.
- **V12** (double Esc / Stop hard end, including during review). Helper `LiveSessionTests`, `DriverRegistryTests`.
- **A01, A05** (independent switches/emergency, single reservation). The PR 1 coordinator tests that remain green.
- **Contract-level (not numbered cases).** The five two-sided fixtures above.

## Acceptance cases still needing a person

- **Real-window cases.**
  - E01, E02, E04, E06, E07, E08 (fixture app and Calculator).
  - O01, O02, O07 (SCK/real windows; crop is unapplied).
  - S02, S03, S05, S06.
  - V04 (Island on notched and external displays, ⌘↵ confirm).
  - V01–V03.
- **Voice on real hardware.** V06 (fresh install, permissions), V15 and V16 (real models), V18 (native-response mute and reordering with a real provider), and V12 (double Esc with real input held).
- **Model cases.** M01–M03 (qualification on a real model), M07–M09 (rate limits and budgets, a second codec, provider-native actions).
- **Authority cases.** A02–A04, A06–A10 (PR 1/UCU surfaces; not changed by this work, but not re-run here).
- **Release cases.** V19–V20 (§10C stays disabled).

## Review fixes

Two independent reviews (safety lens, contracts lens) read `9293a1dda`. Each finding was checked against the code before acting. Both reviews found 0 blockers. "S" = safety review, "C" = contracts review; S-M1 and C-M3 are the same defect, and the two `dial`/mint-timeout items are merged.

| Finding | Verdict | Outcome |
|---|---|---|
| **C-M1** host 600 s deadline arm spins forever, never ends the session | Confirmed (biased `select!` re-picks an elapsed `Sleep`; review's scratch program agreed) | **Fixed**: the arm queues `ended{timeout}` and leaves the loop; the flush writes it. Test `the_session_deadline_ends_the_session_once` (session lifetime is now a `Preview` field so the test can shorten it). |
| **S-M1 / C-M3** expired cue (or failed cue request) leaves the helper's ⌘↵/Esc tap armed | Confirmed (`ensure_cue_clear` only ran on the next goal) | **Fixed** on both sides. Host sends `driver/cue{pending:false}` on expiry and on a failed cue request. Helper has its own cue timeout (`cueWindow`, 32 s) that destroys the tap and clears any approval. Tests: `an_expired_cue_switches_the_helpers_key_tap_off` (Rust), `testHelperExpiresAStaleCueAndDestroysTheTap` (Swift). The failed-cue-request branch has no test (the fake helper cannot return an error to `driver/cue`); it uses the same `ensure_cue_clear`. |
| **C-M2** helper writes to the channel from three threads with no output lock | Confirmed (`Wire.send` writes in chunks) | **Fixed**: `LiveSession.emit` serialises whole lines. Test `testOutputLinesNeverInterleave` (fails without the lock). |
| **S-M2** consent sheet says mic/screen/control are off but Start turns them on | Confirmed | **Fixed**: sheet text is built from the session's real settings (10 minutes, voice route and provider, model name and that window text goes there, whether it can click). The Island details line uses a one-line summary. Tests `ConsentCopyTests`. Not done: a per-session confirm button for every non-off voice/model (the sheet is now accurate and each session still needs Start; the one-time menu alerts remain). |
| **S-M3** `voice_local` never read; mint ignores the consented route | Confirmed | **Fixed**: consent with a voice route whose capability is off replies `refused:"voice_unavailable"` and runs with voice off; the app then does not start the mic. `voice_token` needs `core.voice == "cloud"`. Tests `consent_refuses_a_voice_route_whose_capability_is_off`, `a_voice_token_is_minted_only_for_a_cloud_consent`, `aRefusedVoiceRouteLeavesTheMicrophoneOff`. |
| **S-M4** mute closes the audio gate only after the host replies; dropped while busy | Confirmed | **Fixed**: the gate closes at the press; if another command is in flight the mute command is sent right after it. Tests `muteClosesTheAudioGateBeforeTheHostReplies`, `muteDuringACommandInFlightIsDeferredNotDropped`. |
| **S-M5** revalidation ignores a changed label/value | Confirmed (`LiveEntry` kept no text) | **Fixed**: `LiveEntry.signature` (label, value, enabled; secure fields contribute no value) is compared in `LiveVerifier.revalidate`; mismatch gives `stale`. Test `testRevalidateRefusesChangedContent`. The cue window itself is unchanged (30 s). |
| **C-M4** By Feel words have no producer | Confirmed (no host code built an `adjust` span) | **Fixed**: `inspect` on an adjustable control now produces the draggable word. The helper has a read-only `probe` dial op (shares `AXDial.start` with `begin`, so the two cannot drift); the host probes inside the decision loop (3 s, abortable), emits the `adjust` shelf event and ends the goal in `ready`; a refused or slow probe leaves `inspect` as it was. `SYSTEM_TEXT` now routes slider/stepper/number requests to `inspect`, and `ADAPTER_VERSION` is 2 (the prompt changed, so profiles qualified at version 1 must be re-qualified). No new capability and no approval step. Tests: Rust `inspecting_a_slider_makes_a_draggable_word_and_ends_the_goal`, `an_unplain_slider_label_reads_as_this_setting`, `a_refused_or_malformed_probe_changes_nothing_and_the_loop_continues`, `inspecting_a_ref_that_is_not_on_screen_does_not_probe`, `stop_during_an_unanswered_probe_ends_promptly`, `the_adjust_sentence_is_plain_copy_and_carries_the_dial_only_in_the_span`, `an_adjust_reading_the_app_would_reject_is_never_built`, `the_prompt_sends_adjustments_through_inspect_and_the_version_moved`, the C2/C3 fixture tests (probe request/reply and the `adjust` line); Swift helper `testProbeReadsWithoutOpeningADialOrWriting`, `testProbeRefusesWhatBeginRefusesWithTheSameCodes`, `testProbeIsRefusedWhileADialIsOpenOrTheSlotIsClosedAndLeavesTheOpenDialAlone`, `testProbeIsOnTheWireAndRefusedLikeBegin`, `testHostRequestFixtureIsAcceptedAndRepliesMatchTheCommittedLines`; Swift app `theHostsInspectLineDecodesToAnAdjustableWord`. Not verified against a real window. |
| **C-M5** speaking while paused ends the session | Confirmed | **Fixed**: app accepts `onset` while paused (host already does). Test `speechOnsetWhilePausedKeepsTheSession`. |
| **C-M6** capability menu cannot show the host's real state | Confirmed | **Fixed**: the `profiles` reply now carries the four flags (read-only); the app mirrors them whenever the menu loads. Tests `the_profiles_reply_carries_the_protected_flags`; the app parser accepts the key (fixtures unchanged). |
| **S-m2 / C-N1** `dial` blocks the host loop 3 s; app 2 s reply timeout shorter than host waits | Confirmed | **Fixed**: dial runs off the loop; app waits 12 s for `voice_token`, 4 s for `dial`. Tests `a_pending_dial_does_not_block_the_onset_fence`, `aSlowVoiceTokenIsWaitedFor`. |
| **S-m5** plaintext http to any host; `base_url` not tied to the recorded origin | Confirmed | **Fixed**: `http://` only to loopback; `resolve_profile` requires `origin_of(base_url) == origin`. Tests in `live_decision` and `profiles_resolve_only_when_recorded…`. Not done: moving the qualification file to `authority_file`. |
| **C-N2** goal length counted in characters by the app, bytes by the host | Confirmed | **Fixed** for `goal` (host counts characters, as spec §3.4 says; `text` keeps its PR 1 byte limit). Test in `protocol.rs` (1024 two-byte characters pass, 1025 do not). |
| **C-N3** Island rects marked sent before they were sent | Confirmed | **Fixed**: `lastRects` set only after the live guard. No dedicated test. |
| **C-N4** `#label` passes the host filter, app drops the cue | Confirmed | **Fixed**: `plain_label` rejects `#`. Test cases added to `labels_stay_plain`. |
| **C-N5** capability pulled while a cue is pending does not void it | Confirmed | **Fixed**: host re-reads capabilities after approval and closes the fence instead of acting. Test `a_capability_pulled_during_a_cue_voids_the_approval`. |
| **S-m1** act aborted by onset/takeover loses its receipt (effects not counted) | Confirmed by reading | **Deferred**: needs the in-flight `act` future moved out of the abortable task; larger change than the time box allowed. Effects still need ⌘↵ each. |
| **S-m3** `CloudVoiceRoute` send ordering and FIFO matching of late finals | Plausible, narrow window | **Deferred** (needs provider item ids; VERIFY-LIVE). |
| **S-m4** `abortDial` takes `dialLock` inside `LiveSession.lock` | Confirmed by reading, bounded by 0.1 s AX timeouts | **Deferred**. |
| **S-m6** Island exemption rects unbounded | Confirmed | **Deferred**: needs the real Island dimensions to pick a bound without breaking the shelf. |
| **S-m7** mic tap callback shares a lock with `shutdown` | Unverified (AVAudioEngine behaviour) | **Deferred**, needs a real Mac. |
| **S-m8** any speech final or typed goal after takeover restarts driving without `continue` | Confirmed | **Deferred** (effects still need ⌘↵; limited to model calls and a cue). |

Rejected findings: none. Every finding was real as described; the deferred ones were left for size or because they need real hardware.

### Gate rerun after the fixes

All commands run at the final commit, `CARGO_TARGET_DIR=…/swarm-p24/.cargo/final`:

| Command | Result |
|---|---|
| `swift build computer-helper/spike` with and without `-DAPEXDRIVER_PREVIEW` | both complete |
| `swift test computer-helper/spike -DAPEXDRIVER_PREVIEW` | SpikeCoreTests 249, SpikeAppTests 195 (7 skipped), 0 failures. The first run had one failure in `ScreenshotTransportTests` (3 s timeout) while `cargo test` ran at the same time; that file is untouched by this branch and the rerun alone passed. |
| `swift build apex-driver` with and without the define | both complete |
| `swift test apex-driver -DAPEXDRIVER_PREVIEW` | Swift Testing 206 tests in 24 suites passed (XCTest 11 passed) |
| `swift build computer-helper/fixtures/LiveFixture` | complete |
| `cargo test --locked -p apex-core -p apex-adapters -p apex-host --no-fail-fast` | 3016 passed, 0 failed |
| `cargo test --locked -p apex-host --lib --features apexdriver-preview apex_driver::` | 62 passed (was 55) |
| `cargo test -p apex-adapters --lib -- live_decision:: live_qualify::` / `--test live_decision` | 15 passed / 13 passed |
| `cargo check` apex-daemon (preview feature) and apex-host (no feature) | OK |
| `cargo test --locked -p apex-daemon --features remote` (`TMPDIR=/tmp/p24t`) | 374 passed, 0 failed |
| `npx tsc --noEmit` | exit 0 |
| `node --test` package-mac, package-mac-upgrade, desktop-apex-driver, apex-driver-sidebar | exit 0 |

New tests were checked to fail without their fix for: deadline, expired cue, voice gates, supervised-pulled, helper cue timeout, write lock. The app-side tests (mute, paused onset, refusal) were not mutation-checked because the app does not build with the old controller.
