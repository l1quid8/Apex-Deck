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

## Slice 1c: Host feeds for Alfred's steps (rev 11)

What you should see: every Alfred reply shows its live work steps while he works, a tappable "N steps" under the finished reply that opens the list, and up to three tappable Next steps under his latest reply. Today only admin turns stream steps, and nothing is saved.

Host work, owned by the personal worker (`personal_worker/`), keyed by assistant id + personal event id. No room sequence numbers, no new phone-side state, no new cancellation map.

1. **Live steps for every reply.** `run` already threads a progress listener into `assistant_inference::reason` through `request.admin`; only `admin_conversation` sets it. Set the same `personal-stream` listener on the plain `tools.reason` path through one shared helper, so both paths emit identical events. (Null confirmed this is safe at rev 3.)
   - **Work events only (rev 11).** The helper emits `kind: "work"` (step labels) and never `kind: "text"`. Raw provider text is Alfred's whole reply JSON, so it would carry `nextSteps`, delegations and other fields to every paired device before the Host has parsed or vetted them. No client renders `text` today (phone `AssistantWorkingTurn` and desktop `ApexAgentAll` read only `work` and `receipt`), so `admin_conversation` drops its `text` emission too, which closes the same leak there. Streaming Alfred's reply words is a later feature and must extract `reply` on the Host first.

2. **Saved steps, restart-safe.** The listener also collects `Progress::Work` steps into a capped `ReplySteps` record (reuse `apex_core::work_steps`, `STEPS_PER_REPLY_MAX`, `dropped`). Order of writes, so "N steps" never points at nothing:
   - a. When the provider call ends (success, error, or Stop observed by the worker), append the record to `personal/<assistant>.steps.jsonl` keyed by event id, with the outcome (`done`/`failed`/`stopped`), and `sync_all` it. Same append-and-sync pattern as `storage.rs::append_steps_line_held`, plus torn-tail repair so a partial write can never damage a later record:
     - Before appending, under the storage write lock, read the file's last byte. If the file is non-empty and does not end in `\n`, a previous append was torn by a crash: truncate **only that incomplete suffix**, back to just after the last `\n` (or to 0 if there is none), and `sync_all`. Complete lines are never touched. Only **then** compute the append offset (seek to the new end); never reuse a length read before the trim. The torn fragment was never acknowledged, so nothing points at it. (Null confirmed this is safe under the existing write lock at rev 5.)
     - Each line is one self-contained JSON record carrying its own `eventId`; there is no offset index to go stale.
     - Read scans lines, skips any line that fails to parse (defence in depth), and returns the last record for that event id.
   - b. Only if (a) succeeded, carry `step_count` into the durable state: on success inside `PreparedPersonalReply` (already saved as `event.saved_reply` before publication, so `recover_saved_reply` re-publishes it after a restart; `recover_saved_reply` must copy `step_count` onto the published `PersonalMessage`, and the field is `#[serde(default)]` so older saved replies load with none); on failure or Stop, on the failure/stop notice linked to that event id, in the same `change_assistant` that marks the event.
   - c. If (a) fails, nothing gets a count. The reply still saves; steps are never a reason to fail a reply.
   - d. A crash *during* the provider call loses the in-memory steps; the event recovers as today with no "N steps". We never promise a record we did not write.
   - e. A crash between (a) and (b) leaves an orphan line, which is harmless; an event id is appended at most once per attempt and reads take the last line for that id. A crash *inside* (a) leaves a torn tail, which the next append trims, so a later valid record is always readable.
   - Read: `personal_steps { assistantId, eventId }` returns the record or "Steps are no longer available." The phone shows that text instead of an empty sheet.

3. **Next steps, inside the reply call (rev 10).** Revisions 3 to 9 ran a second, detached model call for suggestions. Every review round found another hole in giving that call its own spending admission, daily-limit accounting, unknown-cost ledger and cancellation. All of that exists only because there was a second paid call. Rev 10 removes it: Alfred's reply is already one JSON object with optional fields (`personal_worker/context.rs`, parsed by `parse_reply` into `ModelReply`), so Next steps become one more optional field of the same call.
   - **Prompt.** Only when Reply suggestions is set to Next steps, the reply instructions gain one line: `"nextSteps": ["..."]`: up to 3 short things the user is likely to ask you next, written as the user would say them; omit when nothing obvious follows. Off and Decision card leave the prompt unchanged.
   - **Parse.** `ModelReply` gets `#[serde(default)] next_steps: Vec<String>`. Sanitize once: trim, drop empties and duplicates, cap each at 80 chars and the list at 3 (`next_steps::MAX_STEPS`). Anything malformed becomes an empty list, never a failed reply.
   - **Eligibility decided once, before any transformation (rev 11).** Later code rewrites the reply in several places (`settle_reply`, the model-handoff control at `personal_worker.rs:886`, the unrouted-handoff fallback at `:1047`, handoff-save and bulk-delete errors), and some of them clear `task` before others look at it, so no single clearing point is reliable. Instead, immediately after `parse_reply` and before `settle_reply`, `std::mem::take` the field out of `ModelReply` into a local `next_steps`. Keep it only if **all** hold on the raw parse: the setting was Next steps at admission; the turn is a plain `tools.reason` reply (not `admin_conversation`, not voice, not computer use); and the reply has no delegations, `bad_delegations == 0`, no handoff draft, task, schedule or helpers (remember/forget are fine). Otherwise it becomes empty. `ModelReply` no longer holds suggestions after that point, so no transformation can leak or resurrect them.
   - **Carried, not re-derived.** The eligible list is passed to `commit_reply` as its own argument and written into `PreparedPersonalReply`. If any rewrite branch inside `commit_reply` replaces the reply text (unrouted handoff, handoff-save error, bulk-delete error), it also empties the carried list, because the suggestions answered text the user will no longer see.
   - **Saved with the reply.** `PreparedPersonalReply` gets `#[serde(default)] next_steps`, so it is in `event.saved_reply` before publication; `recover_saved_reply` copies it onto the published `PersonalMessage` as `nextSteps` (older saved replies load with none). No separate write, no retry, nothing to repair after a crash.
   - **Spending, privacy, cancellation: unchanged by design.** Same call, same endpoint, same input, same admission, same recorded cost (a few dozen extra output tokens). No new model operation, permission rule, cost entry, placeholder, pending state, timeout or recheck. Stop or a new message stops the reply, and the suggestions with it.
   - **Display rule** (phone, unchanged): chips only under the newest Alfred reply; tapping one sends it as a normal `personal_send`.
   - **Tradeoff accepted:** a model can omit or ignore the field, and then there are simply no chips. Quality depends on the reply model, not a separate prompt. Threads keep their existing separate-turn suggestions; this applies to Alfred only.

4. **Phone.** `ApexAgentAll` renders `stepCount` with the existing steps disclosure (fetches `personal_steps` on tap) and `nextSteps` with the existing suggestion chips, only under the newest Alfred reply. Old Hosts lack the fields, so both stay hidden.

Not in 1c: steps for delegated room work (already in that room), syncing beyond the existing `personal-changed` reload, cost display, an explicit Stop for suggestions.

Tests: Host unit tests for (a) plain reply emits `personal-stream` work events with its event id; (b) steps synced before `step_count` is set; a failed steps write still saves the reply without a count; restart after `saved_reply` re-publishes with the count; stop and failure save a record and the count on the notice; a torn tail (half a line, no newline) followed by a new append reads back the new record, and the torn bytes are gone; (c) next steps: parsed from the reply JSON and published on the message; absent field, malformed field, more than 3, duplicates and over-long items all sanitize without failing the reply; empty for delegation/bad-delegation/handoff/task/schedule/helpers/admin/voice/computer-use replies, decided on the raw parse; a reply whose task is removed by the model-handoff control still gets none; each `commit_reply` rewrite branch empties them; no `personal-stream` event of kind `text` is emitted on either path, and no streamed event contains `nextSteps`; prompt line present only under Next steps and absent under Off and Decision card; recovered after a restart from `saved_reply`; an older saved reply without the field recovers with none; **exactly one provider call per reply** whatever the setting (fake provider counts calls). Phone tests for both renders, the "no longer available" read, and old-Host hiding. Live: fake provider that emits 3 steps, phone shows live steps, "3 steps", and 3 chips; tapping one sends once.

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
- Rev 3 → Null (2026-11-30): listener reuse safe; asked for suggestions cancellation without delaying the next reply, privacy and spend checks for the extra call, and restart-safe steps. Rev 4 runs suggestions detached after publish, rechecks saved events at save time, gates on `endpoint_refusal` + no spend prompt + daily limit, records cost, and orders the steps write (sync, then count) so "N steps" always opens a record.

- Rev 4 → Null (2026-11-30): detached `change_assistant` safe (shared lock); optional `step_count` survives recovery if `recover_saved_reply` copies it. Asked to capture one-time approval before admission consumes it, authorize suggestions independently, record cost even when stale, and make the steps append recoverable after a partial write. Rev 5 adds `reply_used_approval` captured pre-admission, a separate non-holding `admit_next_steps`, an unconditional cost write before the staleness check, and torn-tail repair on append with a skip-bad-lines reader. `recover_saved_reply` copies `step_count` onto the published message (Null's note, now explicit in 2b).
- Rev 5 → Null (2026-11-30): `spend_hold` is read-only but treats the human message as a spend request, so it could authorize Next steps under On request; torn-tail repair safe if it trims only the incomplete suffix and computes the offset afterwards. Rev 6 gives Next steps its own `model.next-steps` operation checked with `human=false` plus a budget check with no approval bypass, moves the approval capture inside `admit_model_call`'s closure (returned as `ReplyAdmission`), and states the trim-then-offset order.
- Rev 6 → Null (2026-11-30): `model_spend_hold(..., false)` returns None when no Spend grant resolves, so Next steps could spend with no standing permission; budget split and in-lock approval capture sound. Rev 7 replaces that check with a positive `next_steps_spend_authorized` (Full access, with `model.next-steps` added to `full_access_operation`, or an all-projects, unrevoked **Always** grant) and adds no-grant, Ask, scoped and revoked cases to the tests.
- Rev 7 → Null (2026-11-30): permission gap closed; daily-limit race: a detached call and the next reply can both start against the same remaining budget. Rev 8 skips Next steps whenever a daily limit is set (no reservation ledger), caps them at one in-flight call per assistant, bounds the mid-call limit-on case to that one call, and adds the slow-call race test.

## Owners

Jigga: plan and integration. Null (+ three Luna agents): implementation, one slice per PR. Mythos: independent review of each PR. Wiseup2Riseup: tests each build on the iPhone.
- Rev 9 → Null (2026-11-30): the pending unknown-cost entry could be hidden by later helper/avatar costs, the same-endpoint unknown lookup could keep prompting, and the Costs panel would mislabel `next-steps-pending`. Rev 10 drops the second model call entirely: Next steps become an optional field of Alfred's existing reply JSON, so no separate admission, cost ledger, race or cancellation exists to get wrong. Slice 1c items 1, 2 and 4 are unchanged.
- Rev 10 → Null (2026-11-30): the Host streams raw provider text (including `nextSteps` JSON) as `text` events, and the clearing point at `:1055` runs after other paths may already have cleared `task`. Rev 11 streams work events only on both paths (no client renders `text`), and decides suggestion eligibility once on the raw parse, taking the field out of `ModelReply` before any transformation and carrying only the eligible list into `PreparedPersonalReply`.
