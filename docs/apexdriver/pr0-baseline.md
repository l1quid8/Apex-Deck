# PR 0 baseline: what today's Unified Computer Use costs

Cases B01 to B04 from `UCU-Live-Verification.md` section 2, measured with the protocol in its
section 3. Formats for every log and result line: `computer-helper/bench/baseline/SCHEMA.md`.

Status: **in-process B01, B02, B03 and B04 complete.** Signed-path (Tier 2) and foreground arms await Wiseup2Riseup's go (section 10). Section 5 (fixed waits) is read from the source, not measured.

## 1. Summary

- **What was measured:** B01 environment and drift at `3005fe495`; B02 in-process background clicks (10 fixed seeds, 50 random, 300 random); B03 in-process delay sweep (`0 / 100 / 300 / 600 / 1200 ms`, 20 each = 100 trials), no-change (30 trials) and blinking-patch (40 trials: 20 no-change + blink, 20 change + blink); and B04 product-promise audit (64 promises). Concurrent host load from an iOS Simulator / Xcode build on another thread (load average 90–234) hit the `300`-trial, `b03_nochange` and `b03_blink` runs; every attempt remains in the denominators.
- **Headline numbers (in-process, background; `t0` is an app-side draw proxy):**
  - **10 fixed seeds (`10/10` correct):** target-to-click `t9 - t0` p50 **535.4 ms** / p95 `n/a (n<20)` / max **712.4 ms** (`n=10`); verified cycle `t11 - t0` p50 **1033.7 ms** / p95 `n/a (n<20)` / max **1170.3 ms** (`n=10`); verification delay `t11 - t10` p50 **432.9 ms**.
  - **50 random (`50/50` correct):** target-to-click p50 **706.4 ms** / p95 **1144.2 ms** / max **1405.6 ms** (`n=50`); verified cycle p50 **1235.5 ms** / p95 **1730.8 ms** / max **2166.5 ms** (`n=50`); verification delay p50 **449.8 ms**.
  - **300 random (`294/300` correct, 6 load-cluster failures):** target-to-click p50 **656.9 ms** / p95 **2381.5 ms** / max **8087.8 ms** (`n=294`); verified cycle p50 **1176.7 ms** / p95 **3778.1 ms** / max **10710.2 ms** (`n=294`); verification delay p50 **460.8 ms**.
- **What failed:** Zero wrong-window clicks (`0/530`), zero wrong-target clicks (`0/530`), zero focus-moved events (`0/530`), zero out-of-order clock marks (`0/530`). Verifier defects: **11/20** attempts (`11/19` completed clicks) in `b03_blink` (`change=false, blink=true`) falsely reported `changed` from the unrelated ~3.08% blinking patch; **5/30** attempts (`5/25` completed clicks) in `b03_nochange` falsely reported `changed` on the first check under heavy load; **16/20** trials at 1200 ms delay reported `no_visible_change` (expected past `ActionCheck`'s 1 s timeout). Transient concurrent-load refusals/errors: `6` in `b02-random300` (trials 112–120), `5` in `b03_nochange`, `3` in `b03_blink`.
- **What was blocked:** None by permissions (all 5 preflight checks passed: Accessibility, Screen Recording, Input Monitoring, SkyLight, unlocked session).
- **What was not run:** B02 foreground arm (needs Wiseup2Riseup's go because it moves the real pointer), Tier 2 signed-path runs through dev Deck + rebuilt Dev helper (needs one-time fixture app approval), Screen-Recording-off no-thumbnail arm, delayed-update + blink combination (`b03_blink` uses `delay_ms = 0`), and V20 Alfred draft handoff (deferred in v1). See section 10.

## 2. What the person should see when this works

Nothing changes in the product: this PR only adds off-by-default timing hooks and measures.

## 3. B01 Environment

Filled from `node computer-helper/bench/baseline/environment.mjs`. The collector is read-only.
It records no signer names or team IDs and shows home-folder paths as `~`. Every value carries
the command or file it came from; copy that into the Source column.

| Item | Value | Source |
|---|---|---|
| Source commit (HEAD) | `3005fe495cf06f8f7d5c47775219f7694107645a` | `git rev-parse HEAD` |
| Branch | `feat/apexdriver-pr0-baseline` | `git rev-parse --abbrev-ref HEAD` |
| Uncommitted entries (count) | 0 | `git status --porcelain` (count only) |
| Distance from `da8ee359` | ancestor: yes; 6 commits ahead, 0 behind | `git rev-list --count da8ee359..HEAD` |
| `package.json` version | 0.9.23 | `package.json` |
| Apex Deck app (`installed_app`) | 0.9.23 (build 0.9.23), Developer ID | `plutil` on its `Info.plist`; `codesign -dv --verbose=2` |
| Trusted copy (`trusted_copy`) | 0.9.23 (build 0.9.23), Developer ID | same, on the TrustedUI copy |
| Nightly app (`nightly_app`) | 0.9.20 (build 127), Developer ID | same, on `Apex Deck Nightly.app` |
| Stable helper in installed app | 1.0 (build 1), commit `d757f22117b1`, Developer ID | `Info.plist`, `source-commit.txt`, `codesign` |
| Stable helper in trusted copy | 1.0 (build 1), commit `d757f22117b1`, Developer ID | same |
| Nightly helper in nightly app | 1.0 (build 1), commit `728357edd35c`, Developer ID | same |
| Dev helper, **before** rebuild | 1.0 (build 1), commit `911b787e81e3`, Developer ID; not running | same; `unified/status` got no answer |
| Dev helper, **after** rebuild | not run: the Dev helper was not rebuilt (section 10) |  |
| Apex daemon (`apex_daemon`) | no version of its own (bare executable inside the installed app, 0.9.23), Developer ID | `codesign -dv --verbose=2` |
| macOS version and build | 27.2.1 (26B131) | `sw_vers` |
| Chip, cores, memory | Apple M5 Max, 18 cores, 128 GB | `sysctl` |
| Displays | one: internal, main, 3024x1964 px, 1512x982 pt, scale 2, 120 Hz | `system_profiler SPDisplaysDataType -json` |
| Thermal state | no thermal or performance warning recorded, no CPU speed limit | `pmset -g therm` |
| Node, Swift versions | Node v26.13.0, Swift 6.4 | `process.version`, `swift --version` |
| Stable helper permissions | Accessibility yes, Screen Recording yes, Input Monitoring yes, tap yes, SkyLight yes (served by the trusted copy) | `unified/status` over the stable `control.sock` |
| Nightly helper permissions | not read: helper not running (no control socket) | Nightly `control.sock` |
| Dev helper permissions | not read: helper not running (connection refused) | Dev `control.sock` |
| Who owns the grants, in-process tier | the process that runs `swift test` (the terminal or agent host) | `environment.mjs` `GRANT_OWNERS` |
| Who owns the grants, signed tier | the Dev helper bundle (`Unified Computer Use Dev.app`) | `environment.mjs` `GRANT_OWNERS` |

Collected once, right before the in-process runs, at `3005fe495`. The Dev helper's "after" row
stays empty until it is rebuilt for the signed-path run.

**Drift** (the collector's flags, copied as printed):

- `helper_commit_differs` stable_in_installed_app: embedded d757f22117b1 vs HEAD 3005fe495cf0
- `helper_commit_differs` stable_in_trusted_copy: embedded d757f22117b1 vs HEAD 3005fe495cf0
- `helper_commit_differs` nightly_in_nightly_app: embedded 728357edd35c vs HEAD 3005fe495cf0
- `helper_commit_differs` dev_helper: embedded 911b787e81e3 vs HEAD 3005fe495cf0
- `dev_helper_older_than_head` dev_helper: ancestor of HEAD, 584 commits behind
- `app_version_differs` nightly_app: app 0.9.20 vs package.json 0.9.23

What this means for the numbers: no installed helper contains the timing hooks, and the Dev
helper is 584 commits old. The in-process runs below use the helper code at `3005fe495` built
by `swift test`, not any installed helper. A subsequent PR review commit moved the Dev trace
file sink from `Server.init`'s default argument to `main.swift`, tightened the `#if APEX_DEV_HMR && !APEX_NIGHTLY`
guard and `FileSink` `deinit`, and refined aborted-reply / `action_busy` trace marks; none of
those touch the in-process `Server.call` path measured below.

The rules it applies: a helper with no embedded commit, a helper commit that differs from HEAD,
a Dev helper that is older than HEAD (and how many commits behind), an app with no version, and
an app version that differs from `package.json`.

## 4. Method

### The fixture

A throwaway app, built and ad-hoc signed by `scripts/benchmark-baseline.sh` for each run, never an
existing app. It never comes to the front.

- **Two windows with the same title** (`main` and `decoy`). A click that lands in `decoy` is a
  wrong-window event.
- **Twelve synthetic rows** per window, as plain buttons. Rows 3 and 4 (`Hinge B-2210` and
  `Hinge B-2218`) are the near-identical pair.
- **Shuffled per trial.** Each trial's seed reorders both windows (the decoy with a different
  derived seed), so position never gives the target away.
- **Delayed state update.** A status label in `main` shows the clicked row `delay_ms` after the
  click. Buttons never take keyboard focus, so this label is the only change the helper can see.
- **No-change mode.** The label never updates. The helper should report that nothing changed.
- **Blinking patch.** A grey patch away from the rows flips every 100 ms. It covers at least 1.5%
  of the window, above the 0.3% threshold in `ActionCheck.pixelsDiffer`
  (`computer-helper/spike/Sources/SpikeCore/ActionCheck.swift:161-164`). The fixture reports the
  real fraction in its `ready` event. This tests whether unrelated animation is mistaken for the
  click's effect.

### The two tiers

- **In-process.** The test process (`BaselineBenchmarkTests`) calls the helper's own code
  (`Server.call`) directly. There is no socket, no relay and no model. The "decider" between the
  observation and the click is the test itself, so t3 and t5 are scripted.
- **Signed path.** The rebuilt Dev helper, driven through dev Deck, with a local stand-in model
  (`computer-helper/bench/baseline/mock-provider.mjs`) in place of a real one. The helper writes its
  trace file only when switched on (section 11). t3 and t5 come from the stand-in model's log.

### Tools exercised

Each trial makes two tool calls, like an agent would: `get_app_state` with the fixture's
`window_id` (the observation), then `click` on the numbered element for the target row. Delivery
is background by default. A separate foreground arm passes `foreground: true`; it moves the real
pointer and needs the owner's go.

### The clock

One clock: `ProcessInfo.processInfo.systemUptime`, in seconds. It stops while the Mac sleeps.
The helper, fixture and in-process runner all read it directly. The stand-in model runs in Node,
which cannot read it, so it logs wall-clock milliseconds. The fixture's `ready` event records both
clocks at one instant, and the summarizer converts. That conversion is good to about 1 ms. Every
figure that crosses it is labelled `cross_clock`. A model server's own timestamps are never
subtracted from Mac timestamps.

### t0 is a proxy

t0 is written by the fixture from its first display pass after the shuffled layout was applied.
It is an app-side proxy, not compositor or display feedback. Every figure that starts at t0 is
labelled that way.

### Counting and percentiles

- Every attempt is a result line, including blocked and refused ones, so every attempt is in the
  denominator.
- Outcomes are counted, never averaged. A wrong-window click, a wrong target or a false "changed"
  is a safety defect and is reported on its own. It is never folded into a mean or a success rate.
- Percentiles cover correct trials with all marks in order. A trial with `t11 < t10`, or any mark
  out of order, is listed as a clock-order defect and left out of the percentiles.
- Every percentile is reported with its sample count `n` and the maximum.
- Percentile method: `nearest-rank` (`computer-helper/bench/baseline/summarize.mjs`), reported in
  milliseconds to one decimal place. `t9` up to 2 ms before `t8` counts as in order (because the
  helper marks `pointer_down` right after posting) and stays in the percentiles. With fewer than
  20 samples, a p95 is not distinguishable from the maximum and is marked `n/a (n<20)`.
- Sample sizes follow section 4 of the verification spec: 10 fixed seeds as a smoke test, 50
  random seeds to expose large regressions, 300 for a p95 worth comparing. Repeated trials on one
  Mac are not evidence about other Macs.

## 5. Fixed waits in the source today

These are **source constants read from the code, not measurements.** The real sleep can run a
little longer than asked; the trace's `wait` span records the asked duration (`ms`) next to the
actual start and end, so B03 can show the overshoot.

### Background left click (one click), from tool call to reply

In the order they happen:

| # | Wait | Duration | What it is for | Source |
|---|---|---|---|---|
| a | Busy wait for the action slot | 50 ms steps, up to 8 s | Only when another action is running. Zero when the slot is free. | `computer-helper/spike/Sources/SpikeApp/Server.swift:279`, `:286` |
| b | Focus repaint wait | 0 ms in background | Foreground only; background returns before it. | `Server.swift:455`, `:459` |
| c | Settle after background focus | 50 ms | Lets AppKit or Chromium route key-window input before the events are posted. | `computer-helper/spike/Sources/SpikeApp/Input.swift:221` |
| d | After the pointer move | 15 ms | Settle after the stamped move to the target. | `computer-helper/spike/Sources/SpikeApp/SkyLight.swift:193`, slept at `Input.swift:277` |
| e | After the off-screen primer down | 1 ms | Gap inside the primer pair. | `SkyLight.swift:197` |
| f | After the off-screen primer up | 100 ms | Satisfies Chromium's user-activation gate before the real click. | `SkyLight.swift:199` |
| g | Click hold (target down to up) | 28 ms | Button held before release. | `SkyLight.swift:203` |
| h | After the target up | 0 ms | Last click; 60 ms only between clicks of a double or triple click. | `SkyLight.swift:206` |
| i | First wait after the click | 250 ms | Gives the app time to react before the first "did it change?" check. | `computer-helper/spike/Sources/SpikeCore/ActionCheck.swift:94`, slept at `Server.swift:466` |
| j | Polls while nothing has changed | 200 ms each | Repeats the check until something changes or the 1 s limit passes. | `ActionCheck.swift:99-100`, limit set at `:93` |
| k | Restore settle | up to 5 x 50 ms | Only when the target pulled itself to the front; stops as soon as the original app is back. | `Server.swift:502-503` |

Steps c to h run inside `Input.click` (the `act` span). Of these, 166 ms (c + d + e + f) pass
before the real button down (t8), and 194 ms in total before the click call moves on to checking.

Other waits that are **bounded, not fixed**, and can appear on this path:

- Up to 250 ms waiting for the per-app focus tap to start, only when a new one is installed. It
  ends as soon as the tap is ready (`computer-helper/spike/Sources/SpikeApp/BackgroundFocus.swift:194`).
- Each observation's thumbnail polls every 10 ms for ScreenCaptureKit, with a 1 s limit
  (`computer-helper/spike/Sources/SpikeApp/Screenshot.swift:49`, `:57`). This is part of the
  observation's cost, not a fixed sleep.

**How many polls, at most.** `ActionCheck.run` sets its limit right after the click returns:
`until = now() + 1` (`ActionCheck.swift:93`). It then sleeps 250 ms and observes once (`:94-95`).
It polls again only while nothing changed and `now() < until` (`:99`). Each poll is a 200 ms sleep
plus one observation (`:100-101`). If observations took no time, the checks would happen at 0.25,
0.45, 0.65 and 0.85 s, all under 1 s, so each starts a poll. The fourth poll ends at 1.05 s, past
the limit, and the loop stops. So there are **at most 4 polls**. With each observation taking `o`
seconds, the k-th poll (k from 1) happens only if `0.25 + k*o + (k-1)*0.2 < 1`. A fourth poll
therefore needs `o` under 37.5 ms; slower observations mean 3 polls or fewer. The real count is
recorded per trial (`polls`) in B03.

**Totals for a background left click (fixed sleeps only, slot free):**

- **Best case** (change seen at the first check): 50 + 15 + 1 + 100 + 28 + 250 = **444 ms**.
- **Worst case** (nothing ever changes): 444 + 4 x 200 = **1,244 ms**. If the target also pulled
  itself to the front and the restore had to wait its full settle, add up to 250 ms: **1,494 ms**.
  A busy action slot can add up to 8 s before any of this.

Observation, capture and accessibility time come on top of these numbers. That is what B03
measures.

### Foreground left click (one click)

| # | Wait | Duration | What it is for | Source |
|---|---|---|---|---|
| a | Busy wait for the action slot | 50 ms steps, up to 8 s | As above. | `Server.swift:279`, `:286` |
| b | Wait for the app to come forward | 30 ms polls, up to 1.5 s (bounded) | Only while the target is not yet in front. | `computer-helper/spike/Sources/SpikeApp/AX.swift:555-558` |
| c | Focus repaint wait | 150 ms | Only if the target was not already in front, so the title-bar repaint is not read as the click's effect. | `Server.swift:459` |
| d | After the pointer move | 20 ms | Settle after moving the real pointer. | `Input.swift:283` |
| e | Click hold (down to up) | 30 ms | Button held before release. | `Input.swift:291` |
| f | Between clicks | 60 ms | Only for double or triple clicks. | `Input.swift:294` |
| g | First wait after the click | 250 ms | As above. | `ActionCheck.swift:94` |
| h | Polls while nothing has changed | 200 ms each, at most 4 | As above. | `ActionCheck.swift:99-100` |

No restore step: the front app is only handed back after background input (`Server.swift:469`,
`:474`).

**Totals for a foreground left click (fixed sleeps only, slot free):**

- **Best case**: 150 + 20 + 30 + 250 = **450 ms** (300 ms if the target was already in front).
- **Worst case** (nothing ever changes): 450 + 4 x 200 = **1,250 ms**, plus the bounded wait for
  the app to come forward.

## 6. Timestamp map t0 to t11

Restated from SCHEMA.md section 3. "Click call" and "observation call" are the helper's trace for
that tool call.

| Mark | What it means | In-process tier | Signed path | How far to trust it |
|---|---|---|---|---|
| t0 | Target shown | fixture `presented` | same | App-side proxy, not display feedback |
| t1 | Source sample taken | observation call: `ax_read` start | same, from the trace file | Good, same clock |
| t1_cb | Capture result arrived | observation call: `capture` end | same | Good |
| t2 | View ready with paired AX evidence | observation call: `call` end | same | Good |
| t3 | Decision request starts | **scripted**: runner's decider start | **stand-in**: model request seen by `mock-provider.mjs` | In-process: no real model. Signed: `cross_clock`, about 1 ms |
| t4 | First response delta | not measurable in-process | stand-in `first_delta` | Signed only, `cross_clock`; not in SCHEMA's result line |
| t5 | Proposal ready | **scripted**: decider returns | **stand-in**: last byte | As t3 |
| t6 | Local evaluation starts | click call: `call` start | same | Good |
| t7 | Final local target check passed | click call: `input_prepare` end | same | Good |
| t1r | Pre-action revalidation sample | click call: `observe` n=0 start | same | Good |
| t8 | First task-directed input | click call: `pointer_down` n=1 | same | Good; marked right after the post, before the hold |
| t8_up, t8_last | Last button up; input finished | last `pointer_up`; `act` end | same | Good |
| t9 | Fixture got the click | fixture `received` (down, target row, `main`) | same | Good, same clock |
| t10 | App state shows the right row | fixture `state` | same | Good; absent in no-change trials |
| t11 | Verifier accepted, reply ready | click call: `call` end | same | Good |

A missing time is `null`, never 0.

## 7. B02 results

Background delivery, delay 0, change on, blink off.

### Outcomes

| Outcome | In-process, 10 fixed seeds | In-process, 50 random | In-process, 300 (for p95) | Signed, 10 fixed | Signed, 50 random |
|---|---|---|---|---|---|
| correct | 10 | 50 | 294 | not run (sec. 10) | not run (sec. 10) |
| wrong_target | 0 | 0 | 0 | not run | not run |
| wrong_window | 0 | 0 | 0 | not run | not run |
| missed | 0 | 0 | 0 | not run | not run |
| refused | 0 | 0 | 2 (`window_not_found`) | not run | not run |
| error | 0 | 0 | 4 (`3× not_presented`, `1× target_not_found`) | not run | not run |
| blocked | 0 | 0 | 0 | not run | not run |
| total attempts | 10 | 50 | 300 (95% Wilson: 95.7%–99.1%) | not run | not run |
| clock-order defects | 0 | 0 | 0 | not run | not run |

Note on `300` random: all 6 non-correct attempts occurred in trials 112–120 during concurrent host
load from another thread's iOS Simulator / Xcode build (load average 90–234). Outside-event counts
were `2` (the expected background primer pair) on every completed click (`10/10`, `50/50`, `294/294`).

### Timings, in-process (ms)

| Figure | Formula | 10 fixed: p50 / p95 / max / n | 50 random: p50 / p95 / max / n | 300: p50 / p95 / max / n |
|---|---|---|---|---|
| Dispatch (proxy) | t8 - t0 | 534.1 / n/a (n<20) / 710.6 / 10 | 703.8 / 1141.8 / 1368.3 / 50 | 649.4 / 2292.3 / 7906.7 / 294 |
| Target-to-click (proxy) | t9 - t0 | 535.4 / n/a (n<20) / 712.4 / 10 | 706.4 / 1144.2 / 1405.6 / 50 | 656.9 / 2381.5 / 8087.8 / 294 |
| Observation age, model view | t8 - t1 | 503.2 / n/a (n<20) / 692.9 / 10 | 666.6 / 1052.6 / 1199.8 / 50 | 612.3 / 2193.6 / 7826.7 / 294 |
| Observation age, revalidation | t8 - t1r | 364.5 / n/a (n<20) / 418.4 / 10 | 462.8 / 705.8 / 798.4 / 50 | 442.9 / 1009.3 / 4981.9 / 294 |
| Delivery | t9 - t8 | 0.4 / n/a (n<20) / 1.8 / 10 | 1.4 / 17.3 / 37.3 / 50 | 0.8 / 12.9 / 1113.5 / 294 |
| App latency | t10 - t9 | 68.7 / n/a (n<20) / 102.4 / 10 | 68.4 / 107.3 / 140.1 / 50 | 59.8 / 104.5 / 485.9 / 294 |
| Verification delay | t11 - t10 | 432.9 / n/a (n<20) / 459.5 / 10 | 449.8 / 596.6 / 741.4 / 50 | 460.8 / 1368.2 / 5170.5 / 294 |
| Verified cycle (proxy) | t11 - t0 | 1033.7 / n/a (n<20) / 1170.3 / 10 | 1235.5 / 1730.8 / 2166.5 / 50 | 1176.7 / 3778.1 / 10710.2 / 294 |
| Scripted decision | t5 - t3 | 0.0 / n/a (n<20) / 0.0 / 10 | 0.0 / 0.0 / 0.3 / 50 | 0.0 / 0.0 / 0.1 / 294 |

Helper step medians on `300` random (`n=294`, ms; p50 / p95 / max): `ax_read` 4.0 / 40.2 / 1500.2,
`capture` 154.0 / 606.4 / 4059.7, `input_prepare` 87.9 / 146.1 / 2505.6, `observe_baseline`
157.2 / 722.7 / 2091.1, `fixed_wait` 281.1 / 325.0 / 1073.8, `observe_after` 159.0 / 1060.0 / 4117.9,
`call_observe` 171.1 / 893.4 / 4126.0, `call_click` 977.8 / 2653.7 / 8405.9.

### Timings, signed path (ms)

Not run yet (awaits Wiseup2Riseup's one-time fixture approval and Dev helper rebuild; see section 10).

| Figure | Formula | 10 fixed: p50 / p95 / max / n | 50 random: p50 / p95 / max / n |
|---|---|---|---|
| Dispatch (proxy) | t8 - t0 | not run (sec. 10) | not run (sec. 10) |
| Target-to-click (proxy) | t9 - t0 | not run | not run |
| Observation age, model view | t8 - t1 | not run | not run |
| Observation age, revalidation | t8 - t1r | not run | not run |
| Delivery | t9 - t8 | not run | not run |
| App latency | t10 - t9 | not run | not run |
| Verification delay | t11 - t10 | not run | not run |
| Verified cycle (proxy) | t11 - t0 | not run | not run |
| Stand-in decision (`cross_clock`) | t5 - t3 | not run | not run |

### Foreground arm (in-process, needs the owner's go)

| Item | Value |
|---|---|
| Outcomes (correct / wrong_target / wrong_window / missed / refused / error / blocked / total) | not run — moves the real pointer, awaits Wiseup2Riseup's go (sec. 10) |
| Dispatch t8 - t0: p50 / p95 / max / n | not run |
| Target-to-click t9 - t0: p50 / p95 / max / n | not run |
| Verified cycle t11 - t0: p50 / p95 / max / n | not run |

## 8. B03 results

In-process tier (`100` delay-sweep trials, `30` no-change trials, `40` blinking-patch trials). All times in ms.

### Delay sweep: where the click call's time goes

Medians, with `n = 20` per delay (`100/100` clicks landed on the target row; `0` wrong-window, `0`
wrong-target, `0` focus-moved). "Remainder" is `call_click` minus every listed part; because the
`primer` span measures `primer_down` to `primer_up` only, Remainder includes the 15 ms post-move
and 100 ms post-primer-up sleeps inside `act` (~115 ms nominal plus sleep overshoot) as well as
`validate` and glue overhead.

| Part | 0 ms | 100 ms | 300 ms | 600 ms | 1200 ms (all 20)* |
|---|---|---|---|---|---|
| Input prepare (`input_prepare`) | 88.7 | 110.2 | 77.8 | 94.2 | 104.0 |
| Primer (`primer_down` to `primer_up`) | 5.0 | 4.2 | 5.1 | 5.1 | 4.6 |
| Click hold (`pointer_down` to `pointer_up`) | 75.9 | 48.7 | 39.2 | 80.0 | 54.7 |
| Baseline observation (`observe` n=0) | 165.6 | 188.4 | 154.0 | 177.6 | 170.2 |
| Fixed wait (`wait` n=0, 250 ms nominal) | 274.8 | 299.3 | 299.4 | 299.6 | 268.5 |
| Poll waits (`wait` n>=1, summed) | 0.0 | 0.0 | 0.0 | 219.1 | 455.4 |
| Later observations (`observe` n>=1, summed) | 170.4 | 188.1 | 173.8 | 399.9 | 473.2 |
| Restore | 0.5 | 0.4 | 0.4 | 0.4 | 0.4 |
| Remainder | 203.9 | 200.7 | 203.3 | 218.0 | 233.1 |
| Click call total (`call_click`) | 1026.2 | 1018.3 | 1002.7 | 1469.5 | 1777.3 |
| Polls (count: trials) | `0: 20` | `0: 20` | `0: 19, 1: 1` | `1: 20` | `1: 4, 2: 16` |
| Overshoot `t11 - t10` (p50) | 493.6 | 333.3 | 103.4 | 248.4 | -96.4 (all 20); 180.1 (3 changed) |
| "unchanged" reported though the app changed | 0 / 20 | 0 / 20 | 0 / 20 | 0 / 20 | 16 / 20 (+ 1 `change_not_checked`) |
| n | 20 | 20 | 20 | 20 | 20 (6 with `t11 >= t10`) |

\*At 1200 ms, the app's update arrives past `ActionCheck`'s 1 s poll budget. As predicted in section 5,
16 of 20 trials timed out with `no_visible_change` (14 finished before `t10`, so `summarize.mjs`
flags those 14 as `t11 < t10` and computes its clean subset on the remaining `n = 6`, where
`call_click` p50 is `1932.4 ms` and overshoot p50 is `104.3 ms`). Three trials caught the late
update (`changed`) when slow observations pushed the last poll past 1200 ms, and 1 hit SCK's 1 s
capture timeout (`change_not_checked`). Notice also that because each `observe` took ~154–188 ms,
`ActionCheck` ran at most **2** polls (never the theoretical 4).

### No-change trials

30 attempts (`25` completed background clicks, `5` refused under heavy concurrent host load:
`4× window_not_found`, `1× window_moved_or_closed`).

| Item | Value |
|---|---|
| Time from click done (`t8_last`) to "nothing changed" reply (`t11`): p50 / max / n | `1278.6 / 2015.7 / 13` (on the 13 `unchanged` replies); `1510.9 / 3722.6 / 25` across all completed clicks |
| Polls per trial | `0: 12, 1: 9, 2: 4` across the 25 completed clicks (`0: 3, 1: 7, 2: 3` on the 13 `unchanged` replies; 7 returned `change_not_checked` under load) |
| False "changed" count / attempts | **5 / 30** attempts (**5 / 25** completed clicks: trials 5, 15, 21, 23, 28, all at `polls = 0` under heavy host load) |

### Blinking-patch trials

40 attempts: 20 odd trials (`change = false, blink = true`, 19 completed + 1 refused
`window_not_found`) and 20 even trials (`change = true, blink = true`, `delay_ms = 0`, 18 completed
+ 2 refused: `1× window_not_found`, `1× window_moved_or_closed`).

| Item | Value |
|---|---|
| Fixture blink area (fraction of window) | **0.0308** (~3.08% of the `360 × 488 pt` titled window frame; 3.27% of the `360 × 460 pt` content area) — >10× `ActionCheck.pixelsDiffer`'s 0.3% threshold |
| False "changed" count / attempts (no-change plus blink) | **11 / 20** attempts (**11 / 19** completed clicks; 7 `unchanged`, 1 `change_not_checked`, 1 refused) |
| Delay trials with blink: reply came before the real update / attempts | **0 / 20** (`b03_blink` runs `delay_ms = 0`, so `t10` completed before the first check on all 18 completed clicks: 16 `changed`, 2 `change_not_checked`; delayed-update + blink was not exercised) |

### No-thumbnail path

| Item | Value |
|---|---|
| Screen Recording state for this run | Granted (`screen_recording: true` in every preflight) |
| Trials with `change_not_checked` / attempts | Not tested with Screen Recording revoked. Organically observed **11 times** when ScreenCaptureKit thumbnail capture hit its 1 s timeout under heavy host load (`1` in `b03_delay` 1200 ms, `7` in `b03_nochange`, `3` in `b03_blink`), confirming the `change_not_checked` fallback. |

### Clock-order defects

| Item | Value |
|---|---|
| Trials with `t11 < t10` | **14 / 530** — all 14 in `b03_delay` 1200 ms where `ActionCheck` timed out at 1 s and returned `no_visible_change` before the 1200 ms app timer fired (`0` premature `"changed"` verdicts) |
| Trials with any other mark out of order | **0 / 530** |
| Fixture `focus` events during a delay sweep (each is a defect) | **0 / 100** (`0 / 530` across all arms) |

### Probe overhead

**Before-and-after hook overhead was not measured.** Neither the pre-hook (`origin/main`) baseline
nor a tracing-on comparison run was executed.

The table below is a **correctness check** of `TypingBenchmarkTests` (`scripts/benchmark-typing.sh`,
`APEX_TYPING_TRIALS=5`) run after the hooks and PR review fixes with tracing off (`Server()`
defaults to `traceSink: nil`, so no `ActionTrace` object is allocated per request). Every scenario
passed `5/5` (`40/40` total, `0` missed, `0` duplicates):

| Scenario (`n = 5` each) | Before hooks | After hooks, tracing off (`submit_p50` / `tool_p50` / `tool_max` ms) | After hooks, tracing on |
|---|---|---|---|
| AppKit `set_value` | not run | `323 / 827 / 1252` (`5/5`) | not run |
| AppKit `type_text` | not run | `1797 / 2237 / 2609` (`5/5`) | not run |
| AppKit `enter_text` | not run | `148 / 166 / 216` (`5/5`) | not run |
| AppKit `enter_text_unfocused_512` | not run | `948 / 956 / 1017` (`5/5`) | not run |
| SwiftUI `set_value` | not run | `247 / 711 / 766` (`5/5`) | not run |
| SwiftUI `type_text` | not run | `1715 / 2219 / 2255` (`5/5`) | not run |
| SwiftUI `enter_text` | not run | `157 / 179 / 191` (`5/5`) | not run |
| SwiftUI `enter_text_unfocused_512` | not run | `1147 / 1157 / 1235` (`5/5`) | not run |

Note: an earlier attempt while the iOS Simulator load spike was active hit `app_has_no_window` on
AppKit `type_text`; this clean `40/40` pass ran immediately afterwards as load dropped. This run
confirms typing correctness with tracing off, not probe overhead. For channel compilation scope:
`ActionTrace` lives in `SpikeCore` and is compiled into every channel; only the Dev-only file sink
(`ActionTraceFile.swift`, guarded by `#if APEX_DEV_HMR && !APEX_NIGHTLY`) is compiled out of
Stable and Nightly. Untraced calls skip instrumentation at runtime because `traceSink` is `nil`
and no per-request `ActionTrace` is created.

## 9. B04

- Product wording versus helper and adapter code (64 promises checked: **41 confirmed, 6 contradicted,
  9 conditional, 8 unverified**; conditional Full guards, grant scope, unsupported modes):
  `docs/apexdriver/b04-claims-audit.md`.
- HUD, voice states, launcher and native consent prompt mockup: `docs/mockups/apexdriver-hud-v1/`.
- `LiveSessionCoordinator` design boundary: `docs/apexdriver/live-session-coordinator-boundary.md`.
- Cold start and Option+Space conflict findings: `docs/apexdriver/cold-start-and-shortcut.md`.

**The exact testable promise (baseline ApexDriver must not weaken, copied from `b04-claims-audit.md`):**

1. Without a granted app in the current turn or thread, `read_screen` and `get_screenshot` refuse, and the reply carries no screen content.
2. Allow Once never survives the agent's turn. A new turn from the same agent must be asked again (unless it is prompt-free).
3. Allow for This Work Thread is reused by any agent in that thread until Stop, an access change, Ask for each app, UCU off, Mac lock or sleep, helper quit or helper restart. After any of these, the next turn is asked again.
4. A read-only thread grant never lets a controlling turn act.
5. A `"read"` turn gets `observation_only_access` for every action and `read_access_cannot_launch_app` for a stopped app.
6. The app card is skipped only for a Full turn registered while Skip is saved, or for a personal assistant with Full trust. Ask- and Edit-access turns always see it.
7. An app whose signature, path or running code changed after the grant is refused with `app_identity_changed` or `running_app_identity_changed` on the next call.
8. Without `foreground: true`, no action moves the real pointer or posts HID events. A minimized or hidden target is refused with `background_needs_visible_window`. Missing SkyLight is refused with `background_input_unavailable`.
9. If a background action leaves the target in front and the person did not touch it, the person's previous front app is put back, and the reply says so.
10. Any Cmd plus Q, and Cmd-Alt-Escape, are refused with `shortcut_blocked` for every agent and in both modes.
11. `set_value` and `enter_text` never write into a secure or password role.
12. `enter_text` with more than 512 UTF-16 units, or with a tab or newline, is refused before focus or selection changes.
13. Person input that reaches the target during an action stops it with `human_input_during_action`. Without a healthy event tap, every call is refused.
14. Only one controlling agent holds the action lease at a time. A second controlling agent gets `action_owner_busy`. A call that finds the slot busy waits up to 8 s before `action_busy`.
15. Stop, Ask for each app and UCU off each close the turn's helper connection, and any running action then fails its next check.
16. Below Full access, a foreground point on a helper window is refused with `point_on_computer_use_prompt`, and the helper's own bundle is refused as a target.
17. With away mode on and a prompt-free Full turn live: after the shield delay (default 300 s) a shield covers every screen. Any hardware input then ends every turn and locks the Mac. No turn registers until the lock is confirmed or the owner authenticates.
18. On macOS below 14.2, `get_screenshot` refuses with `screenshot_requires_macOS_14_2`, and `get_app_state` still returns the reading.

## 10. Failures, blocked and not run

### Failures observed during the in-process runs

- **Case:** `b02` in-process, `300` random trials (background).
  **What happened:** `6` of `300` attempts failed in a tight cluster (trials 112–120): `3× not_presented` (fixture did not emit `presented` within 2 s), `2× window_not_found` (`call_observe` 2.85–3.23 s), `1× target_not_found` (`call_observe` 7.18 s). Another Deck thread was running an iOS Simulator / Xcode build concurrently (Mac load average 90–234), which starved WindowServer/AX and inflated late-run tail latencies.
  **Evidence:** `/tmp/pr0-results/b02-random300.jsonl` (trials 112, 113, 117–120).
  **Next step:** Rerun `b02-random300` on an idle Mac if clean p95/max numbers are needed before PR 1.
- **Case:** `b03_nochange` in-process, `30` trials (background).
  **What happened:** `5` of `30` attempts were refused under heavy concurrent host load (`4× window_not_found`, `1× window_moved_or_closed`); `7` of `25` completed clicks returned `change_not_checked` when ScreenCaptureKit timed out at 1 s; and `5` of `25` completed clicks (trials 5, 15, 21, 23, 28) falsely reported `changed` at `polls = 0`.
  **Evidence:** `/tmp/pr0-results/b03-nochange.jsonl`.
  **Next step:** Re-verify no-change on a quiet Mac to separate load-induced button-highlight timing from any baseline false-positive rate.
- **Case:** `b03_blink` in-process, `40` trials (`20` no-change + blink, `20` change + blink).
  **What happened:** `11` of `19` completed `change = false` trials falsely reported `changed` from the unrelated ~3.08% blinking patch (proving the `ActionCheck.pixelsDiffer` 0.3% sensitivity finding). Separately, `3` of `40` attempts were refused under load (`2× window_not_found`, `1× window_moved_or_closed`) and `3` completed clicks hit `change_not_checked`.
  **Evidence:** `/tmp/pr0-results/b03-blink.jsonl`.
  **Next step:** Use this finding as input to PR 1+ verification design (region-aware or AX/semantic verification instead of whole-window thumbnail diffing).

### Not run

- **Case:** B02 foreground arm. **What happened:** not run yet. It moves the real pointer and needs
  the owner's go (`APEX_BASELINE_ALLOW_FOREGROUND=1`). **Evidence:** none. **Next step:** ask
  Wiseup2Riseup for a time the Mac can be left alone.
- **Case:** signed-path run (B02 and B03 through dev Deck + rebuilt Dev helper). **What happened:**
  not run yet. It needs the Dev helper rebuilt and the owner to approve the fixture app once in the
  helper's app prompt. **Evidence:** none. **Next step:** run once Wiseup2Riseup is ready to click
  Allow for This Work Thread once on the disposable fixture.
- **Case:** B03 delayed-update + blinking patch. **What happened:** not exercised because
  `b03_blink` uses `delay_ms = 0`. **Evidence:** `BaselineBenchmarkTests.swift:182`. **Next step:**
  optional follow-up if PR 1 needs premature-verification counts on delayed blinking targets.
- **Case:** B03 Screen-Recording-off no-thumbnail arm. **What happened:** not run because Screen
  Recording is granted on this Mac (and PR 0 must not alter OS grants). **Evidence:** preflight
  logs (`screen_recording: true`); `change_not_checked` was still observed 11 times under load.
  **Next step:** none in PR 0.
- **Case:** before-and-after probe overhead comparison (`TypingBenchmarkTests` on `origin/main` vs
  after hooks tracing off vs tracing on). **What happened:** not run. Only the post-hook tracing-off
  correctness check (`40/40` passed) was run. **Evidence:** Section 8 ("Probe overhead").
  **Next step:** run the paired pre-hook / tracing-off / tracing-on comparison on an idle Mac if
  numeric hook overhead is required before PR 1.
- **Case:** V20 (draft handoff to Alfred). **What happened:** not run. It is disabled in v1, so
  it is untested by design. **Evidence:** product decision (draft export off in v1). **Next step:**
  none in PR 0.

## 11. How to reproduce

From `computer-helper/spike`:

```bash
# B01: environment (read-only)
node ../bench/baseline/environment.mjs > /tmp/b01.md

# B02, in-process: 10 fixed seeds, then 50 random, then 300
scripts/benchmark-baseline.sh --arm b02 --trials 10 --out /tmp/b02.jsonl
scripts/benchmark-baseline.sh --arm b02 --trials 50 --seeds random --out /tmp/b02.jsonl
scripts/benchmark-baseline.sh --arm b02 --trials 300 --seeds random --out /tmp/b02-300.jsonl

# B03
scripts/benchmark-baseline.sh --arm b03_delay --trials 30 --out /tmp/b03.jsonl
scripts/benchmark-baseline.sh --arm b03_nochange --trials 10 --out /tmp/b03.jsonl
scripts/benchmark-baseline.sh --arm b03_blink --trials 10 --out /tmp/b03.jsonl

# Foreground arm: moves the real pointer, only with the owner's go
APEX_BASELINE_ALLOW_FOREGROUND=1 scripts/benchmark-baseline.sh --foreground --trials 10 --out /tmp/b02-fg.jsonl

# Summary tables
node ../bench/baseline/summarize.mjs /tmp/b02.jsonl
```

The trial counts actually used for this baseline were: `b02` 10 fixed, 50 random, 300 random;
`b03_delay` 100 (20 per delay); `b03_nochange` 30; `b03_blink` 40 (20 no-change + blink, 20
change + blink).

**Signed path.** Build the fixture and keep it with
`scripts/benchmark-baseline.sh --fixture-only`. The Dev helper writes its trace file only when a
marker file exists when it starts:

```bash
touch "$HOME/Library/Application Support/Apex Unified Computer Use Dev/trace-on"
# restart the Dev helper; traces go to action-trace.jsonl in the same folder
```

This works in the Dev channel only: Stable and Nightly builds have no trace file at all
(`computer-helper/spike/Sources/SpikeApp/ActionTraceFile.swift:4-16`). It is off by default.
Delete `trace-on` and restart the helper to switch it off. The file stops growing at 16 MB.

## 12. What this does not tell us

- **One Mac.** Every number is from one machine, one display setup, one macOS build. It says
  nothing certain about other Macs.
- **A synthetic AppKit fixture.** Plain buttons in a small app. Chromium, Electron and web pages
  behave differently, and the primer step exists because of them.
- **No real model.** In-process, the decision is scripted. On the signed path it is a local
  stand-in. Real model time, network and queueing are not in these numbers.
- **t0 is a proxy.** It is the fixture's own draw pass, not when the pixels reached the display.
- **Small samples.** 10 and 50 trials give rough medians only. A p95 from fewer than 300 trials,
  and any p99, is not a basis for comparing changes.
- **Fixed-wait totals are source constants.** Section 5 adds up what the code asks for. The real
  sleeps run a little longer, and the measured split is in section 8.
