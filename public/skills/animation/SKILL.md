---
name: animation
description: UI transitions, microinteractions, timing curves, interruptibility, compositor performance, and reduced motion support
---

# Animation

## When to use
Load when authoring, tuning, or auditing UI transitions, microinteractions, drawer or sheet motion, loading choreography, or gesture feedback. Do not load for static layout (`ui-101`), surface polish (`advanced-ui`), flow design (`ux-design`), or phone ergonomics (`mobile-design`).

## Judgment rules
- Motion must clarify spatial continuity, state change, or tactile feedback; never add decorative motion that delays frequent workflows.
- Prefer existing motion tokens. Without them, try 100 to 150ms for toggles and 180 to 260ms for sheets. Tune against real input and travel distance.
- Prefer transform and opacity. Profile clipping and paint costs on target devices. Avoid animating `width`, `height`, `top`, `left`, or heavy shadows on interactive frames.
- Require interruptibility: reversing a toggle or dismissing a sheet mid-flight must redirect smoothly from its current state without snapping, queuing stale transitions, or blocking pointer input.
- Honor `prefers-reduced-motion: reduce`: replace spatial travel and bounce with instant swaps or opacity crossfades (<= 100ms) while keeping progress indicators functional.

## Worked example
A bottom toast previously animated `bottom` and `height` over 450ms and ignored rapid dismissals. Replace it with `transform: translateY(12px)` and `opacity: 0` transitioning to `0` and `1` over 200ms `cubic-bezier(0.2, 0.8, 0.2, 1)`, exit over 140ms ease-in, cancel pending timers on manual dismiss, and drop travel to a 100ms opacity fade under `prefers-reduced-motion`.

## Failure checks
- Trigger open and close five times rapidly to confirm zero stuck overlays, ghost layers, or dead clicks.
- Verify no layout-thrashing properties animate and confirm `prefers-reduced-motion: reduce` removes spatial travel.
- Confirm transitions never delay clicking the next control.

## Evidence limits
Inspecting keyframes or transition code does not prove 60fps smoothness, jank under load, or perceptual feel, and static screenshots cannot capture timing or interruption. Mark smoothness and feel unverified unless observed in a live interactive runtime.
