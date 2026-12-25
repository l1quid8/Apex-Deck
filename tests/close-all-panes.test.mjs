import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { closeAllPlan, closeNeedsConfirm, closeQuestion, stayedOpen, unreachableCloseQuestion } from "../src/closing.ts";
import { detailsOverlay } from "../src/detailsLayout.ts";
import { STOPPED, exited, isRunning, started } from "../src/terminalRun.ts";

const app = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8").replace(/\r\n/g, "\n");

const now = (id, kind, extra = {}) => ({ id, kind, title: id, workspace: "Deck", running: kind === "terminal", reachable: true, ...extra });

test("threads and previews close at once", () => {
  const plan = closeAllPlan([now("a", "chat"), now("p", "preview")]);
  assert.deepEqual(plan, { now: ["a", "p"], ask: [], stay: [], question: null });
});

test("every terminal with a live program is asked about, and named without a state that can go out of date", () => {
  const names = ["dev", "build", "vim", "Codex", "Claude", "logs", "db", "shell"];
  const plan = closeAllPlan([now("stopped", "terminal", { running: false }), ...names.map((id) => now(id, "terminal"))]);
  assert.deepEqual(plan.now, ["stopped"]);
  assert.deepEqual(plan.ask, names);
  assert.equal(plan.question.title, "8 terminals are still running.");
  assert.deepEqual(plan.question.rows, names.map((id) => `${id} · Deck`));
  assert.equal(plan.question.action, "End and close");
  assert.equal(plan.question.cancel, "Keep open");
  assert.equal(closeAllPlan([now("Codex", "terminal")]).question.title, "Codex is still running.");
});

test("a running terminal whose machine isn't connected stays, and one that has ended closes", () => {
  const plan = closeAllPlan([now("far", "terminal", { reachable: false }), now("over", "terminal", { reachable: false, running: false }), now("a", "chat", { reachable: false })]);
  assert.deepEqual(plan, { now: ["over", "a"], ask: [], stay: ["far"], question: null });
});

const from = app.indexOf("  const takeOff = (id: string) => {");
const to = app.indexOf("  /** Highlighted text waiting for a sub-thread's message box.", from);
assert.ok(from >= 0 && to > from, "found the closing functions");
const source = stripTypeScriptTypes(app.slice(from, to));

/** App's own takeOff, endPane, closePane and closeAllPanes. `render` reads the deck again, as App does after a change. */
function deck(panes, { visible = panes, runs = {}, status = {}, focused = null, maximized = null } = {}) {
  const state = { panes, runs, focused, maximized, question: null, closedTasks: [], outside: new Set(), offline: new Set(), toasts: [], dialogs: [] };
  const set = (key) => (value) => { state[key] = typeof value === "function" ? value(state[key]) : value; };
  const refs = [];
  const render = () => {
    let hook = 0;
    const open = (pane) => !state.outside.has(pane.id) && (pane.assistantTaskId || state.panes.some((p) => p.id === pane.id && !p.closed));
    const scope = {
      closeAllPlan, closeNeedsConfirm, closeQuestion, stayedOpen, unreachableCloseQuestion, isRunning, panes: state.panes, viewPanes: visible, visiblePanes: visible.filter(open), runs: state.runs,
      maximized: state.maximized, focusedPane: state.focused, workspaces: [{ id: "w", name: "Deck" }], statusOf: (pane) => status[pane.id] ?? "idle",
      useRef: (value) => (refs[hook++] ??= { current: value }),
      lastOutput: { current: new Map() }, runStart: { current: new Map() }, forgetServer: () => {},
      setPanes: set("panes"), setRuns: set("runs"), setProgramTitles: () => {}, setPreviewStatus: () => {},
      setMaximized: set("maximized"), setFocusedPane: set("focused"), setQuestion: set("question"),
      hostOfPane: (pane) => ({ hostId: pane.hostId ?? "local" }), reachable: (hostId) => !state.offline.has(hostId), toast: (text) => state.toasts.push(text),
      document: { querySelectorAll: (selector) => { assert.equal(selector, '[aria-modal="true"]'); return state.dialogs; } },
      setTaskPaneClosed: (id, closed) => state.closedTasks.push([id, closed]),
    };
    return new Function(...Object.keys(scope), `${source}\nreturn { run: closeAllPanes, close: closePane };`)(...Object.values(scope));
  };
  return { state, render, ...render() };
}
const live = (run = STOPPED) => started(run, 1000);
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
  const { state, run, render } = deck(all, { runs: { ended: exited(live(), 1, 0, 2000), codex: live(), dev: live() }, status: { ended: "needs_input" }, focused: "codex" });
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
  const all = ["popped", "again", "remounted", "ended", "dev"].map((id) => pane(id, "terminal"));
  const { state, run, render } = deck(all, { runs: Object.fromEntries(all.map((p) => [p.id, live()])) });
  run();
  assert.equal(state.panes.length, 5);
  state.outside.add("popped");
  // Its project went away and came back: the pane mounted again and counts its starts from 1 again.
  const remounted = live();
  assert.deepEqual(remounted, state.runs.remounted);
  state.runs = { ...state.runs, again: live(exited(state.runs.again, 1, 0, 2000)), remounted, ended: exited(state.runs.ended, 1, 0, 2000) };
  render();
  state.question.onConfirm();
  assert.deepEqual(state.panes.map((p) => p.id), ["popped", "again", "remounted"]);
  assert.deepEqual(Object.keys(state.runs), ["popped", "again", "remounted"]);
});

test("terminals of a machine that isn't connected stay open, before the question and after it", () => {
  const all = [pane("far", "terminal", { hostId: "vps" }), pane("here", "terminal"), pane("lost", "terminal", { hostId: "pi" })];
  const { state, render } = deck(all, { runs: { far: live(), here: live(), lost: live() } });
  state.offline.add("vps");
  render().run();
  assert.deepEqual(state.toasts, ["1 terminal stayed open because its machine isn't connected."]);
  assert.deepEqual(state.question.rows, ["here · Deck", "lost · Deck"]);
  state.offline.add("pi");
  render();
  state.question.onConfirm();
  assert.deepEqual(state.panes.map((p) => p.id), ["far", "lost"]);
  assert.equal(state.toasts.length, 2);
  assert.equal(stayedOpen(3), "3 terminals stayed open because their machines aren't connected.");
});

test("× says when a terminal's program would be left running on a machine that isn't connected", () => {
  const { state, render } = deck([pane("far", "terminal", { hostId: "vps" })], { runs: { far: live() } });
  state.offline.add("vps");
  render().close("far");
  assert.equal(state.panes.length, 1);
  assert.equal(state.question.title, "far's machine isn't connected.");
  assert.match(state.question.body, /leaves its program running/);
  state.question.onConfirm();
  assert.deepEqual(state.panes, []);
});

test("nothing closes while a dialog is open, wherever it was opened from", () => {
  const { state, run } = deck([pane("a", "chat")]);
  state.dialogs = [{ getClientRects: () => [] }, { getClientRects: () => [{}] }];
  run();
  assert.equal(state.panes[0].closed, undefined);
  state.dialogs = [{ getClientRects: () => [] }];
  run();
  assert.equal(state.panes[0].closed, true);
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
    const scope = { mainView: { kind: "workspace" }, creatingAssistant: false, chatShown: false, picking: false, settingsOpen: null, detailsOpen: false, panel: { full: false }, overlayDetails: false, ...over };
    return new Function(...Object.keys(scope), `return ${rule};`)(...Object.values(scope));
  };
  assert.equal(shown(), true);
  assert.equal(shown({ detailsOpen: true }), true, "a docked side panel leaves the panes in view");
  assert.equal(shown({ overlayDetails: true, panel: { full: true } }), true, "a closed side panel covers nothing");
  for (const over of [{ mainView: { kind: "assistant" } }, { creatingAssistant: true }, { chatShown: true }, { picking: true }, { settingsOpen: "general" }, { detailsOpen: true, panel: { full: true } }, { detailsOpen: true, overlayDetails: detailsOverlay(600, 640) }]) {
    assert.equal(shown(over), false, JSON.stringify(over));
  }
});
