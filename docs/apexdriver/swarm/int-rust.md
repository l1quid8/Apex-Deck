# int-rust · Rust tier integration report

## Merged lanes
`git merge --no-ff` in order r1, r2, r4, r3. All four exited 0 in `status.txt` and had commits and reports; nothing is missing.

## Conflicts resolved
None. All four lanes merged without conflicts. r4's two `mod` lines and r3's rewrite of `mod.rs` merged cleanly, and `mod capabilities; mod voice_token;` sit above `#[cfg(test)] mod tests;`.

## Stubs removed
- `SWARM-STUB(r1)` in `apex-adapters/src/live_decision.rs`: the `computer_live_stub` module is deleted. The file now has `pub use apex_core::computer_live::{decode_proposal, Observation, Proposal, ProposalError, Receipt}`.
- `SWARM-STUB(r1/r2/r4)` in `apex-host/src/apex_driver/decision.rs`:
  - The local `Proposal`, `Receipt`, `Observation` and `profile_id` are replaced by `apex_core::computer_live`.
  - The local adapter types and the `adapter_decide` stub are replaced by `apex_adapters::live_decision` and `live_qualify` (`QualRecord`, `load_records`).
  - `caps_*` and `mint` are replaced by `capabilities::{current, set, clear_all}` and `voice_token::mint`. `mod.rs` calls them directly.
  - `Deps::production` now makes the real model call. Before, it always returned `Transport`.
- `decision.rs` now has `parse_observation`, `has_ref`, `label` and a hand-written `act_json`. The real `Proposal` has no `Serialize`, so `act_json` matches on `Verb`.
- `tests.rs` gets small constructors (`click`, `finish`, `point`, `replace_field`) and `Decision.usage`. The fake helper's observation JSON already matched the real strict `Observation`.
- The `#![allow(dead_code)]` lines in `capabilities.rs` and `voice_token.rs` are removed. No new warnings come from `apex_driver/`.

## Deviations kept and why
- r1: all kept. They are strictness choices inside §3.1 and don't conflict with other lanes. Swift parity (h5) must be proven by the final integrator through the shared fixture.
- r2:
  - `qualify` has an extra signature (config, key, cancel) and returns a `Result`. Kept, because it needs those inputs.
  - Non-streaming only. Kept; §3.4/§4 allow it.
  - `driver-qualifications.json` is a flat JSON array of `QualRecord`. This is now the canonical layout. I removed r3's `{"records":[…]}` fallback by using r2's `load_records`.
- r3:
  - `dial_op` is the wire key for the dial sub-operation. Kept: a5 sends `dial_op` and the §3.4 `op` key collides with the command name. §3.4 should be amended.
  - The `dial`, `voice_token` and `refused` reply states are kept; a5 handles them.
  - `ALLOW_IMAGE=false` is kept (fail closed) until a per-profile image allowance exists.
  - `driver/target` is called after consent only if `decide` is on. Kept.
  - The byte-based 1024 limit on `text` and `goal` is kept (PR 1 behaviour).
  - Shelf label rules and the 30 s cue expiry are kept.
- r4:
  - `supervised` is refused without `decide`, and `decide=false` clears `supervised`.
  - Unknown keys in `driver-capabilities.json` mean malformed, so everything is false.
  - Provider key names are `OPENAI_API_KEY` and `GEMINI_API_KEY`. These are still unconfirmed against the Keys UI (see the cross-tier list).
- Added by me:
  - `resolve_profile` and `list_profiles` now require the record's `adapter_version` and `schema_version` to equal the current `ADAPTER_VERSION` and `SCHEMA_VERSION`. A record qualified against another prompt or schema is unqualified. This was r3's request. A test covers it.
  - Fix for a real r3 teardown bug, found because the PR 1 test `disabled_never_starts_helper_and_cutoff_drops_stalled_session_before_save` failed 5 of 6 runs after the merge. Revocation drops the `run` future, and `abort()` on the socket-owning reader and rpc tasks only schedules their drop. The emergency path could return while the app and helper sockets were still open. The new `Closer` guard in `mod.rs` holds dup'd fds and calls `shutdown(Both)` on drop, so both peers see EOF immediately, on normal exit and on cancellation. The test passed 25 of 25 runs afterwards.

## Cross-tier items for the final integrator
- Confirm the Gemini and OpenAI key names that `voice_token` uses against what the Keys UI stores.
- C3: the `dial_op` key, the reply states (`dial`, `voice_token`, `refused`) and the `seq` echo must match a5's client. a5's report says it sends `dial_op`, accepts `island_rects` from `reserved`, and expects one-line replies. These are not proven end to end.
- The host sends `driver/fence` with `island_rects` on every goal, onset, pause, mute and continue. It sends `driver/cue {pending:false}` after any invalidated cue. h6 must tolerate both.
- The host assumes the helper clears its own cue after `driver/confirmed` and closes the fence after `act`.
- The host maps `driver/ended` to `ended revoked`.
- The helper's observation JSON must exactly match the §3.2 keys. The host parses it with `deny_unknown_fields`, and any extra key makes the host report "I lost sight of the window".
- Fixture parity: `docs/apexdriver/fixtures/proposals.json` (84 cases) must be byte-identical to h5's Swift copy. The Rust fixture's note-handling choices (r1 deviations 1–3) need Swift parity.
- §3.4 should document `dial_op`, and the `dial`, `voice_token` and `refused` reply states.
- VERIFY-LIVE items that stay open:
  - r2: `ReqwestTransport` is untested against a real server, and the `tool_choice` and `max_tokens` shapes are unchecked against real providers.
  - r4: the OpenAI transcription session endpoint and the Gemini auth-token shape.
  - r3: the ordering of the real helper's `driver/*` messages.

## Gate results
All run with `CARGO_TARGET_DIR=…/swarm-p24/.cargo/int-rust`:
- `cargo test --locked -p apex-core computer_live`: 12 passed, 0 failed.
- `cargo test --locked -p apex-adapters live_`: 24 passed, 0 failed, 2 ignored in the lib. Also `--test live_decision`: 13 passed.
- `cargo test --locked -p apex-host --lib --features apexdriver-preview apex_driver::`: 50 passed, 0 failed. Before the `Closer` fix the PR 1 emergency test failed 5 of 6 runs; after the fix the suite passed 25 of 25 repeat runs.
- `cargo check --locked -p apex-daemon --bin apex-daemon --features apexdriver-preview`: OK, no `apex_driver` warnings.
- `cargo check --locked -p apex-host`: OK.
- `cargo test --locked -p apex-core -p apex-adapters -p apex-host` (first run): apex-core 168 passed. apex-adapters: lib 686 passed (3 ignored), tests/* all green, `live_decision` 13. apex-host lib: 1795 passed, 1 failed, 19 ignored. The one failure was `print_mode::tests::print_turn_on_full_access_thread_runs_at_read_and_preserves_saved_access` (print turn timed out under a 364 s full-suite load). It passed 3 of 3 in isolation (about 0.8 s). It is unrelated to this change, and I did not run it on the base commit. Result of the rerun of `-p apex-host`: see the line below.
- Rerun of `cargo test --locked -p apex-host`: exit 0. apex-host lib 1796 passed, 0 failed, 19 ignored (240 s), and all its integration tests passed. The `print_mode` test was a load-timing flake, not a regression.

## Known gaps
- The adapter has never been run against a real provider. Nothing in the tier was exercised against a real helper, because there is no helper in this tier.
- Images are never sent to the model (`ALLOW_IMAGE=false`). The profile-based image allowance (§3.2) is undefined.
- If `decide` is turned on after consent in the same session, the target is never bound. A second `driver/target` call would end the reservation, so goals report that no app was found.
- r3's note: after a cancelled call, the next call may wait up to 25 s if the helper stalls.
- Voice token errors reach the app only as `refused: unavailable`.
- No `unmute` event is emitted (r3).
