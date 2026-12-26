import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { closeAllPlan, closeNeedsConfirm, closeQuestion, reconnectedCloseQuestion, stayedOpen, unreachableCloseQuestion } from "../src/closing.ts";
import { detailsOverlay } from "../src/detailsLayout.ts";
import { sideTerminalProject } from "../src/rightPanelModel.ts";
import { STOPPED, exited, isRunning, started } from "../src/terminalRun.ts";

const app = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8").replace(/\r\n/g, "\n");

const now = (id, kind, extra = {}) => ({ id, kind, title: id, workspace: "Deck", running: kind === "terminal", reachable: true, ...extra });

test("threads and previews close at once", () => {
  const plan = closeAllPlan([now("a", "chat"), now("p", "preview")]);
  assert.deepEqual(plan, { now: ["a", "p"], ask: [], stay: [], question: null });
});

test("every terminal with a live program is asked about, and named without a state that changes from second to second", () => {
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

const slice = (first, last) => {
  const from = app.indexOf(first), to = app.indexOf(last, from);
  assert.ok(from >= 0 && to > from, `found ${first}`);
  return app.slice(from, to);
};
const source = stripTypeScriptTypes([
  slice("  const takeOff = (id: string) => {", "  /** Highlighted text waiting for a sub-thread's message box."),
  slice("  const [closingAll, setClosingAll] = useState", "  // End of Close all."),
].join("\n"));

/**
 * App's own closing code, over a deck held in plain variables. `render` reads the deck
 * again, as App does after a change, and `ask` is the question on screen, if any.
 * `confirm` and `cancel` answer it as ConfirmDialog does.
 */
function deck(panes, { visible = panes, runs = {}, status = {}, focused = null, maximized = null } = {}) {
  const state = { panes, runs, focused, maximized, question: null, closedTasks: [], outside: new Set(), offline: new Set(), toasts: [], dialogs: [], left: [] };
  const set = (key) => (value) => { state[key] = typeof value === "function" ? value(state[key]) : value; };
  const cells = [];
  const render = () => {
    let hook = 0;
    const effects = [];
    const cell = (value) => (cells[hook++] ??= { current: value });
    const open = (pane) => !state.outside.has(pane.id) && (pane.assistantTaskId || state.panes.some((p) => p.id === pane.id && !p.closed));
    const scope = {
      closeAllPlan, closeNeedsConfirm, closeQuestion, reconnectedCloseQuestion, stayedOpen, unreachableCloseQuestion, isRunning,
      panes: state.panes, viewPanes: visible, visiblePanes: visible.filter(open).map((pane) => state.panes.find((p) => p.id === pane.id) ?? pane), runs: state.runs,
      maximized: state.maximized, focusedPane: state.focused, workspaces: [{ id: "w", name: "Deck" }], statusOf: (pane) => status[pane.id] ?? "idle",
      useRef: cell, useMemo: (make) => make(), useEffect: (run) => effects.push(run),
      useState: (value) => { const held = cell(value); return [held.current, (next) => { held.current = next; }]; },
      lastOutput: { current: new Map() }, runStart: { current: new Map() }, forgetServer: () => {},
      setPanes: set("panes"), setRuns: set("runs"), setProgramTitles: () => {}, setPreviewStatus: () => {},
      setMaximized: set("maximized"), setFocusedPane: set("focused"), setQuestion: set("question"),
      hostOfPane: (pane) => ({ hostId: pane.hostId ?? "local" }), reachable: (hostId) => !state.offline.has(hostId), toast: (text) => state.toasts.push(text),
      document: { querySelectorAll: (selector) => { assert.equal(selector, '[aria-modal="true"]'); return state.dialogs; } },
      leaveRunning: (id) => state.left.push(id),
      setTaskPaneClosed: (id, closed) => state.closedTasks.push([id, closed]),
    };
    const now = new Function(...Object.keys(scope), `${source}\nreturn { closeAllPanes, closePane, closingQuestion, setClosingAll };`)(...Object.values(scope));
    for (const run of effects) run();
    return now;
  };
  const ask = () => state.question ?? render().closingQuestion;
  const answer = (go) => () => {
    const now = render(), question = state.question ?? now.closingQuestion;
    if (state.question) state.question = null; else now.setClosingAll(null);
    if (go) question.onConfirm();
  };
  return { state, ask, run: () => render().closeAllPanes(), close: (id) => render().closePane(id), confirm: answer(true), cancel: answer(false) };
}
const live = (run = STOPPED) => started(run, 1000);
const pane = (id, kind, extra = {}) => ({ id, kind, title: id, workspaceId: "w", ...extra });

test("on Threads every pane goes in one press; no thread is deleted or archived, and other decks are left alone", () => {
  const threads = [pane("a", "chat"), pane("b", "chat")];
  const elsewhere = pane("t", "terminal", { agent: "codex" });
  const task = pane("task", "chat", { assistantTaskId: "task" });
  const { state, ask, run } = deck([...threads, elsewhere], { visible: [...threads, task], status: { a: "working" }, focused: "a", maximized: "b" });
  run();
  assert.deepEqual(state.panes, [{ ...threads[0], closed: true }, { ...threads[1], closed: true }, elsewhere]);
  assert.deepEqual(state.closedTasks, [["task", true]]);
  assert.equal(ask(), null);
  assert.equal(state.focused, null);
  assert.equal(state.maximized, null);
});

test("on Code terminals with a live program stay until the one question is confirmed", () => {
  const all = [pane("ended", "terminal"), pane("codex", "terminal", { agent: "codex" }), pane("dev", "terminal"), pane("web", "preview")];
  const { state, ask, run, confirm, cancel } = deck(all, { runs: { ended: exited(live(), 1, 0, 2000), codex: live(), dev: live() }, status: { ended: "needs_input" }, focused: "codex" });
  run();
  assert.deepEqual(state.panes.map((p) => p.id), ["codex", "dev"]);
  assert.equal(state.focused, "codex");
  assert.equal(ask().title, "2 terminals are still running.");
  cancel();
  assert.equal(ask(), null);
  assert.equal(state.panes.length, 2);
  run();
  confirm();
  assert.deepEqual(state.panes, []);
  assert.deepEqual(state.runs, {});
  assert.equal(state.focused, null);
  assert.equal(ask(), null);
});

test("the question follows the deck: a terminal popped out, ended or started again since is left out and stays", () => {
  const all = ["popped", "again", "remounted", "ended", "dev"].map((id) => pane(id, "terminal"));
  const { state, ask, run, confirm } = deck(all, { runs: Object.fromEntries(all.map((p) => [p.id, live()])) });
  run();
  assert.equal(ask().title, "5 terminals are still running.");
  state.outside.add("popped");
  // Its project went away and came back: the pane mounted again and counts its starts from 1 again.
  const remounted = live();
  assert.deepEqual(remounted, state.runs.remounted);
  const over = exited(state.runs.ended, 1, 0, 2000);
  state.runs = { ...state.runs, again: live(exited(state.runs.again, 1, 0, 2000)), remounted, ended: over };
  state.panes = state.panes.map((p) => (p.id === "dev" ? { ...p, title: "Server" } : p));
  assert.equal(ask().title, "Server is still running.");
  confirm();
  assert.deepEqual(state.panes.map((p) => p.id), ["popped", "again", "remounted", "ended"]);
  assert.equal(state.runs.ended, over);
});

test("the question goes away once nothing it asked about is running", () => {
  const { state, ask, run } = deck([pane("dev", "terminal")], { runs: { dev: live() } });
  run();
  assert.equal(ask().title, "dev is still running.");
  state.runs = { dev: exited(state.runs.dev, 1, 0, 2000) };
  assert.equal(ask(), null);
  state.runs = { dev: live(state.runs.dev) };
  assert.equal(ask(), null, "and doesn't come back by itself");
  assert.equal(state.panes.length, 1);
});

test("terminals of a machine that isn't connected stay open, before the question and after it", () => {
  const all = [pane("far", "terminal", { hostId: "vps" }), pane("here", "terminal"), pane("lost", "terminal", { hostId: "pi" })];
  const { state, ask, run, confirm } = deck(all, { runs: { far: live(), here: live(), lost: live() } });
  state.offline.add("vps");
  run();
  assert.deepEqual(state.toasts, ["1 terminal stayed open because its machine isn't connected."]);
  assert.deepEqual(ask().rows, ["here · Deck", "lost · Deck"]);
  state.offline.add("pi");
  assert.deepEqual(ask().rows, ["here · Deck"]);
  confirm();
  assert.deepEqual(state.panes.map((p) => p.id), ["far", "lost"]);
  assert.equal(state.toasts.length, 2);
  assert.equal(stayedOpen(3), "3 terminals stayed open because their machines aren't connected.");
});

test("× never does something else to a program than its question said", () => {
  const far = () => deck([pane("far", "terminal", { hostId: "vps" })], { runs: { far: live() }, status: { far: "working" } });

  const left = far();
  left.state.offline.add("vps");
  left.close("far");
  assert.equal(left.ask().title, "far's machine isn't connected.");
  assert.match(left.ask().body, /leaves its program running/);
  left.confirm();
  assert.deepEqual(left.state.panes, []);
  assert.deepEqual(left.state.left, ["far"]);

  const back = far();
  back.state.offline.add("vps");
  back.close("far");
  back.state.offline.clear();
  back.confirm();
  assert.equal(back.state.panes.length, 1, "it said the program keeps running, so it asks again");
  assert.equal(back.ask().title, "far's machine is connected again.");
  back.confirm();
  assert.deepEqual(back.state.panes, []);
  assert.deepEqual(back.state.left, []);

  const dropped = far();
  dropped.close("far");
  assert.equal(dropped.ask().title, "far is still working.");
  dropped.state.offline.add("vps");
  dropped.confirm();
  assert.equal(dropped.state.panes.length, 1);
  assert.equal(dropped.ask().title, "far's machine isn't connected.");
  dropped.confirm();
  assert.deepEqual(dropped.state.panes, []);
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
  const { state, ask, close, confirm } = deck(all, { runs: { codex: live(), build: live() }, status: { build: "working" } });
  close("codex");
  assert.deepEqual(state.panes.map((p) => p.id), ["build"]);
  assert.equal(ask(), null);
  close("build");
  assert.deepEqual(state.panes.map((p) => p.id), ["build"]);
  assert.equal(ask().title, "build is still working.");
  confirm();
  assert.deepEqual(state.panes, []);
});

test("the title bar button works only while the deck's panes are on screen", () => {
  const button = app.match(/<button className="icon" onClick=\{closeAllPanes\}[\s\S]*?<\/button>/)?.[0] ?? "";
  assert.match(button, /aria-label="Close all panes"/);
  assert.match(button, /disabled=\{!deckShown \|\| visiblePanes\.length === 0\}/);
  assert.match(button, /threads stay in the list, previews don't/);
  const rule = app.match(/const deckShown = ([^;]+);/)[1];
  const shown = (over = {}) => {
    const scope = { mainView: { kind: "workspace" }, creatingAssistant: false, chatShown: false, picking: false, settingsOpen: null, detailsOpen: false, panel: { full: false }, overlayDetails: false, fullPreview: null, ...over };
    return new Function(...Object.keys(scope), `return ${rule};`)(...Object.values(scope));
  };
  assert.equal(shown(), true);
  assert.equal(shown({ detailsOpen: true }), true, "a docked side panel leaves the panes in view");
  assert.equal(shown({ overlayDetails: true, panel: { full: true } }), true, "a closed side panel covers nothing");
  for (const over of [{ mainView: { kind: "assistant" } }, { creatingAssistant: true }, { chatShown: true }, { picking: true }, { settingsOpen: "general" }, { detailsOpen: true, panel: { full: true } }, { detailsOpen: true, overlayDetails: detailsOverlay(600, 640) }, { fullPreview: "p" }]) {
    assert.equal(shown(over), false, JSON.stringify(over));
  }
});

test("the side terminal stays in its project when closing panes leaves none in use", () => {
  const listed = () => true;
  let side = sideTerminalProject(null, "a", "a", listed);
  side = sideTerminalProject(side, "a", "b", listed);
  assert.equal(side.project, "a", "picking a project in the sidebar doesn't move it from the pane in use");
  side = sideTerminalProject(side, null, "b", listed);
  assert.equal(side.project, "a", "and closing that pane doesn't either");
  assert.equal(sideTerminalProject(side, null, "c", listed).project, "c", "picking another project does");
  assert.equal(sideTerminalProject(side, null, "b", () => false).project, "b", "and so does removing the one it was in");
  assert.equal(sideTerminalProject(null, null, "b", listed).project, "b");
});
