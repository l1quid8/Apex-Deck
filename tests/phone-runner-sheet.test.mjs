import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";

register(new URL("./helpers/tsx-loader.mjs", import.meta.url), { parentURL: import.meta.url });
const React = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const { RunnerSheet, runnerIsTerminal, runnerStatusPill, sheetDragOffset, sheetDragDismissed } = await import("../src/phone/RunnerSheet.tsx");
const { RunnerStartBar } = await import("../src/runner/RunnerStartBar.tsx");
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
    hostNowOffsetMs: 0, onAction: noop, onReviewChanges: noop, onClose: noop, ...rest,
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
  assert.match(html, /Write the test/);
  assert.match(html, /Run the suite/);
  assert.match(html, /runner-criteria/);
});

test("with no criteria the sheet avoids fake 0/0 counts", () => {
  const html = sheet();
  assert.doesNotMatch(html, /0\/0/);
  assert.match(html, /Get the checkout retry tests green/);
});

// ---- header pill ------------------------------------------------------------------------------
test("the header pill hides once a run is completed or ended", () => {
  assert.equal(runnerStatusPill(snapshot()), "Working");
  assert.equal(runnerStatusPill(snapshot({ phase: "completed" })), null);
  assert.equal(runnerStatusPill(snapshot({ phase: "ended" })), null);
  assert.equal(runnerStatusPill(snapshot({ dismissed: true })), null);
  assert.equal(runnerStatusPill(null), null);
  assert.equal(runnerIsTerminal(snapshot({ phase: "ended" })), true);
});

test("the pill counts checklist progress, shows loop cadence, and flags check-ins", () => {
  assert.equal(runnerStatusPill(snapshot({ checkpoint: { done: "", next: "", blocker: null, criteria: [
    { id: "a", status: "done", evidence: [] }, { id: "b", status: "pending", evidence: [] },
  ] } })), "1/2");
  assert.equal(runnerStatusPill(snapshot({ kind: "loop", intervalSeconds: 600, phase: "scheduled" })), "10m");
  assert.equal(runnerStatusPill(snapshot({ phase: "waiting" })), "Waiting for you");
  assert.equal(runnerStatusPill(snapshot({ phase: "paused", reason: "limit", limitKind: "check_in" })), "Waiting for you");
  assert.equal(runnerStatusPill(snapshot({ kind: "loop", intervalSeconds: 90, phase: "scheduled" })), "90s");
});

// ---- interval validation ----------------------------------------------------------------------
test("a loop interval is validated by the runner's own parser", () => {
  assert.equal(parseIntervalSeconds("10m"), 600);
  assert.throws(() => parseIntervalSeconds("5s"), /minimum 10s/);
  assert.throws(() => parseIntervalSeconds("48h"), /maximum 24h/);
  assert.throws(() => parseIntervalSeconds("ten"), /expected/);
});

test("a loop sheet carries a validated interval field and a goal sheet does not", () => {
  const loop = sheet({ snapshot: { kind: "loop", prompt: "Check CI", intervalSeconds: 600 }, onUpdateInterval: noop });
  assert.match(loop, /Every/);
  assert.match(loop, /10s to 24h/);
  assert.doesNotMatch(sheet(), /10s to 24h/);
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
  assert.match(loop, /Every 10m/);
  assert.match(loop, /Change schedule/);
  assert.match(loop, /Start loop/);
  for (const html of [goal, loop]) assert.doesNotMatch(html, /Turns|calls|Lifetime|Spend/);
});

// ---- soft check-in vs hard limit (delegated to RunnerControlsView) ----------------------------
test("soft check-in shows Keep going while hard cost limit hides Resume", () => {
  const checkIn = sheet({ snapshot: { phase: "paused", reason: "limit", limitKind: "check_in" } });
  assert.match(checkIn, />Keep going</);
  const hardCost = sheet({ snapshot: { phase: "paused", reason: "limit", limitKind: "cost" } });
  assert.doesNotMatch(hardCost, />Resume</);
  assert.doesNotMatch(hardCost, />Keep going</);
  assert.match(hardCost, /spend cap/i);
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
  assert.match(running, /Working: null/);
  assert.match(running, /role="dialog"/);
  assert.match(running, /aria-modal="true"/);
  assert.match(running, /rs-grip/);
  const paused = sheet({ snapshot: { phase: "paused", reason: "human" } });
  assert.match(paused, />Resume</);
});

test("a finished run offers review and dismiss instead of pause", () => {
  const done = sheet({ snapshot: { phase: "completed" } });
  assert.match(done, /Review changes/);
  assert.match(done, />Dismiss</);
  assert.doesNotMatch(done, />Pause</);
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
  assert.match(phone, /onStart=\{startRunner\}/);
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
