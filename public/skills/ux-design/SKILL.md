---
name: ux-design
description: User flows, information architecture, progressive disclosure, form friction, and error recovery across screens
---

# UX Design

## When to use
Load when designing or diagnosing multi-step journeys, navigation, onboarding, form friction, scope clarity, or error recovery. Do not load for single-screen layout (`ui-101`), surface polish (`advanced-ui`), touch ergonomics (`mobile-design`), or motion (`animation`).

## Judgment rules
- Match the user's mental model rather than internal data structures; label tabs and buttons by user outcome ("Export summary", not "Invoke serializer").
- Keep each step focused on one decision; move rare or advanced settings behind progressive disclosure with safe defaults.
- Prefer reversible actions with undo over confirmation modals. Reserve blocking dialogs for destructive or irreversible operations, and name the exact consequence on the action button ("Delete project", never "OK").
- Make scope explicit: clarify whether a change affects this item, this session, or global defaults, and keep unsaved drafts intact across errors or back navigation.
- Write errors for recovery: state what failed, why in plain language, and how to fix it in place.

## Worked example
A filter panel previously closed on a 400 validation error and showed a generic "Request failed" banner, wiping the user's selections. Fix the flow by keeping the panel open with every chosen filter intact, marking the invalid date range inline with "End date must follow start date", and keeping Apply enabled as soon as the conflict clears.

## Failure checks
- Walk the primary task end to end and verify every dead end offers a clear escape or recovery action.
- Exercise back navigation, page reload, partial input, and failed submissions to confirm user work is never silently lost.
- Verify a first-time user can infer the scope of each toggle or override without reading implementation code.

## Evidence limits
Code tracing and flow walkthroughs verify state transitions and recovery logic, not human comprehension or discoverability. Mark clarity and real-world usability unverified until tested in an interactive session or with an actual user.
