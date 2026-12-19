---
name: refactoring
description: Use when restructuring existing code whose behaviour must stay exactly the same, such as extracting, renaming, moving, splitting or removing duplication
---

# Refactoring

Use this only when behaviour must not change. If the request also fixes a bug or adds something, split it into two changes. Mixed changes cannot be reviewed, because nobody can tell an intended difference from an accident.

## Judgment

1. Pin behaviour before touching it. If no test covers the code, write one that records what it does today, including the odd parts.
2. Treat odd code as load bearing until proven otherwise. A strange default, an extra null check or a repeated call often exists because something once broke.
3. Find every caller with a search, not from memory. Include tests, scripts, configuration and anything that refers to names as text.
4. Move in small steps that each pass the checks. Rename, then move, then reshape, never all three at once.
5. Stop at the request. Do not tidy neighbouring code you happened to read.

## Worked example

Task: three screens each format dates with nearly identical code, so merge them into one helper.

Weak refactor: write a clean helper and replace all three. One screen silently changes, because its copy treated a missing date as "Never" while the others returned an empty string.

Better: first write tests capturing each copy's output for a normal date, a missing date and a date in another time zone. The difference appears immediately. Keep it as an explicit option on the helper, replace one caller at a time, and report the difference so the person can decide whether it was intended.

## Failure checks

- Do the same tests pass before and after, unmodified?
- Is the diff free of behaviour changes, new features and formatting noise?
- Did any public name, saved format, log line or error text change?
- Were differences between duplicates preserved or explicitly reported?
- Is anything now unused that you left behind?

## Evidence limits

"Behaviour is unchanged" is only as strong as the tests that pin it. State what was covered and what was not. If you changed code no test reaches, say you verified it by reading only.
