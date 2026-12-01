# `apex -p` design spec (print mode)

Original print-mode design, 2026-11-29. The interactive-only issuance design below has since been extended to enrolled provisioning scripts. [Current macOS CLI grant management](cli-grant-management.md)

## What it is for

`apex -p` (long form `apex --print`) runs one agent turn without a person at
the keyboard, the way `claude -p` does: from a script, a cron job, CI, or
another tool. It sends one prompt to one agent in the current folder, prints
the result, and exits with a code that says how it ended.

```sh
apex -p "Summarise what changed this week"
git diff | apex -p "Review this diff" --agent claude
apex -p "Fix the failing test" --grant g_7f3a --output-format stream-json
```

Like `claude -p`:

- The prompt is the argument after `-p`. Piped stdin is added as context
  ahead of it. With no prompt argument, the whole of stdin is the prompt.
- It works in the current directory unless `--folder` says otherwise.
- By default it prints only the final reply text. `--output-format json`
  prints one JSON object at the end; `--output-format stream-json` prints the
  event lines in section 3.

Unlike `claude -p`, it never raises access from a flag alone (section 1), and
it stops instead of waiting when an approval is needed (section 2).

It is not a second chat client. It never shows menus, never asks questions on
the terminal, and never approves anything on a person's behalf. `-p` is free
in today's argument parser (`args.rs` only uses `-h` and `-V`).

## Why it needs its own rules

Today the CLI is built around a person being present:

- `authority::assert_trusted_startup` refuses to start without a terminal on
  stdin and stdout.
- Protected commands (runners, approvals, access changes) need a broker
  receipt, and `Journal::issue` only signs one for the pinned installed UI
  after an explicit submit.

An unattended run has no one to make that submit. So `apex -p` cannot mint
authority. It may only **use** authority a person granted earlier, through the
existing broker. Everything below follows from that.

## 1. Access starts at Read

Every run starts at `Access::Read`. With no flags, the agent may read files in
the folder and reply. It may not edit files or run commands. A Read run needs
no grant and never talks to the provenance broker, which matches the rule in
`controller.rs`: reads never ask the broker for authority.

Anything above Read must be granted **explicitly** and **narrowly**:

| Grant          | What it allows                                        | How narrow                                   |
| -------------- | ----------------------------------------------------- | -------------------------------------------- |
| `edit:<glob>`  | Edit files matching the glob                          | Globs are relative to the folder; no `..`, no absolute paths, no bare `**` |
| `run:<argv>`   | Run one exact command prefix, e.g. `run:npm test`     | Matched on parsed argv, not a shell string; no pipes, redirects or `sh -c` |
| `full`         | Everything Full allows today                          | Only through a signed grant (section 5), never a flag alone |

Rules:

- Grants add up; they never widen each other. `edit:src/**` does not let the
  agent run `git commit`.
- There is no "Ask" level in print mode. Ask means "show the person first", and
  there is no person. Anything Ask would have shown becomes an approval stop
  (section 2).
- A grant can only narrow what the agent's own Deck profile allows. If the
  agent is set to Edits in Deck, `apex -p` cannot give it `run:`.
- Any grant above Read must arrive as a signed grant from the broker. Flags on
  the command line only **select** from what that grant covers; they cannot
  create authority. `--allow edit:docs/**` with no matching grant exits 10.

## 1a. One daemon command runs the turn

Today's commands can't run a Read turn safely without a person:

- `RoomCreate` is `Policy::PROTECTED_TERMINAL` (`command.rs`), so making a new
  thread needs a broker receipt, which an unattended run can't get.
- `RoomPost` is open, but it runs the turn at the thread's **saved** access.
  `apex -p --thread <id>` on a thread saved at Edits or Full would run at that
  level. That breaks "starts at Read".
- Changing access first (`room_apply_access`) is the approval surface, which
  `apex -p` must never touch (section 5), and it would change the saved
  setting a person chose.

So `apex -p` sends one new daemon command and nothing else:

```
PrintTurn { folder | thread, agent, prompt, grant: Option<id>, allow: Vec<grant> }
```

- **Admission.** `Policy::OPEN_TERMINAL`, like `RoomPost`. It is safe to leave
  open because it can't raise access on its own: with no `grant` the turn is
  Read; with a `grant` the daemon checks the ledger (section 5) before the
  turn starts. The client never sends an access level.
- **Access is set for this turn only, inside the daemon.** The turn runs at
  Read, or at what the grant and `allow` cover, whatever the thread is saved
  at. The saved access is never read as the turn's access and never written.
  A thread saved at Read is not raised; a thread saved at Full is not used at
  Full.
- **New threads.** With no `--thread`, the daemon creates the thread itself,
  saved at Read, with the one agent and the folder as its `cwd`. This is not
  `RoomCreate` and takes no receipt: a Read thread with one agent grants
  nothing. It is shown in Deck as a print-mode thread.
- **Existing threads.** `--thread` must name a thread in the same folder that
  has the named agent and is not an assistant task thread (those already need
  a receipt to post to). Anything else exits 10.
- **Write slot.** `PrintTurn` waits for the thread's write slot like any turn,
  bounded by `--timeout` (exit 30). It never stops another turn.

## 2. Approval needed: exit, don't wait

When the agent tries something its grants don't cover (an edit outside the
glob, a command not on the list, a tool that would raise access), `apex -p`:

1. Writes an `approval_required` event with what was asked, the tool, the
   path or argv, and the thread id.
2. Stops the turn (the same effect as `room_stop`), so the run does not hold
   the thread's write slot while nobody is watching.
3. Leaves the request visible in the Deck thread, marked
   "Stopped: approval needed, no one to ask", so a person can see it later.
4. Exits with code **20**.

It never waits, never retries, and never approves. The caller decides what to
do: widen the grant and run again, or send it to a person.

There is no timeout-based fallback to "wait a bit for a human". A script that
sometimes hangs is worse than one that fails clearly.

## 3. Output: one JSON event per line

With `--output-format stream-json`, stdout carries only JSON lines (UTF-8,
`\n`-terminated, one object per line). Stderr is for people and may change
freely; nothing should parse it.

The three output formats share one source, so they never disagree:

| `--output-format` | Stdout |
| ----------------- | ------ |
| `text` (default)  | The final reply text only. On an approval stop, nothing on stdout; the reason goes to stderr. |
| `json`            | One object at the end: the `run_finished` event plus `text` (final reply) and `approval` (if any). |
| `stream-json`     | Every event below, one per line. |

The exit code (section 4) is the same in all three, so a script can rely on
`$?` even with plain text output.

Every event has:

```json
{"v":1,"type":"…","run":"<run id>","seq":0,"ts":"2026-11-29T18:04:05.123Z"}
```

- `v` is the schema version. New fields may be added within a version;
  removing or renaming a field bumps it.
- `seq` starts at 0 and increases by one, so a reader can spot a gap.
- The **last** line is always `run_finished`, except when the process is
  killed. A stream without `run_finished` means the run did not end cleanly.

Event types:

| `type`              | When                                   | Main fields |
| ------------------- | -------------------------------------- | ----------- |
| `run_started`       | Before the prompt is sent              | `thread`, `folder`, `agent`, `access`, `grant` (id or null) |
| `step`              | Each agent work step (tool call, read, edit, command) | `kind`, `summary`, `path` or `argv` |
| `message`           | Agent reply text, once per finished message | `text` |
| `approval_required` | Section 2                              | `tool`, `path` or `argv`, `reason` |
| `error`             | Something failed before or during the turn | `code`, `message` |
| `run_finished`      | Always last                            | `exit`, `reason`, `usage` (tokens, cost if known) |

Reply text arrives as whole messages, not token deltas. Callers of print
mode want the result, not a typing effect, and whole messages keep the stream
small and easy to test. Deltas can be a later `--stream-text` flag if someone
needs them.

Step records come from the same source Deck already saves
(`.steps.jsonl`), so what `apex -p` prints matches what the thread shows.

## 4. Exit codes

This list is fixed. New codes may be added only in unused numbers; existing
numbers never change meaning.

| Code | Meaning |
| ---- | ------- |
| 0    | Turn finished normally |
| 1    | Turn failed: the agent or provider reported an error |
| 2    | Usage error: bad flags, bad glob, unknown agent, no prompt |
| 3    | Deck is not reachable (daemon down, socket missing, version mismatch) |
| 4    | Provider not signed in, or out of quota |
| 10   | Access refused: no grant, grant expired, used up, revoked, or doesn't cover the folder, agent or level asked for |
| 20   | Approval needed (section 2) |
| 30   | Time limit reached (`--timeout`, default 30 minutes); turn stopped |
| 130  | Interrupted (SIGINT or SIGTERM); turn stopped |

In `json` and `stream-json` output, every non-zero exit still writes `run_finished` with the same code first,
unless the process could not start at all (code 2 before any output, or 3).

## 5. How it fits with apex-provenance signed approvals

The rule: **a person grants, the broker signs, the daemon checks, `apex -p`
only presents.**

Broker receipts are single-use: `Journal::claim` consumes a receipt once, and
an unclaimed receipt expires after 24 hours (`UNCLAIMED_TTL_MS`). So a grant
that covers 20 runs over 7 days cannot itself be a receipt. The receipt
authorises *creating* the grant; the grant then lives in a protected ledger
that the daemon counts down.

```
person (Deck UI or interactive signed CLI)
   │  "allow agent X in folder F: edit:src/**, run:npm test, 20 runs, 7 days"
   │  (or "unlimited runs" / "never expires", each chosen separately)
   ▼
broker ── issues a print_grant_create receipt (Journal::issue, ui = true)
   │
   ▼
daemon ── claims it at once (single use), then writes the grant into the
          protected ledger print-grants-v1.json (Journal::write_document)
   ⋮
apex -p --grant <id> …     (no terminal, no ability to sign)
   │  presents the grant id with each run
   ▼
daemon ── read_document → checks folder, agent, level, expiry, revoked, uses
          write_document(expected = revision just read) with uses + 1
          applies the grant to this one turn only
```

Details:

- **Granting stays interactive.** A grant is created where receipts are
  already created today: the installed Deck UI, or the signed, root-installed
  `dev.apexdeck.cli` in a real terminal. `apex -p` itself has no way to create or
  widen a grant.
- **Create and revoke are ordinary receipts.** Two new verbs,
  `print_grant_create` and `print_grant_revoke`, are added to `protected()` and
  given a replay key in `stored_command_key()`. Until then they fail closed,
  as every new verb does. The create command binds data dir, folder, agent,
  the grant list, expiry and maximum run count (see "Expiry and run limit"
  below). Both go through the normal
  `issue` → `claim` path, so they get the same uid, data dir, installation
  epoch and issuance-id checks. On Linux they use `issue_at_epoch` /
  `claim_at_epoch` like the other attested verbs. The daemon claims the
  receipt as soon as the person confirms, so the 24-hour limit never bites.
- **The grant lives in a protected ledger.** `print-grants-v1.json` is added
  to the `document_key` allowlist. Only the pinned daemon can read or write
  it, and it is broker-held, so a user-writable file can't add or extend a
  grant. Each entry records the grant id, the bound fields above, `uses`,
  and `revoked`.
- **Expiry and run limit are separate, optional choices.** When creating a
  grant the person picks an expiry date or **Never expires**, and a run
  count or **Unlimited runs**, independently. In the ledger, `expires_at:
  null` means no expiry and `max_runs: null` means no run limit. A grant with
  both set to null works until the person revokes it. The broker's 24-hour
  limit is unaffected: it applies only to the one-time create receipt, which
  the daemon claims as soon as the person confirms. Deck's grant list shows
  such grants as "Until revoked" so open-ended grants stay visible. The
  daemon still counts `uses` on unlimited grants, so the list can show how
  often a grant has run; only the limit check is skipped.
- **Each run is a counted ledger write, not a claim.** The daemon reads the
  ledger, checks the grant, then writes `uses + 1` with
  `write_document(expected = revision it read)`. If another `apex -p` run
  wrote first, the write is rejected ("Protected ledger changed"), the daemon
  re-reads and re-checks, and only then retries. So concurrent runs can't
  race past the limit: a grant for 20 runs stops at 20 even if the grant id
  leaks. With unlimited runs there is no limit to race, but the write still
  goes through compare-and-swap so `uses` stays accurate. A run is counted when its turn starts, not when it finishes, so a
  crashed run still uses one.
- **The grant id is a handle, not a secret.** It only works for the same
  uid, data dir, folder and agent the ledger entry names. Anything else
  exits 10. This binding, plus revoke, is what bounds a grant that never
  expires and has unlimited runs.
- **The grant raises access for one turn.** In `authority::access_effect`
  terms, running with a grant is `Raises`, so it gets the same Linux
  attestation and paired-device checks as any access raise. The raise lives
  only in that `PrintTurn` (section 1a); the thread's saved access is never
  changed, so there is nothing to put back afterwards.
- **`apex -p` never touches the approval surface.** It never sends `room_decide`,
  `room_answer`, `room_apply_access` or `room_set_plan`. Those stay behind the
  existing receipt flow with a person present. That is why section 2 exits
  instead of approving.
- **Read runs skip all of this.** No grant, no broker call, no receipt. That
  keeps the common "summarise / review / explain" case simple and keeps
  unattended runs from becoming a reason to loosen the broker.
- **Revoking** a grant is one action in Deck (and the interactive CLI): a
  `print_grant_revoke` receipt, after which the daemon sets `revoked` in the
  ledger. It takes effect on the next run; a run already in progress
  finishes its current turn.
- **Environment.** `apex -p` keeps the same `check_environment` refusal of
  `APEX_*`, `DYLD_*`, `LD_PRELOAD` and similar overrides. Only the
  terminal requirement is dropped, and only when `-p` is given.

## Command shape

```
apex -p [<prompt>] [--agent <name>] [--folder <path> | --thread <id>]
        [--grant <id>] [--allow <grant>]... [--timeout <duration>]
        [--output-format text|json|stream-json]
```

- **Folder.** The current directory, like `claude -p`. `--folder` picks
  another one; `--thread` continues an existing thread (the flag the CLI
  already has). A wrong folder is safe: a Read run can't change anything, and
  a grant is bound to its folder, so it exits 10.
- **Prompt.** The argument after `-p`. If stdin is piped, it is added as
  context before the prompt. No argument and no piped stdin is exit 2.
- **Agent.** `--agent` picks one; otherwise the folder's default agent, the
  same one the interactive CLI would open.
- **Grants.** With `--grant` and no `--allow`, the run gets everything the
  grant covers. With `--allow`, it gets only the listed subset.
- Without `-p`, `apex` behaves exactly as today. `-p` is what switches off
  the terminal requirement.

## Not in scope

- Approving, answering questions, Plan mode, multi-agent rooms, `/fork`,
  `/export`.
- Running more than one turn per invocation. A loop belongs in the caller.
- Remote hosts. `apex -p` talks to the local daemon only in the first version.

## Build order (for a later plan)

1. Read-only `apex -p`: the `-p` flag, the three output formats, exit codes
   0/1/2/3/4/10/30/130, and the `PrintTurn` daemon command (section 1a) with
   Read as the only access. This adds one open daemon command whose turn is
   clamped to Read in the daemon. It adds no broker verbs, changes no existing
   command's policy, and never changes a thread's saved access.
2. Approval stop: exit 20 path and the "no one to ask" thread marker.
3. Signed print grants: `print_grant_create` / `print_grant_revoke` receipts,
   the `print-grants-v1.json` ledger with compare-and-swap run counting, and
   the Deck UI to create one. This is the only part that touches apex-provenance and gets
   the deeper permission review.

## Open questions

1. Should a stopped approval (section 2) be resumable from Deck, so a person
   can approve it and let the turn continue? This spec stops the turn to free
   the write slot; resuming would need the turn kept alive.
2. Is a per-grant run count enough, or does the person also want a spend cap
   per grant?
3. Should grants be per agent, or may one grant cover several agents in the
   same folder?
