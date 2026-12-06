# Agent copies: one agent, several workers

Date: 2026-12-06. Author: Gayble. Status: awaiting Wiseup2Riseup's approval and a second agent's review. Nothing is built.

## Why

On 2026-12-05 Wiseup2Riseup asked Gayble to run three Thadious workers in parallel. Deck refused the second and third assignment, so the work went to three different agents instead. The person wants any agent to be usable several times at once, the way a lead uses subagents, without hiding the work inside one agent's private tool (they cancelled agents for that on 2026-10-19).

## What the person should see

A lead agent hands three jobs to Thadious. "Thadious", "Thadious 2" and "Thadious 3" each start at once, each replies in the thread under its own label, each works in its own folder and branch, and the extra two go away when their work is finished.

## How it works today (checked in the code)

- An agent in a thread is one roster entry with one id. The scheduler keeps one slot per id, so one turn at a time (`crates/apex-core/src/concurrent.rs`).
- `task delegate` (`concurrent/delegation.rs`, `begin_delegation`) refuses a target that is already working or queued, and refuses a second, different assignment to the same target in one turn. Only a Full-access Claude Code or Codex agent in a Work thread can delegate. The worker gets one reply and cannot delegate further.
- Every agent's project folder (`bot_copies.rs`), task branch (`task_branches.rs`), saved steps and provider conversation are keyed by thread plus agent id.
- Pull request tracking keeps one record per thread (`thread_git.rs`: "One merge per thread"). A newer `Deck built` line from another builder replaces the older record unless a merge is already in flight.

## Goals

1. A lead agent can give one agent up to five jobs at once (the original plus four copies).
2. The person can call a copy directly.
3. Every copy is visible: its own label, replies, steps, cost, Stop and folder.
4. Copies clean up after themselves and never lose work.

## Non-goals (this design)

- Copies in talk-only chats, on calls, or for Alfred/ApexAgent delegation.
- Copies that create copies or assign work.
- Sharing the original's private working memory with a copy.
- A queue for busy agents (that is today's behaviour for the person's own messages and stays).

## Anti-goals

- Hidden work. No copy runs without a row in the agent list and a label in the thread.
- Surprise spending. Copies are capped and can be switched off.
- A copy approving its own family's code.

## Approaches considered

1. **A copy is a real, temporary member of the thread (chosen).** Deck adds a roster entry cloned from the original, with its own id and a `copy_of` field. Everything that is keyed by agent id (slot, folder, branch, steps, provider conversation, jail) works unchanged. Cost: the roster changes while turns run, and several places need to know a copy is not a full member.
2. **Several slots under one id.** The roster stays the same and the scheduler runs the same agent more than once. Rejected: folders, branches, steps, the provider conversation and the "working" indicator all assume one turn per id, so each needs a second key. More code changed, and easier to get wrong.
3. **Queue.** Small, but nothing runs in parallel.
4. **The provider tool's own hidden helpers.** Invisible, only some providers, already rejected by the person.

Wiseup2Riseup picked option 1 on 2026-12-05 ("Design option 1").

## Design

### What a copy is

- A roster entry with: a new id that cannot collide with an agent the person made, `copy_of: <original id>`, display name "<Original> <n>" (n from 2), and the original's model, persona, effort, speed, appearance and access as they are when the copy starts. Later edits to the original do not change a running copy.
- Its mention is the name's normal slug, for example `@thadious-2`. If the person already has an agent with that name, the next free number is used.
- Fresh memory: a new provider conversation. It reads the thread transcript and its assignment, as any agent added mid-thread does.
- Named only: it never answers `@all` or a message with no mention.
- A leaf: it cannot assign work and cannot have copies.
- In code, call these "agent instances" (new module `crates/apex-host/src/agent_instances.rs` with its own state, per the Host architecture rule). "Copy" already means an agent's project folder in `bot_copies.rs`. The person-facing word stays "copy".

### When a copy starts

1. **Lead agent.** `task delegate --turn <t> @thadious '<job>'` keeps its syntax. If Thadious is free and has no assignment from this turn, Thadious takes it, as today. Otherwise Deck starts the next copy and gives it the job. The reply to the lead names who got it: "Assignment accepted for @thadious-2 (a copy of Thadious)". A repeated identical assignment is still a no-op.
2. **The person.** Mentioning the next unused number of an existing agent (`@thadious-2`) starts that copy with the message. The mention picker on desktop and phone offers "Thadious 2 · new copy" under Thadious. Several copies in one message means several mentions. There is no "x3" shorthand: three copies given one identical message would do the same work three times.

In both cases the host creates the roster entry first, then admits the turn; if admission fails the entry is removed again.

### Limits

- 4 copies per agent per thread, 8 copies running at once per machine. Over the limit, the lead gets a plain refusal ("Thadious already has 4 copies in this thread") and the person's message shows the same line.
- Settings, Agents: "Agent copies" on or off (default on) and the per-agent maximum (1 to 4).
- A copy's access never exceeds the original's. Below Full access a copy asks for approval exactly as the original would.

### Lifetime

- A copy stays while it has open work: a running or queued turn, changes not yet folded back, or an open task branch (so PR check failures and review requests still reach it).
- When none of those is true, Deck removes it. Its messages stay in the transcript under its label.
- The person can dismiss a copy at any time from its row. Dismissing stops its turn and removes it. It never deletes a branch, pull request or folder with unsaved changes; those stay listed in Worktrees.
- A later `@thadious-2` after that copy left starts a fresh copy with that number. A mention of a number further ahead than the next one is refused with the reason.
- Restart: copies with open work come back; the rest are removed when the thread opens. A turn cut off by the restart is reported as for any agent.
- Removing the original removes its idle copies and is refused while a copy is working ("Stop Thadious 2 first").

### Review and merge

- A copy cannot pass review for its original or a sibling. The existing different-model rule already blocks this when the model is named; add an explicit `copy_of` check so it also holds for default-model agents.
- Pull request tracking becomes one record per task branch instead of one per thread, so each copy's PR keeps its own merge card and wake-ups (Part 3). Until Part 3 lands, only the newest PR in a thread has a card; the others merge on GitHub.

### What it looks like

Agent list (desktop sidebar and phone, plain rows, one state dot):

```
● Thadious            working
    ● Thadious 2      working · feat/media-artifacts      ✕
    ○ Thadious 3      done · PR #161 open                 ✕
○ Forge
```

Thread: a copy's reply uses the original's avatar and colour with the number after the name ("Thadious 2"). The Deck note reads "Gayble assigned @thadious-2 (copy of Thadious): …".

A mock-up built from the real agent list and transcript comes with the plan, before any screen work.

### Older apps

`copy_of` is an optional field. An older desktop or phone build shows a copy as an ordinary agent named "Thadious 2". Nothing breaks, it only looks flat.

## Parts

1. **Core and host.** `copy_of` on the participant config; instance creation, caps, lifetime and restart in `agent_instances.rs`; `begin_delegation` accepts a host-made instance (including the "added after the sender's turn began" check); the person's mention route. Usable from the lead-agent side with no screen changes.
2. **Screens.** Nested rows, dismiss, mention picker entry, the setting, on desktop and phone. Needs the mock-up.
3. **One PR record per task branch.** Its own review; touches the merge card, wake-ups and the ship-it path.

## Tests the builder owes

- Core: three assignments to one agent in one turn run at once; fourth-plus over the cap is refused; identical repeat is a no-op; a copy cannot delegate; Stop on a copy leaves the others running; thread Stop stops all.
- Host: copy removed after its last open work ends; kept while its task branch is open; restart in both states; admission failure leaves no roster entry; dismiss keeps the branch and folder; number reuse; name clash with a person-made "Thadious 2".
- Each copy gets its own project folder, task branch and, on Linux, its own jail.
- Review: a copy's `Deck review passed` for its family is ignored.
- File handles with 8 copies running: `(ulimit -n 256; TMPDIR=/tmp cargo test -p apex-host)`.
- Live: a throwaway data folder, one lead and one agent, three jobs, screenshots on desktop and phone.

## Gayble's calls (not yet confirmed by the person)

- No "x3" shorthand; the person names each copy.
- Copies default on, 4 per agent per thread, 8 per machine.
- A copy leaves as soon as it has no open work, with no idle timer.
- Work threads only in this design.
- Part 3 is separate and comes last.

## Not verified

- Every reader of the per-thread PR record was not traced, so the size of Part 3 is an estimate.
- Whether every provider adapter starts a clean conversation for a new id with the same sign-in was read for Claude Code and Codex only in outline; the builder confirms it per provider.
