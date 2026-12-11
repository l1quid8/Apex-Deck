# Alfred: conversational handoff (no forms)

Status: plan for review. Owner: Opussy. Reviewer: a different model (permission change, deep review).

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

## Design

**Authority stays where it is:** a job may start only from the human's own, verified, non-legacy message
(the existing `human_requests_work` + `message.outside.is_none()` checks). What changes is *how the human's
words are turned into a destination*. Model-selected fields are no longer the only source.

### A. Host resolves the destination from the human's words ("intent slots")
New module `personal_handoff/intent.rs`. It is pure and unit-tested. It reads only the human message, plus the previous
human message when that message is a bare follow-up ("call it bug #4", "yes", "go").
- **Workers:** whole-word matches against saved profile display names and ids (`session.profiles`, current names only).
  A name the human typed always wins over the model's choice.
- **Thread:** "new thread", "a thread called X", "call it X" → `new_thread` + title. A match on an existing
  thread title → that thread. The "last destination" fallback stays as it is.
- **Project:** "in <project>" / the only authorized project / the last-used project.
- **Mode:** the existing `human_handoff_mode` (the "no file changes" read-only cap stays).

### B. Outside-content guard: one-tap confirm, not a form
When `seen.any()` and the request is a verified human work request, the host builds the destination from the
**human's words only** (A). Model-proposed fields are ignored. The draft is saved fully filled. Alfred posts one line,
"Start **Bug #4** in apex-deck with Opussy + Methos?", with a **Start** button. "go", "yes" and "start" from the human also start it.
If a slot is genuinely missing, Alfred asks **one** question in words ("New thread or Bug #4?"). The next human
message fills the slot (`HandoffSlot` stays the state machine; the answer comes from text, not buttons).

### C. No outside content: start right away (pending the user's decision)
The draft is admitted at once. The reply is the one-line plan, the chip and Stop.

### D. Drop the verb allow-list
`human_requests_work` becomes "the human asked for work on a project". It is true when intent slots (A) found a worker, a thread
or a project together with a task description, OR the model proposed a delegation for this human event. The read-only
cap and the "have you / did you / tell me" question rejects stay. "Yes", "go" and "do it" after an Alfred offer resolve
to the offer recorded on the previous Alfred message (new field `offered_handoff` on that message).

### E. Mode-aware worker check before admission
If a named worker can't run the mode (Gemini + isolated), Alfred says so in one sentence:
"Negron can't work in a separate copy. Use Opussy instead, or run Negron in place?" No job is created.

### F. Real reasons
`Err(e)` from capture/admission is kept and shown as one plain sentence.

### G. UI removal
- Phone + desktop: `HandoffDraftView`'s project/thread/worker pickers and the "Delegate a task" button on
  `delegation_failed` go. The draft is shown as one line plus Start.
- Alfred's "Read the chat. Its saved messages are in Tasks." bubbles move into the grey steps line (already built in #181).

## Out of scope
Thread read limits (Thadious, `fix/alfred-full-thread-reads`). The Tasks-screen "Delegate a task" form for manual use stays.

## Tests
- `intent.rs`: "lets get opussy and methos on X", "create a new thread with opussy", "call it bug#4" follow-up,
  "yes" after an offer, an unknown name → one question, an old name ("Forge") → current profile only if unambiguous.
- `commit_reply`: with `seen.any()`, model workers are ignored and human-named workers are kept.
  Without it, the job starts. Gemini + isolated → refusal sentence, no task.
- Live: re-run the 6:14 sentence and the Dec 6 three-message sequence on the 13 Pro (Dev-HMR bundle).
