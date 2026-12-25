import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { closeAllPlan, closeNeedsConfirm, closeQuestion } from "../src/closing.ts";
import { isRunning } from "../src/terminalRun.ts";

const app = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8").replace(/\r\n/g, "\n");

const now = (id, kind, extra = {}) => ({ id, kind, title: id, workspace: "Deck", agent: false, exited: false, status: "idle", ...extra });

test("threads and previews close at once, even while a thread's agent is working", () => {
  const plan = closeAllPlan([now("a", "chat", { status: "working" }), now("b", "chat", { status: "needs_input" }), now("p", "preview")]);
  assert.deepEqual(plan, { now: ["a", "b", "p"], ask: [], question: null });
});

test("every terminal with a live program is asked about, however quiet", () => {
  const plan = closeAllPlan([
    now("stopped", "terminal", { exited: true }),
    now("ended", "terminal", { agent: true, exited: true, status: "failed" }),
    now("dev server", "terminal"),
    now("build", "terminal", { status: "working" }),
    now("flagged", "terminal", { status: "done" }),
    now("Claude", "terminal", { agent: true, status: "needs_input" }),
  ]);
  assert.deepEqual(plan.now, ["stopped", "ended"]);
  assert.deepEqual(plan.ask, ["dev server", "build", "flagged", "Claude"]);
  assert.equal(plan.question.title, "4 terminals are still running.");
  assert.deepEqual(plan.question.rows, ["Claude · Deck · Waiting for you", "build · Deck · Working", "dev server · Deck · Idle", "flagged · Deck · Idle"]);
  assert.equal(plan.question.action, "End and close");
  assert.equal(plan.question.cancel, "Keep open");
});

test("one running terminal is named, and a long list is cut short", () => {
  assert.equal(closeAllPlan([now("Codex", "terminal", { agent: true })]).question.title, "Codex is still running.");
  const many = closeAllPlan(Array.from({ length: 8 }, (_, i) => now(`t${i}`, "terminal", { agent: true })));
  assert.equal(many.ask.length, 8);
  assert.equal(many.question.rows.at(-1), "and 3 more");
});

const from = app.indexOf("  const takeOff = (id: string) => {");
const to = app.indexOf("  /** Highlighted text waiting for a sub-thread's message box.", from);
assert.ok(from >= 0 && to > from, "found the closing functions");
const source = stripTypeScriptTypes(app.slice(from, to));

/** App's own takeOff, endPane, closePane and closeAllPanes. `render` reads the deck again, as App does after a change. */
function deck(panes, { visible = panes, runs = {}, status = {}, focused = null, maximized = null } = {}) {
  const state = { panes, runs, focused, maximized, question: null, closedTasks: [], outside: new Set() };
  const set = (key) => (value) => { state[key] = typeof value === "function" ? value(state[key]) : value; };
  const refs = [];
  const render = () => {
    let hook = 0;
    const open = (pane) => !state.outside.has(pane.id) && (pane.assistantTaskId || state.panes.some((p) => p.id === pane.id && !p.closed));
    const scope = {
      closeAllPlan, closeNeedsConfirm, closeQuestion, isRunning, panes: state.panes, viewPanes: visible, visiblePanes: visible.filter(open), runs: state.runs,
      maximized: state.maximized, focusedPane: state.focused, question: state.question, workspaces: [{ id: "w", name: "Deck" }], statusOf: (pane) => status[pane.id] ?? "idle",
      useRef: (value) => (refs[hook++] ??= { current: value }),
      lastOutput: { current: new Map() }, runStart: { current: new Map() }, forgetServer: () => {},
      setPanes: set("panes"), setRuns: set("runs"), setProgramTitles: () => {}, setPreviewStatus: () => {},
      setMaximized: set("maximized"), setFocusedPane: set("focused"), setQuestion: set("question"),
      setTaskPaneClosed: (id, closed) => state.closedTasks.push([id, closed]),
    };
    return new Function(...Object.keys(scope), `${source}\nreturn { run: closeAllPanes, close: closePane };`)(...Object.values(scope));
  };
  return { state, render, ...render() };
}
const live = (generation = 1) => ({ state: "running", generation });
const pane = (id, kind, extra = {}) => ({ id, kind, title: id, workspaceId: "w", ...extra });

test("on Threads every pane goes in one press; no thread is deleted or archived, and other decks are left alone", () => {
  const threads = [pane("a", "chat"), pane("b", "chat")];
  const elsewhere = pane("t", "terminal", { agent: "codex" });
  const task = pane("task", "chat", { assistantTaskId: "task" });
  const { state, run } = deck([...threads, elsewhere], { visible: [...threads, task], status: { a: "working" }, focused: "a", maximized: "b" });
  run();
  assert.deepEqual(state.panes, [{ ...threads[0], closed: true }, { ...threads[1], closed: true }, elsewhere]);
  assert.deepEqual(state.closedTasks, [["task", true]]);
  assert.equal(state.question, null);
  assert.equal(state.focused, null);
  assert.equal(state.maximized, null);
});

test("on Code terminals with a live program stay until the one question is confirmed", () => {
  const all = [pane("ended", "terminal"), pane("codex", "terminal", { agent: "codex" }), pane("dev", "terminal"), pane("web", "preview")];
  const { state, run, render } = deck(all, { runs: { ended: { state: "exited", generation: 1 }, codex: live(), dev: live() }, status: { ended: "needs_input" }, focused: "codex" });
  run();
  assert.deepEqual(state.panes.map((p) => p.id), ["codex", "dev"]);
  assert.equal(state.focused, "codex");
  assert.equal(state.question.title, "2 terminals are still running.");
  const { onConfirm } = state.question;
  state.question = null;
  render();
  onConfirm();
  assert.deepEqual(state.panes, []);
  assert.deepEqual(state.runs, {});
  assert.equal(state.focused, null);
});

test("a terminal popped out or started again while the question is open is not ended", () => {
  const all = ["popped", "again", "ended", "dev"].map((id) => pane(id, "terminal"));
  const { state, run, render } = deck(all, { runs: Object.fromEntries(all.map((p) => [p.id, live()])) });
  run();
  assert.equal(state.panes.length, 4);
  state.outside.add("popped");
  state.runs = { ...state.runs, again: live(2), ended: { state: "exited", generation: 1 } };
  render();
  state.question.onConfirm();
  assert.deepEqual(state.panes.map((p) => p.id), ["popped", "again"]);
  assert.deepEqual(Object.keys(state.runs), ["popped", "again"]);
});

test("nothing closes while another question is open", () => {
  const { state, render } = deck([pane("a", "chat")]);
  state.question = { title: "Something else?" };
  render().run();
  assert.equal(state.panes[0].closed, undefined);
  assert.equal(state.question.title, "Something else?");
});

test("× on one pane still asks only about a busy terminal", () => {
  const all = [pane("codex", "terminal", { agent: "codex" }), pane("build", "terminal")];
  const { state, close } = deck(all, { runs: { codex: live(), build: live() }, status: { build: "working" } });
  close("codex");
  assert.deepEqual(state.panes.map((p) => p.id), ["build"]);
  assert.equal(state.question, null);
  close("build");
  assert.deepEqual(state.panes.map((p) => p.id), ["build"]);
  assert.equal(state.question.title, "build is still working.");
  state.question.onConfirm();
  assert.deepEqual(state.panes, []);
});

test("the title bar button works only while the deck's panes are on screen", () => {
  const button = app.match(/<button className="icon" onClick=\{closeAllPanes\}[\s\S]*?<\/button>/)?.[0] ?? "";
  assert.match(button, /aria-label="Close all panes"/);
  assert.match(button, /disabled=\{!deckShown \|\| visiblePanes\.length === 0\}/);
  assert.match(button, /threads stay in the list, previews don't/);
  const rule = app.match(/const deckShown = ([^;]+);/)[1];
  const shown = (over = {}) => {
    const scope = { mainView: { kind: "workspace" }, creatingAssistant: false, chatShown: false, picking: false, settingsOpen: null, sidePanelFull: false, ...over };
    return new Function(...Object.keys(scope), `return ${rule};`)(...Object.values(scope));
  };
  assert.equal(shown(), true);
  for (const over of [{ mainView: { kind: "assistant" } }, { creatingAssistant: true }, { chatShown: true }, { picking: true }, { settingsOpen: "general" }, { sidePanelFull: true }]) {
    assert.equal(shown(over), false, JSON.stringify(over));
  }
});
