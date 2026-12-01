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

## Slice 1c: Host feeds for Alfred's steps (rev 8)

What you should see: every Alfred reply shows its live work steps while he works, a tappable "N steps" under the finished reply that opens the list, and up to three tappable Next steps under his latest reply. Today only admin turns stream steps, and nothing is saved.

Host work, owned by the personal worker (`personal_worker/`), keyed by assistant id + personal event id. No room sequence numbers, no new phone-side state, no new cancellation map.

1. **Live steps for every reply.** `run` already threads a progress listener into `assistant_inference::reason` through `request.admin`; only `admin_conversation` sets it. Set the same `personal-stream` listener on the plain `tools.reason` path through one shared helper, so both paths emit identical `work`/`text` events. (Null confirmed this is safe at rev 3.)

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

3. **Next steps, off the reply path.** After a chat reply is **published** (not before), the worker spawns a detached task and moves on to the next event immediately; it never awaits it. So the next reply is never delayed.
   - **When it runs:** Reply suggestions is set to Next steps (same setting and meaning as threads; Decision card and Off skip it), the reply is an ordinary chat reply (not task, approval, admin receipt, handoff, or voice), the assistant is not paused or archived, and this event is still the newest human event.
   - **Privacy:** `endpoint_refusal(assistant, profile)` must pass, same as the reply. Input is only your message and Alfred's reply text, no memory, room context, connectors or tools, so it never sends more than the reply already did.
   - **Spending, authorized on its own:** it never asks you and never borrows the reply's authorization.
     - *Capture inside admission, under the lock.* `admit_model_call` already runs in one `change_assistant`. Inside that same closure, **before** it pushes the "consumed" receipt onto approved tasks and clears `event.spend_approved`, it computes `used_approval = event.spend_approved || <any task the consumption loop is about to receipt>`. It returns `Ok(Some(ReplyAdmission { used_approval }))` instead of `Ok(true)` (`None` replaces `Ok(false)`); `personal_model_event_admission` passes it through. The worker carries it in memory to the publish point. If true, no suggestions for that reply. Reading it outside the lock would race the consume; reading it inside cannot. A reply recovered after a restart never runs suggestions, so nothing needs persisting.
     - *Its own model operation.* `permissions.rs` gets `next_steps_spend_operation(a, event)` = `model_spend_operation(a, "next-steps", &event.id, &event.source, "")`. Tool `model.next-steps` is a distinct operation: its hash never matches a `model.reply` approval, so it can neither use nor consume one.
     - *Checked as unrequested.* `admit_next_steps(id, event_id, profile)` runs in one `change_assistant` just before the call and does **not** call the reply's `spend_hold` (that treats the human message as a request, and it lets `spend_approved` skip the daily limit). Instead, all must hold, read-only:
       - *Positive authorization, never "no hold".* `model_spend_hold` returns None when no Spend grant resolves (the legacy path), so it cannot gate an automatic call. Instead `next_steps_spend_authorized(a, op) -> bool` is true only if:
         - `full_access_operation(a, op)`, with `"model.next-steps"` added to that function's tool list (explicit Full access covers it like `model.reply`); or
         - `a.permissions.resolve(op, false, false)` returns a grant with `scope == AllProjects`, `!revoked` and `mode == Always`.
         It never consults `model_spend_approved` or the `"legacy"` no-grant path. No grant, **Ask**, **On request**, a narrower scope or a revoked grant all mean false, and the call is skipped. No prompt, no hold, no task is written.
       - *No daily limit set, or skip.* A detached call cannot reserve its cost: the next reply is admitted against `effective_personal_spent_today` while the suggestions call is still out, so both could start against the same remaining budget. Rather than add a reservation ledger (pending entries, settlement, restart cleanup) for a convenience feature, Next steps run **only when `a.budget.daily_limit_micros` is `None`**. With any limit set they are skipped silently, whatever the remaining amount. This is the same rule the Host already uses for standing delegation (`personal_cost_inflight` under a limit), applied the cheap way round: the optional call yields instead of the reply waiting. No `budget_hold` split is needed; `spend_hold` is untouched.
       - *Limit turned on mid-call.* If you set a limit during the ≤20 s call, its cost is recorded when it returns (below) and counts from then on. The overshoot is bounded to that one call: one suggestions call per assistant at a time (a second publish while one is out does not spawn another), capped output tokens, and the reply after the cost lands is checked against it normally.
       - `endpoint_refusal` passes; the event is the newest human event and `Done`; not paused or archived; setting is Next steps.
       It writes nothing. Any failure skips silently.
     - *Cost always recorded.* When the call returns with reported usage, its `cost_entry("next-steps", …)` is written in its own `change_assistant` **first and unconditionally**, before the staleness check, so a call whose result is dropped still counts toward the daily limit. A timed-out or failed call with no usage records nothing, matching how the reply path treats provider errors.
   - **Cancellation, reusing what exists:** a 20 s timeout bounds the call. There is no early abort; instead, after the cost write above, the save rechecks the saved state inside one `change_assistant` and drops the result if any of these is true: a newer human event exists, `reply_stopped` is true for this event, a `reply-stop` exists for any later event, the assistant is now paused or archived, or the setting is no longer Next steps. The phone's Stop button has already gone when the reply settles, so the user "cancels" suggestions by sending a new message or pausing, both of which the save sees.
   - **Saved:** `nextSteps: [String]` (max 3, each capped) on that reply's `PersonalMessage`, emitted via `personal-changed`. Saved once: the save is skipped if `nextSteps` is already set. Not retried after a restart. Tapping one sends it as a normal `personal_send`.

4. **Phone.** `ApexAgentAll` renders `stepCount` with the existing steps disclosure (fetches `personal_steps` on tap) and `nextSteps` with the existing suggestion chips, only under the newest Alfred reply. Old Hosts lack the fields, so both stay hidden.

Not in 1c: steps for delegated room work (already in that room), syncing beyond the existing `personal-changed` reload, cost display, an explicit Stop for suggestions.

Tests: Host unit tests for (a) plain reply emits `personal-stream` work events with its event id; (b) steps synced before `step_count` is set; a failed steps write still saves the reply without a count; restart after `saved_reply` re-publishes with the count; stop and failure save a record and the count on the notice; a torn tail (half a line, no newline) followed by a new append reads back the new record, and the torn bytes are gone; (c) next steps: saved once; skipped on Off/Decision card, paused, privacy refusal, limit reached; skipped when the reply used a one-time spend approval (`ReplyAdmission.used_approval` set inside the admitting `change_assistant`); skipped under an **On request** reply grant even though the human asked for the reply (operation checked as unrequested); skipped with **no Spend grant at all** (revision 0 and a revised policy with no matching grant), under **Ask**, under a project-scoped **Always**, and under a revoked **Always**; runs under an all-projects **Always** and under Full access (and `full_access_operation` now lists `model.next-steps`); a `model.reply` approval never authorizes `model.next-steps`; **any daily limit set (even with budget left) means no suggestions call is made**, checked with a fake provider that counts calls; a `spend_approved` event never gets suggestions; **race test: limit unset, slow (blocked) suggestions call in flight, user sets a limit just above today's spend, sends a new message: the reply is admitted against today's spend, the suggestions cost lands, and the following reply is held over the limit; a second publish during the slow call spawns no second call**; `admit_next_steps` never writes a hold, prompt or task; torn tail trim keeps every complete line and appends after the trimmed end; result dropped when a newer message or Stop lands during the call, **and its cost is still recorded**; the next reply starts while a slow suggestions call is still running. Phone tests for both renders, the "no longer available" read, and old-Host hiding. Live: fake provider that emits 3 steps, phone shows live steps, "3 steps", and 3 chips; tapping one sends once.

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
