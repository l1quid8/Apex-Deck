---
name: qa-testing
description: Design test coverage for acceptance criteria, boundary cases, recovery paths and regressions across supported configurations.
---

# QA & Testing

## Turn a promise into observable checks

For each user-visible promise, identify the starting state, action, expected result and something that must remain unchanged. Choose the cheapest layer that can actually observe the failure. Use unit tests for transformations, integration tests for handoffs and an end-to-end check for critical user journeys.

Select cases where behavior changes. Include both sides of a threshold, interrupted work and a repeat attempt when relevant. Pair configurations that exercise different implementations. Avoid a full matrix of equivalent cases.

## Example — draft restoration

Create two chats with distinct drafts in a temporary profile. Edit A, switch to B, restart, then reopen A. Check exact content in both chats. Clear A and restart again to catch stale restoration. Simulate a failed write and verify the interface never falsely confirms a save.

A component test can verify the warning. A restart test needs a fresh reader of the persisted data. Reusing the original in-memory store can hide a broken write.

## Make results reproducible

Control clocks and completion order where possible. Wait for observable state instead of fixed delays. Check that a deliberately broken fixture trips the assertion. Restore temporary state safely. Report revision, environment, cases passed, failures and skipped configurations. A passing retry still leaves the original flake to investigate.
