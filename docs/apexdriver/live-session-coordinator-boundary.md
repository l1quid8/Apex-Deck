# LiveSessionCoordinator: design boundary (for review before PR 1)

Status: proposal for review. This is a document only. Nothing here is coded.
Audience: Wiseup2Riseup and the PR 1 reviewer.
Spec references: `Apex-Deck-UCU-Live.md` Rev 02, sections 03, 06, 07 and 11; `UCU-Live-Verification.md` cases A01-A10, S01-S06, V01-V04.

How to read the citations:
- `path:line` points at code as it is today. I opened every line cited here.
- `Server.swift` is being edited by other PR 0 lanes (trace hooks). Its citations use the committed file at `e2c9a1797`, written `Server.swift@e2c9a1797:N`. In the working tree the same lines sit a few lines lower.
- All other files cited are unchanged from `e2c9a1797`.
- "Proposal" marks anything that does not exist yet.

---

## 1. What the coordinator is

`LiveSessionCoordinator` is a proposed host subsystem in `crates/apex-host/src/apex_driver/` that owns one standalone ApexDriver session from admission to end. It holds the session's identity, its single in-flight model decision, its budgets and its lifecycle, and it talks to the signed helper through its own registration, never through a thread turn. It is started only by a peer-authenticated `ApexDriver.app`, and closing Deck does not end it.

What stays UCU's and is not touched:
- The UCU turn coordinator in `crates/apex-host/src/computer.rs`: `TurnHook::start_diagnosed` (`computer.rs:615-756`), thread generations and revoke (`computer.rs:248-290`), the per-turn `Active` record and `Lease` (`computer.rs:103-115`, `computer.rs:759-770`), the browser link (`computer.rs:130-183`).
- The helper's `TurnRegistry` (thread, participant, grants, Full access) and the `unified/register-turn`, `unified/bind-turn`, `unified/end-turn` methods (`Server.swift@e2c9a1797:157-181`).
- The model's relay path (section 4 below).
- UCU on/off and App permissions (`computer.rs:305-338`).

Spec rule kept: UCU never calls the live coordinator (spec section 03, dependency rule).

## 2. Owns / must never own

| Owns (proposal) | Must never own |
|---|---|
| Session ID and a fresh single-use session nonce | Rooms, threads, participants, `ParticipantId` |
| Verified `ApexDriver.app` instance binding (boot, user, process) | `ChatPane`, `ThreadComposer`, `ConcurrentRoom`, `Room` |
| Provider binding: one model profile, endpoint, audio and visual recipients | Thread voice submission or call submission |
| Intent revision (bumped on speech onset, correction and Stop) | A synthetic Work turn, a `TurnRequest` or a `ComputerTurn` |
| The single decision slot: at most one in-flight model decision | UCU thread grants ("Allow for This Work Thread") |
| Budgets and deadline (requests, effects, seconds, bytes) | UCU Full access, prompt-free stamp, assistant Full stamp, Away mode |
| Lifecycle state (section 8) | Mic authorization or the audio engine (the app owns the mic) |
| Stop commit and the end record | Credentials, observations or receipts of any other session or turn |
| Its own receipts, sent only to its own `ApexDriver.app` | Room events, work feed, provenance receipts for room commands |

## 3. Forbidden imports

The coordinator module (proposed `crates/apex-host/src/apex_driver/`) must not name any of these. All are real today:

| Forbidden | Where it lives | Why |
|---|---|---|
| `apex_core::concurrent::ConcurrentRoom`, `TurnLifecycleHook`, `HeldWorkPost` | `crates/apex-core/src/concurrent.rs:229`, `:210` | Room scheduler and turn hooks are UCU's path |
| `apex_core::room::Room`, `RoomEvent`, `RoomSnapshot` | `crates/apex-core/src/room.rs:654` | No room state, no room events |
| `apex_core::{ParticipantId, TurnRequest, ComputerTurn}` | `crates/apex-core/src/types.rs:7`, `crates/apex-core/src/participant.rs:19`, `:65` | Thread and participant binding |
| `crate::computer::*` (the UCU turn code: `TurnHook`, `Admission`, `Active`, `Lease`, `BrowserLink`, `registration`, `register_turn`) | `crates/apex-host/src/computer.rs` | Thread-scoped authority |
| `crate::personal_worker` (incl. `personal_worker::browser`, `computer_thread_assistant`) | `crates/apex-host/src/personal_worker.rs`, `computer.rs:5`, `computer.rs:29` | Assistant thread and Deck browser broker |
| `crate::personal_voice`, `crate::live_room_state`, `crate::participant_holds`, `crate::runner`, `crate::command_wake`, `crate::chat_bots`, `crate::bot_copies`, `crate::assistant_*` | `crates/apex-host/src/lib.rs` module list | Thread voice, room streams, holds, runners, agents |
| `crate::Host` | `crates/apex-host/src/host.rs` | Wiring direction is Host to subsystem (AGENTS.md "Host architecture"), not the reverse |
| `apex_adapters::api_tools` (the tool loop, `with_computer`) and `apex_adapters::computer` (relay env) | `crates/apex-adapters/src/api_tools/mod.rs:225-239`, `crates/apex-adapters/src/computer.rs:6-22` | Generic tool loop and turn-token relay |

What the coordinator may reuse (proposal): helper signature verification, the helper socket path and the bounded control RPC. Today these are private functions inside `computer.rs` (`verified_bundle` `computer.rs:409-440`, `socket_path` `:441-448`, `connect` `:451-458`, `rpc` `:469-504`). PR 1 should move them to a shared helper-channel module that both `computer.rs` and `apex_driver/` import, rather than letting `apex_driver/` import `computer.rs`.

Suggested mechanical check for PR 1 (proposal): a unit test in `apex_driver/mod.rs` that walks every `.rs` file under `concat!(env!("CARGO_MANIFEST_DIR"), "/src/apex_driver")` and fails if any non-comment line contains one of the forbidden path fragments above (`ConcurrentRoom`, `TurnLifecycleHook`, `ParticipantId`, `TurnRequest`, `ComputerTurn`, `crate::computer::`, `crate::Host`, `personal_worker`, `personal_voice`, `live_room_state`, `participant_holds`, `api_tools`, `room::`, `thread_id`). Check whole lines, not only `use` lines, so a fully qualified path cannot slip past. Add the reverse test in `computer.rs`: it must not mention `apex_driver`. This is a tripwire, not proof; reviewers still read the diff.

## 4. Why its own registration, not a fake thread

### What the model's click path looks like today

A model's click never passes through the Rust host:
1. The host registers the turn with the helper and gets back nothing but an acknowledgement (`computer.rs:576-580`, `computer.rs:662`).
2. The host hands the turn to the model adapter as `ComputerTurn { relay, thread_id, participant_id, token }` (`computer.rs:673-678`).
3. The adapter adds the helper relay `SpikeMCP` as a stdio tool server and puts the token, thread ID and participant ID in its environment (`crates/apex-adapters/src/api_tools/mod.rs:225-232`, `crates/apex-adapters/src/computer.rs:6-22`).
4. The relay connects to the helper socket itself, sends `unified/bind-turn` with those three values, then forwards every `tools/call` line straight through (`computer-helper/spike/Sources/SpikeMCP/main.swift:26-42`).
5. The helper accepts `bind-turn` from any connection that knows the token; it does not check the peer (`Server.swift@e2c9a1797:174-181`, `TurnRegistry.swift:76-83`).

So the host sees registration and Stop, never individual actions. ApexDriver's spec needs the host to validate each decision and the helper to accept only a validated proposal (spec section 03, path 3). It cannot reuse this relay path.

### What `register` binds today

`TurnRegistry.register` (`TurnRegistry.swift:56-75`) stores a `Turn` (`TurnRegistry.swift:10-27`) keyed by token, binding:
- thread ID and participant ID (`TurnRegistry.swift:42-48`, `:71`);
- effective access `read|ask|edits|full` (`TurnRegistry.swift:59`);
- `assistantFullAccess`, only for `assistant:` threads at Full (`TurnRegistry.swift:61-62`);
- `promptFree`, only at Full (`TurnRegistry.swift:63-64`);
- the daemon control connection (`control`) and `grantScope` (`TurnRegistry.swift:60`, `:72`).

The host sends these in `registration` (`computer.rs:550-566`). `grantScope` is `instance:generation` (`computer.rs:271-273`), where the generation is per thread and bumps on revoke (`computer.rs:277-284`).

### What would go wrong if ApexDriver faked those

| Faked field | What goes wrong | Where |
|---|---|---|
| Thread ID | "Allow for This Work Thread" grants are keyed by thread and scope. A reused or colliding fake ID inherits remembered app grants. | `TurnRegistry.swift:28-31`, `:73`, `:117-118`, `:141-144` |
| Thread + participant | A new registration ends every older turn with the same pair and stops its latches. A collision with a real thread kills a real UCU turn. | `TurnRegistry.swift:68-70` |
| Access `full` | Full skips the app prompt, may target the helper's own bundle and keeps Away mode holding the Mac awake. Violates I3. | `TurnRegistry.swift:122-132`, `:160-170`, `SpikeCore/Core.swift:82-89`, `Server.swift@e2c9a1797:42` |
| Stop | Helper-side stop sends `unified/stop`, which the host turns into `room_stop` on that thread: runner pause, approval rejection, room runtime stop. A fake thread drags room machinery into a desktop stop. | `Server.swift@e2c9a1797:65-74`, `computer.rs:723-729`, `crates/apex-host/src/host.rs:2854-2877` |
| On/off | Turning UCU off revokes every thread at once. A fake-thread session would die with UCU, breaking A01 (each product switch revokes only its own). | `computer.rs:305-310` |
| Token | The token ends up in a model subprocess environment and binds from any same-user connection. Spec: legacy tools cannot bind a Live token. | `crates/apex-adapters/src/computer.rs:12-22`, `Server.swift@e2c9a1797:174-181` |
| Receipts and prompts | Consent text names an agent and a thread; room commands for assistant rooms require provenance receipts. A session has neither. | `Server.swift@e2c9a1797:347-351`, `crates/apex-host/src/command.rs:746-754` |

### What a separate registration must bind (spec invariant I1, proposal)

A new helper record, held outside `TurnRegistry`, so `stopAll`, `isFullAccess`, `hasActivePromptFree` and thread grants never see it:
- owner kind `DriverSession` (never `ThreadTurn`), protocol version;
- host boot ID and logged-in console user;
- verified `ApexDriver.app` instance (audit token derived identity, not PID);
- session ID and single-use session nonce;
- policy revision, action profile (Preview in PR 1; no Full, no prompt-free);
- target process and window identity;
- selected model and audio/visual recipient fingerprints;
- data grants, deadline and budget;
- per action: one intent revision.

No thread ID, no participant ID, no grant scope. Registration arrives only on an `authenticatedDaemon` connection (`TurnRegistry.swift:244-270`) and is refused if the desktop reservation (section 6) is not free.

## 5. Admission: who may start or steer a session

### Why `Need::Never` is not enough

`Need::Never` is checked only for `Trust::Device` connections, that is remote paired phones. The file says so: "Only `Trust::Device` connections are checked; the desktop (`Local`) and LAN phones (`Token`) keep full access" (`crates/apex-daemon/src/authority.rs:4-6`). The refusal is `"not allowed from a remote device"` (`authority.rs:203-208`), applied only in the `Some(guard)` arm (`crates/apex-daemon/src/protocol.rs:881-891`). Local and token callers on macOS reach `None => Ok(())` (`protocol.rs:880`).

`Trust::Local` is "stdio and the local socket: whoever can reach them is the user" (`protocol.rs:281-283`). The daemon's socket checks only the peer's user ID (`crates/apex-daemon/src/ipc.rs:72-85`). So Deck's renderer, the CLI, an SSH session that reaches the socket, a mod and any same-user process all look the same to the daemon.

Today's UCU commands are classified like this: status and on/off are `Need::Paired`; setup and cursor commands are `Need::Never` (`authority.rs:157-160`). A paired phone can switch UCU on.

The welcome message's capability list goes to every caller (`protocol.rs:536-549`). Advertising `apex_driver_v1` there says what the host supports. It grants nothing.

### What admission must require (proposal)

ApexDriver control and capture calls must require all of:
1. A peer-authenticated `ApexDriver.app` identity from the connection's kernel audit token: code signature valid, Developer ID team, the expected ApexDriver bundle identifier, hardened runtime, no `get-task-allow`. The repo already has this primitive for the Deck UI: `crates/apex-provenance/native/peer.m:10-30` (audit token, `SecCodeCopyGuestWithAttributes`, requirement check, runtime flags), used from `crates/apex-provenance/src/main_unix.rs:42-75`. Reuse it; do not trust PID or argv alone.
2. The peer's user is the active console user, and the console session is unlocked. The helper already has this check (`Server.swift@e2c9a1797:28-33`).
3. A fresh session nonce for every call after start, bound to that app instance.
4. The ApexDriver rollout gate on in service, helper and app (spec section 11).

Start additionally needs a deliberate native gesture in the HUD (spec section 06, admission). The Deck sidebar launcher may only ask for the HUD to be revealed. It carries no goal, no target and no grant.

### Caller classes

| Caller | Trust today | May (proposal) | May not |
|---|---|---|---|
| `ApexDriver.app`, peer-authenticated | none yet | Start, consent, steer, mute, text, Stop, end its own session | Use another session's nonce; act on Deck, the helper or itself |
| Deck renderer | `Trust::Local` | Ask to reveal the HUD | Start, steer, pass a goal, read session evidence |
| Mod | runs on this Mac; mod commands are `Need::Never`, so local only (`authority.rs:174`) | Nothing | Anything ApexDriver |
| LAN token phone | `Trust::Token`, full access (`authority.rs:4-6`) | Nothing | Start, steer, reveal |
| Paired remote phone | `Trust::Device` | Nothing (`Need::Never`) | Anything ApexDriver |
| SSH or local socket caller, CLI | `Trust::Local` | Nothing | Anything ApexDriver |
| AppleScript, URL scheme, Dock, menu, shortcut | handled inside `ApexDriver.app` | Reveal the HUD | Start or grant without a native gesture |
| A model, MCP tool or UCU agent | n/a | Nothing | Any ApexDriver call |

Stop is the one exception that should be easy: any authenticated `ApexDriver.app` instance may stop, because Stop only removes authority (see open question 3).

## 6. Desktop reservation vs the helper's action slot

### How it works today

Two separate locks guard the desktop:
1. **The action slot, `activeID`.** Every `tools/call` that is not a browser broker call tries to take `activeID`. If it is held, the call polls every 50 ms for up to 8 seconds, then fails with `action_busy` (`Server.swift@e2c9a1797:268-281`). The slot is released when the action finishes (`Server.swift@e2c9a1797:284`). This wait is blind to owner: a second call from any turn waits.
2. **The writer lease, `ActionLease`.** A turn that can control claims the lease on every call except `list_apps`, reads included (`Server.swift@e2c9a1797:495-497`). Another owner gets `action_owner_busy` for up to 60 seconds after the holder's last operation (`ActionLease.swift:4-18`). It is released on turn end or disconnect (`Server.swift@e2c9a1797:140`, `:170`) and on any new registration if the holder's turn is dead (`Server.swift@e2c9a1797:162-163`). Read-only turns never claim it (`ActionLease.swift:4-5`).

Browser broker calls (Deck's own background browser) are routed before both, off the action queue (`Server.swift@e2c9a1797:264-267`, `:312-345`).

### Where the reservation must sit (proposal)

A new helper-side `DesktopReservation` with one owner at a time: a UCU token or a Live session ID.
- Check it **before** browser broker routing and **before** the 8 s busy wait, inside the same `activeLock` section that assigns `activeID` (`Server.swift@e2c9a1797:264-276`). While a Live session holds it, a UCU call gets an immediate scoped refusal (proposed code `desktop_reserved`), not an 8 s wait.
- Recheck it on the action queue just before `call` runs (`Server.swift@e2c9a1797:282-286`), so a call that queued before the reservation is still refused.
- Live reservation is granted only if `activeID` is nil, the lease has no live owner, and no prompt-free Away turn is active (`TurnRegistry.swift:166-170`). Otherwise ApexDriver gets busy at once. It never waits and never evicts.
- A new UCU `register-turn` must not release a Live reservation (unlike the dead-owner lease release at `Server.swift@e2c9a1797:162-163`).
- ApexDriver never enters the 8 s busy loop.

What each side sees:
- UCU agent while ApexDriver holds the desktop: immediate `desktop_reserved` (proposal). Today the nearest result is `action_busy` after 8 s.
- ApexDriver while a UCU turn is acting or holds the lease: immediate busy with a short reason in the HUD and a Try again button.

### Who wins: options

| Option | Effect | Trade-off |
|---|---|---|
| A. First holder wins, both directions busy at once | Matches spec I2 and section 06 step 2 ("Never take over another owner's operation") | A UCU turn that holds the 60 s lease between steps can block ApexDriver for up to a minute |
| B. ApexDriver preempts UCU | The person at the Mac always gets the desktop | Cancels a thread's work; violates I2 |
| C. UCU always wins | Deck agents never see busy | ApexDriver unusable while any agent is idle-but-leased |

Recommendation: **A**, plus one refinement: an idle UCU lease (no `activeID`, no call in the last few seconds) still counts as busy, and the HUD says which kind of owner holds it ("A Deck agent is using the desktop"), without naming the thread. Whether to block Deck's background-browser calls too while a Live session is reserved is open question 2.

## 7. The direct local Stop and the speech-onset fence

Spec rule (section 03): Stop and speech onset reach the helper's dispatch fence without waiting on the coordinator, the model channel or the action queue.

### Today's stop paths

- **Deck thread Stop.** `room_stop` calls `computer.revoke(thread, participant)` (`host.rs:2854-2856`). Revoke bumps the generation and drops the `Active` record (`computer.rs:277-290`). Dropping it shuts the control socket (`computer.rs:117-124`). The helper's read loop ends and its cleanup ends the turn and releases the lease (`Server.swift@e2c9a1797:139-146`). `TurnRegistry.end` stops the turn's latches (`TurnRegistry.swift:112`).
- **Helper-side stop, `stopIsolatedRun`.** Clears cursor overlay, stops every activity latch, releases the lease and Electron access, stops every turn and sends `unified/stop` to each daemon control connection (`Server.swift@e2c9a1797:65-74`). It runs on Away takeover, screen lock, session resign, sleep and quit (`SpikeApp/main.swift:37`, `:39-43`, `:71`, `:79-80`). It is global: it ends every turn, not one owner.
- **Per request cancel.** `notifications/cancelled` marks one request ID cancelled on that connection's latch (`Server.swift@e2c9a1797:151`).
- **The fence itself.** `Latch` has its own lock, separate from the action queue (`SpikeCore/Latch.swift:39-55`). `stop()` sets `stopped` and bumps the epoch (`Latch.swift:56-61`). `dispatch` checks, validates, checks again, then posts (`Latch.swift:173-179`). A stop between the second check and the post is not caught; the spec says the same (section 06, stop semantics).
- **Physical input.** The activity tap feeds every latch (`SpikeApp/Input.swift:24-33`), and `check` refuses on human input during an action (`Latch.swift:180-189`). This path is already local.

### What is missing for ApexDriver (proposal)

1. **A direct ApexDriver-to-helper connection.** Today the helper trusts only `authenticatedDaemon`: an `apex-daemon` in `serve` mode whose code hash matches the daemon inside the same Deck bundle (`TurnRegistry.swift:237-270`). There is no way for another signed app to be recognised. PR 1 needs a separate check, for example `authenticatedDriverApp`, using the same audit-token approach with the ApexDriver requirement. It must not widen `authenticatedDaemon`.
2. **A stop and fence verb set only.** That connection carries Stop, speech onset, mute and nothing that creates authority. No registration, no capture, no action.
3. **Owner-scoped stop.** `stopIsolatedRun` ends everything. ApexDriver Stop must end only its session. Lock, sleep, quit and Away takeover should still end both (spec section 06 preemption list), so `stopIsolatedRun` must also end Live sessions.
4. **A soft fence for onset.** `Latch.stop()` is terminal until `start()`. Speech onset must close dispatch for the current intent revision without ending the session. Proposal: a Live dispatch arbiter with an intent-revision epoch; onset bumps it; every effect checks it inside one critical section with the post.
5. **Stop commit serialized with final admission.** One lock that both "admit this post" and "commit stop" take, so the trace can say who won (S02).
6. **No answer needed.** Stop is fire and forget from the app's side; the helper commits locally and tells the coordinator afterwards.

## 8. State machine

From spec section 06. "Closes first" means the transition revokes or fences authority before anything else happens.

| From | To | Trigger | Closes first |
|---|---|---|---|
| (start) | Requested | Native gesture in HUD | - |
| Requested | Reserved | Local admission and the exclusive desktop slot | - |
| Reserved | Consent | Verified helper | - |
| Consent | Observing | Consent bound | - |
| Observing | Deciding | Eligible view | - |
| Deciding | Observing | Inspect or stale read | Discards the view |
| Deciding | Reviewing | One permitted proposal | Dispatch disabled, screen publication suspended |
| Reviewing | Rechecking | Approved once | Old input epoch retired |
| Rechecking | Observing | Changed before dispatch | Approval consumed and discarded |
| Rechecking | Executing | Valid writer and target | - |
| Executing | Verifying | Receipt | - |
| Verifying | Observing | Expected result | - |
| Deciding, Reviewing, Executing, Verifying | Steering | Speech onset or correction | Yes: fence current intent revision, withdraw pending approval |
| Steering | Observing | Final and reconciled | - |
| Steering, Verifying | Suspended | Unclear, partial or unknown effect | Yes: non-actuating |
| Suspended | Observing | Explicit local resolution | - |
| Deciding | Listening | Task complete | Writer lease released |
| Listening | Observing | New in-scope goal | New lease required |
| Listening | Ending | Close | Yes |
| Any | Ending | Hard Stop, takeover, denied authority, lock, lost control channel, expiry, budget exhausted | Yes: dispatch and audio gates close before cleanup |
| Ending | (end) | Cleanup done | Reservation and lease released last |

PR 1 has no real control: states after Consent run only with controlled signals and mock sinks (spec section 11).

## 9. What PR 1 must prove before it merges

- [ ] A01: UCU off revokes only UCU; ApexDriver off revokes only ApexDriver; the global cutoff revokes both before persistence, including with a simulated save failure.
- [ ] A02: start and steer from LAN token phone, paired phone, SSH or local socket, Deck renderer, mod, AppleScript, URL and replay are all refused before any data or effect. Launcher reveals the HUD only.
- [ ] A03: substituted app instance, model profile or endpoint rejected; a thread token or room ID offered as a session credential rejected.
- [ ] A04: existing UCU Read, Plan, Ask, Edits and Full tests pass unchanged; a session started with remembered thread grants, Full and assistant grants present inherits none of them.
- [ ] A05: UCU actions, an idle leased thread, a queued action, Away and ApexDriver consent raced in both orders: one owner, immediate busy, no hung or cancelled room.
- [ ] A06: browser broker call, legacy MCP call and a second Full user during the Live card are refused before routing.
- [ ] A07: closing a Deck thread or removing a participant neither ends nor grants the session; revoking the session profile stops only the session.
- [ ] A08: control channel dropped with data channel open closes the data channel; reconnect with retired identity rejected.
- [ ] A09: writer lease expiry during deliberation or approval is not extended by frames or heartbeats.
- [ ] A10: Full turn attempts on the helper, Deck, ApexDriver, protected surfaces and credential fields all denied with content-free reasons.
- [ ] S01: HUD Stop, menu Stop, double Escape and local voice stop each recorded separately with inference held open; UCU thread Stop tested separately; no cross-owner effect.
- [ ] S02: cancellation injected at each point; the trace names the winner; zero new effects after stop commit.
- [ ] S03: interruption between mouse down and up releases only agent-owned state.
- [ ] S04: external input while dispatch is pending ends control; tap recovery grants nothing.
- [ ] S05: lock, sleep, user switch, app quit, helper or daemon kill: nothing resumes.
- [ ] S06: saturated capture, stalled writer and hung AX query together: Stop is still local, request-to-commit delay reported.
- [ ] V01: menu, Dock, shortcut and Deck launcher start one HUD with Deck UI closed; no room created.
- [ ] V02: threaded work and ApexDriver observation side by side; only conflicting desktop calls get busy; UCU thread regressions pass.
- [ ] V03: repeated reveal and minimize produce no duplicate session and no Deck window activation.
- [ ] V04: the HUD never steals target focus or consumes synthetic clicks.
- [ ] The forbidden-import test (section 3) is in place and passes.

U01-U05 are also PR 1 exit cases (spec section 11) but belong to the HUD lane.

## 10. Open questions for Wiseup2Riseup

1. **Who wins the desktop?** Recommendation: first holder wins, both sides get an immediate busy, no preemption (option A).
2. **Does a Live reservation also block Deck's background-browser calls?** Recommendation: yes in v1, refuse them immediately with `desktop_reserved`; relax later only if a test shows the browser can never reach the consent UI.
3. **Should Stop need the session nonce?** Recommendation: no; any peer-authenticated `ApexDriver.app` may stop its owner's session, because Stop only removes authority. Steering needs the nonce.
4. **Where does the session live if the daemon restarts?** Recommendation: nowhere; a daemon restart ends the session and the helper expires it on its own watchdog.
5. **May a LAN token phone or paired phone reveal the HUD?** Recommendation: no; only local surfaces (launcher, Dock, menu, shortcut) reveal it.
6. **Should PR 1 move helper verification and RPC out of `computer.rs` into a shared module?** Recommendation: yes, as a no-behaviour-change refactor in its own commit, so `apex_driver/` never imports UCU turn code.
