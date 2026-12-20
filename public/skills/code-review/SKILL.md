---
name: code-review
description: Review a proposed change or pull request for concrete regressions, broken contracts and missing failure coverage.
---

# Code Review

## Establish the review boundary

Record the base and head revisions. Read the requested behavior and compare the actual diff with the merge base. Separate pre-existing problems from behavior introduced or exposed by this change. Follow changed contracts into callers, persisted records and older clients when relevant.

For each material risk, construct a reachable input and trace what happens before and after the change. Inspect whether a test would fail for the wrong implementation. Spend more time on irreversible effects, ownership changes and silent corruption than on formatting.

## Example — retry after a timeout

A save now retries once. Check whether the server may commit before its response is lost. Follow the operation ID through both attempts. If each attempt allocates a new ID and the server deduplicates by ID, demonstrate two records from one user action. If a unique constraint already prevents duplicates, verify the second response before filing a finding.

## Return actionable findings

Lead with the highest impact issue. Give the file and line, triggering sequence, observed or predicted consequence, and a focused regression check. Mark predictions clearly. Keep optional cleanup separate. Avoid filling a quota.

With no findings, state what was inspected and where coverage remains weak. Distinguish tests you ran from evidence supplied by the author. Recheck the exact new head after fixes before issuing a pass.
