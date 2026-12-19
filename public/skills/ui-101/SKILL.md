---
name: ui-101
description: Foundational screen layout, hierarchy, typography, spacing, contrast, and core component states
---

# UI 101

## When to use
Load when building or repairing core layout, visual hierarchy, typography scale, spacing rhythm, color contrast, or state completeness on a view. Do not load for surface polish and dark-mode craft (`advanced-ui`), multi-step flows (`ux-design`), touch ergonomics (`mobile-design`), or motion timing (`animation`).

## Judgment rules
- Give each viewport region one clear primary action; demote secondary actions with outline or ghost styles before adding size or color.
- Start with three type tiers per panel (title, body, metadata) drawn from existing tokens rather than inventing intermediate sizes.
- Keep related controls closer together than separate groups. Use existing spacing tokens and check the grouping at a glance.
- Meet contrast floors: at least 4.5:1 for normal text and 3:1 for large text and control boundaries. Never communicate status with color alone.
- Check applicable states: populated, empty, loading, error, and long-text overflow.

## Worked example
A settings panel for "Backup schedule" originally rendered a 20px bold heading, equal-weight primary buttons for Cancel and Save, and uniform 12px spacing everywhere. Fix it by setting the title to 16px medium with a 13px muted description 4px below, separating sections by 24px, making Save the lone primary button and Cancel a ghost button, and placing inline validation text directly beneath the failing input.

## Failure checks
- Confirm title and primary action stand out first at a glance.
- Test strings at 2x length for clipping, overlap, and unwanted horizontal scroll.
- Verify visible keyboard focus rings on every interactive control and actionable copy for empty and error states.

## Evidence limits
Reading markup and CSS does not prove rendered contrast, actual line wrapping, or zero overlap. If your environment cannot render or inspect the live view, report layout and contrast checks as unverified rather than passing.
