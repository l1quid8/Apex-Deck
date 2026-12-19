---
name: visual-inspection
description: Inspect rendered screens for clipping, hierarchy, contrast, focus and responsive regressions using captures and interaction checks.
---

# Visual Inspection

## Inspect the actual surface

Record the build, viewport in CSS pixels, text scale, theme and fixture. Capture the primary journey with realistic content. Include the narrowest supported layout and a width just either side of a layout change. Compare the same state and content when evaluating a visual diff.

First read the screen without interacting. Identify the current task, primary action and any competing emphasis. Then inspect edges, baselines, wrapping and scroll boundaries. Measure suspected overlap with element bounds. Check contrast using rendered foreground and background colors where available.

## Example — a save button disappears

Open the form with a long translated label and an inline validation error. Focus the last field. Compare the visible viewport bottom with the footer bounds. Scroll to the end, then activate Save with keyboard and pointer. A document with no horizontal overflow can still hide the footer inside a clipped container.

Check focus visibility after the error and confirm the first invalid field can be reached. Repeat with the error cleared.

## State what the evidence proves

Attach a labeled capture or precise reproduction for each defect and describe its user impact. Separate measured failures from design preferences. A screenshot cannot establish keyboard behavior. A simulated phone viewport cannot establish physical keyboard occlusion, safe areas or touch behavior on a device.
