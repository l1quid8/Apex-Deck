# Alfred, Dot-style, in the real iPhone app — build plan

Written 2026-11-30 by Jigga. Status: **revision 2 after Null's review (2026-11-30). No code yet.**

## What the user should see when it works

On the iPhone, Alfred has his own bottom tab that looks and behaves like the v39 canvas: menu left, his real avatar and name centred, Call right, Dot-style bubbles, today's message box unchanged, and his avatar opens the Dot-style menu (browser, Computers, Edit, memory, start screen, Pause).

## Source of truth

- Design: Alfred Dot canvas v39 (`mockups/alfred-dot-review-2026-11-27/` in the main checkout, untracked; `canvas-source/*.dc.html`, `boards/R13-*.png`, `side-by-side/25-round13.png`). Notes `rebuild`, `kept`, `qa`, `memory`, `callkb` in `canvas-source/canvas.json` list every decision.
- Real UI to build from: `src/phone/PhoneApp.tsx`, `src/phone/phone.css`, `src/ApexAgentAll.tsx` (today's Alfred chat, opened as the `personalOpen` overlay), `src/PersonalPanels.tsx` (memory + rules), `src/phone/VoiceCall.tsx` + `voice-call.css` (call in the box), `src/QuestionForm.tsx` (question card).

## The one architectural rule

**The canvas is a prototype; the Host is the engine.** Rounds 5–13 spent most of their effort making a localStorage fake behave like the Host (settle windows, Web Locks, claimOnce, session expiry, posting records). None of that is ported. Every decision, queue, Stop/Resume, delivery and answer goes through the Host paths that already exist (question settlement, `src/turnQueue.ts`, PR #118/#119 participant hold). The phone build is presentation plus routing. If a board needs a behaviour the Host doesn't have, it becomes a separate Host slice, not phone-side state.

## Slices (one PR each, in order)

| # | Slice | Boards | New Host work? |
|---|---|---|---|
| 1 | **Alfred tab + Dot chrome.** Add `alfred` to the phone `Tab` type and tab bar; render `ApexAgentAll phone` inside a Dot shell instead of the `personalOpen` overlay, with a tab header that keeps the existing composer, inner panels and Back behaviour (Null confirmed this works without extracting the chat body). Header: round glass Menu (left), avatar + name pill top-centre with the chat blurring under it, round Call (right). Bubbles: dark grey for Alfred, mint-to-cyan pill for you, no tails, day/time dividers. Message box **unchanged** (round +, TL;DR pill, mic when empty, Send when typed). Keyboard up hides the tab bar (existing `:root[data-keyboard]`). Keeps what phone Alfred renders today: working status + queue count, Stop, quotes, @ picker. Old overlay entry points (Agents/Tasks) open the tab. Plus three small fixes: **(a)** `/plan` shows the Plan chip on the phone (today `planOn && !phone` hides it); **(b)** drafts survive relaunch (see Drafts below); **(c)** "Seen" only from Host data (see Seen below). | 1, 12 | No |
| 1b | **Kept-control parity.** The canvas `kept` list assumed controls phone Alfred does not have yet. Each is wired from an existing Deck component or Host feed, never rebuilt: live step details and saved "N steps" (Host step records, `.steps.jsonl`); tappable Next steps (reply suggestions, PRs #65/#66/#68); "Queue for…" (the phone thread composer's existing control). The in-composer call strip moves to slice 4. Ships as its own PR so slice 1 stays reviewable. | 1 | No — if a feed is missing for the Alfred room, that control drops from 1b and becomes a Host follow-up |
| 2 | **Avatar menu.** Glass dropdown from the avatar: Alfred's browser (opens today's browser view), Computers (collapsed; expands to real hosts with reachability, from the session host list), Edit Alfred (today's `AssistantEditor`), Alfred's memory (slice 3), Set as start screen (phone-local setting, opens the app on the Alfred tab), Pause. No Delete. | 2, 3 | No — Host Pause exists |
| 3 | **Memory screen.** Full-screen view over the chat, two sections — What he remembers / How he handles work — re-hosting `PersonalPanels` memory and rules panels as-is. Back returns to the chat with the draft intact. | 10 | No |
| 4 | **Call in the header + call strip.** Header Call starts today's `VoiceCall` for Alfred's room; the box turns into the existing call pill (Mute · wave + clock · End). End returns to the same chat and draft. Phone Alfred has no in-composer call strip today; this slice adds it from the `VoiceCall` pieces already used in phone threads. | 11 | No |
| 5 | **Continuity.** Alfred's check-in links open the thread at the pending question with today's question card; Back returns to Alfred with the draft. A lock-screen notification that lands on the question. | 6–9 | **Yes** — background push is not built (`apex-push` crate missing, see memory). Separate plan. |

Slices 1, 1b, 2–4 are UI-only and can ship one at a time. Slice 5 waits for its own plan.

## Available Host feeds (slice 1b)

- `personal_send` saves an incoming event immediately. The personal worker processes one reply per assistant at a time. The Alfred composer uses the shared phone queue copy while the online Host reports a reply in progress.
- The Host's `personal-stream` emits work labels for live admin turns. Alfred's working disclosure renders the matching labels it receives while the tab is open. Other personal replies retain the existing working status.
- General live progress, saved step counts and suggested next steps need Host follow-ups keyed by assistant and personal event or message ID. The existing room step index and reply decision API use room transcript sequence numbers.

## Slice 1c: Host feeds for Alfred's steps (rev 3)

What you should see: every Alfred reply shows its live work steps while he works, a tappable "N steps" under the finished reply that opens the list, and up to three tappable Next steps under his latest reply. Today only admin turns stream steps, and nothing is saved.

Host work, owned by the personal worker (`personal_worker/`), keyed by assistant id + personal event id. No room sequence numbers, no new phone-side state.

1. **Live steps for every reply.** `run` already threads a progress listener into `assistant_inference::reason` through `request.admin`; only `admin_conversation` sets it. Set the same `personal-stream` listener on the plain `tools.reason` path. One shared helper, so both paths emit identical `work`/`text` events. Rename `AdminTurn` is out of scope.
2. **Saved steps.** The listener also collects `Progress::Work` steps into a capped `ReplySteps`-shaped record (reuse `apex_core::work_steps`, `STEPS_PER_REPLY_MAX`, `dropped`). On settle, append one line to `personal/<assistant>.steps.jsonl` keyed by event id, in the same write path that saves the reply (failure to save steps never fails the reply; it just drops the count). The saved assistant `PersonalMessage` gets `stepCount` (u32, skip if 0). New read `personal_steps { assistantId, eventId }` returns the record. Stopped or failed replies save what ran, with the outcome.
3. **Next steps.** After a settled chat reply, when Reply suggestions is not Off, run `next_steps::ASK_THREE` read-only against the same profile, 20 s timeout, cancelled by any newer human message or Stop for that assistant. Result saved as `nextSteps: [String]` on that `PersonalMessage` (max `MAX_STEPS`), emitted via `personal-changed`. Tapping one on the phone sends it as a normal `personal_send`. Skipped for task/approval/admin-receipt replies and when the assistant is paused.
4. **Phone.** `ApexAgentAll` renders `stepCount` with the existing steps disclosure (fetches `personal_steps` on tap) and `nextSteps` with the existing suggestion chips. Old Hosts lack the fields, so both stay hidden.

Not in 1c: steps for delegated room work (already in that room), syncing to other devices beyond the existing `personal-changed` reload, cost display.

Tests: Host unit tests for (a) plain reply emits `personal-stream` work events with its event id, (b) steps saved and `stepCount` set, steps-file failure still saves the reply, (c) next steps saved once, skipped on Off/paused/new message/Stop; phone tests for both renders and old-Host hiding. Live: fake provider that emits 3 steps, phone shows live steps, "3 steps", and 3 chips; tapping one sends once.

## Drafts (slice 1)

Today the draft lives in React memory: it survives tab switches, not relaunch. Slice 1 saves the **text only** to phone `localStorage`, keyed by host id + Alfred lane, written on change (debounced) and deleted when the Host acknowledges the send. Attachments, quotes and Plan/TL;DR state are not persisted; a relaunch restores the words. This is presentation state on one device, so it stays phone-side and does not break the architectural rule. It is not synced to the Mac.

## "Seen" (slice 1)

"Seen" must mean the Host started Alfred's reply to that message, never a client guess. Source: the Host's pending-reply event the phone already receives (`AssistantWorkingTurn`). Show "Seen" under your newest message once a reply event linked to that message id has arrived or a later Alfred reply exists. If the event does not carry the message id, slice 1 ships **without** "Seen" and linking it becomes a one-line Host follow-up. No "Delivered", no read receipts from other devices.

## Out of scope

- Any port of canvas storage, lock or settle logic.
- Mac app changes. The canvas is iPhone-only; the Mac keeps today's Alfred pane.
- Changing the TL;DR pill or the message box (Tyler kept it as-is on 2026-11-27).

## Tests and evidence per slice

- Unit/DOM tests next to the touched components; `npx tsc --noEmit`; existing phone tests.
- Screenshot the real phone build (Deck Phone tab simulator, `"$APEX_DECK_BIN" phone help`) at iPhone 16 Pro size against a throwaway daemon, side by side with the matching `boards/R13-*.png`. Real-UI DOM, no hand styling.
- Slice 1 checklist: tab opens Alfred; draft text survives tab switches and a force-quit relaunch, and is gone after a successful send; `/plan` shows the Plan chip; "Seen" appears only after the Host starts the reply (offline Host: never); keyboard up hides tab bar and keeps the newest reply in view; every `kept` control is present; Face ID relaunch still lands on the chosen start screen.
- Review: Null reviews this plan; Mythos (different model) reviews each PR.

## Review log

- Rev 1 → Null (2026-11-30): assistant Pause exists via the Host (slice 2 keeps Pause); `ApexAgentAll` can live in a tab; kept-list gaps found (steps, N steps, Next steps, Queue for…, call strip, `/plan` chip); drafts memory-only; "Seen" unsourced. Rev 2 adds slice 1b, moves the call strip to slice 4, and specifies Drafts and Seen.
- Rev 3 (2026-11-30): slices 1–4 built (PR #121, `17807c2c`). Adds slice 1c, the Host feeds that 1b could not wire: live steps for every reply, saved "N steps", Next steps. To Null.

## Owners

Jigga: plan and integration. Null (+ three Luna agents): implementation, one slice per PR. Mythos: independent review of each PR. Wiseup2Riseup: tests each build on the iPhone.
