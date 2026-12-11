# Alfred: conversational handoff (no forms)

Status: rev 2, Negron findings 1-6 folded in. Owner: Opussy. Reviewer: a different model (permission change, deep review).

## What the user should see

You say "lets get opussy and methos on bug #4 in a new thread". Alfred answers in one line:
"Starting **Bug #4** in apex-deck with Opussy + Methos · can edit files", with the job chip and Stop under it.
There's no project, thread or agent picker.

## Evidence (iPhone 13 Pro, regular app 0.9.21, WDA probe 2026-12-10)

- 6:14 "create a new thread with opussy. Build the #2 option…". Alfred showed the project/thread/worker picker
  (the outside-content guard fired because an earlier thread read was in context). The job record is
  `task-…027`: `thread: null`, `workers: ["forge","mythos"]`, `mode: isolated`. Opussy (`jigga`) was dropped.
  Negron (`forge`, Gemini) leads and can't run an isolated job, so the job sits at "needs you".
- 5:50 and 5:51 were refused, and 5:52 "In tiles/features **run** …" worked. The only difference was the opening verb.
- 6:01 "Yes" to Alfred's own offer got "There is no single active task to control."
- Dec 6: "Lets start a new thread with opussy and methos", then "Call it bug#4", then "Why". None of them started anything.

## Root causes in code (main d709b405)

1. A verb allow-list gates work: `assistant_conversation.rs:~1535` and `assistant_delegation.rs:85` (`human_requests_work` / `direct_imperative`).
2. `personal_worker.rs:1077` (`commit_reply`): when `seen.any()` is true, every model delegation is replaced with an
   **empty** unrouted draft (`save_unrouted_human_handoff`, project/destination/workers all None).
   Names the human typed ("with opussy") are thrown away, and the human has to re-pick them in a 3-step form.
3. `personal_worker.rs:1103`: `Err(_)` from `capture_personal_handoff` drops the reason, so the user only sees "Deck turned down the project details".
4. Worker options (`personal_handoff_options_impl`) offer workers that can't run the job's mode (Gemini for `isolated`).
   They also name workers by the first room that has that participant id, and ids are reused under old names
   (`forge` is Forge or Negron, `jigga` is Jigga or Opussy).
5. Small shape errors in Alfred's delegation (worker display name vs id, a missing new-thread title) are refused instead of normalised (`personal_worker.rs:~2146`).

## Design (rev 2, after Negron's review of da6f4e57)

**Authority stays host-side.** A job may start only from the human's own, verified, non-legacy message
(`message.outside.is_none()`), and only when the **host** recognises work intent in that text. A model-proposed
delegation never counts as intent on its own (rev 1's "OR the model proposed a delegation" made the check circular).

### A. One `PendingHandoff` state machine (replaces rev 1's `offered_handoff` and N-1 lookback)
`save_unrouted_human_handoff` and `save_personal_handoff_draft` collapse into one draft that persists partial slots:
`project`, `destination` (thread or `new_thread` + title), `workers`, `mode`, `original_request`, `missing`.
`missing` gains a `Confirm` slot (`HandoffSlot::Confirm`, `HandoffSelection::Confirm`, regenerated
`src/generated/protocol.ts`). After every fill, `missing` is recomputed with `missing_slot_for`, never the hardcoded
Project → Thread → Workers order (`apply_selection`, `personal_handoff_select_impl`).
- `original_request` and `mode` come from the human message that opened the draft. A "no file changes" cap survives follow-ups.
- The draft is set aside by any unrelated human message, so a later "yes" can't fire it.

### B. Intent slots from the human's words (`personal_handoff/intent.rs`, pure, unit-tested)
Reads only the current human message (and, when a draft is open, fills only `draft.missing`).
- **Work intent:** existing imperative verbs + scope strip, plus natural frames: "let's / lets", "we need / we should /
  i think we need", "get X on", "put X on", "new thread with…". Questions, quotes, negations and the
  "have you / tell me / do you / did you" rejects stay rejected. `direct_imperative` is shared with per-project ApexAgent
  (`assistant_conversation.rs:1655`); the new frames go in a personal-only wrapper so that boundary doesn't move.
- **Workers:** only with assignment framing (`with / use / have / ask / get / put / assign <name>`, `@name`, or a bare
  answer to a Workers question). Negated mentions ("not Negron", "don't use Negron") are skipped. "Fix the null check"
  does not name Null. Names resolve against `session.profiles` current display names first; an old id only if unambiguous.
- **Thread:** "new thread", "a thread called X", "call it X" → `new_thread` + title; an exact existing title → that thread.
- **Project:** "in <project>", else the only authorized project, else ask one line (never guess).
- **Mode:** `human_handoff_mode` on `original_request`.

### C. `commit_reply` flow
1. If a draft is open, `personal_handoff_human_reply` handles it first: cancel; confirm ("yes / go / start") only when
   `missing == Confirm` **and** no worker question is waiting; otherwise fill `missing` via `intent.rs`.
   Confirm matching stays local to `personal_handoff.rs`; the shared `PlainReply` contract
   (`assistant-handoff-replies.tsv`) is unchanged. A bare "yes" with no draft and no single waiting worker goes to the
   model instead of failing with "no single active task" (the 6:01 case).
2. Otherwise build one candidate. Human slots override model `project / destination / workers`.
   When `seen.any()` is true, **every** model field is ignored, including `brief`: `brief = original_request`.
3. **Mode check on every worker**, not only the lead, with a sync helper shared from `assistant_isolation.rs`
   (`assistant_service.rs:1419` checks all participants). Personal delegation never runs `InPlace`
   (`assistant_delegation.rs:219`, `assistant_service.rs:170`, `personal_handoff.rs:824`), so the only offers are an
   isolation-capable worker or read-only: "Negron can't work in a separate copy. Use Opussy instead?" Draft keeps
   everything else with `missing = Workers`.
4. A slot still missing → save the draft with that one slot and ask one question in words ("New thread or Bug #4?").
5. All slots filled:
   - Host-recognised intent, `!seen.any()`, and the user's setting allows it → admit now; reply is the one-line plan + chip + Stop.
   - Otherwise (`seen.any()`, the model proposed work on non-work text, or the user wants confirm-always) →
     `missing = Confirm`; the **host renders** the one-line plan (project, thread, workers, mode) with Start / Cancel.

### D. Taint that lasts (pre-existing gap, widened by #208's full reads)
`admin_conversation` tracks `seen_outside` but never returns it (`admin.rs:431,536`), and `commit_reply` only sets
`OutsideSource::Screen` (`personal_worker.rs:1225`). After `FRESH_RESULT_MS` (2 min) Alfred's own summary of a read
thread is in context with `seen.any() == false`. Fix: return `seen_outside` and persist `OutsideSource::Report` on any
reply produced after reading thread or memory content.

### E. Real reasons and normalisation
- Keep `Err(e)` from capture/admission (`personal_worker.rs:1103`) and show it as one sentence.
- `reply_json` (`:342-355`) records why a delegation failed schema parsing, not just a `bad_delegations` count.
- `task_check` (`:2146`): when `argv[0]` is a known room tool (`room.assign`…), move it to `task.tool` instead of refusing.
- `delegation_failed` is tagged from a typed kind, not by string-matching the old refusal text (`:1225`).
- `delegation_worker` (`:1040`) resolves names for `new_thread` from saved profiles, not only existing rooms.
- `personal_handoff_options_impl` (`personal_handoff.rs:892`) stops letting old room names shadow `session.profiles`.

### F. Alfred knows the agents up front
`personal_room_context` includes eligible saved profiles (id, current display name, can run isolated) so step 0 can
delegate without `app.agent.list` (`admin.rs:450` strips delegations when `step > 0`).

### G. UI
- Phone + desktop: `HandoffDraftView` loses the project/thread/worker pickers. It shows the host-rendered one-line plan
  with Start / Cancel when `missing == Confirm`, and nothing extra while a question is asked in words.
- The "Delegate a task" button on `delegation_failed` goes.
- "Read the chat. Its saved messages are in Tasks." folds into the grey steps line only for **succeeded inline** reads
  whose reply has `stepCount > 0` (`assistantConversation.ts:18`). Failed, standalone and scheduled reads stay visible.

## Decisions (Wiseup2Riseup, 2026-12-10)
- Clean request in your own words (no thread read in context): **start right away** with Stop on the job chip.
  Anything after Alfred read a thread still needs a tap on Start or "go".
- Agents named but no project: **ask one line** ("Which project: apex-deck or hem?"). Never guess.
- A named agent can't run isolated: **suggest an eligible agent and wait** for "yes" or a name. No silent swap,
  no read-only fallback.
- Mock-up (4 screens, no pickers) approved: build it.

## Out of scope
Thread read limits (PR #208). The Tasks-screen "Delegate a task" form stays. Mid-turn steer from Alfred's chat (dropped).

## Tests
- `intent.rs`: "lets get opussy and methos on X", "create a new thread with opussy", "use Opussy, not Negron",
  "have Opussy fix what Negron broke" (Opussy only), "fix the null check" (no worker), "call it bug#4" filling a draft,
  "yes" with no draft, old name "Forge" → current profile only if unambiguous.
- `commit_reply`: `seen.any()` ignores model workers and brief; no-taint start; Gemini or any non-isolated worker →
  one sentence, no task; "no file changes" survives a "call it X" follow-up; unrelated message sets the draft aside.
- Taint: a reply written after `app.thread.read` is still tainted after 2 minutes.
- Live: the 6:14 sentence, the Dec 6 three-message sequence, and "Yes" to an Alfred offer, on the 13 Pro (Dev-HMR bundle).
