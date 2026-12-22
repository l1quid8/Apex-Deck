# Alfred Honest Results Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Alfred stops losing conversations, agent settings and jobs, and never reports something as done when it wasn't.

**Architecture:** All behaviour changes are in the Rust host (`crates/apex-host`). Archive stops deleting the room; history changes ask one shared "can this task run again?" check first; agent edits merge under the profile lock; queued jobs are re-read at the moment they start; start failures leave a durable marker that the existing delegation-report pass turns into one chat message.

**Tech Stack:** Rust (tokio, serde), React/TypeScript for two copy changes, `cargo test`, `node --test`.

**Spec:** `docs/superpowers/specs/2026-12-21-alfred-honest-results-design.md`

## Global Constraints

- Line numbers are from `origin/main` at `bc9e7e1e6`. Find the named function if they have moved.
- Worktrees come from `origin/main` per `AGENTS.md`; run `npm ci` in each. Never build in the shared dev checkout.
- **PR A** `fix/alfred-keep-work`: Tasks 1 to 3. **PR B** `fix/alfred-honest-results`: Tasks 4 to 7. The two are independent. Task 8 runs on both.
- PR A's first commit adds this plan and the spec.
- `npx tsc --noEmit` must pass. Both PRs need a cross-model review and the user's yes before merge.
- No attribution lines in commits or PR text. No new dependencies. No saved-file format change that an older build can't read.
- Lock order: personal document, then task ledger. Never take the personal lock while holding a room lock.
- Never raise an agent's access, including read to ask. Never report tasks that failed before this ships.
- Rust tests: `cargo test -p apex-host --lib <name>`.

## Review Focus

1. Replying in an archived task whose status is Failed or Interrupted: refused, because the folder is gone. (Task 1)
2. Alfred sends `null` for fields he means to leave alone: treated as "not sent", never as "clear". (Task 3)
3. A task is paused or cancelled while waiting for the project's checkout: it must not start or be marked Failed. (Task 4)
4. The same job fails to start again after a retry: it is reported again. A restart does not report it twice. (Task 5)
5. A reply holds both a dropped schedule and a kept job: the job waits for Start and the person still sees what was dropped. (Task 6)

## Files

| File (under `crates/apex-host/src` unless noted) | Change |
|---|---|
| `assistant_service.rs` | Archive, continuation check, fresh dispatch, start-problem marker |
| `host.rs` | Check before revert and rewind; `retire_room_runtime` |
| `storage.rs` | `patch_admin_agent_profile` |
| `personal_admin.rs`, `personal_admin/catalog.rs` | Partial agent edits |
| `assistant_delegation.rs`, `personal_worker/delegation_reports.rs` | Report start problems |
| `personal_worker.rs`, `personal_worker/admin.rs` | Keep or drop actions after a lookup; approval wording |
| `src/AssistantProjects.tsx` | Archive wording |

---

## PR A: `fix/alfred-keep-work`

### Task 1: Archive keeps the conversation

**Files:** Modify `assistant_service.rs` (`"archive"` arm ~1768-1850, `continue_thread_expected_with_answer_guidance` ~1326-1362), `src/AssistantProjects.tsx:320`. Test: `assistant_service.rs` tests, `tests/assistant-projects-component.test.mjs`.

**Interfaces:** Produces `pub(crate) fn task_continuation_refusal(task: &AssistantTask) -> Option<String>` in `assistant_service.rs` (Task 2 uses it), and `fn retire_room_runtime(&self, id: &str) -> Result<(), String>` in `host.rs`: everything `room_delete` tears down except the tombstone, the transcript and the journal.

Archived threads now stay in the desktop and phone lists until the person deletes them. That is intended.

- [ ] **Step 1: Write the failing tests.** In `isolated_task_runs_in_task_worktree_and_accepts_through_integration`, replace the assertion that the execution `is_tombstoned()` after archive with:

```rust
let child = archived.execution_thread_id.clone().unwrap();
assert!(!f.host.assistant_tasks.execution(&child).unwrap().unwrap().is_tombstoned());
assert!(f.host.store().room(&child).unwrap().is_some());
assert!(!Path::new(execution_path).exists());
```

Add `archived_task_thread_opens_but_refuses_replies`: take a queued isolated task through `begin_attempt` and `finish_attempt` with `Failed` (`ReadyForReview` can't move straight to `Failed`), record the transcript, archive, then assert:

```rust
let state = f.host.room_state(child.clone()).unwrap();
assert_eq!(state["snapshot"]["transcript"], transcript_before);
let error = f.runtime.block_on(f.host.assistant_continue_thread(/* child, "carry on" */)).unwrap_err();
assert_eq!(error, "This task is archived, so it can't run again. You can still read the conversation.");
```

Repeat the `room_state` assertion on a second `Host` opened on the same data folder, to cover a restart. Before archiving, open the room and assert afterwards that the host holds no live handle, runner or command wake for it. Copy the argument list for `assistant_continue_thread` from the existing call at ~4876.

- [ ] **Step 2: Run them.** Both FAIL: the execution is tombstoned and the room is gone.
- [ ] **Step 3: Change the archive arm.** Remove `tombstone_task_executions` (nothing else calls it, so delete the function) and `room_delete`. Extract `retire_room_runtime` from `room_delete` and `room_delete_body_locked`: computer access, runner, command wakes, file snapshots, agent sessions, pending approvals, agent copies, temp folder and the live handle. `room_delete` keeps using it. Archive calls it before `archive_worktree`, after its refusal checks, and refuses if the worker is busy. Keep the lease, worktree and `archivedAtMs` handling.
- [ ] **Step 4: Extract `task_continuation_refusal`** from the existing status `match`, the pending-integration check and the `budget_exceeded` check, keeping their messages. Put the archived check first, with the message above. Call it from the function it came from.
- [ ] **Step 5: Change the desktop wording.** Confirm: `Archive this isolated worktree? The task result, accepted changes and worker conversation stay.` Paragraph: `Archiving removes only the isolated worktree. The worker conversation stays readable.` Update the component test to match.
- [ ] **Step 6: Run** `cargo test -p apex-host --lib assistant_service` and `node --experimental-strip-types --test tests/assistant-projects-component.test.mjs tests/assistant-registry.test.mjs tests/assistant-task-model.test.mjs tests/assistant-tasks-component.test.mjs`. Expected: PASS.
- [ ] **Step 7: Commit** `fix(assistant): keep the conversation when a task is archived`

### Task 2: Retry and Revert check before removing anything

**Files:** Modify `assistant_service.rs`, `host.rs` (`room_rewind` ~6356, `room_revert_plan` ~6379, `room_revert` ~6405). Test: `assistant_service.rs` tests.

**Interfaces:** Consumes `task_continuation_refusal`. Produces `pub(crate) fn require_task_history_change(&self, id: &str) -> Result<(), String>` on `Host`: `Ok` for a thread with no execution entry; otherwise `Err("Nothing was removed. {reason}")` when the check refuses. If the task record is missing or the entry is tombstoned, the reason is `The task behind this thread is gone.`

Also produces `fn validate_delegated_attempt(&self, task: &AssistantTask) -> Result<(), String>` in `assistant_delegation.rs`: the checks `begin_delegated_attempt` makes before it claims the attempt (paused, archived, source, access, project tools, endpoint, standing authority). `begin_delegated_attempt` calls the same code.

- [ ] **Step 1: Write the failing test** `finished_task_thread_refuses_history_changes_without_losing_messages`. For a `Done`, a `Cancelled` and a `Running` task, call `room_revert_plan(child, 1, None)`, `room_revert(child, 1, None, true, vec![])` and `room_rewind(child, 1)`. Each must return an error starting with `Nothing was removed. `, and the saved transcript must be equal before and after. For a `ReadyForReview` task, `room_revert` must succeed. For an ordinary thread, it must succeed.

Add `retry_while_the_assistant_is_paused_keeps_the_reply`: a `ReadyForReview` delegated task with its assistant paused. `room_revert` with `bot: Some(worker)` returns `Nothing was removed. The owning assistant is paused.` and the transcript is unchanged. The same call with `bot: None` succeeds, because Revert puts the message back in the box.
- [ ] **Step 2: Run it.** FAIL: the revert succeeds on the finished task.
- [ ] **Step 3: Implement** the check. Call it as the first line of all three functions, before `invalidate_room_runner`, and again in `room_revert` and `room_rewind` after the room lock is held and before anything is cleared. When `bot` is set (a Retry), `room_revert_plan` and `room_revert` also run the workspace-assignment check from `continue_thread_expected_with_answer_guidance` and `validate_delegated_attempt`. Run those only at the top: they take the personal lock, which must never be taken while the room lock is held.
- [ ] **Step 4: Run** the new test plus `cargo test -p apex-host --lib room_revert`, `room_rewind` and `curation_tests`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(assistant): refuse retry before removing a reply that can't be replaced`

### Task 3: Agent edits change only what was sent

**Files:** Modify `personal_admin/catalog.rs`, `personal_admin.rs:464`, `storage.rs` (beside `save_admin_agent_profile`), `personal_worker/admin.rs` (the prompt line holding `Use the normal reply format when finished`). Test: `storage.rs`, `personal_admin.rs`.

**Interfaces:** Produces:

```rust
// catalog.rs: arguments of app.agent.update; app.agent.create keeps Profile
struct AgentUpdate { profile: AgentPatch, clear: Option<Vec<AgentField>> }
// AgentPatch: id required; display_name, backend (Value), persona, access, can_read_images,
// effort, speed, appearance, media, voice all Option; unknown fields refused
enum AgentField { Persona, Effort, Speed, Appearance, Media, Voice } // snake_case on the wire

// storage.rs: returns (session, profile before the edit)
pub(crate) fn patch_admin_agent_profile(&self, patch: Value, clear: &[AgentField])
    -> Result<(Value, Value), String>
```

Merge rules, inside `edit_admin_profiles`:
- Skip `id` and every `null`. Copy every other sent key over the saved value.
- If `backend` has the same `kind` and `tool` as the saved one, copy its non-null keys over the saved backend. Otherwise replace the backend.
- Remove each key in `clear`. A key both sent and cleared is an error: `Choose either a new value or clear for {field}.`
- Refuse `access` above the saved level, in the order `read` < `ask` < `edits` < `full`: `Raise this agent's access in the agent editor.` `check_profile_binding` alone would allow read to ask.
- Parse the merged value as `ParticipantConfig`, then run `check_profile_binding` and the duplicate-mention check on it. The saved id is kept.

- [ ] **Step 1: Write the failing tests.** `admin_agent_patch_keeps_everything_not_sent` in `storage.rs` saves this agent, seeding `session.json` directly because it has Full access:

```rust
json!({"id":"opus","display_name":"Opussy","persona":"Always write tests first.","access":"full",
  "effort":"high","voice":"bf_emma","future":42,
  "backend":{"kind":"agent","tool":"claude_code","model":"opus"}})
```

Assertions, each from a fresh copy:
- `{"id":"opus","display_name":"Opal","persona":null}` changes only `display_name`; the rest of the JSON is equal, `future` included.
- `clear: [Persona]` empties the persona and nothing else.
- `{"id":"opus","backend":{"kind":"agent","tool":"claude_code"}}` keeps `model: "opus"`.
- With `access` saved as `read`, sending `ask`, `edits` or `full` each returns the access error and saves nothing. Lowering `full` to `read` works.
- An unknown id returns `Agent no longer exists`.

In `personal_admin.rs`, `agent_rename_undo_restores_the_whole_profile`: rename through `app.agent.update`, undo, and assert the saved JSON equals the original.

- [ ] **Step 2: Run them.** FAIL: the function doesn't exist, and the catalog refuses a profile without `backend`.
- [ ] **Step 3: Implement** the types, the merge, and the split between create and update in `run_admin_tool`. Undo keeps using `save_admin_profile_if` with a full replace.
- [ ] **Step 4: Tell Alfred.** Add to the prompt line: `app.agent.update changes only the profile fields you send. profile needs id and may hold display_name, backend, persona, access, can_read_images, effort, speed, appearance, media, voice. To empty a field, list it in clear: persona, effort, speed, appearance, media, voice.` Assert in a test that every name in this sentence is accepted by `validate_call`. `AgentPatch` must stay snake_case; the `arguments!` macro would make it camelCase, so derive it directly.
- [ ] **Step 5: Run** `cargo test -p apex-host --lib admin`. Expected: PASS, including `admin_profiles_preserve_identity_revisions_and_previous_json`.
- [ ] **Step 6: Commit** `fix(assistant): merge agent edits instead of replacing the profile`

---

## PR B: `fix/alfred-honest-results`

### Task 4: Start each job from its latest saved copy

**Files:** Modify `assistant_service.rs` (`dispatch_task` ~724, `dispatch_isolated_task` ~965, `redispatch_recovered_queued` ~1166). Test: `assistant_delegation/new_thread_tests.rs`.

**Interfaces:** Produces `fn fresh_queued_task(&self, id: &str) -> Result<AssistantTask, String>`: re-reads the task, runs `ensure_delegated_start`, and errors with `This job is no longer waiting to start.` unless it is `Queued` with no attempts. Also `pub(crate) fn dispatch_queued(self: &Arc<Self>, task: &AssistantTask) -> Result<(), String>`, which is the body of today's loop.

Cause: the loop takes a list, a job's announcement gate is released (revision + 1), `ensure_delegated_start` passes because it reads the new copy, and the job then starts from the old one. `set_result_data` refuses the old revision and `fail_dispatch` marks the job Failed.

- [ ] **Step 1: Write the failing tests** in `new_thread_tests.rs`:

```rust
#[test]
fn queued_job_starts_from_its_latest_revision() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let receipt = f.host.prepare_personal_delegation(new_thread(&f)).unwrap();
    let stale = task(&f, &receipt);
    f.host.assistant_tasks.set_result_data(&stale.id, stale.revision, &stale.owner, stale.result_data.clone()).unwrap();
    f.host.dispatch_queued(&stale).unwrap();
    let finished = wait_for(&f, &stale.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.attempts.len(), 1);
}
```

Add the same test with `mode: TaskMode::Isolated`; if that mode can't run with scripted workers, assert that the result isn't `This task changed; reload it before acting.` Add `note_saved_while_waiting_for_a_slot_survives`: fill the project's isolation slots, dispatch, save a `note`, free a slot, and assert the job runs and still holds the note; it FAILS today with the same message. Add a guard test that may already pass, `job_paused_while_waiting_for_the_checkout_does_not_start`, using `f.input` in Isolated mode because read-only jobs take no gate: hold the project's `checkout_gate`, dispatch, pause the task, release the gate, and assert there are no attempts and the status isn't `Failed`.

- [ ] **Step 2: Extract `dispatch_queued` with no behaviour change, then run.** The first test FAILS with `This task changed; reload it before acting.`
- [ ] **Step 3: Use `fresh_queued_task`** at the start of `dispatch_task`, after each checkout-gate acquisition, after the isolation slot is acquired, and after `assistant_isolation::prepare` returns (both outcomes). Add setup fields to the fresh task's `result_data`, so a note or budget saved meanwhile survives. Use the returned task for every later revision. Keep the last `ensure_delegated_start` before `begin_delegated_attempt`.
- [ ] **Step 4: Run** `cargo test -p apex-host --lib assistant_delegation` and `assistant_service`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(assistant): start queued jobs from their latest saved copy`

### Task 5: Say so when a job never starts

**Files:** Modify `assistant_service.rs` (`fail_dispatch` ~1208, the `NeedsYou` startup branch ~1032), `assistant_delegation.rs` (`cancel_invalid_standing_queue` ~350, `reconcile_delegation_results` ~430), `personal_worker/delegation_reports.rs`. Test: `assistant_delegation/standing_tests.rs`.

**Interfaces:** Produces `result_data["startProblem"] = {"atMs": u64, "reason": String}`, saved just before the task becomes `Failed`, `NeedsYou` or `Cancelled` without an attempt, or while it stays `Queued` because it isn't allowed to start. Also `pub(crate) fn start_problem(task: &AssistantTask) -> Option<String>` in `delegation_reports.rs`, which returns `None` without the marker, with any attempt, or in any other status.

Copy, where the title is the new thread's title, or the first 80 characters of the request, and the reason is the marker's:

| Status | Message |
|---|---|
| Failed | `I couldn't start **{title}**. {reason}` |
| NeedsYou | `**{title}** needs you before it can start. {reason} Open the task to continue.` |
| Cancelled | `I didn't start **{title}**. {reason}` |
| Queued | `**{title}** can't start yet. {reason}` |

- [ ] **Step 1: Write the failing tests.**
  - `job_that_fails_before_starting_is_reported_once`: delete the fixture repo's `.git`, delegate an isolated job, dispatch, wait for `Failed`, then call `reconcile_delegation_results()` twice and once more on a restarted host. Assert exactly one message with that task's id, containing `I couldn't start` and `Delegated editing requires a Git checkout`.
  - `job_that_needs_setup_is_reported`: add `package.json` and `yarn.lock` to the repo and assert one `needs you before it can start` message.
  - `second_failed_start_is_reported_again`: set `startProblem.atMs` to a later time on the failed task and assert a second message.
  - `approved_job_that_cannot_start_is_reported_once`: approve a job in Ask mode, turn the project's tools off before it dispatches, run the pass three times, and assert one `can't start yet` message.
  - `old_start_failures_stay_quiet`: a `Failed` task with no attempts and no marker posts nothing.
- [ ] **Step 2: Run them.** All but the last FAIL: no message is posted.
- [ ] **Step 3: Save the marker** at the three sites, and in the loop of `redispatch_recovered_queued` when `ensure_delegated_start` refuses a job without `standingTrust`. Skip that last case while the announcement is unpublished, the task is paused or cancelled, or the assistant is paused, and don't rewrite a marker whose reason is unchanged. A task the person cancelled or deleted gets none.
- [ ] **Step 4: Report it** in `reconcile_delegation_results`, after the attempts loop and under the same lock and deleted-task check. Use `delegation_reports::post`. The key in `delegated_result_receipts` is `(project, task.id, "start", atMs)`, serialized like the existing key. When a pass saved a marker, call `reconcile_delegation_results` again after the loop, outside any `change_personal` closure.
- [ ] **Step 5: Run** `cargo test -p apex-host --lib assistant_delegation` and `delegation_reports`. Expected: PASS.
- [ ] **Step 6: Commit** `fix(assistant): tell the person when a job never starts`

### Task 6: After a lookup, save it or say it wasn't saved

**Files:** Modify `personal_worker/admin.rs` (~508-516), `personal_worker.rs` (~955, `commit_reply` ~1136-1176), `personal_worker/reply_details.rs`. Test: `personal_worker/tests.rs`.

**Interfaces:** Produces, in `personal_worker.rs`:

```rust
enum DropReason { ReadOthersText, AlreadyActed }
fn drop_unreviewed_actions(reply: &mut ModelReply, why: DropReason) -> Option<String> // the notice
```

`CompletedReply` gains `dropped_notice: Option<String>`. Both apply only after a tool step (`turn.acted`):

| When | Dropped | Notice |
|---|---|---|
| `turn.read_outside`, or the turn began with outside text (`turn_outside`) | `task`, `schedule`, `helpers` | `I didn't {items}, because I'd just read text written by others. Ask me for just that and I'll do it.` |
| Otherwise, `turn.tried_change` | `task`, `helpers`, `delegations`, `handoff_draft` (they could repeat what he just did) | `I didn't {items}, because I'd already made a change in this reply. Ask me for just that and I'll do it.` |

Items, joined with `or`: `run the command`, `save the schedule`, `start the helpers`, `hand off the job`.

- [ ] **Step 1: Write the failing tests,** using `Fixture`, `Fake::say`, `personal_send` and `drain` as in `conversational_admin_records_each_step_and_does_not_replay_a_delivered_action`:

| Test | Script | Assert |
|---|---|---|
| `schedule_after_a_list_lookup_is_saved` | `app.agent.list`, then a daily `df -h` schedule | 1 schedule |
| `memory_after_a_list_lookup_is_saved` | `app.agent.list`, then `remember` | 1 fact |
| `job_after_a_list_lookup_starts` | `app.agent.list`, then one delegation in a Full project | 1 task, `Starting` message |
| `command_after_reading_a_thread_is_dropped_and_said` | `app.thread.read`, then a `task` | no new task beyond the read; reply starts with `I didn't run the command` |
| `schedule_after_project_notes_is_dropped_and_said` | `app.project.memory_list`, then a schedule | 0 schedules; reply starts with `I didn't save the schedule` |
| `job_and_schedule_after_reading_waits_for_start` | `app.thread.read`, then a delegation and a schedule | 0 schedules, 0 started tasks, 1 pending handoff; the message holds the notice and the Start question |
| `dropped_action_notice_is_not_replaced_by_a_job_question` | "Have Maya fix the login": `app.thread.read`, then a `task` | reply starts with `I didn't run the command`; 0 pending handoffs |
| `job_after_creating_a_thread_is_not_started_twice` | `app.thread.create`, then a delegation | 0 tasks; reply holds `hand off the job` |
| `memory_after_a_change_is_saved` | `app.thread.create`, then `remember` | 1 fact |

- [ ] **Step 2: Run them.** The first three FAIL with nothing saved. The "said" and notice tests FAIL on the reply text.
- [ ] **Step 3: Implement.** In `admin_conversation`, stop reducing the final response to its text. `turn.read_outside` is already set for both thread reads and project notes; leave it. In `personal_worker.rs`, right after `settle_reply` and before `propose_model_handoff_control`, call `drop_unreviewed_actions` by the table and pass the notice in `CompletedReply`. In `commit_reply`, skip `hold_unproposed_handoff` when there is a notice, and put the notice before the final reply text, with a blank line, after handoff resolution. Nothing else in `commit_reply` changes. Update the old comment about unreviewed actions.
- [ ] **Step 4: Run** `cargo test -p apex-host --lib personal_worker` and `personal_handoff`. Expected: PASS, including the existing "untrusted content" tests.
- [ ] **Step 5: Commit** `fix(assistant): keep or report actions that follow a lookup`

### Task 7: Say "needs your OK" instead of "Submitted"

**Files:** Modify `personal_worker/admin.rs` (`native_admin_room_task` return ~470, the reply at ~614). Test: `personal_worker/tests.rs`.

**Interfaces:** Produces `"taskStatus"` in the JSON `native_admin_room_task` returns for a submitted task.

| Status | Reply |
|---|---|
| NeedsYou | `This needs your OK first. Nothing has happened yet.` |
| Failed, Cancelled | `That didn't work. {the task's own result line}`; the receipt only says "Action failed" |
| Done | `{summary}` |
| Anything else | `I've started it, but it hasn't finished yet.` |

- [ ] **Step 1: Write the failing test** `admin_action_waiting_for_approval_says_so`: Ask access, ask "Tidy up the thread names" (a direct "Rename X to Y" runs without approval by design), script `app.thread.rename`, and assert the reply equals the NeedsYou text and the thread's title is unchanged. Add `failed_admin_action_is_not_called_submitted` with the Failed row, asserting the real reason appears.
- [ ] **Step 2: Run them.** FAIL: the reply starts with `Submitted pt-`.
- [ ] **Step 3: Implement** the table.
- [ ] **Step 4: Run** `cargo test -p apex-host --lib personal_worker`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(assistant): say when an action is waiting for approval`

---

### Task 8: Prove both PRs

- [ ] **Step 1:** In each worktree run `cargo test -p apex-host`, `npx tsc --noEmit` and `npm test`. If something fails, run it on `origin/main` before calling it unrelated, and record both results.
- [ ] **Step 2:** Build `cargo build -p apex-daemon --features test-support --bin apex-daemon-fixture` in each worktree and rerun the audit's break-tests against it:

| Break-test | Audit result | Must become |
|---|---|---|
| Archive a finished task, open its thread | permanently deleted | opens |
| Retry on a finished task | 4 messages to 3 | 4 messages, `Nothing was removed.` |
| Rename an agent | other settings erased | only the name changes |
| 4 jobs at gaps of 0, 1, 2, 300 and 301 ms | 2 or 3 of 4 die | 0 die, 5 runs each |
| No-Git and Yarn projects | silent | one message each |
| Look up, then schedule, remember or delegate | nothing saved | saved |

- [ ] **Step 3:** Open the PRs with these results. Get a cross-model review of each, fix the findings and rerun the affected checks. Then ask the user before each merge.
