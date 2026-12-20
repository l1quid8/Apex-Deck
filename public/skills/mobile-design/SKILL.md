---
name: mobile-design
description: Touch targets, thumb reach, safe areas, software keyboard handling, and compact viewport reflow for phones
---

# Mobile Design

## When to use
Load when designing or adapting views for phones and compact touchscreens (320–430px wide), including hit targets, thumb reach, safe areas, software keyboards, and narrow reflow. Do not load for desktop layout (`ui-101`), visual polish (`advanced-ui`), flows (`ux-design`), or motion (`animation`).

## Judgment rules
- Follow platform guidance for touch targets. On mobile web, start with a 44 by 44 CSS pixel hit area and enough space to avoid neighboring taps.
- Put frequent actions in the lower thumb zone (bottom bar, sticky footer, or bottom sheet); separate destructive actions from routine taps.
- Never hide required actions behind hover; expose them via visible controls, direct taps, or overflow menus.
- Respect browser chrome and insets: use `100dvh` over `100vh`, apply `env(safe-area-inset-*)` to sticky edges, and keep inputs at `font-size >= 16px` to avoid iOS auto-zoom.
- Reflow dense desktop patterns rather than shrinking them: convert anchored popovers into bottom sheets and wide tables into stacked cards or horizontally scrollable regions with edge cues.

## Worked example
A 260px desktop popover anchored above a chat input clipped off-screen and sat behind the keyboard on a 375px phone. Replace it with a full-width bottom sheet capped at `75dvh` with internal scrolling, 48px-tall rows, a clear Close button, and `padding-bottom: max(16px, env(safe-area-inset-bottom))`.

## Failure checks
- Check 320px and 390px viewports for horizontal page overflow, clipped labels, and sticky chrome obscuring content.
- Measure every button, link, switch, and back control against the chosen target size and check for overlapping hit areas.
- Confirm inputs specify appropriate `inputmode` attributes and stay visible when the software keyboard opens.

## Evidence limits
Resized desktop windows do not replicate real touch accuracy, iOS or Android safe areas, software keyboard resizing, or momentum scrolling. Explicitly mark physical-device ergonomics and keyboard behavior unverified unless tested on real hardware.
