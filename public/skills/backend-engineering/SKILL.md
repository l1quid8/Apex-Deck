---
name: backend-engineering
description: Use when writing or changing code that saves data, runs concurrently, retries, or crosses a process or network boundary
---

# Backend Engineering

Use this when the code can be interrupted, repeated, or run twice at once.

## Judgment

1. Assume every step can fail halfway. For each write, ask what the data looks like if the process dies on the next line.
2. Assume every request arrives twice. Retries, double taps and reconnects are normal traffic, so make repeated operations safe to repeat.
3. Bind work to its target when it starts, not when it finishes. Anything asynchronous must carry the id it belongs to, never read "the current one" on completion.
4. Validate at the boundary. Data from disk, network or another process is untrusted until checked, including data your own older version wrote.
5. Make failures visible. A swallowed error is a bug report you will never receive.
6. Change saved formats additively. Old readers must survive new data and new readers must survive old data.

## Worked example

Bug: tapping Send on a slow connection creates two messages.

Weak fix: disable the button after the first tap. A network retry still duplicates, and so does a second device.

Better: the client creates a message id before sending. The server verifies membership, atomically enforces uniqueness within the sender and conversation, and returns the existing record only for a matching retry. Reject conflicting payloads. Then verify by sending the same request twice and confirming one row exists.

## Failure checks

- Simulate interruption between related writes in a disposable test store. Is the result readable and repairable?
- Send the same request twice, then twice at the same moment.
- Complete a slow operation after the user has moved elsewhere. Did it land in the original place?
- Feed it an empty value, an oversized value and a record from the previous version.
- Does every error path release what it acquired?

## Evidence limits

Passing tests on one machine prove little about timing. State which interleavings you actually exercised and which you only reasoned about. Never claim a race is fixed without a test that failed before the change. Do not assume you may delete, migrate or rewrite stored data; ask first.
