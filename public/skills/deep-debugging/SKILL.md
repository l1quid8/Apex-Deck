---
name: deep-debugging
description: Diagnose unexplained failures, intermittent regressions, races and lost state by isolating the first incorrect transition.
---

# Deep Debugging

## Find the first wrong transition

Write down the smallest sequence that fails, the expected state and what actually changed. Preserve the failing input or seed. For intermittent problems record frequency and timing before adding instrumentation. Use a disposable fixture when replay could affect real data.

Trace one operation across input, dispatch, completion, persistence and display. Follow stable identifiers through those boundaries. Log only the identifiers and transitions needed to distinguish causes, redacting sensitive values. Compare against a successful run. Stop at the earliest divergence.

## Example — an attachment vanishes

Start an upload in chat A, switch to B, then finish the upload. Two hypotheses predict different observations.

- If storage contains the file under B, inspect which chat ID the completion handler used.
- If storage contains it under A, reopen A and compare the draft selector with persisted state before changing the uploader.

Hold completion behind a controllable promise in the test. Release it after switching. Assert A contains the file exactly once and B is unchanged. Repeat without switching as a control.

## Verify causality

Show the regression test fails on the original behavior and passes with the smallest correction. Remove temporary tracing. Report the observed cause, checks run and any difference between the test and the reported environment. If reproduction fails, identify the next observation that would distinguish the remaining hypotheses.
