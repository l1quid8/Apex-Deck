# UCU typing bench (web / Electron)

An opt-in, local-only fixture for measuring how Unified Computer Use types into web
and Electron text fields. It answers one question with a number: **does the app
ever end up holding the text that was typed, in the way the app itself stores it?**

Nothing is installed, no user browser profile or account is touched, and no typed
text is written to disk. Every value is reduced to a length and a hash on arrival.

This is the web half of the bench. Native AppKit and SwiftUI fields are covered by
the separate helper-side bench.

## Fields

| Field | What it catches |
|---|---|
| `native` | The plain uncontrolled field. A silent accessibility write appears to work here. |
| `react` | A React controlled input. The app keeps its own copy of the text, so a write that skips the event system leaves that copy stale while the field still looks right. |
| `search` | A form that submits on Return. Checks that Return submits exactly once, with the right query. |

The page reports running totals; a reset records a baseline, so each trial is graded
only on its own activity.

## Methods

| Method | What it posts |
|---|---|
| `axwrite` | Only `AXUIElementSetAttributeValue` on the field. This is what `set_value` does today: silent, no focus change, no keystrokes. |
| `axfocus` | The same write, then a click on the field, so a commit key has somewhere to land. |
| `keystroke` | Click, select all, type. The honest path, which the app cannot miss. |

`axwrite` and `axfocus` with `--submit` are the point of the exercise: they show
whether the current commit-key behaviour is reliable and what it costs.

## Run it

```bash
node build.mjs                                        # bundles the page
swiftc -O drivers/typebench.swift -o dist/typebench   # needs Accessibility for that binary
node run.mjs --host brave --method axwrite --field react --trials 10
node matrix.mjs --trials 10 --out results/local.json   # every host, field and method
```

Hosts:

- `brave` launches Brave with a throwaway `--user-data-dir` in a temp folder, pointed
  at the local page.
- `electron` launches a throwaway-profile Electron window running the same page.

Both hosts close their window and delete the throwaway profile when the run ends,
whether it passed, failed or was interrupted. Pass `--keep` to leave the window open
for inspection; `matrix.mjs` also sweeps any stray bench window and profile after
every cell and at the end.

Pass `--submit` (through `run.mjs`) for the search field. `matrix.mjs` sets it
itself from the field name.

## What it needs

- macOS with Brave installed for the `brave` host, or Electron's binary from
  `node_modules` for the `electron` host.
- Accessibility permission for the compiled `dist/typebench` binary. A fresh build
  is a new binary, so the grant may have to be repeated after rebuilding.
- A clear screen is not required, but the `keystroke` method does bring the bench
  window to the front and leaves it there.

## Reading the result

Each trial is `PASS` or `FAIL` plus the reasons. A pass means the app's own state
matched the expected value; the visible text alone is never enough. `react_state_stale`
is the important one: it means the field displayed the text but the app never got it.

`medianMs` is wall-clock time for the whole trial, including the fixed settle wait.
It compares methods against each other; it is not a latency figure for the helper.

## Baseline (recorded before any helper change)

Ten trials per cell, one Mac, Brave 159.1.101.63 and Electron 40. `PASS` counts trials
where the app ended up holding the typed text in its own state.

| Host | Field | `axwrite` | `axfocus` | `keystroke` |
|---|---|---:|---:|---:|
| Brave | native | 10/10 | 10/10 | 10/10 |
| Brave | react | 10/10 | 10/10 | 10/10 |
| Brave | search | **0/10** | 10/10 | 10/10 |
| Electron | native | 10/10 | 10/10 | 10/10 |
| Electron | react | 10/10 | 10/10 | 10/10 |
| Electron | search | **0/10** | 10/10 | 10/10 |

Two things this shows:

- **A silent write plus Return does not submit.** Both hosts fail the search field every
  time with `no_submit`: the text is written, but the page never sees a Return, so a form
  never fires. That is the bug `enter_text` exists to fix.
- **The plain write does reach React here.** Chromium forwards an accessibility value
  write as an input event, so `react_state_stale` did not appear. The Brave address bar
  was expected to be the weak spot too, and it is not modelled yet — it has its own
  autocomplete and history behaviour that this fixture does not reproduce.

Brave runs with `--force-renderer-accessibility`. Without it Chromium builds no
accessibility tree until asked, the driver never finds a field, and every Brave cell
fails with `driver_failed`.
