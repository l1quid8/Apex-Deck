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

test("only terminals with something to lose are asked about", () => {
  const plan = closeAllPlan([
    now("shell", "terminal"),
    now("ended", "terminal", { agent: true, exited: true, status: "exited" }),
    now("busy", "terminal", { status: "working" }),
    now("Codex", "terminal", { agent: true }),
    now("Claude", "terminal", { agent: true, status: "needs_input" }),
  ]);
  assert.deepEqual(plan.now, ["shell", "ended"]);
  assert.deepEqual(plan.ask, ["busy", "Codex", "Claude"]);
  assert.equal(plan.question.title, "3 terminals are still running.");
  assert.deepEqual(plan.question.rows, ["Claude · Deck · Waiting for you", "busy · Deck · Working", "Codex · Deck · Idle"]);
  assert.equal(plan.question.action, "End and close");
  assert.equal(plan.question.cancel, "Keep open");
});

test("one running terminal is named, and a long list is cut short", () => {
  assert.equal(closeAllPlan([now("Codex", "terminal", { agent: true })]).question.title, "Codex is still running.");
  const many = closeAllPlan(Array.from({ length: 8 }, (_, i) => now(`t${i}`, "terminal", { agent: true })));
  assert.equal(many.ask.length, 8);
  assert.equal(many.question.rows.at(-1), "and 3 more");
});

/** App's own takeOff, endPane, closePane and closeAllPanes, over a deck held in plain variables. */
function deck(panes, { visible = panes, runs = {}, status = {}, focused = null, maximized = null } = {}) {
  const from = app.indexOf("  const takeOff = (id: string) => {");
  const to = app.indexOf("  /** Highlighted text waiting for a sub-thread's message box.", from);
  assert.ok(from >= 0 && to > from, "found the closing functions");
  const state = { panes, runs, focused, maximized, question: null, closedTasks: [], forgotten: [] };
  const set = (key) => (value) => { state[key] = typeof value === "function" ? value(state[key]) : value; };
  const scope = {
    closeAllPlan, closeNeedsConfirm, closeQuestion, isRunning, panes, viewPanes: visible, visiblePanes: visible, runs,
    maximized, focusedPane: focused, workspaces: [{ id: "w", name: "Deck" }], statusOf: (pane) => status[pane.id] ?? "idle",
    lastOutput: { current: new Map() }, runStart: { current: new Map() }, forgetServer: (id) => state.forgotten.push(id),
    setPanes: set("panes"), setRuns: set("runs"), setProgramTitles: () => {}, setPreviewStatus: () => {},
    setMaximized: set("maximized"), setFocusedPane: set("focused"), setQuestion: set("question"),
    setTaskPaneClosed: (id, closed) => state.closedTasks.push([id, closed]),
  };
  const js = stripTypeScriptTypes(app.slice(from, to));
  const fns = new Function(...Object.keys(scope), `${js}\nreturn { run: closeAllPanes, close: closePane };`)(...Object.values(scope));
  return { state, ...fns };
}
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

test("on Code running terminals stay until the one question is confirmed", () => {
  const all = [pane("shell", "terminal"), pane("codex", "terminal", { agent: "codex" }), pane("build", "terminal"), pane("web", "preview")];
  const running = { state: "running" };
  const { state, run } = deck(all, { runs: { shell: running, codex: running, build: running }, status: { build: "working" }, focused: "codex" });
  run();
  assert.deepEqual(state.panes.map((p) => p.id), ["codex", "build"]);
  assert.equal(state.focused, "codex");
  assert.equal(state.question.title, "2 terminals are still running.");
  state.question.onConfirm();
  assert.deepEqual(state.panes, []);
  assert.deepEqual(state.runs, {});
  assert.equal(state.focused, null);
});

test("× on one pane still asks only about a busy terminal", () => {
  const all = [pane("codex", "terminal", { agent: "codex" }), pane("build", "terminal")];
  const { state, close } = deck(all, { runs: { codex: { state: "running" }, build: { state: "running" } }, status: { build: "working" } });
  close("codex");
  assert.deepEqual(state.panes.map((p) => p.id), ["build"]);
  assert.equal(state.question, null);
  close("build");
  assert.deepEqual(state.panes.map((p) => p.id), ["build"]);
  assert.equal(state.question.title, "build is still working.");
  state.question.onConfirm();
  assert.deepEqual(state.panes, []);
});

test("the title bar has a named Close all button that is off when no panes are showing", () => {
  const button = app.match(/<button className="icon" onClick=\{closeAllPanes\}[\s\S]*?<\/button>/)?.[0] ?? "";
  assert.match(button, /aria-label="Close all panes"/);
  assert.match(button, /disabled=\{!deckShown \|\| visiblePanes\.length === 0\}/);
  assert.match(button, /threads stay in the list/);
});
