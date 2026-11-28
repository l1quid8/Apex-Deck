// tests/design-tab.test.mjs
// The Design tab is one tab that switches design, never a second canvas. These
// tests hold the opening rules: one shared tab, a path that survives a reload,
// and a design artifact that routes to it instead of to the source viewer.
import test from 'node:test';
import assert from 'node:assert/strict';
import * as model from '../src/rightPanelModel.ts';
import { EMPTY_ARTIFACTS, KIND_LABEL, kindForPath, opensItself, upsertFromFile } from '../src/artifacts.ts';
import { dockPoppedDesign } from '../src/popoutModel.ts';

const { designName, designWhere } = model;

const at = (n) => n;

test('opening a design adds one tab and opens the panel', () => {
  const next = model.openDesignTab(model.defaultPanel(), "design/home/canvas.json", at(1));
  assert.equal(next.open, true);
  assert.equal(next.tabs.filter((t) => t.kind === "design").length, 1);
  assert.equal(next.tabs.find((t) => t.kind === "design").designPath, "design/home/canvas.json");
  assert.equal(next.active, "design");
});

test('opening a second design switches the same tab instead of adding one', () => {
  const first = model.openDesignTab(model.defaultPanel(), "design/home/canvas.json", at(1));
  const second = model.openDesignTab(first, "design/pricing/canvas.json", at(2));
  const designs = second.tabs.filter((t) => t.kind === "design");
  assert.equal(designs.length, 1);
  assert.equal(designs[0].designPath, "design/pricing/canvas.json");
  assert.equal(second.active, "design");
  // Nothing else moved: the fixed tabs are still first and second.
  assert.deepEqual(second.tabs.slice(0, 2).map((t) => t.kind), ["dashboard", "tasks"]);
});

test('opening a design leaves the other tabs and their state alone', () => {
  const before = model.openTab(model.defaultPanel(), "browser", at(1), "http://localhost:3000");
  const after = model.openDesignTab(before, "design/home/canvas.json", at(2));
  const browser = after.tabs.find((t) => t.kind === "browser");
  assert.equal(browser.url, "http://localhost:3000");
  assert.equal(after.tabs.length, before.tabs.length + 1);
});

test('the tool menu adds a Design tab with no design yet, and it shows an empty state', () => {
  const next = model.openTab(model.defaultPanel(), "design", at(1));
  const tab = next.tabs.find((t) => t.kind === "design");
  assert.equal(tab.designPath, undefined);
  assert.equal(next.active, "design");
});

test('a saved design tab keeps its path across a reload', () => {
  const saved = model.openDesignTab(model.defaultPanel(), "design/home/canvas.json", at(1));
  const loaded = model.parsePanel(JSON.stringify(saved));
  assert.equal(loaded.tabs.find((t) => t.kind === "design").designPath, "design/home/canvas.json");
});

test('a damaged save cannot invent a design path', () => {
  const state = model.openDesignTab(model.defaultPanel(), "design/home/canvas.json", at(1));
  const broken = { ...state, tabs: state.tabs.map((t) => (t.kind === "design" ? { ...t, designPath: 42 } : t)) };
  const loaded = model.parsePanel(JSON.stringify(broken));
  const tab = loaded.tabs.find((t) => t.kind === "design");
  assert.equal(tab.designPath, undefined);
  assert.equal(tab.kind, "design");
});

test('closing the Design tab leaves the fixed tabs and does not strand the active tab', () => {
  const open = model.openDesignTab(model.defaultPanel(), "design/home/canvas.json", at(1));
  const closed = model.closeTab(open, "design");
  assert.equal(closed.tabs.some((t) => t.kind === "design"), false);
  assert.notEqual(closed.active, "design");
  assert.ok(closed.tabs.some((t) => t.id === closed.active));
});

test('canvas.json is a design artifact; a second write is a new version, not a second design', () => {
  assert.equal(kindForPath("design/home/canvas.json"), "design");
  assert.equal(kindForPath("design/home/Login.dc.html"), null);
  assert.equal(kindForPath("notes/readme.md"), "markdown");
  assert.equal(KIND_LABEL.design, "Design");
  const version = (source, n) => ({ source, by: "b1", seq: n, at: n });
  const first = upsertFromFile(EMPTY_ARTIFACTS, "design/home/canvas.json", version('{"pages":[]}', 1), "a1");
  assert.equal(first.artifact.kind, "design");
  assert.equal(first.file.artifacts.length, 1);
  const second = upsertFromFile(first.file, "design/home/canvas.json", version('{"pages":[1]}', 2), "a2");
  assert.equal(second.file.artifacts.length, 1);
  assert.equal(second.file.artifacts[0].versions.length, 2);
});

test('a design shows its folder name, not the canvas file', () => {
  assert.equal(designName("design/home/canvas.json"), "home");
  assert.equal(designName("design/home"), "home");
  assert.equal(designName("canvas.json"), "Design");
  assert.equal(designWhere("design/home/canvas.json"), "design");
  assert.equal(designWhere("canvas.json"), "");
});

test('a Windows path is the same design as a POSIX one', () => {
  assert.equal(kindForPath("C:\\work\\Home\\canvas.json"), "design");
  assert.equal(kindForPath("C:\\work\\Home\\Login.dc.html"), null);
  assert.equal(kindForPath("C:\\work\\notes\\readme.md"), "markdown");
  assert.equal(designName("C:\\work\\Home\\canvas.json"), "Home");
  assert.equal(designWhere("C:\\work\\Home\\canvas.json"), "C:\\work");
});

test('writing a design opens it only when that takes nothing away', () => {
  const quiet = { wasOpen: false, autoOpen: true, dismissed: false, typing: false, roomy: true };
  assert.equal(opensItself(quiet), true);
  assert.equal(opensItself({ ...quiet, wasOpen: true, typing: true, roomy: false, autoOpen: false }), true);
  assert.equal(opensItself({ ...quiet, typing: true }), false);
  assert.equal(opensItself({ ...quiet, roomy: false }), false);
  assert.equal(opensItself({ ...quiet, dismissed: true }), false);
  assert.equal(opensItself({ ...quiet, autoOpen: false }), false);
});

test('two designs are told apart by their folder, not by the word Design', () => {
  const version = (seq) => ({ source: '{"pages":[]}', by: 'b1', seq, at: seq });
  const home = upsertFromFile(EMPTY_ARTIFACTS, "design/Home/canvas.json", version(1), "a1");
  const both = upsertFromFile(home.file, "design/Phone/canvas.json", version(2), "a2");
  assert.deepEqual(both.file.artifacts.map((a) => a.title), ["Home", "Phone"]);
  assert.notEqual(KIND_LABEL.design, both.file.artifacts[0].title, 'the generic label is not a name');
});

test('a design keeps its name on Windows paths and through a new version', () => {
  const version = (seq) => ({ source: '{"pages":[]}', by: 'b1', seq, at: seq });
  const made = upsertFromFile(EMPTY_ARTIFACTS, "C:\\work\\Checkout\\canvas.json", version(1), "a1");
  assert.equal(made.file.artifacts[0].title, "Checkout");
  const again = upsertFromFile(made.file, "C:\\work\\Checkout\\canvas.json", version(2), "a2");
  assert.equal(again.file.artifacts.length, 1, 'a second write is a version, not a second design');
  assert.equal(again.file.artifacts[0].title, "Checkout");
});

test("opening a design docks its popped-out window instead of stacking a second canvas", () => {
  const home = { id: "design", kind: "design", usedAt: 0, designPath: "design/Home/canvas.json" };
  const popped = [{ token: "tok", id: "design", tab: home, spot: { index: 1, active: "artifacts" } }];
  const panel = model.openTab(model.defaultPanel(), "artifacts", 1);
  const next = dockPoppedDesign(panel, popped, "design/Phone/canvas.json", 2);
  // The window to close is reported, and it leaves the popped list.
  assert.equal(next.closeToken, "tok");
  assert.deepEqual(next.popped, []);
  // Exactly one Design tab comes back, and it is showing Phone.
  const designs = next.panel.tabs.filter((t) => t.kind === "design");
  assert.equal(designs.length, 1);
  assert.equal(designs[0].designPath, "design/Phone/canvas.json");
  // The tab is back on screen, not merely restored.
  assert.equal(next.panel.active, "design");
});

test("opening a design with nothing popped out leaves the pop-out list alone", () => {
  const panel = model.openTab(model.defaultPanel(), "artifacts", 1);
  const next = dockPoppedDesign(panel, [], "design/Phone/canvas.json", 2);
  assert.equal(next.closeToken, null);
  assert.deepEqual(next.popped, []);
  assert.equal(next.panel.tabs.filter((t) => t.kind === "design")[0]?.designPath, "design/Phone/canvas.json");
});

test("a popped-out tab that is not the design is left detached", () => {
  const browser = { token: "tok-b", id: "browser", tab: { id: "browser-1", kind: "browser", usedAt: 0, url: "https://example.com" }, spot: { index: 1, active: "artifacts" } };
  const next = dockPoppedDesign(model.openTab(model.defaultPanel(), "artifacts", 1), [browser], "design/Phone/canvas.json", 2);
  assert.equal(next.closeToken, null);
  assert.deepEqual(next.popped, [browser]);
});
