import { test } from "node:test";
import assert from "node:assert/strict";
import { addMachine, editMachine, loadMachines, saveMachines, withHints } from "../src/phoneRules.ts";
import { isOfficialRelay, LEGACY_RELAY, normalizeRelayUrl, parsePairingLink, scansAtLaunch, startPairing, withPairedMachine, RELAY } from "../src/phone/pairing.ts";
import { EventRouter } from "../src/phone/remotePlugin.ts";

const HOST = "ab".repeat(32);
const now = 1_800_000_000;
const tick = () => new Promise((resolve) => setImmediate(resolve));

function link(fields = {}) {
  const wire = { v: 1, host: HOST, name: "Tyler's Mac Studio", relay: RELAY, addrs: ["192.168.1.20:41641"], inv: "BwcHBwcHBwcHBwcHBwcHBw", secret: "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk", exp: now + 300, ...fields };
  return `apexdeck://pair?p=${Buffer.from(JSON.stringify(wire)).toString("base64url")}`;
}

const direct = { id: "local", name: "My Mac", kind: "mac", url: "ws://192.168.1.20:7421", token: "abc123" };
const paired = { id: "h-1", name: "Apex-Terminal", kind: "server", transport: "iroh", hostEndpointId: HOST, addrs: ["203.0.113.7:41641"], pairedAt: 5 };

test("loadMachines reads an old WebSocket-only list unchanged", () => {
  const raw = JSON.stringify([direct, { id: "h-2", name: "VPS", kind: "server", url: "wss://vps.example.com", token: "t" }]);
  assert.deepEqual(loadMachines(raw), JSON.parse(raw));
});

test("loadMachines reads a mixed list and drops a broken paired entry", () => {
  const raw = JSON.stringify([direct, paired, { ...paired, id: "h-3", name: "Bad", hostEndpointId: "nope" }]);
  assert.deepEqual(loadMachines(raw), [direct, paired]);
  assert.deepEqual(loadMachines(saveMachines(loadMachines(raw))), [direct, paired]);
});

test("a paired machine edits its name and id but keeps how it's reached", () => {
  const list = editMachine([direct, paired], "h-1", { ...paired, name: "VPS", id: "h-9", hostEndpointId: "c".repeat(64) });
  assert.deepEqual(list[1], { ...paired, name: "VPS", id: "h-9" });
});

test("a paired Mac still has to use the id local", () => {
  assert.throws(() => addMachine([], { ...paired, kind: "mac", id: "h-1" }), /local/);
});

test("the camera and paste go through the same parser", () => {
  assert.equal(RELAY, "https://connect.apexdeck.ai/");
  assert.equal(LEGACY_RELAY, "https://apex-terminal.xyz/");
  const preview = parsePairingLink(`  ${link()}\n`, now);
  assert.deepEqual(preview, { name: "Tyler's Mac Studio", host: HOST, relay: RELAY, customRelay: false, addrs: ["192.168.1.20:41641"], exp: now + 300, os: "" });
});

test("the parser also accepts apexdeck-nightly:// pairing links and refuses unknown schemes", () => {
  const nightlyLink = link().replace(/^apexdeck:\/\//, "apexdeck-nightly://");
  const preview = parsePairingLink(`  ${nightlyLink}\n`, now);
  assert.deepEqual(preview, { name: "Tyler's Mac Studio", host: HOST, relay: RELAY, customRelay: false, addrs: ["192.168.1.20:41641"], exp: now + 300, os: "" });
  const otherScheme = link().replace(/^apexdeck:\/\//, "apexdeck-other://");
  assert.throws(() => parsePairingLink(otherScheme, now), { message: "This code isn't from Apex Deck." });
});

test("the parser accepts the legacy apex-terminal.xyz relay and requires opt-in for custom self-hosted relays", () => {
  assert.equal(isOfficialRelay(RELAY), true);
  assert.equal(isOfficialRelay(LEGACY_RELAY), true);
  assert.equal(isOfficialRelay("https://CONNECT.ApexDeck.AI:443"), true);
  assert.equal(isOfficialRelay("https://relay.selfhosted.example/"), false);

  const legacy = parsePairingLink(link({ relay: LEGACY_RELAY }), now);
  assert.equal(legacy.relay, LEGACY_RELAY);
  assert.equal(legacy.customRelay, false);

  const customLink = link({ relay: "https://Relay.SelfHosted.Example:8443" });
  assert.throws(() => parsePairingLink(customLink, now), { message: "This code isn't from Apex Deck." });
  const custom = parsePairingLink(customLink, now, { allowCustomRelay: true });
  assert.equal(custom.relay, "https://relay.selfhosted.example:8443/");
  assert.equal(custom.customRelay, true);

  for (const bad of [
    "http://relay.example.com/",
    "https://localhost/",
    "https://a.localhost/",
    "https://127.0.0.1/",
    "https://169.254.169.254/",
    "https://[::1]/",
    "https://[::ffff:127.0.0.1]/",
    "https://[fe80::1]/",
    "https://relay.example.com/path",
    "https://user@relay.example.com/",
    "https://relay.example.com/?q=1",
    "https://relay.example.com:0443/",
    "https://foobar/",
    "https://0177.0.0.1/",
  ]) {
    assert.equal(normalizeRelayUrl(bad), null, bad);
    assert.throws(() => parsePairingLink(link({ relay: bad }), now, { allowCustomRelay: true }), { message: "This code isn't from Apex Deck." }, bad);
  }
});

test("the dev pairing URL previews and delivers the original invitation to native pairing", () => {
  const original = link();
  const dev = original.replace("apexdeck:", "apexdeck-dev:");
  assert.deepEqual(parsePairingLink(dev, now), parsePairingLink(original, now));
  let received;
  startPairing({ pair(url) { received = url; return new Promise(() => {}); } }, dev, "iPhone", () => {});
  assert.equal(received, original);
});

test("a link naming another relay is refused", () => {
  assert.throws(() => parsePairingLink(link({ relay: "https://evil.example/" }), now), { message: "This code isn't from Apex Deck." });
});

test("things that aren't our links are refused the same way", () => {
  for (const text of ["https://example.com", "apexdeck://pair?p=!!!", link({ v: 2 }), link({ host: "XYZ" }), link({ addrs: "x" })]) {
    assert.throws(() => parsePairingLink(text, now), { message: "This code isn't from Apex Deck." }, text);
  }
});

test("an expired code says so", () => {
  assert.throws(() => parsePairingLink(link({ exp: now - 600 }), now), /expired/);
  // Within the two-minute skew it still reads.
  assert.ok(parsePairingLink(link({ exp: now - 60 }), now));
});

test("hello.addrs and hello.relay replace the saved hints", () => {
  assert.deepEqual(withHints(paired, ["myhome.ddns.net:41641"]).addrs, ["myhome.ddns.net:41641"]);
  assert.equal(withHints(paired, ["203.0.113.7:41641"]), paired, "unchanged list keeps the same object");
  assert.equal(withHints(paired, undefined), paired);
  assert.equal(withHints(paired, [1]), paired);
  const upgraded = withHints(paired, ["203.0.113.7:41641"], "https://CONNECT.ApexDeck.AI");
  assert.equal(upgraded.relay, RELAY);
  assert.equal(withHints(upgraded, ["203.0.113.7:41641"], RELAY), upgraded, "unchanged relay keeps the same object");
  assert.equal(withHints(upgraded, undefined, "http://insecure.example/"), upgraded, "invalid relay is ignored");
});

class FakePlugin {
  router = new EventRouter();
  next = 1;
  cancelled = [];
  answer = null;
  async pair() { if (this.answer) await this.answer; return this.next++; }
  async pairCancel(handle) { this.cancelled.push(handle); this.emit({ type: "closed", handle, code: 1000, reason: "closed" }); }
  listen(handle, cb) { return this.router.listen(handle, cb); }
  emit(event) { this.router.deliver(event); }
}

test("the pairing screen shows the code from pairCode, then done after the machine approves", async () => {
  const plugin = new FakePlugin();
  const states = [];
  startPairing(plugin, link(), "iPhone", (state) => states.push(state));
  await tick();
  plugin.emit({ type: "pairCode", handle: 1, code: "123 456", hostName: "Tyler's Mac Studio" });
  plugin.emit({ type: "pairDone", handle: 1, hostEndpointId: HOST, addrs: ["192.168.1.20:41641"], name: "Mac", hostName: "Tyler's Mac Studio" });
  plugin.emit({ type: "closed", handle: 1, code: 0, reason: "bye" });
  assert.deepEqual(states, [
    { kind: "dialing" },
    { kind: "code", code: "123 456", hostName: "Tyler's Mac Studio" },
    { kind: "done", paired: { hostEndpointId: HOST, addrs: ["192.168.1.20:41641"], name: "Tyler's Mac Studio" } },
  ]);
});

test("a closed for an old pairing handle doesn't touch the current attempt", async () => {
  const plugin = new FakePlugin();
  const first = [];
  const attempt = startPairing(plugin, link(), "iPhone", (state) => first.push(state));
  await tick();
  attempt.cancel();
  const second = [];
  startPairing(plugin, link(), "iPhone", (state) => second.push(state));
  await tick();
  plugin.emit({ type: "closed", handle: 1, code: 14, reason: "denied" });
  plugin.emit({ type: "pairCode", handle: 2, code: "654 321", hostName: "Mac" });
  assert.deepEqual(second.map((state) => state.kind), ["dialing", "code"]);
  assert.deepEqual(first.map((state) => state.kind), ["dialing"]);
});

test("Deny, expiry and a used code each say what happened", async () => {
  for (const [code, words] of [[14, /denied/], [11, /expired/], [12, /already used/], [1003, /different machine/]]) {
    const plugin = new FakePlugin();
    const states = [];
    startPairing(plugin, link(), "iPhone", (state) => states.push(state));
    await tick();
    plugin.emit({ type: "closed", handle: 1, code, reason: "x" });
    assert.equal(states.at(-1).kind, "failed");
    assert.match(states.at(-1).message, words);
  }
});

test("cancel before the native call answers still cancels that handle", async () => {
  const plugin = new FakePlugin();
  let release;
  plugin.answer = new Promise((resolve) => { release = resolve; });
  const states = [];
  const attempt = startPairing(plugin, link(), "iPhone", (state) => states.push(state));
  attempt.cancel();
  release();
  await tick();
  await tick();
  assert.deepEqual(plugin.cancelled, [1]);
  assert.deepEqual(states.map((state) => state.kind), ["dialing"]);
});

test("a drop after the machine's ok still counts as paired", async () => {
  const plugin = new FakePlugin();
  const states = [];
  startPairing(plugin, link(), "iPhone", (state) => states.push(state));
  await tick();
  plugin.emit({ type: "pairDone", handle: 1, hostEndpointId: HOST, addrs: [], name: "Mac", tier: "full" });
  plugin.emit({ type: "closed", handle: 1, code: 1005, reason: "lost" });
  assert.equal(states.at(-1).kind, "done");
});

test("a handle whose early events overflow is closed and its subscriber hears why", () => {
  const overflowed = [];
  const router = new EventRouter((handle) => overflowed.push(handle));
  for (let i = 0; i < 65; i++) router.deliver({ type: "line", handle: 3, line: `l${i}` });
  assert.deepEqual(overflowed, [3]);
  router.deliver({ type: "line", handle: 3, line: "after" });
  const got = [];
  router.listen(3, (event) => got.push(event));
  assert.equal(got.length, 1);
  assert.equal(got[0].type, "closed");
  assert.equal(got[0].code, 1001);
});

test("a handle that finds the early table full is closed, not silently dropped", () => {
  const overflowed = [];
  const router = new EventRouter((handle) => overflowed.push(handle));
  for (let h = 1; h <= 33; h++) router.deliver({ type: "opened", handle: h });
  assert.deepEqual(overflowed, [33]);
  const got = [];
  router.listen(33, (event) => got.push(event));
  assert.deepEqual(got.map((e) => [e.type, e.code]), [["closed", 1001]]);
  // Handles that fit still get their events.
  const first = [];
  router.listen(1, (event) => first.push(event.type));
  assert.deepEqual(first, ["opened"]);
});

const OTHER_HOST = "cd".repeat(32);
const scanned = (fields = {}) => ({ id: "h-new", name: "Studio", kind: "server", transport: "iroh", hostEndpointId: OTHER_HOST, addrs: ["198.51.100.4:41641"], pairedAt: 99, ...fields });
const vps = { id: "h-2", name: "VPS", kind: "server", url: "wss://vps.example.com", token: "t" };

test("a machine paired again by its endpoint ID keeps its place, id and name, and takes the new addresses", () => {
  const list = [direct, paired];
  const next = withPairedMachine(list, scanned({ id: "h-9", name: "Renamed", hostEndpointId: HOST, addrs: ["198.51.100.4:41641"] }));
  assert.equal(next.length, 2, "no duplicate");
  assert.equal(next[0], direct);
  assert.deepEqual(next[1], { ...paired, addrs: ["198.51.100.4:41641"], pairedAt: 99 });
});

test("a name doesn't prove a machine is the same one: an address-and-token entry with that name stays", () => {
  assert.throws(() => withPairedMachine([vps, direct], scanned({ id: "h-3", name: "  vps " })), /already a machine called/);
  const mac = { ...direct, id: "local", kind: "mac", name: "Studio" };
  assert.throws(() => withPairedMachine([mac], scanned({ name: "Studio" })), /already a machine called/);
});

test("two machines can't share a name, so a new one is refused rather than added as a copy", () => {
  assert.throws(() => withPairedMachine([paired], scanned({ name: "apex-terminal" })), /already a machine called/);
  assert.equal(withPairedMachine([paired], scanned({ name: "Studio" })).length, 2);
});

test("a machine that matches nothing is added at the end", () => {
  const next = withPairedMachine([direct, paired], scanned());
  assert.equal(next.length, 3);
  assert.equal(next[0], direct);
  assert.equal(next[1], paired);
  assert.deepEqual(next[2], scanned());
});

test("the camera opens at launch only when no machine is saved and the phone can pair by QR code", () => {
  assert.equal(scansAtLaunch(0, true), true);
  assert.equal(scansAtLaunch(1, true), false);
  assert.equal(scansAtLaunch(0, false), false);
  assert.equal(scansAtLaunch(2, false), false);
});

test("pairing a Mac takes the place of the phone's Mac, old-style or paired, whatever its name", () => {
  const mac = scanned({ id: "local", kind: "mac", name: "Studio" });
  assert.deepEqual(withPairedMachine([paired, direct], mac), [paired, { ...mac, id: "local", kind: "mac" }]);
  const pairedMac = { ...mac, name: "Old Mac", hostEndpointId: "ef".repeat(32) };
  assert.deepEqual(withPairedMachine([pairedMac, paired], mac), [mac, paired]);
});

test("an old-style server with the same id is replaced even under another name", () => {
  const next = withPairedMachine([vps], scanned({ id: "h-2", name: "Apex-Terminal" }));
  assert.deepEqual(next, [{ id: "h-2", name: "Apex-Terminal", kind: "server", transport: "iroh", hostEndpointId: OTHER_HOST, addrs: ["198.51.100.4:41641"], pairedAt: 99 }]);
});
