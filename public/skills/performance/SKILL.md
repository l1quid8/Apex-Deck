---
name: performance
description: Use when something is measurably slow, janky, or heavy on memory, battery or network, or when a change risks making it so
---

# Performance

Use this when there is a speed or resource complaint. Do not use it to tidy code that merely looks inefficient.

## Judgment

1. Reproduce and measure first. Record the number, the data size, the device and the build type. Development instrumentation can skew timings.
2. Find where the time goes before proposing a fix. The slow part is usually not the part that looks slow.
3. Ask how the cost grows. Something fine with 20 items and bad with 2,000 is a growth problem, so measure scaling at intermediate sizes.
4. Prefer doing less over doing it faster. Skip work, do it once, or do it later, before reaching for caches or threads.
5. Change one thing, then measure again under the same conditions.
6. Count what the fix costs. A cache needs a rule for going stale. Background work needs cancellation.

## Worked example

Complaint: the conversation list takes four seconds to open with 2,000 conversations.

Weak fix: assume rendering is the cause and add list virtualization. It still takes over three seconds.

Better: time each stage. Rendering is 300 ms. Loading is 3.5 seconds, because the code fetches the last message for each conversation in a separate query. Replace 2,000 queries with one. Measure again with the same data on the same machine and report before and after.

## Failure checks

- Is there a before number and an after number from identical conditions?
- Did you test at realistic and worst-case size, not sample data?
- Did results stay correct, including ordering and stale data after an edit?
- Did memory, startup time or battery get worse in exchange?
- Is the slowest supported device covered, or named as untested?

## Evidence limits

One run is an anecdote. Report how many runs you took and the spread. Numbers from your machine do not transfer to a phone or to a cold start. Say "measured" only for what you timed and "expected" for everything else. If you could not measure at all, say so and do not claim an improvement.
