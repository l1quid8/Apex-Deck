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
node run.mjs                                   # reused windows, 10 trials per field and method
node run.mjs --trials 3 --fields search --methods set_value,type_text
node run.mjs --window untouched --trials 1     # one fresh window per field and method
node run.mjs --text ascii --out results/local.json
node run.mjs --check                           # only the bench's check on its own grading
```

By default, the runner reuses a small window for each field and method. It opens
one window at a time in the bottom right corner, then closes it before the next
combination. With two supported methods that means six windows over the run.
The helper targets the fixture in the background. The runner records any helper
warnings about the frontmost app changing. The window follows the current desktop,
including full-screen apps, so the helper can read it. Close it or press Ctrl-C
to stop the run and clean up.

Use `--window untouched` to open a fresh window **for every trial**. To measure both
conditions, use `--window untouched,reused`. With two methods and ten trials that
opens 66 windows in sequence. Skipped methods open no windows.

It needs macOS with Xcode, an unlocked screen, `npm ci` done in the repo, and
Accessibility and Input Monitoring for the app the command runs from (Terminal, or
Deck). Input Monitoring is how the helper notices you taking over the window.
`--check` needs none of the permissions and shows no window at all.

Run it when the Mac is quiet. The helper works to short deadlines (half a second to
find a window, a second for a screenshot), and a Mac that is busy compiling misses
them: times go up, and refusals and repeated readings appear that have nothing to
do with typing. The run says so when the load is higher than the Mac's cores can
carry, and `--out` records the load before and after.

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

## The window a trial meets

Typing into a window nothing has touched and typing into one that is already in use
are different things, and a number that mixes them says little about either. So
each is measured apart, and each is made true by how the windows are opened, not by
the order things happen to run in:

| Window | What the trial meets | How the run makes that true |
|---|---|---|
| `untouched` | A window that nothing has clicked, typed or written in since it opened. The helper has read it and done nothing else. | A new window is opened for **every trial** and closed after it, each with a new profile and a new run of the helper's driver, so the helper starts from nothing too. Ten trials are ten windows. |
| `reused` | A window the helper has already acted in. | One window for the whole cell. The helper clicks the field once, in the background, and then every trial runs in that same window, one after another. |

An `untouched` window is good for exactly one trial, because after that trial it is
no longer untouched; the driver refuses a plan that asks for more. A `reused`
trial's window has had the one click and every earlier trial of its own cell in it,
and nothing else.

No two cells share a window. A cell's numbers never depend on which fields or
methods ran before it, or on whether they ran at all.

Two things to keep in mind when reading the numbers:

- An `untouched` window is also only about three seconds old, and an app that young
  is still settling after its launch. Its times can run a little slower than the
  `reused` ones for that reason alone.
- Both are windows in the background that no person has used. The bench never
  brings its window forward, so the nearest it gets to "a window you were working
  in" is one the helper has clicked in.

## The bench checks its own grading first

Before anything is typed, the run replays a set of known sequences in the real
page, in a window that is never shown, and has the real fixture server grade each
one (`electron/check.mjs`). They are the page's own events, fired from inside it:
nothing goes through the helper or the keyboard. Among them, on each field:

- typed in full, which must pass;
- written with no event, which must fail with `no_input_events`;
- part typed and the rest written with no event, which must fail with
  `input_value_mismatch` even though the field ends up showing all of the text;
- left alone straight afterwards, which must fail, and which only can if the page
  cleared itself properly after text it never heard about.

And on the search form: text written with no event, sent with Return, and only
then followed by its input event. Everything ends up right, and it must still fail,
with `submit_before_input`.

If any sequence is graded differently from how it should be, the run stops there
and prints no numbers. It reports how many sequences it checked.
`node run.mjs --check` runs only this.

## How a trial is graded

1. The driver arms a trial with the length and SHA-256 hash of the text it is about
   to type. The server gives the trial an ID and tells the page.
2. The page clears itself and reports back. Arming fails if it does not.
3. The driver types, through the helper.
4. The server waits for the page to go quiet, asks it what it holds now, and grades
   that answer. Asking matters: a write that fires no event is never reported on
   its own.

The page's grade is right only if, for **the target field** in this trial:

- it fired at least one input event, and **the last one carried the right text**.
  An app learns a field's text from these events, so what the last one carried is
  what the app has. The page takes that value at the moment the event fires;
- it shows the right text;
- React's own copy is the right text (for `react`);
- the form was submitted exactly once, it sent the right text, and by that moment
  the field's input events had carried that text (for `search`). An app that keeps
  its own copy of the query sends that copy, not what the field shows.

The other two fields must still be empty and untouched, and a field that is not the
search field must not submit the form. A report for any other trial is refused, and
a new trial only starts once the page has reported itself empty, with no events
counted and nothing carried over, so one trial can never borrow from another.

Showing the right text is not enough on its own, and neither is having fired an
event. A field that fired an event for the first 16 characters and then had the
rest written into it with no event shows all of the text, but the app was only ever
told the first 16. That fails with `input_value_mismatch`.

| Reason | Meaning |
|---|---|
| `no_input_events` | The field never fired an input event, so the app was never told. |
| `input_value_mismatch` | The field's last input event carried different text, so what the app was told is not what was typed, whatever the field shows now. |
| `dom_value_mismatch` | The field does not show the text. |
| `react_state_stale` | The field shows the text but React's own copy does not have it. |
| `no_submit` / `submit_repeated` | Return did not submit the form, or submitted it more than once. |
| `submitted_value_mismatch` | The form was submitted with different text, for example a Return that arrived early. |
| `submit_before_input` | When the form was submitted, the field's input events had not carried the text yet, so an app sending its own copy of the query would have sent something else. |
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
  again. The row reports `text went in anyway` when the field and app both received
  the full text and the other fields stayed untouched, even if Return never arrived
  or the form submitted incorrectly. This count confirms text delivery only.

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
For even counts, the median averages the two middle times. Neither includes the grading wait. Timings are only comparable between runs made
one at a time: two runs at once are safe, but they slow each other down.

## What leaves the page, and what is kept

Text typed into the page stays in the page. The page hashes each value itself, what
each input event carried included, and sends the server only lengths, SHA-256
hashes and counts; the server refuses a report that holds anything else, or one
whose parts cannot all be true. The driver likewise sends the server only the
length and hash of the text it will type, and reports each trial to `run.mjs` in
names, counts and times. The page can only talk to its own server
(`Content-Security-Policy: default-src 'self'`), and the server only answers its
own page and local callers.

A hash is not a secret for short text: anyone holding it can try likely strings
until one matches. Here the hashes stay in the server's memory on this Mac and are
gone when the run ends. The bench writes nothing typed to disk, `--out` saves only
counts and timings, and each window's throwaway profile is deleted when the window
closes.

## What a run owns

`run.mjs` makes one temp folder, a private copy of Electron inside it (its own
bundle ID, so the helper can never confuse it with another app), a throwaway
profile for each window, the fixture server, and one window process and one driver
process at a time. A separate hidden window checks the grading before the timed
trials. The runner cleans up its own resources on completion, failure or
interruption. It never looks for processes or folders
by name, so two runs at once do not touch each other.

The driver is the helper's own test bundle, run directly so that it is one process
and `run.mjs` holds it. It only ever reads or types into the process ID of the
window `run.mjs` opened, and only after checking that app's signature and bundle ID.

If `run.mjs` itself is killed outright (`kill -9`, or an agent turn cut short), it
cannot clean up, so three things happen without it: the window sees its pipe from
`run.mjs` close and quits, the driver stops because its window and the fixture are
gone, and `sweep.mjs` (a small second process holding another such pipe) removes
the temp folder. `sweep.mjs` is handed that one folder's path and removes nothing else. Only
if it is killed too is the folder left for macOS to clear.

## Baseline

On macOS 27.2.1 with Electron 44.5.1, the helper at `bf22adaa` supports two of
the three methods. The default run checked all 18 grading sequences, then ran
ten mixed-text trials per cell in **reused** windows. Each row started in its own
window with one background click. No untouched trials are included in these numbers.

| Field | Method | Passed | Tool median | Notes |
|---|---|---:|---:|---|
| Plain input | `set_value` | 10/10 | 51.5 ms | |
| React input | `set_value` | 10/10 | 40.5 ms | |
| Search form | `set_value` + Return | 0/10 | 1,578.5 ms | No submit in any trial |
| Plain input | `type_text` | 10/10 | 1,161 ms | One read retried |
| React input | `type_text` | 10/10 | 1,100 ms | |
| Search form | `type_text` + newline | 10/10 | 1,168.5 ms | One correct submit per trial |

The direct write reached the plain and React inputs. On the search form the page
received the full query, but the separate Return never submitted it. The helper
warned on all ten failures, nine with `no_visible_change` and one with
`change_not_checked`. No actions were refused. The helper reported no changes to
the frontmost app during the measured calls.

The one-minute load average rose from 15.8 to 102.8 on 18 cores. Treat these
timings as observations under load. Run again on an idle Mac for speed comparisons.
The helper skipped `enter_text` because this baseline predates PR #275.

## Separate ApexDriver check

I ran the same fixture and test driver against the Swift helper from PR #275
(`d1ebdf9a160dd30dcc3c9a966f62bad67b28fb5b`) in an isolated copy. This check
does not require a merge or an installed Deck build.

| Window | Field | `enter_text` passed | Tool median |
|---|---|---:|---:|
| Reused | Plain input | 10/10 | 197 ms |
| Reused | React input | 10/10 | 197.5 ms |
| Reused | Search form | 10/10 | 247 ms |
| Untouched | Search form | 0/3 | All refused with `field_focus_changed` |

The untouched result combines one initial trial and two follow-up trials in fresh
windows. In the initial run, `type_text` with a newline submitted once and
`set_value` plus Return did not submit. The checks ran under load and measured
only this Electron fixture. **A successful run in reused windows does not establish
that ApexDriver can focus a newly opened window.** Reproduce that case with
`node run.mjs --methods enter_text --fields search --window untouched --trials 3`
on a helper that includes PR #275.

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
