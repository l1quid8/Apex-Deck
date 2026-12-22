# Alfred: stop losing work, stop claiming false success

Date: 2026-12-21. Status: design approved by Wiseup2Riseup on 2026-12-21. Nothing is built.

## Why

The [2026-12-21 audit](../../alfred-audit-2026-12-21/README.md) proved that Alfred deletes conversations, erases agent settings, and says he saved or started things when he didn't. An assistant with more power is worse until this is fixed, so it comes first.

## What the person should see

1. **Archive** removes only a task's working folder. Its conversation still opens and can be read.
2. **Retry or Revert** in a task thread that can't run again removes nothing and says why.
3. **Editing an agent** changes only what was asked for. A field is cleared only when that is asked for.
4. **Jobs started close together** all start.
5. **A job that fails or gets stuck before it starts** produces one message in Alfred's chat with the reason.
6. **After looking something up,** Alfred's schedule, memory or job is really saved, or he says it wasn't. When an action needs approval he says that, not "Submitted".

## Rules

- Lookup of Deck's own lists (agents, projects, threads list, settings, assistants, schedules): the final reply's actions go through the normal checks.
- After reading thread messages or project notes in the same reply: a job waits for Start; a command, schedule or helper is dropped and he says so; memory keeps its current check.
- After he has already changed something in the same reply: a further job, command or helper is dropped and he says so, so work can't start twice. Memory and schedules are kept.
- An agent edit never raises access. The existing check runs on the merged agent.
- Tasks that failed before this ships are not reported retroactively.

## Approaches

| Fix | Picked | Turned down |
|---|---|---|
| Archive | Keep the conversation, remove the folder | A clearer warning: still loses the conversation |
| Agent edits | Deck merges the change into the saved agent | Alfred resends the whole profile: one missed field erases it again |
| Job starts | Re-read the job right before starting | Retry on failure: hides the bug |
| After a lookup | Keep or drop by what he read, and say so | Always drop: fails ordinary requests. Always keep: other people's text could set commands or schedules |

## Not included

Replying in finished tasks, removing the word-matching, new admin powers, the unasked-delete hole, alerts for a running worker that needs approval, the Yarn project's broken Retry, `/clear` in task threads. Conversations already lost to Archive can't be recovered.

## Left to the builder

Internal names and helper placement, within the plan.
