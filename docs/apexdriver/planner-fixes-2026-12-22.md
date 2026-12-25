# ApexDriver: planner fixes of 2026-12-22

Status: the tests pass. This still needs an independent review and a try in a live app before it merges.

ApexDriver's planner handles requests that no exact command can read: the model picks each step, and the Host
judges it before it is sent. This is a round of 24 edits to that planner and to the Mac helper. They build on the two
commits before this one, which add the planner and let it work across every window on a display.

The working copy was lost on 2026-12-24 and rebuilt the same day from its recorded edits. With the first 23 in, every
changed file matched a patch saved on 2026-12-22. Edit 24 was made after that patch, so the record is its only source.

## The 24 edits

| # | Part | What it does |
|---|---|---|
| 1 | Mac helper | Each look says which box has the keyboard |
| 2 | Mac helper | Test for edit 1 |
| 3 | Mac helper | Each look says which rows are selected |
| 4 | Mac helper | Allows Return again once the screen has been looked at afresh; adds the rule for a new line |
| 5 | Mac helper | Reads where the keyboard is, and puts a new line in as text instead of pressing Return |
| 6 | Mac helper | Tests for edits 4 and 5 |
| 7 | Shared types, Host | Carries the same facts and the new-line step to the Host |
| 8 | Mac helper | Says where the cursor is; never focuses a box again that already has the keyboard |
| 9 | Shared types | Adds cursor states and the "open this file" step |
| 10 | Shared types, Host | Connects the new steps |
| 11 | Host | Rules for the keyboard, opening files and app names |
| 12 | Host | Plain lists no longer count as places where the arrow keys move a selection |
| 13 | Host | Keys and typing go only where the keyboard still is; approvals name what they land on; a closed window or a dead end no longer loses the task |
| 14 | Host | Finishes the planner's side of "open this file" |
| 15 | Host | Small compile fix |
| 16 | Host | Pause, resume, Escape and approvals that nobody answers |
| 17 | Mac helper | A fading text cursor no longer counts as a changed window |
| 18 | Mac helper | Keeps the text in a box that selects everything when it takes the keyboard |
| 19 | Mac helper | Edit 18 now compares a box's exact label |
| 20 | Host | Rewrites how "don't do this" and sending words are judged |
| 21 | Host | Updates one test sentence |
| 22 | Model instructions | Tells the planner about the new steps |
| 23 | Host | Three more tests |
| 24 | Host | After a scroll, forgets which text box the cursor was in |

## Test results

Run on 2026-12-24 with all 24 edits in:

| Part | Result |
|---|---|
| ApexDriver in the Host | 513 passed, 0 failed |
| `apex-adapters` | 727 passed, 4 ignored, 0 failed |
| `apex-core` | 193 passed, 0 failed |
| Mac helper, app tests | 635 run, 15 skipped, 0 failed |
| Mac helper, core tests | 331 run, 0 failed on the second run |
| Island app | 289 passed, 0 failed |

In the first run of the Mac helper's core tests, `testMaximumBase64ImageFitsResponseBudgetEvenWithSlashes` hit its
3-second limit while the Mac was very busy.

Not run: the Host's other tests, and anything in a live app.

## Known gap

Opening a file doesn't work yet. The planner can ask to open a listed file or folder, but the Mac helper refuses that
step as unknown. The helper's half is a separate change that isn't here.
