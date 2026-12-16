# PR 0 baseline: what today's Unified Computer Use costs

Cases B01 to B04 from `UCU-Live-Verification.md` section 2, measured with the protocol in its
section 3. Formats for every log and result line: `computer-helper/bench/baseline/SCHEMA.md`.

Status: **structure only. No measurement has been run yet.** Every cell that needs a measured
value says `not run yet`. Section 5 (fixed waits) is complete because it is read from the source,
not measured.

## 1. Summary

Wiseup2Riseup, the five lines below are filled in by the lead after the runs.

- **What was measured:** not run yet
- **Headline numbers:** not run yet (target-to-click p50 / p95 / max, n; verified cycle p50 / p95 / max, n)
- **What failed:** not run yet
- **What was blocked:** not run yet
- **What was not run:** not run yet (see section 10 for the known list)

## 2. What the person should see when this works

Nothing changes in the product: this PR only adds off-by-default timing hooks and measures.

## 3. B01 Environment

Filled from `node computer-helper/bench/baseline/environment.mjs`. The collector is read-only.
It records no signer names or team IDs and shows home-folder paths as `~`. Every value carries
the command or file it came from; copy that into the Source column.

| Item | Value | Source |
|---|---|---|
| Source commit (HEAD) | not run yet | |
| Branch | not run yet | |
| Uncommitted entries (count) | not run yet | |
| Distance from `da8ee359` (ancestor? commits ahead / behind) | not run yet | |
| `package.json` version | not run yet | |
| Apex Deck app (`installed_app`): version, build, signature class | not run yet | |
| Trusted copy (`trusted_copy`): version, build, signature class | not run yet | |
| Nightly app (`nightly_app`): version, build, signature class | not run yet | |
| Stable helper in installed app: version, embedded commit, signature class | not run yet | |
| Stable helper in trusted copy: version, embedded commit, signature class | not run yet | |
| Nightly helper in nightly app: version, embedded commit, signature class | not run yet | |
| Dev helper, **before** rebuild: version, embedded commit, signature class | not run yet | |
| Dev helper, **after** rebuild: version, embedded commit, signature class | not run yet | |
| Apex daemon (`apex_daemon`): version, signature class | not run yet | |
| macOS version and build | not run yet | |
| Chip, cores, memory | not run yet | |
| Displays: connection, pixels, points, scale, refresh | not run yet | |
| Thermal state | not run yet | |
| Node, Swift versions | not run yet | |
| Stable helper permissions (Accessibility, Screen Recording, Input Monitoring, tap, SkyLight) | not run yet | |
| Nightly helper permissions | not run yet | |
| Dev helper permissions | not run yet | |
| Who owns the grants, in-process tier | the process that runs `swift test` (the terminal or agent host) | `environment.mjs` `GRANT_OWNERS` |
| Who owns the grants, signed tier | the Dev helper bundle (`Unified Computer Use Dev.app`) | `environment.mjs` `GRANT_OWNERS` |

The Dev helper is recorded twice: once before it is rebuilt for this PR, and once after. The
"after" row is the build the signed-path numbers belong to.

**Drift** (the collector's flags, copied as printed):

- not run yet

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
- Percentile method: not run yet (the lead fills in the method `summarize.mjs` uses). With fewer
  than 20 samples, a p95 is not distinguishable from the maximum and is marked as such.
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
| correct | not run yet | not run yet | not run yet | not run yet | not run yet |
| wrong_target | not run yet | not run yet | not run yet | not run yet | not run yet |
| wrong_window | not run yet | not run yet | not run yet | not run yet | not run yet |
| missed | not run yet | not run yet | not run yet | not run yet | not run yet |
| refused | not run yet | not run yet | not run yet | not run yet | not run yet |
| error | not run yet | not run yet | not run yet | not run yet | not run yet |
| blocked | not run yet | not run yet | not run yet | not run yet | not run yet |
| total attempts | not run yet | not run yet | not run yet | not run yet | not run yet |
| clock-order defects | not run yet | not run yet | not run yet | not run yet | not run yet |

### Timings, in-process (ms)

| Figure | Formula | 10 fixed: p50 / p95 / max / n | 50 random: p50 / p95 / max / n | 300: p50 / p95 / max / n |
|---|---|---|---|---|
| Dispatch (proxy) | t8 - t0 | not run yet | not run yet | not run yet |
| Target-to-click (proxy) | t9 - t0 | not run yet | not run yet | not run yet |
| Observation age, model view | t8 - t1 | not run yet | not run yet | not run yet |
| Observation age, revalidation | t8 - t1r | not run yet | not run yet | not run yet |
| Delivery | t9 - t8 | not run yet | not run yet | not run yet |
| App latency | t10 - t9 | not run yet | not run yet | not run yet |
| Verification delay | t11 - t10 | not run yet | not run yet | not run yet |
| Verified cycle (proxy) | t11 - t0 | not run yet | not run yet | not run yet |

### Timings, signed path (ms)

| Figure | Formula | 10 fixed: p50 / p95 / max / n | 50 random: p50 / p95 / max / n |
|---|---|---|---|
| Dispatch (proxy) | t8 - t0 | not run yet | not run yet |
| Target-to-click (proxy) | t9 - t0 | not run yet | not run yet |
| Observation age, model view | t8 - t1 | not run yet | not run yet |
| Observation age, revalidation | t8 - t1r | not run yet | not run yet |
| Delivery | t9 - t8 | not run yet | not run yet |
| App latency | t10 - t9 | not run yet | not run yet |
| Verification delay | t11 - t10 | not run yet | not run yet |
| Verified cycle (proxy) | t11 - t0 | not run yet | not run yet |
| Stand-in decision (`cross_clock`) | t5 - t3 | not run yet | not run yet |

### Foreground arm (in-process, needs the owner's go)

| Item | Value |
|---|---|
| Outcomes (correct / wrong_target / wrong_window / missed / refused / error / blocked / total) | not run yet |
| Dispatch t8 - t0: p50 / p95 / max / n | not run yet |
| Target-to-click t9 - t0: p50 / p95 / max / n | not run yet |
| Verified cycle t11 - t0: p50 / p95 / max / n | not run yet |

## 8. B03 results

In-process tier unless a row says otherwise. All times in ms.

### Delay sweep: where the click call's time goes

Medians, with n. "Remainder" is the click call's total minus every listed part.

| Part | 0 ms | 100 ms | 300 ms | 600 ms | 1200 ms |
|---|---|---|---|---|---|
| Input prepare (`input_prepare`) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Primer (move to primer up, plus its 100 ms) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Click hold (down to up) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Baseline observation (`observe` n=0) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Fixed wait (`wait` n=0) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Poll waits (`wait` n>=1, summed) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Later observations (`observe` n>=1, summed) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Restore | not run yet | not run yet | not run yet | not run yet | not run yet |
| Remainder | not run yet | not run yet | not run yet | not run yet | not run yet |
| Click call total | not run yet | not run yet | not run yet | not run yet | not run yet |
| Polls (count) | not run yet | not run yet | not run yet | not run yet | not run yet |
| Overshoot `t11 - t10` | not run yet | not run yet | not run yet | not run yet | not run yet |
| "unchanged" reported though the app changed | not run yet | not run yet | not run yet | not run yet | not run yet |
| n | not run yet | not run yet | not run yet | not run yet | not run yet |

Expected from section 5, not measured: at 1200 ms the update comes after the check's 1 s limit,
so the helper should report no visible change even though the click worked.

### No-change trials

| Item | Value |
|---|---|
| Time from click done to "nothing changed" reply: p50 / max / n | not run yet |
| Polls per trial | not run yet |
| False "changed" count / attempts | not run yet |

### Blinking-patch trials

| Item | Value |
|---|---|
| Fixture blink area (fraction of window) | not run yet |
| False "changed" count / attempts (no-change plus blink) | not run yet |
| Delay trials with blink: reply came before the real update / attempts | not run yet |

### No-thumbnail path

Only if Screen Recording is missing for the tier being run. Without a thumbnail, and with buttons
that take no focus, the helper cannot tell, and the reply should carry `change_not_checked`.

| Item | Value |
|---|---|
| Screen Recording state for this run | not run yet |
| Trials with `change_not_checked` / attempts | not run yet |

### Clock-order defects

| Item | Value |
|---|---|
| Trials with `t11 < t10` | not run yet |
| Trials with any other mark out of order | not run yet |
| Fixture `focus` events during a delay sweep (each is a defect) | not run yet |

### Probe overhead

The lead runs the typing benchmark (`scripts/benchmark-typing.sh`) before and after the hooks.

| Item | Before hooks | After hooks, tracing off | After hooks, tracing on |
|---|---|---|---|
| Typing benchmark: p50 / max / n | not run yet | not run yet | not run yet |
| Source commit | not run yet | not run yet | not run yet |

## 9. B04

- The product wording versus what the helper really does (conditional Full guards, grant scope,
  unsupported modes): `docs/apexdriver/b04-claims-audit.md`. Not yet in the folder when this was
  written; path unverified.
- HUD, voice states and native prompt mockup: `docs/mockups/apexdriver-hud-v1/`. Session boundary:
  `docs/apexdriver/live-session-coordinator-boundary.md` (not yet in the folder; path unverified).

**The exact testable promise** (copied from the audit): not run yet

## 10. Failures, blocked and not run

Each entry uses this format:

- **Case:** what was being run (arm, tier, trial count).
  **What happened:** one or two plain sentences.
  **Evidence:** result file, trace lines or test output.
  **Next step:** who does what.

Known before any run:

- **Case:** B02 foreground arm. **What happened:** not run yet. It moves the real pointer and needs
  the owner's go (`APEX_BASELINE_ALLOW_FOREGROUND=1`). **Evidence:** none yet. **Next step:** ask
  Wiseup2Riseup for a time the Mac can be left alone.
- **Case:** signed-path run (B02 and B03 through dev Deck). **What happened:** not run yet. It needs
  the owner to approve the fixture app once in the helper's app prompt. **Evidence:** none yet.
  **Next step:** the owner approves once; the lead runs it.
- **Case:** V20 (draft handoff to Alfred). **What happened:** not run yet. It is disabled in v1, so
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

The trial counts for B03 above are examples; record the ones actually used. `summarize.mjs` is
written by another lane and was not in the folder when this document was written.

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
