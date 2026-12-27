# Provenance journal compaction

This is a source/tested follow-up on `docs/assistant-workspace-plan`, not native
activation acceptance. Phase 4 and Full access execution rules are unchanged.

## Behavior

The broker compacts its candidate journal before mutating operations once the
live entry count reaches 75,000, and retries compaction if the serialized
candidate exceeds 128 MiB, on Windows too. It uses the existing atomic write and fsync path;
it acknowledges only after persistence. Failed operations discard the candidate.
Read operations do not compute or discard a new checkpoint.

`CheckpointPayload` contains domain/kind, generation, a consumed-key/claim-time
map, and cumulative folded/resolved/orphaned/expired counters. It is signed with
the established Ed25519 authority key using `Signed`. `Journal::open` verifies
the signature and structure before constructing the cached claim map. Journal
has no public Deserialize implementation, preventing accidental unverified
loads. `validate(public_key)` rejects malformed keys/counters and overlap
between checkpoint claims and live entries.

- Resolved claims fold immediately; their original payloads/outcomes are removed.
- Unresolved claims fold after seven days, retaining consumed keys. Later finish
  attempts explicitly report archival, not successful outcome recording. This is
  a retention policy, not proof an old operation has finished.
- Fresh unresolved claims remain finishable. Legacy zero/unknown timestamps never
  expire unresolved entries automatically.
- Unclaimed entries expire after one day. Claim checks expiry independently of
  the compaction threshold. Compaction may remove these never-consumed entries.
- Renewing a never-consumed expired submission requires a trusted UI issuance.
  New receipts have an optional random `issuanceId` so old receipts cannot be
  revived by renewal. Exact live retries reuse the original token; legacy
  receipts without this field remain readable.
- Code Review's `project_triage_queue`, `project_triage_diff` and
  `project_triage_reviewers` only read, and the first runs on a timer. Once
  finished, or unresolved for seven days, they fold without keeping a claim and
  count as expired. Their old receipts still cannot be claimed, because a claim
  needs the live entry with the same `issuanceId`. Only the trusted UI could
  submit the same read again. Reads from a paired phone keep their claim, since
  a phone's key names the connection and request but not the command.
- Both issue and claim refuse checkpoint-consumed keys. Repeated compaction and
  restart cannot re-mint authority for a consumed submission. Finish explicitly
  reports archival for folded keys. Finish remains idempotent for live entries.

Journal version remains 1, compatible with the requested existing version
checks. Do **not** downgrade to the pre-compaction broker: that binary ignores
checkpoint fields and cannot enforce archived claim state. Root-owned build
pins and controlled installation remain part of this requirement. Update broker
and daemon together: older receipt parsers reject the new `issuanceId` field.

## Claim archive

The checkpoint holds up to 200,000 claims. When a compaction would exceed that,
all of them move into one segment of `archive` in `journal.json`: the first 128
bits of each key, sorted, as base64. `CheckpointPayload.archive` names the count
and SHA-256 of each segment under the same signature, so loading refuses a
segment that is missing, added, reordered or changed. Issue, claim, finish and
the overlap check look in the segments too. A shared 128-bit prefix could only
refuse a new submission, never admit an old one. Claim times are not kept; no
decision used them.

A computer already at the limit recovers at its first write after the update,
without a migration step. `archive` is absent until then, so other journals keep
the old form. Once it is there, an older broker refuses to load the journal
(`deny_unknown_fields`) instead of forgetting the archived claims, which also
means that going back to such a build stops the protected service.

## Requested eight tests

All pass with `cargo test -p apex-provenance` (23 library tests and one native
audit-token rejection test, zero failures):

1. `compaction_preserves_claim_set_and_rejects_replay`
2. `compaction_never_reissues_a_consumed_submission`
3. `compaction_leaves_live_unclaimed_receipts_claimable`
4. `compaction_does_not_fold_recent_unresolved_claims`
5. `archived_submission_finish_is_reported_not_silently_dropped`
6. `checkpoint_signature_is_verified_on_load`
7. `expired_unclaimed_receipt_fails_closed_and_can_be_reissued`
8. `compact_if_due_is_testable_with_a_low_threshold`

`TMPDIR=/tmp MACOSX_DEPLOYMENT_TARGET=13.0 cargo test --workspace --lib --features apex-daemon/remote`
passes: 1,106 tests, five existing ignores, zero failures.

`npx tsc --noEmit`, `git diff --check`, and all four desktop provenance wrapper
tests also pass. The wrapper tests include unchanged ordinary Full access
transport.

Five additional regressions cover legacy JSON, signed malformed checkpoints/live
entry overlap, recovery at the real 100,000-entry limit, below-threshold expiry
and renewal token rejection, and failed compaction preserving the original
journal. The expiry test was observed failing before implementing the fix.

## Limits and remaining activation work

This reclaims live-entry slots and payload bytes; it is not infinite retention.
Checkpoint claims remain capped at 200,000 and signed payloads at 16 MiB, and the
archive at 3,000,000 claims (about 64 MiB). The
fully serialized journal remains bounded at 128 MiB, including protected
ledgers. Capacity failures preserve claims and reject the transaction. A journal
filled entirely with noneligible live entries cannot be reclaimed yet. Growing
beyond the archive cap needs a separate storage/retention design, not silent
claim eviction. Whole-file root rollback protection needs an external monotonic
anchor and remains outside the same-UID worker threat boundary.

### Missing or older files

`journal-head` notes that a journal exists. Each file is looked for once, and
only the system's "not found" counts as missing: a file that cannot be read stops
the broker with an error. If `journal.json` is missing while the note or a log is
there, the broker refuses instead of beginning with an empty one. Windows checks
this at every request, before it answers.

On Mac and Linux every full save writes three files in this order: `journal.json`,
an empty `journal.log`, then the note with the SHA-256 of that `journal.json`. No
change is acknowledged from it, and nothing is appended to the log, until all
three are on disk. If any step fails, the change is refused and the next change
starts with a full save; reads, and repeats that change nothing, are still
answered. If the log is missing beside the exact `journal.json` the note names,
the broker refuses to start. An older copy than the last one saved loads, with a
line in the service's log that is written before anything is saved. It is not
refused, because a failed update restores the journal from its backup, without a
log if it had none.

Windows has no log and does not count its saves, so there the note only says that
a journal exists, and an older copy is not noticed. A first save counts once both
the journal and the note are on disk.

Not covered: a journal lost together with the note and the log, one lost on a
computer that has not saved anything since it got this version, a crash after a
first save that was never acknowledged, and files changed by an administrator.
To go on without a lost log on purpose, an administrator has to remove
`journal-head`, which forgets what only that log recorded.

### One broker

The Mac and Linux broker holds `broker.lock` while it runs. It takes the lock
after reading its configuration and before it reads or changes the key or the
journal, so two brokers from this version on cannot both write. A broker from
before the lock is noticed only while its socket answers.

Native installation,
positive trusted-client acceptance, crash/reboot testing, project-memory ledger
protection and legacy migration remain outstanding.

The full workspace test command remains red in the four documented real-process
CLI tests because the protected service is absent; see
[the validation report](provenance-validation.md#full-suite-is-not-green). No
production fallback, ignored test, or access restriction was added to hide this.
