import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ALREADY_PAIRING, createPairingGate, holdCamera, listenerFailure, openIncomingLinks, reserveLocal, routePairingLink, shouldAutoScan, takeScan } from "../src/phone/incomingLinks.ts";
import { RELAY } from "../src/phone/pairing.ts";

const HOST = "ab".repeat(32);
const now = 1_800_000_000;

function link(fields = {}) {
  const wire = { v: 1, host: HOST, name: "Tyler's Mac Studio", relay: RELAY, addrs: ["192.168.1.20:41641"], inv: "BwcHBwcHBwcHBwcHBwcHBw", secret: "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk", exp: now + 300, ...fields };
  return `apexdeck://pair?p=${Buffer.from(JSON.stringify(wire)).toString("base64url")}`;
}

const OTHER = link({ host: "cd".repeat(32), name: "Other Mac" });
const flush = () => new Promise((resolve) => setImmediate(resolve));

function fakeApp() {
  let listener = null;
  let launch = Promise.resolve(undefined);
  const calls = [];
  const app = {
    calls,
    listener: () => listener,
    holdLaunch() {
      let resolve;
      launch = new Promise((r) => { resolve = r; });
      return resolve;
    },
    setLaunch(value) { launch = Promise.resolve(value); },
    emit(url) { listener?.({ url }); },
    addListener(event, cb) {
      calls.push(["listen", event]);
      listener = cb;
      return Promise.resolve({ async remove() { if (listener === cb) listener = null; } });
    },
    getLaunchUrl() {
      calls.push("launch");
      return launch;
    },
  };
  return app;
}

function session(app, deliver) {
  const refused = [];
  const invalid = [];
  const started = [];
  const opened = openIncomingLinks(app, async (url) => {
    started.push(url);
    return deliver(url);
  }, {
    refuse: (message) => refused.push(message),
    invalid: (message) => invalid.push(message),
  });
  return { ...opened, refused, invalid, started };
}

test("the warm listener is registered before getLaunchUrl is awaited", () => {
  const app = fakeApp();
  app.holdLaunch();
  openIncomingLinks(app, async () => "cancelled", { refuse() {}, invalid() {} });
  assert.deepEqual(app.calls, [["listen", "appUrlOpen"], "launch"]);
});

test("a cold-start link keeps the scanner closed and starts pairing", async () => {
  const app = fakeApp();
  const url = link();
  app.setLaunch({ url });
  const run = session(app, async () => "paired");
  const launch = await run.launch;
  await flush();
  assert.equal(launch, url);
  assert.equal(shouldAutoScan(launch, 0, true), false);
  assert.deepEqual(run.started, [url]);
});

test("with no launch link the camera still opens when nothing is paired", async () => {
  const app = fakeApp();
  const run = session(app, async () => "cancelled");
  assert.equal(await run.launch, null);
  assert.equal(shouldAutoScan(null, 0, true), true);
  assert.equal(shouldAutoScan(null, 2, true), false);
  assert.equal(shouldAutoScan(null, 0, false), false);
});

test("a warm link from Threads or Settings opens Add a machine without overriding identity", async () => {
  for (const from of ["threads", "settings"]) {
    const app = fakeApp();
    let screen = { tab: from, kind: "server", adding: false };
    openIncomingLinks(app, async (url) => {
      assert.equal(url, link());
      screen = { ...screen, ...routePairingLink() };
      return "cancelled";
    }, { refuse() {}, invalid() {} });
    app.emit(link());
    await flush();
    assert.deepEqual(screen, { tab: "machines", kind: "server", adding: true });
  }
});

test("the same cold-start link from both sources pairs once", async () => {
  const app = fakeApp();
  const url = link();
  const release = app.holdLaunch();
  const run = session(app, async () => "paired");
  app.emit(url);
  release({ url });
  await run.launch;
  await flush();
  assert.deepEqual(run.started, [url]);
  assert.deepEqual(run.refused, []);
});

test("a link delivered during startup, before getLaunchUrl resolves, is handled", async () => {
  const app = fakeApp();
  const url = link();
  const release = app.holdLaunch();
  let finish;
  const run = session(app, () => new Promise((resolve) => { finish = resolve; }));
  assert.deepEqual(app.calls, [["listen", "appUrlOpen"], "launch"]);
  app.emit(url);
  await flush();
  assert.deepEqual(run.started, [url]);
  release({ url });
  assert.equal(await run.launch, url);
  await flush();
  assert.deepEqual(run.started, [url]);
  assert.equal(shouldAutoScan(url, 0, true), false);
  finish("cancelled");
});

test("cancel, then the same link, starts a new attempt", async () => {
  const app = fakeApp();
  const url = link();
  const run = session(app, async () => "cancelled");
  app.emit(url);
  await flush();
  app.emit(url);
  await flush();
  assert.deepEqual(run.started, [url, url]);
});

test("a temporary connection failure, then the same link, works", async () => {
  const app = fakeApp();
  const url = link();
  const run = session(app, async () => "failed");
  app.emit(url);
  await flush();
  app.emit(url);
  await flush();
  assert.deepEqual(run.started, [url, url]);
  assert.deepEqual(run.refused, []);
});

test("a second link while pairing is refused", async () => {
  const app = fakeApp();
  const url = link();
  let release;
  const run = session(app, () => new Promise((resolve) => { release = resolve; }));
  app.emit(url);
  app.emit(OTHER);
  assert.deepEqual(run.started, [url]);
  assert.deepEqual(run.refused, [ALREADY_PAIRING]);
  release("cancelled");
  await flush();
  app.emit(OTHER);
  await flush();
  assert.deepEqual(run.started, [url, OTHER]);
});

test("a link that paired is ignored for the rest of the session", async () => {
  const app = fakeApp();
  const url = link();
  const run = session(app, async () => "paired");
  app.emit(url);
  await flush();
  app.emit(url);
  await flush();
  assert.deepEqual(run.started, [url]);
  assert.deepEqual(run.refused, []);
});

test("a malformed link uses the existing not-ours words and does not start pairing", async () => {
  const app = fakeApp();
  const run = session(app, async () => "paired");
  app.emit("https://example.com");
  await flush();
  assert.deepEqual(run.invalid, ["This code isn't from Apex Deck."]);
  assert.deepEqual(run.started, []);
  app.emit(link());
  await flush();
  assert.deepEqual(run.started, [link()]);
});

test("camera and links share one gate, in both directions", async () => {
  const app = fakeApp();
  const refused = [];
  const gate = createPairingGate((message) => refused.push(message));
  const started = [];
  let release;
  const opened = openIncomingLinks(app, (url) => {
    started.push(url);
    return new Promise((resolve) => { release = resolve; });
  }, { refuse() { refused.push("from hooks"); }, invalid() {}, broken() {} }, gate);
  const scanned = link();
  assert.equal(reserveLocal(gate, scanned), true);
  app.emit(OTHER);
  await flush();
  assert.deepEqual(started, [], "a link during a camera attempt does not start");
  assert.deepEqual(refused, [ALREADY_PAIRING]);
  gate.release(scanned, "cancelled");
  app.emit(OTHER);
  await flush();
  assert.deepEqual(started, [OTHER]);
  const pasted = link({ name: "Pasted Mac" });
  assert.equal(reserveLocal(gate, pasted), false, "paste during a link attempt does not take the slot");
  assert.deepEqual(refused, [ALREADY_PAIRING, ALREADY_PAIRING]);
  assert.deepEqual(started, [OTHER]);
  release("cancelled");
  await flush();
  assert.equal(reserveLocal(gate, pasted), true);
  opened.close();
});

test("an incoming link while the camera scan is unresolved is refused, and the scan carries on", async () => {
  const app = fakeApp();
  const refused = [];
  const gate = createPairingGate((message) => refused.push(message));
  const started = [];
  const opened = openIncomingLinks(app, async (url) => {
    started.push(url);
    return "cancelled";
  }, { refuse() {}, invalid() {}, broken() {} }, gate);
  assert.equal(holdCamera(gate), true);
  const scanned = link({ name: "Scanned Mac" });
  app.emit(OTHER);
  await flush();
  assert.deepEqual(started, [], "the link does not start while the camera is open");
  assert.deepEqual(refused, [ALREADY_PAIRING]);
  assert.equal(takeScan(gate, scanned), true, "the scan result keeps the slot");
  app.emit(OTHER);
  await flush();
  assert.deepEqual(started, []);
  gate.release(scanned, "cancelled");
  app.emit(OTHER);
  await flush();
  assert.deepEqual(started, [OTHER], "a cancelled scan lets the next link through");
  opened.close();
});

test("a listener that fails to register is reported, and the launch link is still read", async () => {
  const refused = [];
  const broken = [];
  const hooks = { refuse() {}, invalid() {}, broken(message) { broken.push(message); } };
  const sync = fakeApp();
  sync.addListener = () => { throw new Error("no bridge"); };
  openIncomingLinks(sync, async () => "cancelled", hooks);
  assert.deepEqual(sync.calls, ["launch"]);
  assert.deepEqual(broken, [listenerFailure(new Error("no bridge"))]);

  const asyncApp = fakeApp();
  asyncApp.addListener = () => Promise.reject(new Error("bridge missing"));
  openIncomingLinks(asyncApp, async () => "cancelled", {
    refuse(message) { refused.push(message); },
    invalid() {},
    broken(message) { broken.push(message); },
  });
  await flush();
  assert.deepEqual(broken, [
    "Pairing links aren't being received: no bridge",
    "Pairing links aren't being received: bridge missing",
  ]);
  assert.deepEqual(refused, []);
});

test("an expired link uses the existing expired words", async () => {
  const app = fakeApp();
  const run = session(app, async () => "paired");
  app.emit(link({ exp: Math.floor(Date.now() / 1000) - 600 }));
  await flush();
  assert.deepEqual(run.invalid, ["This code has expired. Press Pair phone on the machine for a new one."]);
  assert.deepEqual(run.started, []);
});

test("an apexdeck-nightly:// cold-start and warm link starts pairing cleanly", async () => {
  const app = fakeApp();
  const nightlyUrl = link().replace(/^apexdeck:\/\//, "apexdeck-nightly://");
  app.setLaunch({ url: nightlyUrl });
  const run = session(app, async () => "paired");
  const launch = await run.launch;
  await flush();
  assert.equal(launch, nightlyUrl);
  assert.deepEqual(run.started, [nightlyUrl]);
  assert.deepEqual(run.invalid, []);
});

test("Alfred launcher links open only local review or chat, deduplicate cold launch and allow another tap", async () => {
  const app = fakeApp();
  const launch = app.holdLaunch();
  const seen = [];
  const rejected = [];
  const opened = openIncomingLinks(app, () => assert.fail("unexpected pairing"), {
    refuse: assert.fail, invalid: message => rejected.push(message), onAlfred: route => seen.push(route),
  });
  const url = "apexdeck-dev://alfred/actions";
  app.emit(url);
  launch({ url });
  assert.equal(await opened.launch, url);
  assert.equal(shouldAutoScan(url, 0, true), false);
  assert.deepEqual(seen, ["actions"]);
  app.emit(url);
  app.emit("apexdeck-nightly://alfred");
  app.emit("apexdeck://alfred");
  for (const invalid of ["apexdeck://alfred/actions?title=external", "apexdeck://alfred/save", "other://alfred/actions", "apexdeck://user@alfred"]) app.emit(invalid);
  assert.deepEqual(seen, ["actions", "actions", "alfred", "alfred"]);
  assert.equal(rejected.length, 4);
  opened.close();
  app.emit(url);
  assert.equal(seen.length, 4);
});

test("a covered Alfred launch leaves the review alone and closing it shows feedback without navigating", () => {
  const source = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
  const effect = source.match(/useEffect\(\(\) => \{\s+if \(!phoneLaunch\) return;[\s\S]*?\}, \[phoneLaunch,[^\]]+\]\);/);
  assert.ok(effect);
  const run = new Function("useEffect", "phoneLaunch", "setPhoneLaunch", "covered", "alfredEditor", "replyingToWorker",
    "phoneActionsOpen", "openAlfred", "setPhoneActionsOpen", "notice", "setNotice", effect[0]);
  for (const route of ["alfred", "actions"]) {
    const events = [];
    let pending = route;
    const render = (covered = false, editor = null, notice = "", reviewing = false, worker = false) => run(fn => fn(), pending,
      value => pending = value, covered, editor, worker, reviewing, () => events.push("open"), () => events.push("actions"),
      notice, text => events.push(text));
    render(route === "alfred", route === "actions" ? {} : null);
    render(true);
    render(false, null, "Check the saved event before retrying.");
    assert.deepEqual(events, []);
    render();
    render();
    assert.equal(events.length, 1);
    assert.match(events[0], /again/);
    assert.equal(pending, null);
    pending = route;
    render(false, null, "", false, true);
    assert.equal(pending, "blocked");
    pending = "actions";
    render(true, null, "", true);
    render();
    assert.equal(events.length, 1);
    pending = route;
    render();
    assert.deepEqual(events.slice(1), route === "actions" ? ["open", "actions"] : ["open"]);
  }
});

test("an unsupported Alfred shortcut explains the iPhone requirement without opening pairing or the scanner", async () => {
  const app = fakeApp();
  const launch = app.holdLaunch();
  const refused = [], invalid = [];
  const opened = openIncomingLinks(app, () => assert.fail("unexpected pairing"), {
    refuse: message => refused.push(message), invalid: message => invalid.push(message),
  });
  const url = "apexdeck://alfred/actions";
  app.emit(url);
  launch({ url });
  assert.equal(await opened.launch, url);
  assert.equal(shouldAutoScan(url, 0, true), false);
  assert.equal(refused.length, 1);
  assert.match(refused[0], /iPhone/);
  app.emit("apexdeck-nightly://alfred");
  assert.equal(refused.length, 2);
  assert.deepEqual(invalid, []);
  app.emit(url + "?title=external");
  assert.equal(invalid.length, 1);
  opened.close();
});
