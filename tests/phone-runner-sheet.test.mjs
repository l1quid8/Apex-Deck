import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";

register(new URL("./helpers/tsx-loader.mjs", import.meta.url), { parentURL: import.meta.url });
const React = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const { RunnerSheet, sheetDragOffset, sheetDragDismissed } = await import("../src/phone/RunnerSheet.tsx");
const { runnerStatus } = await import("../src/runner/ask.ts");
const { RunnerStartBar } = await import("../src/runner/RunnerStartBar.tsx");
const { RunnerProgressLine } = await import("../src/runner/RunnerProgressLine.tsx");
const { parseIntervalSeconds } = await import("../src/runner/types.ts");

const noop = () => {};
const snapshot = (over = {}) => ({
  schemaVersion: 1, id: "run-1", roomId: "room-1", revision: 3, generation: 1,
  kind: "goal", phase: "running", reason: "none", objective: "Get the checkout retry tests green",
  workers: ["null"], limits: { schemaVersion: 1, maxTurns: 30, maxInvocations: 120, lifetimeMs: 7200000, maxCostMicros: 5000000 },
  usage: { turns: 2, invocations: 5, costMicros: null, unknownCostTurns: 0, elapsedMs: 90000 },
  startedAt: Date.now() - 90000, deadlineAt: Date.now() + 7000000, checkpoint: null, ...over,
});
const sheet = (over = {}) => {
  const { snapshot: patch, ...rest } = over;
  return renderToStaticMarkup(React.createElement(RunnerSheet, {
    hostNowOffsetMs: 0, onAction: noop, onAnswer: noop, onReviewChanges: noop, onClose: noop, ...rest,
    snapshot: snapshot(patch ?? {}),
  }));
};

const phone = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
const css = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");
const composerPanel = readFileSync(new URL("../src/phone/ComposerPanel.tsx", import.meta.url), "utf8");

// ---- checklist vs descriptive activity (via shared RunnerControlsView) ----------------------
test("a checkpoint with criteria is shown as a checklist inside the sheet", () => {
  const html = sheet({ snapshot: { checkpoint: { done: "Two done", next: "Run the tests", blocker: null, criteria: [
    { id: "Write the test", status: "done", evidence: ["checkout.test.ts"] },
    { id: "Run the suite", status: "pending", evidence: [] },
  ] } } });
  assert.match(html, /Done: <\/span>Write the test<small>checkout\.test\.ts/);
  assert.match(html, /To do: <\/span>Run the suite/);
  assert.match(html, /runner-steps/);
});

test("with no criteria the sheet avoids fake 0/0 counts", () => {
  const html = sheet();
  assert.doesNotMatch(html, /0\/0/);
  assert.match(html, /Get the checkout retry tests green/);
});

// ---- header pill ------------------------------------------------------------------------------
test("the header pill hides once a run is completed or ended", () => {
  assert.equal(runnerStatus(snapshot()).text, "Working");
  assert.equal(runnerStatus(snapshot({ phase: "completed" })), null);
  assert.equal(runnerStatus(snapshot({ phase: "ended" })), null);
  assert.equal(runnerStatus(snapshot({ dismissed: true })), null);
  assert.equal(runnerStatus(null), null);
});

test("the pill counts checklist progress, shows loop cadence, and flags check-ins", () => {
  assert.equal(runnerStatus(snapshot({ checkpoint: { done: "", next: "", blocker: null, criteria: [
    { id: "a", status: "done", evidence: [] }, { id: "b", status: "pending", evidence: [] },
  ] } })).text, "1/2");
  assert.equal(runnerStatus(snapshot({ kind: "loop", intervalSeconds: 600, phase: "scheduled" })).text, "10m");
  assert.equal(runnerStatus(snapshot({ kind: "loop", intervalSeconds: 90, phase: "scheduled" })).text, "90s");
  assert.deepEqual(runnerStatus(snapshot({ phase: "waiting" })), { text: "Needs you", tone: "needs" });
  assert.deepEqual(runnerStatus(snapshot({ phase: "paused", reason: "limit", limitKind: "check_in" })), { text: "Checking in", tone: "needs" });
  assert.match(phone, /const runnerPill = runnerStatus\(props\.runner\);/);
});

// ---- interval validation ----------------------------------------------------------------------
test("a loop interval is validated by the runner's own parser", () => {
  assert.equal(parseIntervalSeconds("10m"), 600);
  assert.throws(() => parseIntervalSeconds("5s"), /minimum 10s/);
  assert.throws(() => parseIntervalSeconds("48h"), /maximum 24h/);
  assert.throws(() => parseIntervalSeconds("ten"), /expected/);
});

test("a loop sheet says its schedule and offers to change it; a goal sheet has none", () => {
  const loop = { kind: "loop", prompt: "Check CI", intervalSeconds: 600 };
  assert.match(sheet({ snapshot: loop, onUpdateInterval: noop }), /Runs every 10 minutes\. <button[^>]*>Change</);
  assert.doesNotMatch(sheet({ snapshot: loop }), />Change</, "nothing to press where it can't be changed");
  assert.doesNotMatch(sheet(), /Runs /);
});

// ---- no limit inputs anywhere -----------------------------------------------------------------
test("the sheet has no turn, call, lifetime or spend fields", () => {
  const html = sheet({ snapshot: { kind: "loop", prompt: "Check CI", intervalSeconds: 600 } });
  assert.doesNotMatch(html, /Turns \/ runs/);
  assert.doesNotMatch(html, /Total calls/);
  assert.doesNotMatch(html, /Lifetime/);
  assert.doesNotMatch(html, /Spend cap/);
  assert.equal((html.match(/type="number"/g) ?? []).length, 0);
});

test("the shared start bar asks for nothing but a loop's cadence", () => {
  const goal = renderToStaticMarkup(React.createElement(RunnerStartBar, { kind: "goal", objective: "Ship it", intervalSeconds: 600, onInterval: noop, onStart: noop, onCancel: noop }));
  const loop = renderToStaticMarkup(React.createElement(RunnerStartBar, { kind: "loop", objective: "Check CI", intervalSeconds: 600, onInterval: noop, onStart: noop, onCancel: noop }));
  assert.match(goal, /Start goal/);
  assert.doesNotMatch(goal, /Change schedule/);
  assert.match(goal, /Want me to keep working on this until it&#x27;s done\?/);
  assert.match(loop, /Want me to do this every 10 minutes\?/);
  for (const html of [goal, loop]) assert.match(html, />Not now</);
  assert.match(loop, /Change schedule/);
  assert.match(loop, /Start loop/);
  for (const html of [goal, loop]) assert.doesNotMatch(html, /Turns|calls|Lifetime|Spend/);
});

// ---- soft check-in vs hard limit (delegated to RunnerControlsView) ----------------------------
test("a check-in asks to keep going, while a used-up budget names what more would cost", () => {
  const checkIn = sheet({ snapshot: { phase: "paused", reason: "limit", limitKind: "check_in" } });
  assert.match(checkIn, /Should I keep going\?<\/p>/);
  assert.match(checkIn, />Keep going</);
  assert.match(checkIn, />Stop here and summarize</);
  assert.doesNotMatch(checkIn, />Pause</, "the question's own answers stand in for the controls");
  const hardCost = sheet({ snapshot: { phase: "paused", reason: "limit", limitKind: "cost" } });
  assert.match(hardCost, /used its \$5\.00 budget/);
  assert.doesNotMatch(hardCost, />Keep going</, "nothing that spends without saying how much");
  assert.match(hardCost, />Keep going with another \$5\.00</);
});

// ---- detached composer ------------------------------------------------------------------------
test("the phone composer no longer welds the runner to the input", () => {
  assert.doesNotMatch(phone, /<RunnerDrawer/);
  assert.doesNotMatch(phone, /<RunnerSetup/);
  const formAt = phone.indexOf("<form className={`ph-composer");
  const barAt = phone.indexOf("{props.runnerSetup}");
  assert.ok(barAt > 0 && barAt < formAt, "the start bar sits above the composer form");
  assert.match(phone, /<RunnerSheet snapshot=\{props\.runner\}/);
  assert.match(phone, /<RunnerProgressLine snapshot=\{props\.runner\}/);
  assert.match(phone, /mutateRunnerDetailed\(runnerBackend,openPane\.id,runner,'update_interval'/);
  assert.match(css, /\.ph-input \{[^}]*border-radius: 23px/);
});

test("the transcript uses RunnerProgressLine and the header pill opens the sheet", () => {
  assert.match(phone, /className={`rs-pill/);
  assert.equal((phone.match(/onRunnerSheet\(true\)/g) ?? []).length, 2);
});

test("what a run is doing is still read out once its line has gone", () => {
  const line = (over) => renderToStaticMarkup(React.createElement(RunnerProgressLine, { snapshot: snapshot(over), hostNowOffsetMs: 0 }));
  const heard = (over) => /^<span class="runner-live-region" role="status">([^<]*)<\/span>/.exec(line(over))?.[1];
  assert.equal(heard({}), "Goal: Working");
  assert.match(line({}), /class="runner-line"/);
  for (const [over, words] of [
    [{ phase: "paused", reason: "limit", limitKind: "check_in" }, "Goal: Keep going?"], [{ phase: "paused", reason: "stuck" }, "Goal: Stuck. Keep trying?"],
    [{ phase: "completed" }, "Goal finished"], [{ kind: "loop", phase: "ended" }, "Loop ended"],
  ]) {
    assert.equal(heard(over), words);
    assert.doesNotMatch(line(over), /class="runner-line"/, "the question or the note says it on screen");
  }
});

test("a run's replies are ordinary replies, and its question comes in its agent's bubble", () => {
  assert.doesNotMatch(phone, /RunnerWork/, "nothing folds a run's replies away");
  assert.match(phone, /const runnerQuestion = props\.runner && !\(props\.runner\.workers\[0\] in props\.working\) \? runnerAsk\(props\.runner\) : null;/);
  assert.match(phone, /<RunnerQuestion ask=\{runnerQuestion\} disabled=\{paused \|\| props\.sending\} onAnswer=\{props\.onRunnerAnswer\} \/>/);
});

test("words that steer a run are posted for it to read, and never name the thread", () => {
  const send = phone.slice(phone.indexOf("async function send() {"), phone.indexOf("/** Answer the question on the form"));
  assert.match(send, /runner\?\.roomId === sentPane\.id && !draft\.files\.length && !sentQuotes\.length && !sentSkills\.length/);
  assert.match(send, /host\.backend\.roomPostTo\(paneId, text, \[\], undefined, undefined, true\)/, "nobody is asked to answer, and the default recipient stays");
  assert.match(send, /to\.length \? queue\.sendOnce\(text, to\)/, "nor does asking one agent change it");
  assert.match(send, /const title = !talk && /);
});

// ---- messages survive --------------------------------------------------------------------------
test("pausing, resuming and ending keep every message: nothing clears the transcript", () => {
  const action = phone.slice(phone.indexOf("const onRunnerAction="), phone.indexOf("const armRunner="));
  assert.doesNotMatch(action, /setMessages|setRoom\(/);
});

// ---- the sheet's own behaviour -----------------------------------------------------------------
test("the sheet offers dialog chrome, pause, end, and details of the work", () => {
  const running = sheet();
  assert.match(running, />Pause</);
  assert.match(running, />End goal</);
  assert.match(running, /null is working on this/);
  assert.match(running, /role="dialog"/);
  assert.match(running, /aria-modal="true"/);
  assert.match(running, /rs-grip/);
  const paused = sheet({ snapshot: { phase: "paused", reason: "human" } });
  assert.match(paused, />Keep going</);
});

test("a finished run offers review and dismiss instead of pause", () => {
  const done = sheet({ snapshot: { phase: "completed", changedPaths: ["src/checkout.ts"] } });
  assert.match(done, />Review changes</);
  assert.match(done, />Dismiss</);
  assert.doesNotMatch(done, />Pause</);
  assert.doesNotMatch(sheet({ snapshot: { phase: "completed" } }), />Review changes</, "nothing to review");
});

test("the + panel still starts a goal or a loop", () => {
  assert.match(composerPanel, /onRunner\?\.\(kind\)/);
  assert.match(composerPanel, /'goal','loop'/);
});

// ---- review regressions -----------------------------------------------------------------------
test("ordinary Send never starts an armed runner mode", () => {
  const sendBody = phone.slice(phone.indexOf("async function send() {"), phone.indexOf("/** Answer the question on the form"));
  assert.match(sendBody, /if \('command' in parsed\) \{/);
  assert.doesNotMatch(sendBody, /'command' in parsed \|\| runnerMode/);
  assert.doesNotMatch(sendBody, /runnerMode!/);
  assert.match(phone, /onStart=\{\(\)=>startRunner\(runnerStart\)\}/);
});

test("clear confirmation is scoped to the runner id and cleared on close or thread switch", () => {
  assert.match(phone, /const runnerClear=useRef<string\|null>\(null\);/);
  assert.match(phone, /useEffect\(\(\)=>\{runnerClear\.current=null;setRunnerMode\(null\);setRunnerDiff\(null\);setRunnerSheet\(false\);\},\[openPane\?\.id\]\);/);
  assert.match(phone, /const setRunnerSheetOpen=\(open:boolean\)=>\{if\(!open\)runnerClear\.current=null;setRunnerSheet\(open\);\};/);
  assert.match(phone, /onRunnerSheet=\{setRunnerSheetOpen\}/);
  assert.match(phone, /const clear=action==='end'&&runnerClear\.current===runner\.id;/);
  assert.match(phone, /if\(result\.confirmEnd\)\{runnerClear\.current=result\.snapshot\?\.id/);
});

test("swipe-to-dismiss tracks displacement from the starting pointer position", () => {
  const sheetSource = readFileSync(new URL("../src/phone/RunnerSheet.tsx", import.meta.url), "utf8");
  assert.match(sheetSource, /dragStart\.current = event\.clientY;/);
  assert.match(sheetSource, /sheetDragOffset\(dragStart\.current, event\.clientY\)/);
  assert.match(sheetSource, /sheetDragDismissed\(startY, event\.clientY\)/);
  assert.match(sheetSource, /translateY\(\$\{dragOffset\}px\)/);
  // Start at y=200: dragging down 30px translates 30px, not 230px or 0px.
  assert.equal(sheetDragOffset(200, 230), 30);
  // Dragging upward clamps at 0px.
  assert.equal(sheetDragOffset(200, 160), 0);
  // Small downward drag does not dismiss; 64px or more dismisses.
  assert.equal(sheetDragDismissed(200, 263), false);
  assert.equal(sheetDragDismissed(200, 264), true);
  assert.equal(sheetDragDismissed(200, 320), true);
});

test("dismissing a runner closes the bottom sheet and guards rendering", () => {
  assert.match(phone, /then\(next=>\{setRunner\(next\);if\(!next\|\|next\.dismissed\)setRunnerSheet\(false\);\}\)/);
  assert.match(phone, /props\.runner && !props\.runner\.dismissed && props\.runnerSheetOpen/);
});
