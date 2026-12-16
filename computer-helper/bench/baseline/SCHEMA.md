# PR 0 baseline: shared formats

Everything the baseline tools exchange. The helper hooks, the fixture, the runner, the summarizer
and the stand-in model all code against this file. Change it here first.

Rules that hold for every format below:

- **One clock.** Every `t` is seconds on `ProcessInfo.processInfo.systemUptime` (mach absolute
  time; it stops while the Mac sleeps). The helper, the fixture and the in-process runner all read
  it directly. Node cannot, so `mock-provider.mjs` logs wall-clock milliseconds, and the fixture's
  `ready` event carries both clocks so the summarizer can convert. That conversion is good to
  about 1 ms and every figure that crosses it is labelled `cross_clock`.
- **No content.** Logs hold numbers, row indexes, window roles (`main`, `decoy`) and words from
  fixed lists. No labels, titles, text, coordinates, paths or bundle IDs.
- **Synthetic only.** The fixture's rows are the fixed list below. Nothing real is read or sent.

## 1. Helper trace line (`ActionTrace.jsonLine()`)

One JSON object per tool call, written after the reply.

```json
{"v":1,"seq":12,"tool":"click","outcome":"ok","code":"point_outside_window",
 "notes":{"mode":"background","change":"changed","stray":"no"},
 "marks":[{"p":"request","e":"p","t":81234.118},{"p":"observe","e":"s","t":81234.34,"n":0}]}
```

- `seq`: process-wide ordinal, in arrival order. `tool`: a known tool name or `other`.
- `outcome`: `ok`, `refused`, `error`, `busy`. `code`: refusal code up to its first `;`, only if
  it is lowercase letters, digits and underscores, else `other`. Absent when `ok`.
- `marks[].p` is a `TracePhase` raw value, `e` is `s` (start), `e` (end) or `p` (point).
  `n` and `ms` are optional small integers.

| Phase `p` | Edge | Where | Meaning |
|---|---|---|---|
| `request` | p | `Server.read` | the `tools/call` frame was parsed |
| `admitted` | p | `Server.read` | the busy wait (up to 8 s) ended; this call owns the action slot |
| `queue` | p | `Server.read` | the action queue started this call |
| `call` | s/e | `Server.read` | `Server.call` |
| `reply` | s/e | `Server.read` | reply written (`publishScreenshot` or `fail`) |
| `ax_read` | s/e | `Server.call` | `ClientSession.read`: the accessibility walk |
| `capture` | s/e | `Server.call` | `WindowScreenshot.capture`: ScreenCaptureKit plus JPEG |
| `validate` | s/e | `Server.checked` | argument checks and delivery mode |
| `focus` | s/e | `Server.checked` | foreground focus and its 150 ms repaint wait (near zero in background) |
| `prepare` | s/e | `Server.checked` | pre-baseline step (`type_text`'s field click and 100 ms wait) |
| `observe` | s/e | `Server.checked` | one `ActionView`. `n=0` baseline before the action, `n>=1` after |
| `act` | s/e | `Server.checked` | the input call (`Input.click` and friends) |
| `wait` | s/e | `Server.checked` | one sleep in the check loop. `n=0` the fixed 250 ms, `n>=1` 200 ms polls. `ms` = asked duration |
| `restore` | s/e | `Server.checked` | handing the front app back after background input |
| `input_prepare` | s/e | `Input.click` | verify, background focus and its 50 ms settle |
| `move` | p | `Input.click` | pointer move posted |
| `primer_down`, `primer_up` | p | `Input.click` | off-screen primer pair posted (background left click only) |
| `pointer_down`, `pointer_up` | p | `Input.click` | target button posted. `n` = click number from 1 |

Point marks in `Input.click` are written right after the event is posted, before that step's sleep.

## 2. Fixture

`Benchmarks/BaselineFixture.swift` and `Benchmarks/BaselineFixtureEvents.swift`, compiled together
by `scripts/benchmark-baseline.sh` with `swiftc -parse-as-library` into a throwaway ad-hoc-signed
app. Bundle ID `dev.apexdeck.baselinefixture.<uuid>`, `LSUIElement`, accessory activation policy,
windows ordered below everything (`order(.below, relativeTo: 0)`), never activated.

- Two windows with the **same title**, `UCU baseline inventory`: `main` and `decoy`. Each shows the
  twelve rows as `NSButton`s (role `AXButton`, title = the row label), one per line, in an order
  shuffled per trial. A click on any decoy row is a wrong-window event.
- A status label in `main` shows the selected row. It updates `delay_ms` after the click, or never
  in a no-change trial. Buttons refuse first responder, so a click moves no focus and the delayed
  update is the only thing `ActionCheck` can see.
- A blink patch in `main`, well away from the rows, flips between two greys every 100 ms while
  blinking is on. It covers at least 1.5% of the window so it clears `ActionCheck.pixelsDiffer`'s
  0.3% threshold; the fixture reports the real fraction.

Row identities and labels (index = identity, never the on-screen position). Rows 3 and 4 are the
near-identical pair:

| # | Label | # | Label | # | Label |
|---|---|---|---|---|---|
| 0 | `Bracket A-1042` | 4 | `Hinge B-2218` | 8 | `Washer E-5507` |
| 1 | `Bracket A-1077` | 5 | `Latch C-3301` | 9 | `Spacer F-6012` |
| 2 | `Clamp A-1190` | 6 | `Latch C-3355` | 10 | `Gasket G-7120` |
| 3 | `Hinge B-2210` | 7 | `Spring D-4409` | 11 | `Rivet H-8031` |

### Commands (runner to fixture, one line each on the fixture's standard input)

```
trial <trial> <seed> <target> <delay_ms> <change 0|1> <blink 0|1>
quit
```

`trial`: integer from 1. `seed`: unsigned 64-bit; shuffles both windows (main with `seed`, decoy
with `seed ^ 0x9E3779B97F4A7C15`) using SplitMix64 and Fisher-Yates. `target`: row identity 0 to 11.
A new `trial` line clears the previous selection and any pending delayed update.

### Events (fixture to runner, JSON lines on the fixture's standard output)

```json
{"ev":"ready","t":81230.5,"wall":1797400000.123,"main":4711,"decoy":4712,"blink_area":0.018}
{"ev":"presented","t":81231.0,"trial":1,"target":3,"proxy":"app_display_pass"}
{"ev":"received","t":81231.9,"event_t":81231.899,"trial":1,"window":"main","row":3,"kind":"down"}
{"ev":"action","t":81231.93,"trial":1,"window":"main","row":3}
{"ev":"state","t":81232.23,"trial":1,"row":3}
{"ev":"focus","t":81232.0,"trial":1,"window":"main"}
```

- `ready`: once, after both windows are on screen. `main` and `decoy` are window numbers, which
  match `list_windows`' `w-<n>`. `wall` is seconds since 1970 read at the same instant as `t`.
- `presented` (**t0**): written from the first display pass after the trial's layout was applied.
  It is an app-side proxy, not compositor feedback, and is labelled so.
- `received` (**t9**): a mouse down or up reached a row, from an `NSEvent` local monitor.
  `event_t` is `NSEvent.timestamp`. `row` is -1 when the event hit the window outside every row.
- `action`: the button's action fired.
- `state` (**t10**): the status label now shows that row. Never written in a no-change trial.
- `focus`: the window's first responder changed. Any of these inside a delay sweep is a defect.

## 3. Trial result (runner to summarizer)

The in-process runner prints one line per trial, prefixed `BASELINE `, and appends the same JSON
to `$APEX_BASELINE_OUT` when set.

```json
{"v":1,"tier":"inproc","arm":"b02","trial":1,"seed":1,"target":3,"delay_ms":0,"change":true,
 "blink":false,"mode":"background","outcome":"correct","code":null,"polls":0,
 "change_seen":"changed","note":"none",
 "t":{"t0":0,"t1":0,"t1_cb":0,"t2":0,"t3":0,"t5":0,"t6":0,"t7":0,"t1r":0,"t8":0,"t8_up":0,
      "t8_last":0,"t9":0,"t10":0,"t11":0},
 "spans_ms":{"ax_read":0,"capture":0,"validate":0,"input_prepare":0,"primer":0,"click_hold":0,
             "observe_baseline":0,"observe_after":0,"fixed_wait":0,"poll_wait":0,"restore":0,
             "call_observe":0,"call_click":0}}
```

- `tier`: `inproc` (test process drives `Server.call`) or `signed` (Dev helper over its socket).
- `arm`: `b02`, `b03_delay`, `b03_nochange`, `b03_blink`.
- `outcome`: `correct`, `wrong_target`, `wrong_window`, `missed`, `refused`, `error`, `blocked`.
  Every attempt is a line, so every attempt is in the denominator.
- `change_seen`: the trace's `change` note. `note`: `none`, `no_visible_change`,
  `change_not_checked` or `front_app_changed`, read from the tool's reply text.
- A missing time is `null`, never 0.
- `outside_events`: how many mouse events the fixture received outside every row. A background
  left click posts an off-screen primer pair first and the fixture sees both, so 2 is normal there.
- `focus_moved`: present and `true` only when the fixture reported a `focus` event in the trial.
- `primer` is `primer_down` to `primer_up`. `click_hold` is `pointer_down` n=1 to `pointer_up` n=1.
- `t8` is written just after the post call returns, so the fixture can log `t9` a fraction of a
  millisecond earlier. The summarizer allows 2 ms on that one pair before calling it out of order.

| Key | Source | Verification mark |
|---|---|---|
| `t0` | fixture `presented.t` | t0 (app-side proxy) |
| `t1` | observation call: `ax_read` start | t1 source sample |
| `t1_cb` | observation call: `capture` end | t1 callback arrival |
| `t2` | observation call: `call` end | t2 view ready with paired AX evidence |
| `t3`, `t5` | decider start and return (in-process), or stand-in model request and last byte (signed, `cross_clock`) | t3, t5. t4 is not measurable in-process |
| `t6` | click call: `call` start | t6 local evaluation begins |
| `t7` | click call: `input_prepare` end | t7 final local target validation |
| `t1r` | click call: `observe` n=0 start | the pre-action revalidation sample |
| `t8` | click call: `pointer_down` n=1 | t8 first task-directed input |
| `t8_up`, `t8_last` | last `pointer_up`; `act` end | t8 detail |
| `t9` | fixture `received` kind `down` on the target row in `main` | t9 |
| `t10` | fixture `state` | t10 |
| `t11` | click call: `call` end | t11 verifier accepted, reply ready |

Derived figures the summarizer reports: dispatch `t8-t0`, target-to-click `t9-t0`, observation
age twice (`t8-t1` model view, `t8-t1r` revalidation), delivery `t9-t8`, app latency `t10-t9`,
verification delay `t11-t10`, verified cycle `t11-t0`. Any trial with `t11 < t10`, or with marks
out of order, is listed as a defect and left out of the percentiles.

## 4. Runner environment

| Variable | Meaning |
|---|---|
| `APEX_BASELINE_FIXTURE` | path to the fixture `.app`; unset means the tests skip |
| `APEX_BASELINE_ARM` | `b02` (default), `b03_delay`, `b03_nochange`, `b03_blink` |
| `APEX_BASELINE_TRIALS` | trial count, 1 to 300, default 10 |
| `APEX_BASELINE_SEEDS` | `fixed` (seeds 1..N, default) or `random` |
| `APEX_BASELINE_FOREGROUND` | `1` passes `foreground: true`; moves the real pointer |
| `APEX_BASELINE_OUT` | file to append result lines to |

## 5. Stand-in model log (`mock-provider.mjs --log`)

```json
{"ev":"request","wall_ms":1797400000123,"n":1,"bytes":20480}
{"ev":"first_delta","wall_ms":1797400000140,"n":1}
{"ev":"done","wall_ms":1797400000161,"n":1,"tool":"click"}
```

`n` counts chat requests from 1. Every line also carries `mono_ms` (`performance.now()`), for
intervals inside the provider. The first line is `{"ev":"start","delay_ms":N}`. No request or
response bodies are logged, only sizes.

## 6. Environment record (`environment.mjs --json`)

One object, `{"v":1,"case":"B01",...}`: source commit and distance from the spec snapshot, each
helper bundle and app with version, embedded commit and signature class, the machine, each
running helper's permission state, and a `drift` list. Home paths are written with `~`; signer
names and team IDs are never written.
