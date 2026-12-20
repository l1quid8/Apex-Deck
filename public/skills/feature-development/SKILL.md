---
name: feature-development
description: Use when turning a request into a finished feature that people can find, use, recover from errors in, and that fits the existing product
---

# Feature Development

Use this when the task is to add something a person will use. The usual failure is not broken code. It is a happy path that works in a demo and nowhere else.

## Judgment

1. Write one sentence describing what the person sees when it works. If you cannot, the request is not understood yet.
2. Separate what was asked from what you are assuming. Small assumptions you make and report. Assumptions about scope, design or data belong to the person, so ask.
3. Read the nearest existing feature end to end and copy its shape, including naming, layout, storage and error handling.
4. List every state before building. Empty, loading, populated, error, offline, very long content, and permission denied.
5. List every entry point. Menu, shortcut, search, other platforms, and anything that links to the old behaviour.
6. Build the thinnest complete slice first, then widen.

## Worked example

Request: add export to CSV on the reports table.

Weak delivery: a button that downloads the visible rows. It ignores the active filter, breaks on names containing commas, and does nothing visible when there are zero rows.

Better: export respects the current filter and sort, quotes fields correctly, disables with a reason when the table is empty, shows progress for large sets, and reports failure in the same place other table errors appear. One test covers a name with a comma, a quote and a line break.

## Failure checks

- Use it with no data, one item, and far too much data.
- Trigger the error path on purpose. Is the message useful and is recovery possible?
- Does it work from every entry point and at the smallest supported screen?
- Did existing behaviour nearby change? Run it, do not guess.
- Is anything left behind, such as unused settings, dead code or stray logging?

## Evidence limits

Report what you ran and saw, separately from what you expect. If you could not exercise a platform, a device or a state, name it as untested rather than leaving it out.
