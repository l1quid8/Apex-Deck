---
name: advanced-ui
description: Surface elevation, theme parity, density tuning, visual restraint, and polish for complex interfaces
---

# Advanced UI

## When to use
Load when elevating an already-structured interface with intentional surface depth, light and dark theme parity, visual density tuning, or refined component craft. Do not load to repair broken basic hierarchy (`ui-101`), flow friction (`ux-design`), mobile touch ergonomics (`mobile-design`), or motion choreography (`animation`).

## Judgment rules
- Start with three tiers (canvas, panel, raised overlay). In dark mode, separate layers with subtle luminance steps and 1px low-opacity borders instead of heavy drop shadows.
- Cut decorative clutter: eliminate cards nested inside cards, unmotivated gradients, and redundant borders whenever spacing or a slight surface tint already establishes separation.
- Keep corners concentric using `outerRadius = innerRadius + padding` (for example, a 16px container with 6px padding frames a 10px control).
- Match density to user intent: try compact rows (32 to 40px) for pointer-driven workspaces, right-aligned numeric columns, and `font-variant-numeric: tabular-nums`; reading or onboarding views need wider margins.
- Enforce semantic tokens across themes so light and dark modes preserve muted-text legibility, border definition, and focus contrast without one-off color overrides.

## Worked example
A metrics screen used glowing gradient cards, double borders, 44px headlines, and jagged proportional digits. Refine it into a neutral canvas with flat elevated panels, 1px hairline borders, concentric 12px/8px radii, `tabular-nums` right-aligned columns, and one accent color reserved strictly for active selection and positive or negative deltas.

## Failure checks
- Audit for redundant nested boxes and mismatched corner radii.
- Check light and dark themes (when supported) for washed-out hairlines, harsh shadow halos, or low-contrast muted text.
- Confirm numeric columns align vertically and accent color stays a disciplined minority of the viewport.

## Evidence limits
Static styles and token definitions do not prove perceptual balance, dark-mode glare, or subpixel border crispness across displays. If rendering or screenshot inspection is unavailable in the session, mark visual polish and theme parity as unverified.
