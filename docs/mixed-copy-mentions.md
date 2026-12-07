# Mixed Original + Copy Mentions (`@agent @agent-2`)

## Decision

A message that names both an original agent and a copy of that same agent (for example, `@flash @flash-2 ...`) is **one work item fanned to both lanes** — matching every other multi-mention such as `@flash @negron`. It stays one chat message, one client queue item (editable and cancelable as a single row while waiting), one host receipt, and one dispatched turn batch.

No code change is needed: the current client queue and host hold logic already enforce these semantics, and the existing guards stay untouched.

## Verified Behavior

1. **Waits for the original's queue before starting the copy.** When the original agent is busy (`working`), the message stays in the client queue until the original goes idle; nothing is sent to the host and no copy is created early. At dispatch, the host creates the copy and delivers the prompt to both lanes together in a single batch.
2. **Refused before copy creation if the original is paused.** When the original agent is held/paused, the entire message is refused (`"A selected agent is paused. Send to each agent separately."`) before any copy is created. If a later admission check fails after copies are created, the host rolls them back so no orphaned copy remains on the roster.
3. **Paused mixed sends are enforced client-side too via `multiHoldRefusal`.** `TurnQueue.multiHoldRefusal` (`src/turnQueue.ts:794-798`) refuses any typed multi-recipient message (`to.length > 1`) when any recipient is in `hostHolds` (for example, when the copy already exists on the roster or when a message spans multiple lanes). It is evaluated at `src/turnQueue.ts:873` to refuse the item immediately before dispatch and re-checked at `src/turnQueue.ts:932` against the fresh recipient list returned by `this.ask` so the next drain pass refuses it. When the copy does not yet exist (`item.to` resolves to `[original]`, so `to.length === 1`), `transferring` forwards the message to the host, where `crates/apex-host/src/participant_holds.rs:153-158` refuses it before copy creation runs.

## Code References (Keep Untouched)

- **Client copy-only guard:** `asksOnlyNewCopyOf` (`src/recipients.ts:58-63`, specifically `if (namedIn(text, people).includes(lane)) return false;` at line `61`, covered by `tests/recipients.test.mjs:77-84`, line `80`).
- **Client queue invariants:** `copyOnly` and `transferring` (`src/turnQueue.ts:871-872`) gate `blocked`, `paused`/`working`, `waitForResume`, and failure-pause handling (`src/turnQueue.ts:885-886`, `:894`, `:1005`). Relaxing `asksOnlyNewCopyOf` to treat `@flash @flash-2` as `copyOnly` would leapfrog earlier queued items for `@flash`, bypass holds/working state, and remove the message from the editable client queue prematurely.
- **Client multi-hold refusal:** `multiHoldRefusal` (`src/turnQueue.ts:794-798`), checked at `src/turnQueue.ts:873` and re-checked after recipient refresh at `src/turnQueue.ts:932`.
- **Host hold enforcement:** `starts_copy` (`crates/apex-host/src/participant_holds.rs:147-158`) requires `!names_original`, returning `"A selected agent is paused. Send to each agent separately."` before `recipients_with_copies` runs at line `192`.
- **Host copy creation and batch fan-out:** `preview_targets` (`crates/apex-core/src/agent_copies.rs:104-117`), `recipients_with_copies` / `add_requested_copies` (`crates/apex-host/src/agent_instances.rs:133-184`), rollback via `forget_agent_copies` (`crates/apex-host/src/agent_instances.rs:188-195`), and single-batch admission in `begin_client_post_keeping_default` (`crates/apex-core/src/concurrent.rs:417-453`).

## Usage and Standing Constraints

- **Synced fan-out:** Mention `@flash @flash-2` in one message when you want both to receive the same prompt together after `@flash` finishes.
- **Immediate parallel copy:** Send a separate message addressed only to `@flash-2` when you want the copy to spin up and run without waiting on `@flash`.
- **Sequential copy numbers:** When requesting multiple new copies in one message, name them in ascending order (for example `@flash-2 @flash-3`, not `-3` before `-2`), as `plan_copy` (`crates/apex-core/src/agent_copies.rs:39-48`) requires each new copy to be the next free number.
- **Future independent-lane semantics:** Supporting independent pause, edit, or cancel per lane for a single mixed prompt would require a dedicated multi-item queue path rather than relaxing `asksOnlyNewCopyOf`.
