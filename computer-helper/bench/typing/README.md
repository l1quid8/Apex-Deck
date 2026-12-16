# UCU typing bench (web)

Measures how Unified Computer Use types into web text fields, with one question
per trial: **did the app end up holding the text, the way the app itself stores it?**

It types through the helper's own tools (`set_value`, `type_text`, `press_key`, and
`enter_text` once the helper has it) with the helper's background input, so the
numbers describe what an agent gets, and the Mac stays usable while it runs.

This is the web half of the bench. Native AppKit and SwiftUI fields are covered by
the helper's own typing benchmark, which arrives with `enter_text` in PR #275
(`computer-helper/spike/scripts/benchmark-typing.sh`).

## Run it

```bash
cd computer-helper/bench/typing
node run.mjs                                   # every field and method, 10 trials each
node run.mjs --trials 3 --fields search --methods set_value,type_text
node run.mjs --text ascii --out results/local.json
```

One small window opens in the bottom right corner for the length of the run (about
70 seconds for the full set) and closes by itself. It never takes the keyboard and
never comes to the front, and the run counts it if the helper ever reports
otherwise. It shows on whichever desktop you are on, a full-screen app's included,
because the helper can only read a window that is on the screen. Ctrl-C stops the
run, and so does closing the window by hand; either way everything the run started
is taken down.

It needs macOS with Xcode, an unlocked screen, `npm ci` done in the repo, and
Accessibility and Input Monitoring for the app the command runs from (Terminal, or
Deck). Input Monitoring is how the helper notices you taking over the window.

The exit code says whether the run completed, not how the typing did: a run with
failing cells still exits 0. A relative `--out` path is taken from this folder,
where `results/` is ignored by git.

## What it types into

The page has three fields, and each trial uses one of them:

| Field | What it catches |
|---|---|
| `native` | A plain input. The app only learns of a change through the field's input event. |
| `react` | A React controlled input. React keeps its own copy of the text, so a write that skips its events leaves that copy stale while the field still looks right. |
| `search` | A form that submits on Return. Return has to submit exactly once, with the full text. |

Every trial starts from nothing: the page clears all three fields, drops focus and
confirms that before anything is typed. So each method also has to get the cursor
into the field itself, as an agent meeting the page for the first time would.

| Method | What the driver calls |
|---|---|
| `set_value` | `set_value` on the field, then `press_key Return` for the search field. |
| `type_text` | `type_text` with the field as its element (the helper clicks it first), ending in a newline for the search field. |
| `enter_text` | `enter_text` with `submit` for the search field. Skipped when the helper under test has no such tool. |

The text is `Deck-<random>-<n>-sample-🌍é`, the same shape the native bench types.
`--text ascii` leaves out the emoji and the accent, to tell a typing problem from a
Unicode one.

## How a trial is graded

1. The driver arms a trial with the length and SHA-256 hash of the text it is about
   to type. The server gives the trial an ID and tells the page.
2. The page clears itself and reports back. Arming fails if it does not.
3. The driver types, through the helper.
4. The server waits for the page to go quiet, asks it what it holds now, and grades
   that answer. Asking matters: a write that fires no event is never reported on
   its own.

The page's grade is right only if **the target field** got an input event, holds
the right text, has the right text in React's copy (for `react`), and was submitted
exactly once with the right text (for `search`). The other two fields must still be
empty and untouched, and a field that is not the search field must not submit the
form. A report for any other trial is refused, so one trial can never borrow from
another.

| Reason | Meaning |
|---|---|
| `no_input_events` | The field never fired an input event, so the app was never told. |
| `dom_value_mismatch` | The field does not show the text. |
| `react_state_stale` | The field shows the text but React's own copy does not have it. |
| `no_submit` / `submit_repeated` | Return did not submit the form, or submitted it more than once. |
| `submitted_value_mismatch` | The form was submitted with different text, for example a Return that arrived early. |
| `unexpected_submit` | Typing into a plain field submitted the form. |
| `other_field_changed` | Text or events turned up in a field that was not the target. |

Every trial ends in exactly one of three ways:

- **passed**: the helper's call returned normally, and the page's grade is right.
- **failed**: the helper's call returned normally, and the page's grade is wrong.
  The row then says whether the helper gave any sign of it. `helper flagged` counts
  the trials where its reply carried its own caution (`no_visible_change`, or
  `change_not_checked` when it could not look). `no warning` counts the trials where
  it said nothing, and that is the number that matters most: the agent is told it
  typed, with no hint that the app does not hold the text.
- **refused**: the helper declined the action, for example because you touched the
  window. Never a pass, whatever the page holds, because an agent told no tries
  again. When the text went in all the same, the row says so (`text went in anyway`):
  that is the case where trying again types it twice.

Three more things are counted beside those:

- **flagged though it worked**: the helper's caution on a trial that passed. A false
  alarm.
- **front app**: the helper's notes about the app in front changing during an
  action. `bench_window_came_forward` means this bench's window took the front,
  which it must never do. `another_app_came_forward` is some other app, nearly
  always you switching apps while it ran.
- **read again**: a `read_screen` was refused or came back without the field, and
  the driver had to read again before it could act. The window was there, so this
  is the helper's reading going wrong.

Only the names of the helper's notes are kept, never a reply's text.

`tool p50` is the median time inside the helper's calls for the action, over the
trials where the call returned normally. `read p50` is the `read_screen` before it.
Neither includes the grading wait. Timings are only comparable between runs made
one at a time: two runs at once are safe, but they slow each other down.

## What leaves the page, and what is kept

Text typed into the page stays in the page. The page hashes each value itself and
sends the server only lengths, SHA-256 hashes and counts; the server refuses a
report that holds anything else. The driver likewise sends the server only the
length and hash of the text it will type. The page can only talk to its own server
(`Content-Security-Policy: default-src 'self'`), and the server only answers its
own page and local callers.

A hash is not a secret for short text: anyone holding it can try likely strings
until one matches. Here the hashes stay in the server's memory on this Mac and are
gone when the run ends. The bench writes nothing typed to disk, `--out` saves only
counts and timings, and the window's throwaway profile is deleted with the run.

## What a run owns

`run.mjs` makes one temp folder, a private copy of Electron inside it (its own
bundle ID, so the helper can never confuse it with another app), a throwaway
profile, the fixture server, the window's process and the driver's process. It
takes down exactly those when the run ends, fails or is interrupted, and waits
until they are gone. It never looks for processes or folders by name, so two runs
at once do not touch each other.

The driver is the helper's own test bundle, run directly so that it is one process
and `run.mjs` holds it. It only ever reads or types into the process ID of the
window `run.mjs` opened, and only after checking that app's signature and bundle ID.

If `run.mjs` itself is killed outright (`kill -9`, or an agent turn cut short), it
cannot clean up, so three things happen without it: the window sees its pipe from
`run.mjs` close and quits, the driver stops because the fixture is gone, and
`sweep.mjs` (a small second process holding another such pipe) removes the temp
folder. `sweep.mjs` is handed that one folder's path and removes nothing else. Only
if it is killed too is the folder left for macOS to clear.

## Baseline

Electron 44.5.1 (Chromium), macOS 27.2.1, the helper as of `bf22adaa` (before
`enter_text`), 10 trials per cell, mixed text, run alone, with a full-screen app in
front.

| Field | Method | Passed | Tool p50 | Notes |
|---|---|---|---|---|
| `native` | `set_value` | 10/10 | 13 ms | |
| `native` | `type_text` | 10/10 | 1330 ms | |
| `react` | `set_value` | 10/10 | 18 ms | |
| `react` | `type_text` | 10/10 | 1263 ms | |
| `search` | `set_value` + Return | **0/10** | 1397 ms | `no_submit` ×10, helper flagged `no_visible_change` ×10 |
| `search` | `type_text` + newline | 10/10 | 1337 ms | |
| all three | `enter_text` | skipped | | not in this helper yet |

No trial was refused, no reading had to be repeated, the helper raised no false
alarm, and the bench window never came forward.

What that says:

- **A written value followed by Return never submits.** The write puts the text in
  the box without putting the cursor there, so the Return has nowhere to land. This
  has the same shape as the failure first seen in the Brave address bar, and it
  happens 10 times out of 10. The helper does not hide it: its reply to the Return
  carries `no_visible_change` every time. But the call still returns normally with
  the text sitting in the box, so it is on the agent to notice the note.
- **A written value does reach the page here**, React's copy included. Chromium
  turns the accessibility write into a real input event. So a stale React copy is
  not something this page shows; the missing submit is.
- **Typing works on all three fields, at about 1.3 seconds a call.** One Return
  press that changes nothing costs about 1.4 seconds on its own (that row is a
  13 ms write plus the one key), so much of the time is the helper watching for a
  change, not sending keys.

## What it does not cover

- **A browser.** The helper only acts on an app when exactly one copy of it is
  running, so a throwaway Brave next to your own Brave cannot be driven, and
  nothing here touches your own browser. The page is ordinary web content and
  should behave the same in any Chromium browser, but that is not measured here.
- **The Brave address bar**, with its autocomplete and history. That was the
  original report, and it is browser chrome, not a page. It needs a way to drive a
  second copy of a browser first.
- **Electron apps other than this one**, and rich text editors such as the ones in
  Slack and Discord.
- **A window on another desktop, or one that is hidden or minimised.** The bench
  window stays on the desktop in front for the whole run.
- **Foreground input.** The bench never asks for it.
