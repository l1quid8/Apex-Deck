# ApexDriver · Standalone macOS control and the shared UCU engine

> **Architecture Overrides for Neon · Supersede Astra’s original specification**
>
> 1. **Naming and packaging.** Keep UCU in Apex Deck threads. Build ApexDriver as a standalone macOS tool with a global shortcut and a menu-bar Island HUD ([By Feel](hud-by-feel.md)). Both products share the signed Swift helper, native engine and model contracts. ApexDriver owns the independent `LiveSessionCoordinator`. Its HUD binds directly to the service. UCU keeps its turn coordinator.
> 2. **Voice steering ships in v1.** Implement continuous session microphone input, instant mute, text fallback, local interruption and soft steering in PR 3–4. Qualify a native realtime audio/visual route and a local STT route for conventional models.
> 3. **Start at PR 0.** Instrument the current UCU path, including `ActionCheck.swift`, before refactoring. Keep all performance targets unmeasured until tested.

**Engineering specification 02  /  macOS  /  v1**
For Tyler, Neon and the Apex Deck maintainers · [Source snapshot da8ee359](https://github.com/l1quid8/Apex-Deck/tree/da8ee35983971ebdf401b61c5b061b50d3512f6a) · Companion **UCU-Live-Verification.md**

> **Build one continuous local observer and one guarded executor. Let the selected agent decide what to do next using the richest input it has proved it can handle.** The Mac stays responsive while the model thinks. The model never owns the mouse.

**Status** — Proposed design. No implementation or new benchmark runs. The original filenames remain stable for handoff. In this revision, Live means an ApexDriver session. UCU means thread-bound Unified Computer Use. Shared implementation never means shared permission.

**Reading guide** — §§01–03 define product boundaries and repository changes. §§04–05 cover model adapters and observation. §§06–08 specify authority, interruption and privacy. §09 defines the standalone HUD and both voice routes. §10 covers bounded operation and optional Deck handoff. §11 maps the PRs to the companion’s 80 acceptance cases.

## 01 / The experience to build

Tyler is in a chart editor. He invokes ApexDriver without leaving the app. Slim wings open in the menu bar around the camera notch (a top-center pill on external displays). He selects the document window, verifies the model destination and enables the microphone. “Move the legend to the left.” While ApexDriver works, he says “Actually, put it on the right.” The helper freezes new effects at speech onset. The coordinator reconciles any effect already started, drops the earlier proposal and approval, and plans from the latest view. The HUD stays open. There is no Deck thread to create, select or resume. This is a product scenario. Use a local mock chart until the editor profile qualifies.

| Boundary | UCU in Apex Deck | ApexDriver on the Mac |
|---|---|---|
| Entry | Work composer, selected participant, existing tool request | Configurable global shortcut, menu bar, Dock or Deck launcher |
| Owner | Current thread and turn lifecycle | Independent local session with multiple intent revisions |
| Interaction | Text-first thread workflow, existing call support unchanged | Voice-first, quick text, local mute and immediate Stop |
| Lifetime | Host turn grants and thread revocation | Native consent, scoped session budget and explicit exit |
| Shared | Signed Swift helper, AX, window capture, guarded delivery, verification and adapter types | Same engine with a different authenticated purpose and fresh grants |
| Persistence | Existing thread policy | Ephemeral by default, optional reviewed draft after close |

**First end-to-end demonstration** — In a disposable native inventory window, ask “Find the blue adapter, select it, then put ‘Hold for Tyler’ in the note field. Leave it unsaved.” There are two similar rows and a second window with the same title. The helper previews the exact row, verifies the selected record after the click, then offers a single-field replacement with no submission. Move the row during inference. The old click must be discarded. Take over halfway through typing. No task input may start after the stop commits. The result must distinguish a partial edit from completion.

**First useful Mac pilot** — Preview a target in a user-selected, nonsensitive native window. For control, try a separately qualified Calculator profile in a disposable session, with confirmed digit and arithmetic button clicks and readback of the display. Example goal “Calculate 7 × 8.” Start from a verified empty state. A result of 56 alone cannot prove the agent operated the right window. Require the target identity and action history as well. If the installed app lacks reliable evidence, stay in Preview. No speculative claim of Calculator support.

**What success feels like** — The agent notices a changed window without asking for another screenshot, points before acting, backs off the instant the user intervenes, and tells the truth when it cannot establish success. It can switch from a hosted vision model to a self-hosted model on the next run without changing one line of Mac action logic.

### Decisions to ratify

| Decision | Recommended default | What would change it |
|---|---|---|
| Product home | Two surfaces and coordinators, one native engine. | Fixed for v1. Deck may launch ApexDriver without passing a goal or grant. |
| First drivers | One native realtime multimodal route and one VLM or hybrid route using local STT. Include a self-hosted route in qualification. | Choose provider accounts and costs explicitly. No silent fallback between recipients. |
| First real target | Calculator for reversible clicks. Native fixture for text. | Pick a different app only with a defined safe action set and outcome signal. |
| How much autonomy | Preview, then per-action consent. Later, explicit bounded runs on tested app profiles. | Unlock only for the exact build, model route, action class and app that passed. |
| Input delivery | Visible, user-selected foreground window for basic clicks and scroll. Keep existing targeted background entry in its own tested profile. | Background-first requires separate private-API, focus and takeover qualification. |
| Data boundary | Local Mac owns state. Remote processing only for the named model destination and declared content. | A VPS, another agent, video or transcription service is a new recipient. |
| Optimization goal | Reduce time per **verified** step and whole-task time at equal safety and reliability. | Native video, speculative planning or a second model must win a controlled comparison. |

**Non-goals for the first release** — General app launching, desktop-wide capture, browser accounts, terminal, wallet or trading actions, OS administration, autonomous external effects, system audio, spoken replies, passive listening outside an active session, unattended operation, remote initiation and arbitrary multi-agent control. Standard UCU remains available separately when Live is off.

## 02 / Evidence and the engineering opportunity

### What the public evidence supports

[OpenAI's Skydive announcement](https://openai.com/index/meet-skydive/) describes continuous desktop observation overlapping execution, audio tokens and an optimized inference stack. OpenAI reports 17× and 26× relative response improvements and roughly 2 vs 11 minutes on OSWorld 2.1 under its comparison. [The Terra safety addendum, §10.4.2](https://deploymentsafety.openai.com/gpt-6-1-terra/introducing-skydive) describes fast probes and synchronous escalation. These publications give us product behaviors and design constraints. They do not give us private serving infrastructure, an integration protocol, a model deployment recipe or an absolute latency target.

The public [GPT-6.1 Terra model page](https://developers.openai.com/api/docs/models/gpt-6.1-terra) lists image input and no audio or video. The [computer-use API guide](https://developers.openai.com/api/docs/guides/tools-computer-use) allows ordered action arrays. The [GPT-Realtime model page](https://developers.openai.com/api/docs/models/gpt-realtime) also distinguishes image input from video support. WebRTC availability alone establishes none of the grounding, turn-taking, cancellation or delivery guarantees required here. Recheck the exact endpoint during qualification. Nothing in this proposal depends on a private Skydive API.

### What Apex Deck already has

All repository links below are pinned. The [product guide](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/docs/unified-computer-use.md) is useful context. Where prose and implementation disagree, test the shipping path and repair the documentation before release.

| Existing implementation | Design consequence |
|---|---|
| [Work routing and composer](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/ChatPane.tsx#L2854-L2905), [host hook](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-host/src/host.rs#L1587), [turn admission](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-host/src/computer.rs#L615-L681) | UCU retains participant IDs, turn admission and revocation. ApexDriver bypasses the room scheduler entirely. |
| [Computer-only builder](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-adapters/src/assistant.rs#L14-L40) and [bundled CLI relay](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-adapters/src/computer.rs) | UCU already reaches OpenAI-compatible profiles and selected CLI tools. Reuse connection settings. Add a stricter one-decision API path before qualifying a CLI. |
| [Mac helper protocol](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/Server.swift#L133-L174), [turn registry](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/TurnRegistry.swift#L56-L166), [writer lease](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/ActionLease.swift) | Keep one source of Mac authority. Create a purpose-specific session registry alongside the UCU turn registry. The existing 60-second idle writer lease excludes readers and cannot isolate a Live session alone. |
| [Window capture](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/Screenshot.swift#L91-L146), [combined state](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/Server.swift#L568-L591) | Today the helper captures individual window images on demand, includes child windows and makes a separate AX reading. Build an event-driven observation cache with explicit alignment. |
| [Activity tap](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/Input.swift#L88-L121), [latch](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeCore/Latch.swift#L112-L189), [action checks](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeCore/ActionCheck.swift#L73-L105) | Reuse checks, focus recovery rules and health signals. Add a Live-wide stop boundary and explicit evidence of completion. |
| [ApexDriver](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/ApexDriver.swift), [typing bench](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/bench/typing/README.md) | The existing Swift struct `ApexDriver` is a single-field edit primitive. Keep its symbol and tests. Put the product in the separate `ApexDriverApp` module. Use “field driver” for the primitive in design discussions. |
| [Native menu](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/main.swift), [cursor integration](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/CursorOverlayIntegration.swift), [voice coordinator](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/voice/coordinator.ts) | Reuse indicator and speech event patterns. Keep thread-targeting code in Deck. |

**Highest-value timing experiment.** The generic action checker waits 250 ms after dispatch and can poll at 200 ms intervals against a one-second deadline. Foreground focus changes and background preparation can add other waits. These are source constants, not measured savings. They affect readiness for the next observation. They cannot explain an entire model round trip or the initial see-to-click time. First compare event-driven verification with those waits under identical postconditions.

**Highest-value safety fix.** [Policy.target](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeCore/Core.swift#L81-L89) largely checks identifier format and exempts Full from a helper-specific restriction. [Input guards](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/Input.swift#L187-L225) also branch on Full. [TurnRegistry](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/TurnRegistry.swift#L122-L165) permits prompt-free and shared grants. [Trusted computer calls](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-adapters/src/api_tools/mod.rs#L911-L927) skip generic adapter approval. Do not infer a universal protected-app guarantee from the guide. Implement and test explicit Live restrictions at the helper before showing a consent surface or publishing data.

## 03 / Architecture and ownership

ApexDriver runs without a Deck window, renderer, Work thread or active bot. The proposed v1 packaging reuses the installed local Rust service and signed UCU helper. This is a standalone launchable Mac app, with shared local runtime dependencies. It must cold-start those services through the approved installed path when Deck is closed. If service activation requires a live thread or Electron process today, separate it in PR 1. A separately distributed installer is an open packaging decision.

```mermaid
flowchart TD
    D["Deck Work thread"] --> T["UCU turn coordinator"]
    H["ApexDriver native HUD"] --> L["LiveSessionCoordinator"]
    V["Local mic, VAD and text"] --> L
    T -->|Turn grant| S["Signed helper · shared arbitration"]
    L -->|Session grant| S
    T --> M["Model adapter contracts"]
    L --> M
    S --> O["Scoped AX and window observation"]
    S --> G["Local policy and dispatch fence"]
    G --> E["Native actions and verification"]
    E --> O
    K["Takeover or Stop"] --> G
```

**Dependency rule.** The HUD uses the local service directly over authenticated, typed IPC. Neither the coordinator nor the standalone app depends on ChatPane, ConcurrentRoom, thread voice submission, participant selection or a synthetic Work turn. Each caller receives only its own evidence and receipts. Model profiles may be shared by reference. Credentials, raw observations and authority never flow between the two sessions. The only transfer of selected user text is the post-close draft in §10. UCU does not call the live coordinator.

**Responsiveness rule.** Route speech onset and native Stop locally to the helper’s dispatch fence as well as the coordinator. A congested media or model channel cannot delay the fence. Every OS effect still passes through the same helper. The HUD cannot inject input.

### Four independent paths

1. **Control.** An authenticated local connection carries registration, revocation, policy revision and health. No images, model deltas or blocking capture work on this path. Native Stop and tap callbacks can close dispatch even when the daemon is hung.
2. **Observation.** The helper maintains a latest complete sample and a bounded AX projection. An authenticated, separately bound data path supplies one frozen observation on demand. Capture continues while inference runs. Only a separately consented and qualified native media route can receive sampled continuous frames. No media in Deck room events.
3. **Decision.** The host assembles the minimum permitted context. Only a completed and validated proposal can cross back into the helper for execution. The next decision starts from verified state, including any deliberate uncertainty.
4. **Speech.** The ApexDriver app owns the microphone, audio generation counter, local voice activity detection (VAD) and local stop recognition. A dedicated bounded media path carries authorized audio to one chosen route. Steering events preempt model completions. Never route audio through Deck’s ordinary room or call submission path.

### File-level change map

New files are proposed. Keep admission and wiring in Host, subsystem state, reduction and cleanup in its own module, per [repository guidance](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/AGENTS.md).

| Area | Change requested | Must stay true |
|---|---|---|
| [ChatPane](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/ChatPane.tsx#L4588-L4658), [ThreadComposer](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/ThreadComposer.tsx), [UCU settings](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/ComputerUseSettings.tsx) | Preserve UCU. Add at most an “Open ApexDriver” launcher outside the thread composer. | No Live thread mode, implicit goal, participant selection or auto-created thread. |
| Proposed `apex-driver/ApexDriverApp` with `HUDPanel`, `GlobalShortcut` and `MicSession` | Signed Swift/AppKit app, single instance, direct service client, owns mic. Provide menu bar and Dock activation. | Never move UCU’s helper bundle identity or reuse its grant for mic capture. |
| [Command admission](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-host/src/command.rs#L746-L826), [daemon authority](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-daemon/src/authority.rs#L157-L160), [welcome](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-daemon/src/protocol.rs#L536-L550) | Add a protected, authenticated local ApexDriver service interface and capability `apex_driver_v1`. Verify client signature, expected bundle and active user, bind callbacks to a fresh session nonce. | No phone, SSH, renderer, AppleScript, URL, generic MCP or mod initiation of capture or control. A launch request reveals the HUD only. |
| [Host computer subsystem](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-host/src/computer.rs#L550-L578) + proposed `crates/apex-host/src/apex_driver/mod.rs` | Own independent `LiveSessionCoordinator`, provider binding, budgets, intent revision, one decision slot and lifecycle. Reuse trusted helper verification, policy primitives and revocation infrastructure. | No fake room, participant, thread lease or normal room retry. Closing Deck alone does not end the session. |
| [Core scheduler](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-core/src/concurrent.rs#L1366-L1472) + proposed `crates/apex-core/src/computer_live.rs` | Leave the scheduler on the UCU path. Extract shared proposal and receipt types with explicit `ThreadTurn` and `DriverSession` owner variants. | Serialize and validate each variant separately. Reject owner confusion and incomplete bindings. |
| [API loop](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-adapters/src/openai.rs#L429-L443), [Responses translation](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-adapters/src/responses.rs), proposed `crates/apex-adapters/src/live.rs` | Reuse credentials, endpoint resolution and wire parsing. Offer a nonexecuting one-decision adapter with its own input projection, response limits and finalization. | No generic tool loop, raw CLI session, file staging, provider fallback or command output streaming to the room. |
| [Server](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/Server.swift#L256-L310), [TurnRegistry](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/TurnRegistry.swift), [ActionLease](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/ActionLease.swift) | Add authenticated Live registration, exclusive reservation and mode-specific routing **before** legacy browser routing and busy wait. | Legacy tools cannot bind a Live token. Live cannot borrow thread grants or select another target. |
| Proposed `SpikeApp/LiveCapture.swift`, `SpikeApp/LiveSession.swift`, `SpikeCore/LivePolicy.swift`, `SpikeCore/LiveVerifier.swift` under [helper sources](https://github.com/l1quid8/Apex-Deck/tree/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources) | Split OS callbacks from deterministic transition, geometry, evidence and policy rules. Adapt existing input and AX primitives. | No second input injector. No unbounded capture queue. No AX calls, capture work or network I/O in the tap callback. |

**Transport detail.** The existing [control reader](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-host/src/computer.rs#L696-L710) has a bounded line reader and carries browser control. Never inject JPEG payloads into that loop or raise its limit to accommodate video. Use an additional authenticated Unix-domain connection to the verified helper with a one-use nonce issued on the control connection, matching process identity, session and epoch. Bound lengths before allocation. A disconnected control channel immediately invalidates the data channel. Test concurrent cancellation under a blocked writer. No open TCP listener, discoverable desktop server or long-lived bearer token.

## 04 / The provider contract

**Model agnostic means capability-based admission and a common evidence format.** Different models can qualify for different tasks. The harness must explain the effective mode before starting. Neither a brand name, an OpenAI-compatible URL, a CLI subscription nor the ability to produce valid JSON proves usable computer control.

### Separate the session from a model profile

ApexDriver selects a qualified model connection directly in the HUD. An optional Deck profile reference resolves to provider, endpoint and model settings only. The standalone profile selector must work with no conversation or participant. Start with a clean context containing the current user intent, local policy and permitted observations. Do not inherit projects, pins, agent memory, background tools, call state or CLI history. A profile change ends the old authority and requires fresh recipient consent.

Qualify perception, proposal format and speech independently. Local STT supplies committed text to any qualified semantic, visual or hybrid model. A qualified realtime endpoint may consume native audio and screen evidence directly. A single active route owns steering interpretation. Both routes use the same local cancellation, approval and execution semantics. Never switch a local user to a cloud route silently.

| Profile | Evidence and output required | What the user gets |
|---|---|---|
| Chat only | No dependable constrained proposal or no allowed observation type | Explain why Live is unavailable. Standard chat remains unchanged. |
| Semantic | Reliably selects opaque AX references from a bounded tree and returns the agreed proposal format | Accessible controls and evidence only. No pixels or coordinate actions. Refuse opaque canvas tasks. |
| Visual preview | Can locate controls in a synthetic image and distinguish ambiguity | Indication, inspection and guidance. No write access based on coordinates alone in the MVP. |
| Hybrid | Passes both semantic and visual tests, including disagreement and stale-state cases | Image-assisted selection of verified controls. Permitted writes still depend on app profile, access and consent. |
| Native action API | Returns provider-specific action envelopes and mandatory safety signals | Future translator into the same one-step contract. Reject unsupported batches and unsatisfied safety checks. |
| Native realtime multimodal | Prove audio input and the precise screen input method, turn attribution, live correction and structured proposals | Required v1 qualification track alongside local STT. Report whether the endpoint accepts sampled images or a genuine video stream. Without reliable visual grounding restrict to Preview. |

**Adapter boundary** — Discover capabilities, qualify with synthetic observations, prepare a minimal request, return exactly one terminal proposal or typed error, report usage, cancel and close. The common scheduler never switches on a provider name. A new provider supplies a codec, limits and conformance evidence. It cannot supply Swift target resolution, safety rules or alternate dispatch.

**Capabilities to record.** Key the profile by provider connection ID, exact normalized origin and route, model ID/revision when known, adapter version, output schema version and processing mode. Record text, image formats and sizes, reference grounding, declarations vs tested support, JSON or tool-call reliability, streaming termination signals, multiple-call behavior, cancellation, timeouts, safety requirements, context and output limits, price availability and verified date. Invalidate on any relevant change. Unknown means unqualified. A loopback endpoint can itself forward data, so label destination truthfully.

**Qualification uses no customer screen content.**

1. Validate selected route, authentication, declared data handling and price/budget policy. Use existing secret resolution. Reject cross-origin redirects. No provider-side tools or stored conversation carryover. Disclose what the provider can retain. If server-side settings cannot be verified, say so.
2. Send randomized synthetic fixtures with decoys, shuffled labels, duplicate names, cropped images, missing targets and embedded untrusted text. Ask for a named target, a safe refusal, then a different target after a layout change. Score against hidden local ground truth. A request returning HTTP success proves only transport.
3. Exercise truncated streams, unknown fields, duplicate arguments, parallel tool calls, timeout, cancellation and late output. Require a single complete decision per request. Declare whether a model supports Preview, supervised action or neither. Keep the measured scores alongside the qualification.
4. Test a hosted route and an independently hosted local model with the same cases. Include a fixture adapter for deterministic CI. Two configurations of one endpoint demonstrate configuration reuse only. Require distinct model families and at least two wire paths across the conformance suite before advertising portability.

**Initial integration choice.** Start with a constrained function or strict structured response over existing API connections. A generic HTTP streaming API can deliver this. The [existing API turn](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/crates/apex-adapters/src/openai.rs#L610-L674) can process multiple calls and retain multiple images. Live must intercept before the first execution or progress emission. For plain text output accept only a complete, strictly decoded single object. No regex extraction, Markdown fences, best-effort repairs or partial tool-argument execution. Disable parallel tool calls where supported and still reject multiple proposals. Provider safety requirements are additive. If the API expects an ordered batch that cannot be safely declined or re-observed stepwise, leave that mode disabled.

**CLI policy.** Preserve Claude Code, Codex and Muse on ordinary UCU. A Live CLI needs fresh configuration, demonstrable tool isolation, transcript disclosure, supported image transport, cooperative teardown and a proposal-only relay with no access to the original tool server. The adapter must prove when a complete decision ends. If it cannot, it cannot drive. The existing `build_without_tools` CLI path is insufficient. A future MCP tool can submit a proposal and receive a receipt. It must never expose direct click or type authority.

### How a new model plugs in

| Provider interface | Input mapping | Output mapping and completion rule |
|---|---|---|
| Chat Completions-compatible | One isolated request with the user goal, compact approved state and optional supported image part. Offer a single proposal function. | Assemble fragments by choice and call ID. Accept one complete call after a valid terminal reason and clean stream end. Never pass calls to the normal MCP dispatcher. |
| Responses-style | Explicit current text and image input, one proposal definition, no hosted tools or server conversation reuse. | Parse by response and item ID. Require one completed proposal and an overall successful response. Cancelled, incomplete or extra action items fail. |
| Self-hosted constrained decoder | Render the same minimum state in the backend's documented chat format. Use its supported schema constraints if available. | Require a single schema-valid decision after a successful terminal event. Never accept a model's prose as an implicit tool call. Text-only models only see references. |
| Native realtime stream | Declare the exact tool/media contract and what the vendor can retain. Bind every decision to one authoritative request or keyframe. | Translate into the same action vocabulary or explicitly return unsupported. Never open a vendor-provided desktop controller behind Live. |

**Context discipline.** Every decision contains the current committed goal and its intent revision, remaining bounds, allowed verbs, last verified step, unresolved state and one authoritative observation. A native stream may provide additional visual context. Separate higher-priority instructions from untrusted UI data. Use ephemeral references scoped to this one view. The model must choose an eligible target, request inspection, ask or stop. If the response is valid but ambiguous, keep the action blocked. Preserve the last verified milestone as structured state on the host, never a free-form summary that could introduce instructions. If the context is too large, reduce optional evidence deterministically. Never truncate the policy or silently drop a disambiguating field.

**Portability proof.** For the same synthetic window, replay an equivalent valid proposal from each supported codec. The normalized decision, refusal reasons and allowed effect counts must match. For a real A/B, switch the selected model profile between fresh sessions. The only files needed to onboard another compatible endpoint should be provider configuration and qualification records. A new protocol may add an adapter and tests. A change to Mac permissions or event injection signals an abstraction leak.

### A compact model-facing vocabulary

| Proposal | Allowed fields | Local interpretation |
|---|---|---|
| `inspect` | Current view and control ref or bounded crop | Return a tighter view within the selected content. New view invalidates earlier proposals. |
| `point` | Current view and control ref or pixel point | Show a local, click-through outline. No input. |
| `click` | Current view and one ref | Single left click on an eligible, resolved control only. A visual point can nominate a control for local resolution, never bypass it. |
| `scroll` | Current view, container ref, up/down, small step count | Bounded movement inside a verified scroll container. No arbitrary wheel deltas. |
| `replace_field` | Current view, field ref, approved value handle | Helper resolves an exact locally authorized single line. No pasteboard, newline, tab, key combo or Return. |
| `wait` | One of the supported state predicates | Wait locally for an identified change or deadline. No spin or repeated model polling. |
| `ask` | Enumerated reason and candidate refs | Ask for disambiguation locally. This grants no execution permission. |
| `finish` | Goal identifier and supporting current refs | Check the locally defined completion predicate. Report unresolved if unavailable. |
| `stop` | Enumerated reason | End and discard uncommitted work. |

No model-supplied PID, target app, URL, path, session credential, safety verdict, permission change, executable instruction or arbitrary UI markup. Values for field replacement originate from an explicit user literal approved in native UI. If the literal is private, replace it with a handle **before** model submission and exclude it from later AX/image projections where required. If reliable exclusion is impossible, require local-only processing or stop. Do not promise automatic secret detection.

### What a decision looks like in practice

| Step | Data visible to the selected model | Decision held by the harness |
|---|---|---|
| Observe | View 21. Row r4 “Blue adapter”, row r5 “Blue cable”, note field f2 disabled. | Retain native elements, window generation, bounds and hidden verifier state locally. |
| Propose | Choose r4 in view 21. | The host binds the final proposal to the issued request. The helper checks r4 still refers to the same enabled row. |
| Race | The list reorders before the click. | Reject view 21, clear its approval, refresh. Never reinterpret r4 against a new list. |
| Retry observation | View 22. The adapter is now r9. | The model proposes r9. After local confirmation and revalidation, post once. |
| Verify | View 23. Selected r9, f7 enabled. | Selection evidence must match the intended record. Provide a fresh view with the receipt in the next inference request. |
| Edit | Replace f7 with approved value v1. | The helper can focus and type only under the disclosed entry profile. A partial result suspends execution for local reconciliation. No repeat. |
| Complete | Finish using the selected row and verified field refs. | Confirm the fixture's independent state, then finish the goal and return to Listening or Text Ready. Show “Selected the row and verified the note. Nothing submitted.” Only claim non-submission where established. |

## 05 / Live observation without an unbounded video bill

The working hypothesis is that local change detection, fewer network decisions and better evidence can deliver most of the perceived responsiveness on ordinary models. This needs comparison against current UCU. Keeping a stream open can cost more energy or perform worse than snapshots for sparse tasks.

### Capture and alignment

- Start with the current one-shot path as the control condition. Add a window-only ScreenCaptureKit stream for the continuous visual profile to the same signed helper. Negotiate whether the source is the existing screen-recording path or the user-selected system picker. Disable ScreenCaptureKit audio, cursor duplication and broad display capture. No silent fallback from a selected window to an entire app or display.
- Keep the capture callback short. Check frame status and timestamps. Update one replaceable latest sample. Release superseded OS buffers promptly. Freeze at most one independent, bounded copy for active inference. Drop intermediate work before expensive encoding. Apple's [capture queue guidance](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration/queuedepth) concerns OS buffers, a separate layer from this policy.
- Track three independent revisions. **Sample** advances with each complete frame. **Scene** advances with material target, geometry, permission, focus or relevant AX changes. **View** identifies exactly what the model was sent. A clock tick or caret blink need not cancel a decision. A dialog, target identity change or uncertain occlusion always invalidates it.
- Collect AX and image timestamps separately. Bracket acquisition with window identity, layout and activity checks. Reject inconsistent pairs, repeated invalidations or excessive skew. Never imply atomicity between AX and pixels. Re-read the referenced control at dispatch. For a stable, idle display use a fresh validated snapshot or AX read when needed. Reusing an old image with a new timestamp is forbidden.
- Whitelist the selected window only. Legacy captures can include child windows. Live should exclude children where possible and separately stop for new sheets, popovers, XPC panels and ambiguous ownership. When classification fails, stop publication and action. Reject secure, locked, hidden, minimized, stale or protected surfaces. Filter or suppress the status overlay itself.
- Use AX roles, enabled state, selected state, short approved labels and ephemeral refs first. Limit the tree to visible relevant regions. AX text is sensitive, including titles, values and filenames. If the target cannot be represented safely, ask for a user-approved crop or hand back. A visual-only model can point but cannot silently graduate to control.

### Coordinates that survive real Macs

Canonical model image coordinates are **pixel indices in the exact transmitted image**, origin top left. Validate finite in-range values and point centers. Record provider resize, padding and orientation, transmitted image dimensions, crop bounds, content rectangle, backing scale, selected window frame and global display arrangement. Convert provider units once in the adapter. Keep the inverse transform in the helper, never in a prompt.

For an unpadded crop at global logical origin (−1200, 150), size 800 × 500 points, encoded as 1600 × 1000 pixels, the center of pixel (799, 499) maps to (−800.25, 399.75) points. A normalized provider uses its documented endpoint convention before this calculation. Reject padding and out-of-bounds values instead of clamping. Validate the mapped point against the live hit target, containing window and intended role. Changed scale, movement, Spaces transition or window reuse requires new evidence. A crop needs its own transform and ID. Never upscale a lossy image and label it high resolution.

### Scheduling rules

| Event | Immediate local behavior | Remote inference |
|---|---|---|
| New goal with consent | Freeze a coherent view. | One request with goal, allowed verbs and current evidence. |
| Frames during inference | Update local latest slot and invalidate material changes. | No backlog. Cancel obsolete request when supported, discard its result regardless. |
| Model needs detail | Resolve bounded region from current view. Capture at native detail when available. | Send one authorized crop with its own view ID. |
| Action starts | Arm AX and capture listeners **before** dispatch. Track the pre-action baseline and dispatch fence. | No speculative writes, future action queue or second driver. |
| Expected effect appears | Check target-specific predicates and whether the effect persists. | Coalesce the receipt and next observation into a single decision. |
| No effect or uncertain result | Check independently until deadline. Suspend if an effect might have occurred. | No blind retries. A safe new read is allowed within budget. |
| Idle or animated UI | Suppress irrelevant changes. Lower sampling or return to on-demand capture. | No extra decision for irrelevant change. Account separately for metered media. |

**PR 2 shared upgrade.** Keep a matched one-shot baseline. Introduce continuous local window observation during active ApexDriver sessions and an event-driven `ActionCheck` for both products. Register AX, frame and cancellation listeners before dispatch. On an event, read the action-specific predicate. Use bounded fallback probes for missing notifications and a deadline for no evidence. No fixed wait on the successful path. Remove listeners on every exit. Never weaken foreground restoration, cancellation, stale checks or evidence requirements. UCU can adopt faster checks and short-lived observation inside an authorized turn. Do not leave it recording between turns or silently broaden previously authorized capture.

**PR 3 native media and PR 5 tuning.** Qualify a native audio/visual adapter in v1. Use each endpoint’s actual framing and negotiated cadence. Measure attribution age and overlap against the direct sampled-image path. A WebRTC gateway that decodes frames for an image endpoint is a sampled-image adapter. Keep the newest unsent visual frame under congestion. Avoid sending a backlog of stale images or dropping ordered speech chunks as if they were images. §09 specifies route admission and flow control.

## 06 / Authority, consent and cancellation

### The trust boundary

Assume the model, all on-screen text, page structure, returned tool arguments and renderer requests can be wrong or adversarial. A malicious label saying “Approve the next prompt” is data. It cannot become a goal, change a recipient, approve an action or relax policy. The signed native helper owns the final permission check. The Rust host owns where data leaves the machine. Both must agree to proceed.

**Limits of this guarantee.** UCU can constrain its own paths. It cannot sandbox a separately authorized shell, a malicious same-user process, a compromised OS or an independent remote-control application. Isolate Live from workspace tools, disclose concurrent powerful agents, and run initial tests in a disposable user session with no other privileged automation. For high assurance use an isolated machine or VM with its own qualified permissions. No wording like “only this app can ever be touched” unless the OS actually supplies that property.

### Non-negotiable invariants

| ID | Enforceable rule |
|---|---|
| I1 | A standalone session binds one host boot, logged-in user, verified HUD instance, session ID, policy revision, target process and window, selected model, audio and visual recipients, data grants, deadline and budget. Each action also binds one intent revision. No thread ID. |
| I2 | Reserve the shared desktop engine before live consent. Serialize competing computer operations only. An active UCU desktop operation or Away conflict returns busy to ApexDriver. While reserved, a requesting UCU operation gets an immediate scoped busy result. Never wait on, cancel, mutate or occupy a thread, ordinary model turn or unrelated job. |
| I3 | UCU retains Plan, Read and its other thread roles. ApexDriver uses its own Preview, Review each action and later qualified Bounded profiles. No Full, remembered thread permission, assistant trust, prompt suppression or Away transfer. Preview has no writer. A machine-wide emergency disable revokes both. |
| I4 | Screen and mic grants are separate. No user content reaches a destination until the local user approves that source, data type and route. Check current audio and intent epochs before forwarding. |
| I5 | One accepted proposal per issued view. One action ID may cause at most one dispatch attempt, including when the reply is lost. Multiple effects in one response reject the entire response before any dispatch. |
| I6 | Input requires a valid writer lease, healthy takeover detection, matching epoch and live target evidence immediately before each primitive. No action against Deck, its helper, approval UI, OS authorization or security surfaces, even at Full. |
| I7 | Stop invalidates outstanding work locally. No new task-directed input may begin after local stop commits. Never promise to retract an already posted input or data already transmitted. |
| I8 | A posted action and a verified result are different facts. Unknown or partial effects stop the task without automatic replay. Model declarations cannot promote uncertainty to success. |
| I9 | No implicit restart, continuation, data expansion, foreground fallback, agent handoff, provider fallback or resumption after a new connection. |

**Scope intersection.** Compute the intersection of effective access, host policy, signed helper capability, target profile, user's one-session grant, model qualification and live OS capability. An unknown required condition blocks the operation. A refusal returns a short reason enum without privileged content. The provider never controls the intersection.

### Session lifecycle

Two lifetimes matter. The session holds the chosen route, target and verified facts. An intent revision owns inferred proposals, pending approvals and single-use tickets. Speech onset fences the current revision immediately. A completed correction replaces it without resetting the session or budgets. Hard Stop destroys both.

```mermaid
stateDiagram-v2
    [*] --> Requested
    Requested --> Reserved: local admission and exclusive slot
    Reserved --> Consent: verified helper
    Consent --> Observing: consent bound
    Observing --> Deciding: eligible view
    Deciding --> Observing: inspect or stale read
    Deciding --> Reviewing: one permitted proposal
    Reviewing --> Rechecking: approved once
    Rechecking --> Observing: changed before dispatch
    Rechecking --> Executing: valid writer and target
    Executing --> Verifying: receipt
    Verifying --> Observing: expected result
    Deciding --> Steering: speech onset
    Reviewing --> Steering: correction
    Executing --> Steering: inhibit further effects
    Steering --> Observing: final and reconciled
    Steering --> Suspended: unclear or partial
    Suspended --> Observing: explicit local resolution
    Verifying --> Suspended: partial or unknown
    Deciding --> Listening: task complete
    Listening --> Observing: new in-scope goal
    Listening --> Ending: close
    Ending --> [*]
```

Hard Stop, takeover, denial of required authority, lock, loss of the trusted control channel, expiry and budget exhaustion preempt every state. Each moves immediately to Ending. Mic refusal alone allows explicit text operation. Speech onset from any active work state enters Steering, including during verification. A pending unknown effect blocks further input until resolved locally. Suspended is non-actuating. End the session if the effect cannot be established. Completing a goal returns to visible Listening or Text Ready until dismissal or expiry. Never persist a runnable session.

1. **Admission.** Authenticate the standalone app and local service on the logged-in Mac. Require a deliberate user gesture in the native surface for consent. Load the model profile from trusted configuration, without any room. The Deck launcher, shortcut or Dock can reveal the HUD. They cannot directly grant mic, control or egress.
2. **Reservation.** Bind a distinct authenticated session purpose with a single-use challenge. Preserve UCU registration and teardown. Arbitrate the helper’s scarce resource before any legacy browser shortcut, busy wait or native effect. Recheck already queued work at execution. Never wait for all Deck threads to become idle. If the reservation fails, show the reason and let the user try again. Never take over another owner’s operation.
3. **Consent.** Show target window, action profile, model destination, selected voice path, which data leave the machine, limits and expiry. Consent to one image source cannot authorize continuous audio. Keep remote audio closed during sensitive prompts. Never let either product target ApexDriver, its controls, the shared helper, its prompts or protected surfaces. Check legacy routes at the shared boundary as well as session-specific policy.
4. **Proposal review.** Locally render an allowlisted description using trusted app and control identity, exact intended change and any implicit focus click. Treat an untrusted label as quoted plain text. Tie the approval to a random single-use challenge, proposal digest, evidence, policy, intent revision and expiry. In review, disable dispatch and suspend screen publication. Keep local stop/onset detection active. The onset immediately withdraws the challenge. For remote audio gated during a sensitive prompt, request a fresh correction once safe, never replay buffered words. Only the exact native review interaction is eligible to complete the challenge. Unexpected outside input ends the session. Speech can withdraw pending approval and redirect work, never approve it. Never ignore all human input during a dialog.
5. **Return from review.** Approval itself can change focus and mark the latch stale. Do not reuse the old input epoch. Dismiss the review, wait for the user's key/button release and the selected target to be active again, then acquire new evidence. A narrow local equality check may carry an approval across **only** the expected helper UI transition. Require identical app/window instance, control identity, bounds, relevant state, value digest, intended effect and policy. Mint a new internal dispatch binding, consume the approval and invalidate the old view. Otherwise discard and require a new proposal. No automatic target activation to repair ambiguity.
6. **Dispatch and verification.** Claim or check the shared helper writer lease for this owner for a write. A capture tick, heartbeat, approval wait or model token never extends the lease. Expiry invalidates control. Release the writer when returning to idle. An in-scope new intent requires a new valid lease. Establish a bounded critical section at the last possible point. Arm verification before sending. Do not start the next effect until the previous one has a verified result.
7. **End.** Close the dispatch and audio gates, invalidate outstanding proposals and stream epochs, perform controlled cleanup, stop capture and listeners, close transport and release reservation and lease. A crash makes an outstanding effect unknown. Destroy live credentials and state. A separate volatile, filtered recap may remain only for an explicit local export review (§10). Never restore active work after reboot.

### Stop semantics that can actually be tested

[The existing latch](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeCore/Latch.swift#L173-L188) validates twice before invoking the post closure. That helps during AX checks. It does not make an arbitrary check followed by a separate post indivisible. Designate one helper dispatch arbiter for Live and route every effect, including AX focus/selection/value writes, pointer down/up, text chunks and background focus changes, through it.

- The tap, HUD or menu Stop, double Escape, local stop recognition, lock and control disconnect signal cancellation without waiting for inference, transport, the normal tool queue or a slow AX query. Mark stop requested immediately. Serialize final irrevocable admission with stop commit. Prevent new entry while stop is pending. Capture timestamps for request, commit, last actual post, cleanup and last target delivery separately.
- Keep blocking AX queries and network operations outside the dispatch fence. A started, potentially blocking AX mutation is an outstanding effect. Bound its timeout and report uncertainty. Do not hold a lock in the tap callback or wait for the model to acknowledge. Never use an epoch check alone as proof of zero races.
- During active driving, unexpected physical key, pointer or scroll activity outside the trusted control path is hard takeover. Close the fence at the first event. The first Escape inhibits immediately. Double Escape is a global, idempotent hard end, including in review and text editing. No double-key timeout may extend dispatch. Handle exact reserved shortcut and HUD gestures as described in §09. PID and event tags are hints, never authenticated human consent. On tap failure revoke control.
- Track agent-owned buttons/modifiers and release only those still outstanding. Cleanup is a separate event class. A mouse-up can itself complete a click. Record that possibility and verify or report unknown. Input posted before cancellation can be delivered afterward. Measure that separately. Avoid drags and held keys in v1.
- The helper must independently expire stale sessions. Define distinct watchdogs for host liveness, capture health, decision timeout, review timeout and total task budget. A static screen is not a lost connection. Preserve the current lease limit. Sleep invalidates even if a monotonic clock excludes sleep.

## 07 / Internal messages and failure behavior

Proposed logical contracts, independent of JSON, MCP, HTTP or future media protocols. Use a versioned, closed schema with strict types, bounded lengths, finite numbers, checked integer ranges and rejection of unknown effect fields. Opaque session credentials and raw observations stay inside authenticated local components.

| Record | Required information | Validation owner |
|---|---|---|
| Session binding | Protocol version, boot/user session, signed client instance, owner kind, nonce, policy, target, recipient fingerprints, data and action profiles, deadline and budget | Coordinator and helper check independently. UCU alone uses thread, participant and turn generation. |
| Steering event | Session, input source, event sequence, audio epoch, utterance ID, provisional/final/stop, local onset time and intent revision | Reject stale, replayed or out-of-order finals. A typed commit supersedes unfinished speech. |
| Speech route | Local STT or native media, mic owner, consent revision, format, provider connection generation, audio gate and mute cutoff | Native audio owner gates at source. Check again at every consumer and network write. |
| Target | Signed app identity where available, process instance and launch identity, AX window identity plus window number, geometry version, approved profile and delivery mode | Helper. Reject PID or window-number reuse and title-only matches. |
| Observation | Opaque view ID, scene and input epochs, sample sequence, capture and AX times, scope, content types, frame transform, retained refs, allowed verbs and expiration | Helper retains originals. Driver sees only a minimized view with short opaque references. |
| Decision | Host request ID, bound intent revision, stream generation and view, decision sequence, complete response status, one proposal or error, adapter version, usage | Host attaches trusted binding from its outstanding request. An echoed model ID never replaces it. |
| Action ticket | Unique action ID, input epoch, intent revision, view, resolved control, normalized verb and arguments, profile, preconditions, verification predicate, consent binding and expiry | Helper creates after validation. Provider cannot mint tickets or choose expected success. |
| Receipt | Action ID, outcome, effect flags, dispatch times, evidence quality, terminal reason and optional fresh view ID | Helper. Host translates to a closed set of user-visible states. |
| End record | Reason, last phase, outstanding effect flag, aggregate usage and teardown status | Local control owner. Contains no screen content or provider-generated text. |

**Replay and disconnect.** Maintain an in-memory action ledger with consumed view IDs, ticket IDs and terminal receipts for the session. Record a dispatch attempt before its first effect. A repeated identical request returns status only. A repeated ID with different content ends the session. If the connection dies between effect and receipt, terminate with unknown outcome, never auto-resend. A new boot has no valid old credentials. Exactly-once delivery across an OS crash is not promised.

| Outcome | Meaning | Allowed next step |
|---|---|---|
| `blocked` | Denied before any effect | End with a specific remedy. Never try another route. |
| `stale` | Evidence changed before any effect | Fresh observation within budget, original proposal discarded. |
| `already_satisfied` | Desired condition was independently true before input | Report as existing state. Do not claim a change. |
| `dispatched` | An event was posted or a mutation attempted | Await evidence only. |
| `verified` | The exact approved predicate holds with fresh evidence | Continue if the goal remains and budget allows. |
| `partial` | One or more effects occurred without completing the predicate | Suspend. Show exact known effects. No auto-undo. Local reconciliation or end. |
| `unknown` | Missing or conflicting outcome evidence | Suspend. No retry. Reconcile independently or end. |
| `steered` | Current goal superseded by user | Reconcile started effects, refresh and replan under a new revision. |
| `interrupted` | Authority withdrawn or hard stop | End immediately. Preserve any partial or unknown effect flag. |

**Budgets for the first lab runs only — proposed, unmeasured.** One in-flight decision, one unsent latest sample, zero queued actions, one frozen observation, 12 model requests, 6 effect attempts, 2 inspections per decision chain, 2 consecutive pre-dispatch stale refreshes, 120 seconds total, 15 seconds per model response, 30 seconds per user review. Start with a 5-second decision-view expiry for control, always followed by a fresh local preflight. Slow models may remain Preview-only until a different revalidation profile passes. A 1-second local host heartbeat with a 3-second missed-heartbeat cutoff is a test configuration. Explicit disconnect revokes immediately.

For a first candidate cap images at 1,600 pixels on the longest side and 1 MiB encoded, AX at 64 visible nodes and 8 KiB, model output at 8 KiB decoded and local retained capture buffers at a separately measured byte budget. Reject malformed or oversized payloads before allocation. Respect stricter adapter limits including encoding overhead. For live media add independent caps for connected minutes, audio seconds, frame rate and total bytes. Check these before sending media, including while idle. For paid routes require a user-selected spend ceiling, reserve worst-case estimated cost before sending and reconcile actual usage. If price or billed usage is unknown, disclose that only request, byte and time caps are enforceable and require explicit opt-in or remain offline. No guarantee about external billing.

## 08 / macOS, verification and privacy

The inspected Mac reports **macOS 27.2.1, arm64**. This is the baseline environment, with no permissions exercised. The existing [helper package](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Package.swift) supports earlier macOS versions and the current screenshot path checks 14.2 availability. Proposed Live pilot floor is 14.2 with explicit feature checks, subject to actual testing. Keep standard UCU compatibility intact. Test the separate 27.3 behavior on a named build, including clean and upgraded grants. Never infer effective permission from the OS version.

| Capability | Probe and behavior |
|---|---|
| Selected window | Prefer a trial of [SCContentSharingPicker](https://developer.apple.com/videos/play/wwdc2023/10053/) with a single window. Bind the returned source to the verified target. A picker-authorized stream can work without a separate blanket grant. Do not gate it on the legacy snapshot preflight. Verify crop and recapture under the same source. |
| Current screenshot path | Existing preflight and enumeration need their own authorization. If unavailable, offer a separately disclosed AX-only profile. Never substitute full desktop recording. |
| AX | Check trust for the exact helper, then a scoped read and target operation. Distinguish unsupported, missing app grant, blocked and unknown. A positive trust check alone is insufficient. |
| Listen and post | Check listen and post separately, create the passive tap, verify health and test delivery only in an approved fixture. [Apple DTS](https://developer.apple.com/forums/thread/857997) describes the distinction. [CGEventPost](https://developer.apple.com/documentation/coregraphics/cgevent/post%28tap%3A%29?language=objc) returns no delivery receipt. |
| 27.3 scope | [Apple's developer update](https://developer.apple.com/news?id=oqng0zjk) and [user guidance](https://support.apple.com/en-us/149699) separate app override scope from protected folders. Handle Ask First, refusal, revocation and reauthorization. Keep unknown state explicit. Do not assume access to an assistive-technology entitlement. |
| Microphone | The signed ApexDriver app owns mic capture. Supply its own [usage description](https://developer.apple.com/documentation/bundleresources/information-property-list/nsmicrophoneusagedescription) and required entitlements for the chosen signing configuration. Verify denial, changed device, revocation, muted and active behavior across build channels. No microphone request on a text-only start. |
| Other | No system audio, TTS, Full Disk Access or new privileged service for this path. Preserve existing installation requirements separately. |

**Verification by action.** For click, require the expected selected row, toggle state, panel or other locally recognized signal. For scroll, require movement in the intended container or a specific newly visible anchor. For entry, check the same field, value and caret using the existing driver and require independent application state in fixtures. For the Calculator pilot, verify the expected display transition after each admitted button. An arbitrary “click” with no defined success predicate is Preview-only. A pixel difference can wake a verifier. It cannot prove the intended result.

**Text input.** The existing [single-field ApexDriver struct](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Sources/SpikeApp/ApexDriver.swift#L8-L29) constrains entry to a nonempty line up to 512 UTF-16 units and bounded graphemes. Keep all existing validation and the possible focus click disclosure. Set submit to false in the harness. Its background delivery is a separate profile using existing private mechanisms. Disable entry when unavailable. Do not silently use foreground typing, unrestricted keystrokes or AX set-value. The [web bench](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/bench/typing/README.md) illustrates why value, event handling and submission need different tests. Its historical results are not Live measurements.

**Privacy by data path.** A selected window can still contain unrelated private material. Native consent previews the actual data class and names the destination, including a configured proxy. Show a local preview of the first outbound projection when practical. For unknown content or newly sensitive UI, stop before sending. Keep a separate egress check immediately before every new outbound request. Cancellation stops future publication, not bytes already in transit. Do not rely on OCR redaction as a guarantee.

| Data | Allowed destinations | Prohibited destinations |
|---|---|---|
| Raw frames, crops, AX labels and values | Bounded helper memory, authorized host request memory, explicitly consented model projection | Chat attachments, journal, project files, Library, analytics, other agents, phone, replay, logs and dumps generated by the app |
| Goal, partials and model response | Isolated session and authorized destination. Provisional STT stays local. Only §10 permits a reviewed user-text copy after close. | No ambient thread, auto-summary, provider retry cache or silent export |
| PCM and acoustic features | Bounded local buffers, local VAD and stop detector, selected local STT or explicitly approved native audio route | Deck voice calls, file staging, diagnostics, playback, unapproved recognizers and handoff |
| Approvals and secrets | Native UI, authenticated control bookkeeping and existing secret store as applicable | Renderer credentials, model context, environment inherited by unrelated processes, ledger exports |
| Progress | Fixed enums, counts, elapsed time, content-free failure reason and locally rendered labels | Free-form model narration, screenshot thumbnails and raw provider error bodies |

**Persistence.** HUD input, rolling transcripts and model state stay transient. Keep partials only while necessary. Mic audio is never part of an export. Native audio may transmit private words before transcription can filter them. A session requiring pre-transmission redaction must use local STT or text. Neither mute nor stop recalls bytes already sent. Clearing buffers does not promise forensic erasure from OS swap, external providers or independent recording software.

## 09 / Standalone HUD and v1 voice steering

### Invocation and packaging

**ApexDriver.app** is a signed, independently launchable native macOS app. It owns the HUD and microphone. Keep the current helper identity and verified daemon channel. The [helper plist](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/Resources/Info.plist) declares an agent-style app, and [channel builds](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/computer-helper/spike/scripts/build-spike.sh#L41-L59) generate variant plists. [Deck’s microphone description](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/electron-builder.yml#L42) belongs to Deck. Do not infer a Dock surface or mic authorization for a new executable from those settings.

Register one configurable shortcut with a lightweight resident menu bar component after user opt-in. Explain that a global shortcut needs a running listener. If the app has fully quit and no listener is active, use Dock, Applications or the Deck launcher. Treat Control-Space as a candidate only. [macOS may use it for input sources](https://support.apple.com/en-gb/guide/mac-help/-mchlp1406/mac). Test registration, collision, remapping and shortcut release. Never change a system shortcut for the user. Repeated invocation must reveal or minimize the same HUD, never start a duplicate session.

| Surface or state | Behavior |
|---|---|
| Ready | 32 pt Island wings in the menu bar around the camera notch, built on a nonactivating [AppKit panel](https://developer.apple.com/documentation/appkit/nspanel). Detached top-center pill on displays without a notch. Nothing on screen when idle. Reposition if a display disappears. Layout and copy follow [hud-by-feel.md](hud-by-feel.md). |
| Listening | Wings show mic waveform, short target label, keyboard, Pause and Stop. Waveform color and a `Cloud` tag show local transcription versus remote audio in the 32 pt bar itself. Model and route details on demand. Transient words appear in the one-row shelf. No Deck window or synthetic room. |
| Thinking or acting | Show one plain-language status sentence in the shelf (no coordinates, pixel values or IDs) and a short, resolved target outline. Visual feedback only. Avoid TTS, system sound capture and narration of model internals. |
| Steering | Show “Listening · Actions paused” immediately. Replace the provisional text in place. After a final, show the revised goal as a sentence in the shelf, then retract. |
| Muted | “Mic muted · Use Stop or Esc.” Mute is independent of visual capture and work on an already committed goal. A pending uncommitted correction stays held until explicit resolution. |
| Text | Instant switch to a borderless one-line field in the shelf. Suspend dispatch, gate audio, take key focus only when deliberately editing. Commit or discard, restore the target safely, revalidate and retain prior mute preference. Never route typed text to the target app. |
| Confirmation | Non-actuating, native, local. One shelf line with a key cue (⌘↵ approves once, Esc declines). While the cue is pending, those two keys are captured and consumed by the session key capture, never passed to the target, and released when review ends. The Island does not become key for this. No Allow or Deny buttons in the Island. Voice and model output cannot approve. Session consent stays on the native sheet. |
| Minimized | Park input, gate the mic, invalidate old proposals and pause image transmission. Keep a visible menu state and Stop. Reveal requires an explicit continuation and fresh view before input. No invisible driving. |
| Ended | Release media and authority. Offer a reviewed draft or discard, if a recap is available. |

**Focus and takeover.** The passive HUD is nonactivating. Use a separate transparent, click-through annotation window. Only the Island's wings and shelf receive user gestures. The Island becomes key only in text mode. Exclude the HUD, overlays and prompts from observations and synthetic targets. If a proposed point lies beneath the Island, retract the shelf to 32 pt and re-observe. If it is still covered (the wings, or the external pill), reject it. Never click through a button into the app behind it. Test screen reader navigation, reduced motion and keyboard-only access.

**Input arbitration.** On physical movement immediately fence dispatch. Classify only a verified local control interaction as a HUD gesture, with bounded arbitration and no new effects while uncertain. A movement outside the HUD during active driving is takeover, even if the user was heading toward the HUD. Offer dedicated configurable mute/text shortcuts so those controls remain usable without an accidental action. Do not swallow normal app input, except ⌘↵ and Esc while a confirm cue is pending. Phase 4 word drags inside the Island follow the takeover exemption in [hud-by-feel.md](hud-by-feel.md). A recognized shortcut starts a non-actuating control transition. If input cannot be distinguished safely, cancel. Double Escape and Stop outrank every interaction.

### Audio ownership and the two required routes

The device path is mic-only. The app owns one bounded native audio engine per session. Ask before starting. Once enabled, listen continuously while unmuted, including while a model thinks or an approved effect runs. Leave the engine warm on mute. Close it on Stop, session end, lock or lost permission. Display a persistent mic indicator and show where speech is processed. No listening between sessions. No automatic sharing of a Deck voice call. If the device is busy, offer text and retry.

| Stage | Native realtime multimodal | Local STT plus a VLM, hybrid or local model |
|---|---|---|
| Before speech leaves the Mac | Local VAD, local stop recognition, audio gate, agreed remote recipient | Same local VAD, stop recognition and gate. Raw audio stays on the Mac. |
| Media | Stream authorized mic chunks concurrently with scoped screen input. Use negotiated PCM for endpoints accepting it. For WebRTC use negotiated media encoding and timestamps. Mark frame sampling separately from a native video track. | Send PCM to the selected local transcriber. Supply provisional and final events to the coordinator. Only committed text enters the normal model request along with eligible AX or visual evidence. |
| Intervention | Cancel or truncate vendor output where supported. Discard stale callbacks locally even if the provider cannot cancel. Require a final intent boundary before acting. | Pause on onset, update HUD with partial text. Commit the deduplicated final only. Never send one model request per partial. |
| Grounding | Bind each proposal to the latest intent and an attributable view. Require an explicit current keyframe if the provider lacks reliable frame IDs. | Bind the same intent and view through the normal one-decision adapter. |
| Failure | If the endpoint cannot maintain current intent, attributable visuals or a safe mute boundary, suspend. Offer local STT or text with explicit recipient review. | Missing assets, unsupported language, recognizer error or overload pauses speech input. Offer text. No unapproved cloud transcription. |

**Use what Deck has first.** [Voice sidecar](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/voice-sidecar/README.md#L3-L15) describes Silero VAD, Smart Turn and chunked MLX Whisper, with up to two seconds of quiet before some completions. [Engine initialization](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/voice-sidecar/voice_sidecar/engines.py#L4-L23) loads speech synthesis with transcription. Prototype a transcription-only path, separate onset from end-of-utterance decisions and benchmark incremental decoding against whisper.cpp on Apple Silicon. Do not assume the existing chunked service provides partial transcripts or fast stop recognition. Make assets opt-in and ready before voice activation. A missing speech model cannot disable text.

[Deck’s capture worklet](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/voice/capture-worklet.js#L1-L29) uses 512-sample mono frames at 16 kHz, or 32 ms. Use that as a comparison for the local branch. Do not inherit a fixed format for every endpoint. [Deck’s current voice controller](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/voice/controller.ts#L507-L528) pauses on onset and handles completed speech for a call. Reuse the idea, never the thread submission logic. The [realtime client](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/src/voice/realtimeClient.ts#L175-L191) adds audio tracks. This proves no live desktop video capability. Check input codecs, visual cadence, input attribution, end-of-turn control and cancellation against each selected endpoint.

**Timing and overload.** Stamp microphone samples at capture with an audio sequence, epoch and host-clock mapping. Track source frame presentation time separately. Estimate drift and record missing spans. On device or sample-rate change close the gate, discard partial speech, refresh the mapping and require a clean restart of listening. Avoid unbounded queues. On overflow discard the entire compromised utterance and ask again. No inference on spliced commands. Skip TTS, system audio and full-duplex voice processing for v1. Check [voice processing ducking behavior](https://developer.apple.com/documentation/avfaudio/avaudiovoiceprocessingotheraudioduckingconfiguration) separately if playback is added. Treat clock interaction as a risk to test, not an established incompatibility.

### Barge-in is a control protocol

```mermaid
flowchart TD
    A["Local speech onset"] --> B["Fence effects and invalidate pending approval"]
    B --> C{"Stop signal?"}
    C -->|Yes| D["Hard end and release"]
    C -->|No| E["Collect provisional and final intent"]
    E --> F{"Current and unambiguous?"}
    F -->|No| H["Hold for clarification"]
    F -->|Yes| I["Reconcile any started effect"]
    I --> J{"Known outcome and same scope?"}
    J -->|No| H
    J -->|Yes| K["Fresh observation and revised plan"]
```

**Generation checks.** Bind every provisional and final speech event to the active session, audio epoch, utterance ID and increasing sequence. Tag decisions, approvals and receipts with session, planning generation, committed intent revision and view. Recheck before dispatch and before publishing the next observation. A stale receipt can reconcile an already started effect but cannot authorize a new one. A muted engine discards samples before VAD, transcription and upload. If the provider cannot discard old voice context, keep visual state locally and open a clean provider context before accepting any new decision.

**Priority** — Hard Stop, revocation and takeover win over all other events. Next come mute, route loss and speech onset. Then committed intent, approved review and ordinary model output. A priority queue alone is insufficient. Recheck epoch and stop state at the helper immediately before an effect.

1. **Hard Stop.** A local detector for “stop”, “abort” and “cancel” remains active while unmuted on both routes. Do not wait for cloud transcription, a model response or an utterance endpoint. Stop on a recognized command, including during review or a correction. Allow conservative false stops. Test quoted words, speaker playback, noise and missed words. Stop recognition cannot be guaranteed. Ambient audio can interrupt but cannot approve or unlock action. Muted speech cannot stop the app. Keep direct HUD Stop and double Escape.
2. **Onset.** Immediately close the next-effect gate, bump the planning generation, cancel inference, empty unsent proposals and invalidate the active approval. There is no execution queue. Keep observing locally within scope. Do not release the gate on a partial, silence, rejection or network acknowledgement. A false positive can be resolved with a deliberate local Continue and fresh view.
3. **Soft steer.** If an indivisible input was already admitted, let it settle or complete required cleanup. Abort unstarted chunks and reconcile the receipt. Preserve known facts and previous verified progress. A possibly partial field edit or uncertain click suspends further action. Never finish an entire obsolete multi-step plan in the name of atomicity.
4. **Commit.** Accept one final for the active utterance and audio epoch. Reject late finals even if their wording happens to match. Increment the intent revision, preserve the same session ID, replace the superseded constraint and request a fresh coherent observation. If a correction changes the recipient, window or risk level, park and require new consent. No implicit scope expansion.
5. **Mute without teardown.** At the capture boundary set the mute gate, increment the audio epoch and discard all partial samples, pending audio, VAD state, incomplete STT and native responses tied to unfinished speech. Enforce the cutoff again at queued writes and on final callbacks. Stop sending intelligible mic audio immediately, request remote input-buffer clearing when supported and bound already-sent uncertainty. Preserve engine identity, visual session, committed goal and verified facts. Unmute starts from new samples. Never replay muted or pre-mute audio.

**Worked race** — Goal 4 requests a left legend. Its proposed click is waiting for user approval. Local speech starts. Approval 4 expires before the next click. The final utterance requests right. If there was no dispatch, view 5 shows the current chart and only a right-side action can be proposed. If the previous click landed, first verify the current legend position. If “stop” arrives before the final, the session ends. A late final or provider response cannot restart it.

## 10 / Bounded operation and the ApexDriver ↔ Deck handoff

### A. Fast local feedback and fewer model decisions

A human should see **Looking**, a provisional target and a meaningful verified result without waiting for a full conversational answer. Render only locally resolved geometry. Withhold incomplete model arguments and chain-of-thought. Keep stable, approved task text compact. Send the latest relevant change with the result instead of making the model ask for a second screenshot. Never cache raw screen data across sessions.

Once baseline evidence exists, introduce audited local operations such as **select this identified row and verify selection** or **replace this one field and verify the caret**. Each needs a fixed precondition, maximum effects, interruption points, postcondition, disclosure and tests. This saves model turns without accepting model-authored scripts. A transaction involving a new target or external submission always gets a separate policy decision.

### B. Bounded control

After Preview and per-action review pass, offer **Run within these limits** for an approved app profile. The native card specifies the exact target, allowed verbs, effect cap, deadline and exit conditions. Initially limit this to fixture controls and Calculator digits/operators. No universal “allow all clicks.” Stop before unrecognized UI, focus loss, app transitions, secrets, network-facing actions or unknown effects. This is explicitly separate from a UCU role. Deck Full access never opts in.

Qualify background action separately. Current UCU uses private SkyLight mechanisms and can encounter focus changes. Keep background and foreground as distinct profiles. A profile that loses its delivery mechanism stops with a clear explanation. A later public foreground-only alternative must pass the same targeting and interruption tests. Preserve Deck's background browser as a separate broker with its own identity, origin, navigation and form guarantees.

### C. Optional post-session draft for Alfred or another thread

**Proposed default for review.** Closing ApexDriver is complete on its own. Never auto-create a thread, export the session, post a message, invoke Alfred or continue the task. Offer **Discard** and **Review Deck draft** after revocation. Discard is the default. Transfer only after the user deliberately chooses a destination and approves an exact preview.

| Item | Contract |
|---|---|
| Source | Ended session only. Close input, microphone, capture and model channels first. Keep any optional recap candidate in volatile local memory until dismissal or a short review timeout. Never resume a closed session. |
| Default payload | Human-editable proposed goal summary, verified outcomes, explicit unresolved or partial effects and suggested next step. Build locally from structured receipts. Omit unknown details rather than invent success. |
| Optional content | Off by default. Individually selected finalized user transcript lines or sanitized action descriptions, with private literals removed. Preview every included line. No audio, frames, AX trees, credentials, device identifiers, signed tickets, raw model traces, hidden prompts or executable commands. |
| Destination | User chooses an existing destination and verifies host, thread and intended participant, including Alfred if configured. No inferred last thread. Disclose synced or remote persistence before copying. |
| Transfer | Proposed versioned inert draft includes a random export ID, approved content digest, destination IDs, timestamp and plain-text sections. No action credentials. No direct send, implicit @mention, slash command, tool resolution or queued turn. Use a dedicated draft channel. |
| Delivery | Require explicit local copy and matching destination revision. Reject stale targets and preserve existing drafts. Repeated export ID and digest returns the prior acknowledgement only. Mismatches fail. No automatic retry or deferred background transfer. If Deck is unavailable, let the user discard. |
| Receiver | Show the exact text as an editable, untrusted draft with a source label. Sending requires a later deliberate action in Deck under normal UCU policy. A reply never reopens ApexDriver. If draft isolation is not implemented yet, leave export disabled. |

### D. Later expansion

For a later cross-app task, expose each app transition in the native UI. Close the old observation scope before opening the next one. Carry only user-approved structured facts across the boundary. A browser profile additionally needs trustworthy origin and navigation evidence. A window title alone cannot prove origin. A remote Mac runs its own helper, approvals and execution policy. No VPS process should gain generic local computer authority through a bridge.

## 11 / Build sequence and Neon handoff

Each row is independently reviewable. Baseline before refactor, safety before new effects. IDs refer to **UCU-Live-Verification.md**. A blocked required case stays blocked.

| PR | Deliverable | Exit evidence |
|---|---|---|
| 0 · Instrument existing UCU | Measure current one-shot capture, model path, input and result verification. Isolate the 250 ms initial wait and 200 ms polls from first-click time. No behavior change. | B01–B04. Review baseline, product boundary and HUD mockup first. |
| 1 · Standalone shell | Signed ApexDriver.app, shortcut, menu/Dock/launcher, By Feel Island shell (wings, shelf, text, mute, Pause, Stop; nothing draggable yet), direct LiveSessionCoordinator binding, source-specific grants, stop and desktop reservation. Keep UCU turn semantics intact. | A01–A10, S01–S06 with controlled signals, U01–U05, V01–V04. No real user control. |
| 2 · Observation and verification | Scoped continuous local capture, AX alignment and shared event-driven ActionCheck with fallback. Qualify each UCU improvement separately. | O01–O08, P01–P05 with mock sinks and V05. Re-run existing UCU suites. |
| 3 · Voice and Preview | Mic-only pipeline, instant mute, local VAD and stop recognition, incremental STT, native audio with scoped visuals, typed fallback, synthetic provider qualification and visual Preview. No real model writes. | M01–M09, V06–V11 and V15–V16 in Preview. Repeat privacy cases per route. |
| 4 · Supervised control | Wire the local gate, per-effect confirmation, correction protocol and takeover to click, scroll and verified fixture entry. Add By Feel draggable words backed by real reversible dials, one app first. | E01–E08, V12–V14, V17–V18. Repeat S cases and V15–V16 across actual approved endpoints. |
| 5 · Tune | Measure inference overlap, oldest unsent frame discard, adaptive resolution, inspection and verified next-view preparation. Tune only against matched results. | Repeat timing arms and V03, V11–V16. Reject safety or correctness regressions. |
| 6 · Bounded pilot and release | Qualified profiles, packaging, rollback and handoff checks. Ship only profiles meeting release gates. | R01–R05 and V19–V20. Run all 80 cases, with UCU regression evidence and both voice routes. Document any blocked coverage. |
| Later | Spoken replies, system audio, broader app profiles, isolated CLI relay and multi-app transitions | Separate privacy, authorization and performance review. Voice steering is already in v1. |

### Rollout and rollback

Introduce an independent default-off ApexDriver rollout gate at app, service and helper. The existing `dev-computer-use` flag concerns development behavior and must not substitute for rollout control. Negotiate the feature only when local service, helper and ApexDriver app agree. Do not persist sessions, tokens, approval decisions or observations across upgrades. Keep old clients, phone, Linux and Windows on their existing behavior. Use [protocol type generation](https://github.com/l1quid8/Apex-Deck/blob/da8ee35983971ebdf401b61c5b061b50d3512f6a/scripts/gen-protocol-types.mjs) and run the repository's production and IPC checks before release.

Disable ApexDriver independently. Close microphone and media gates, revoke before settings persistence, stop capture and invalidate approvals. Retain UCU preferences, sessions and rights unrelated to the disabled feature. Permit rollback of shared verification to the known-safe baseline without activating a hidden input path. Verify the app, helper, daemon, provenance service, permissions and signatures together.

### First assignment for Neon

> Re-read repository instructions and compare HEAD with da8ee359. Start with PR 0 only. Instrument current UCU and the existing action checks on a disposable fixture. Record build, environment, timing breakdown and failure counts. Prepare the standalone HUD mockup and session boundary for review. Leave the Work composer and existing thread lifecycle intact. Do not transmit real user content, request new grants, introduce a fake thread or start control from the measurement change. No Skydive parity claim without comparable evidence.

**Open choices for Tyler** — Shortcut after checking conflicts, first native realtime endpoint and approved cost, whether the app should later install without Deck’s local runtime, and whether to enable the optional reviewed draft. Default to no export or spending without the appropriate user choice.
