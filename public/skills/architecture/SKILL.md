---
name: architecture
description: Use when deciding where new state or a new responsibility lives, which module owns it, and what may depend on what
---

# Architecture

Use this when the question is "where does this belong?" rather than "how do I write it?". If the owner is already obvious and only the code is missing, use feature-development instead.

## Judgment

1. Name the single owner of every piece of state. If two modules can both write it, you have not finished designing.
2. Draw the dependency direction. Lower layers never import higher ones. A change that needs a circular import is telling you the boundary is in the wrong place.
3. Find the existing pattern first. Search for how the codebase already solved the nearest similar problem and follow it unless you can say what it costs.
4. Pick the smallest design that survives the next known requirement, not an imagined one.
5. Write each decision as decision, why, cost if wrong. A decision with no stated cost has not been examined.

## Worked example

Request: show sync status in the sidebar and in the settings screen.

Weak design: each screen polls the server and keeps its own status. They disagree for seconds at a time, and a third screen means a third copy.

Better: one sync module owns the status and its transitions. Screens subscribe and render. Decision: one owner with subscribers. Why: one source means the screens cannot disagree. Cost if wrong: if a screen later needs per-view status, the module needs a keyed store.

## Failure checks

- Can you name the one writer for each new piece of state?
- Does anything import upward or sideways into another feature's internals?
- What happens to this state on restart, on a second window, and on a failed write?
- Did you add an abstraction with only one caller?
- Is the migration path for existing saved data written down?

## Evidence limits

A design is a claim, not a result. Say which parts you verified by reading the code and which you inferred from names. Do not state that a design scales, performs, or is safe until something has measured it.
