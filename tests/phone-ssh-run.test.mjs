import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { ConnectFailure, olderThan, readFeed, runSetup } from "../src/phone/sshRun.ts";
import { PAIR, dataFolderCheck, findService, pairCommand, probeBin, report, shellQuote, startPlain, startUser, stopUserService, trustCheckScript } from "../src/phone/sshScripts.ts";
import { channelFromAppInfo, resolveAppChannel, verifiedChannelFromAppInfo } from "../src/phone/appChannel.ts";
import { loadMachines, saveMachines } from "../src/phoneRules.ts";

test("PAIR script omits --tier", () => {
  assert.equal(PAIR.includes("--tier"), false);
  assert.match(PAIR, /apex-daemon pair --json$/);
});

const SHA = "a".repeat(64);
const FEED = JSON.stringify({ schemaVersion: 1, version: "0.9.8", daemons: [{ arch: "x86_64", name: "apex-daemon-linux-x86_64", sha256: SHA }] });
const LINK = "apexdeck://pair?p=test";
const desktopScripts = Object.fromEntries(Object.entries({ posixProbe: "probe.sh", windowsProbe: "probe.ps1", posixInstall: "install.sh", windowsInstall: "install.ps1" })
  .map(([key, file]) => [key, fs.readFileSync(new URL(`../shared/ssh-bootstrap/${file}`, import.meta.url), "utf8")]));
const decodedCommand = (command) => command.includes("-EncodedCommand ") ? Buffer.from(command.split(" ").at(-1), "base64").toString("utf16le") : command;

/** A server that answers each script by what's in it. `pair` scripts the machine's side of pairing. */
function server(over = {}) {
  const ran = [];
  const invocations = [];
  const stdin = [];
  const written = [];
  const state = { closed: false, streamClosed: false, ...over.state };
  const answers = {
    probe: { os: "Linux", arch: "x86_64", user: "demo", uid: "1000", sudo: "yes", sha256: "yes", fetch: "curl", systemd: "yes", ...over.probe },
    running: over.running ?? "",
    tools: over.tools ?? "claude=installed\ncodex=installed\n",
  };
  const answer = (command, input) => {
    const body = input && decodedCommand(command).includes("[Console]::ReadLine()") ? Buffer.from(input, "base64").toString("utf8") : decodedCommand(command);
    if (body.includes("apex_command") && body.includes("apex_default")) return over.desktopProbe ?? { code: 1 };
    if (body.includes("apex_hash")) return over.desktopInstall ?? {};
    if (/apex-deck-update(?:-windows)?\.json/.test(body) && over.desktopFeed) return over.desktopFeed;
    if (command.includes("uname -s")) return over.probeResult ?? { stdout: Object.entries(answers.probe).map(([key, value]) => `${key}=${value}`).join("\n") };
    if (body.includes("[Environment]::OSVersion.Platform")) return over.windowsProbe ?? { code: 127 };
    if (command.includes("apex-deck-update.json")) return over.feed ?? { stdout: FEED };
    if (command.includes("sudo -n true")) return { code: over.sudoFree ? 0 : 1 };
    if (command.includes("sudo -S -p '' -k true")) return { code: over.badPassword ? 1 : 0 };
    if (command.includes("sha256sum")) return over.install ?? { stdout: "installed=yes" };
    if (command.includes("apt-get")) return {};
    if (command.includes("command -v apex-daemon") && !command.includes("uname")) return { stdout: "/usr/local/bin/apex-daemon\n" };
    if (command.includes("is-active \"apex-daemon@$user.service\"")) return { stdout: answers.running };
    if (command.includes("apex-daemon@demo.service") && command.includes("cat >")) return { stdout: "service=apex-daemon@demo.service\n" };
    if (command.includes("show -p ControlGroup")) return { stdout: `switched=${over.switched ?? "now"}\n` };
    if (command.includes("remote on")) return { stdout: "remote=on\n" };
    if (command.includes("claude-login")) return { stdout: answers.tools };
    if (command.includes("dev.apexdeck.app") && command.includes("__nodata__")) {
      // fresh server override: if over.fresh true, return __nodata__
      if (over.fresh) return { stdout: "__nodata__\n" };
      // existing server: return folder path
      return { stdout: "/home/demo/.local/share/dev.apexdeck.app\n" };
    }
    if (command.includes("host-trust.json")) {
      if (over.hasTrust) return { stdout: JSON.stringify({ trusted: true, trusted_at_ms: Date.now(), epoch: "abc", boot_id: "boot" }) };
      return { stdout: "__notrust__\n" };
    }
    return {};
  };
  const session = {
    fingerprint: "SHA256:abcdefghijklmnopqrstuvwxyz",
    async exec(command, options = {}) {
      ran.push(command);
      invocations.push({ command, stdin: options.stdin });
      if (options.stdin) stdin.push(options.stdin);
      return { code: 0, stdout: "", stderr: "", ...answer(command, options.stdin) };
    },
    async open() {
      return {
        listen(onLine, onEnd) { state.onEnd = onEnd; state.onLine = onLine; onLine(JSON.stringify({ event: "link", link: LINK })); },
        async write(text) { written.push(text); },
        async close() { state.streamClosed = true; },
      };
    },
    async close() { state.closed = true; },
  };
  return { session, ran, stdin, invocations, written, state };
}

function deps(box, over = {}) {
  const saved = [];
  const keys = {};
  return {
    saved, keys,
    desktopScripts,
    connect: async () => box.session,
    knownKey: () => null,
    rememberKey: (hostPort, fingerprint) => { keys[hostPort] = fingerprint; },
    keep: async () => {},
    save: (paired, request) => saved.push({ paired, request: { ...request } }),
    pair(link, onCode) {
      const done = (async () => {
        const machineCode = over.machineCode ?? "123456";
        const ack = onCode("123456");
        box.state.onLine(JSON.stringify({ event: "claim", code: machineCode, label: "iPhone" }));
        await ack;
        if (over.pairFails) throw new Error(over.pairFails);
        return { hostEndpointId: "b".repeat(64), addrs: [], name: "box" };
      })();
      return { done, cancel: over.onPairCancel ?? (() => {}) };
    },
    ...over.deps,
  };
}

const request = (over = {}) => ({ label: "VPS", host: "203.0.113.1", port: 22, user: "demo", password: "hunter2", key: null, passphrase: "", keep: false, ...over });

async function run(box, dependency, ask = request()) {
  const events = [];
  const started = runSetup(ask, dependency, (event) => {
    events.push(event);
    if (event.kind === "trust") {
      // auto-decline trust in tests to avoid hang, unless test overrides
      started.decideTrust(false);
    }
  });
  await started.done;
  return { events, ask, failed: events.find((event) => event.kind === "failed"), done: events.find((event) => event.kind === "done"), steps: events.filter((event) => event.kind === "step").map((event) => event.id) };
}

test("a fresh server runs every step, pairs and signs out", async () => {
  const box = server();
  const dependency = deps(box);
  const { steps, done, failed, ask } = await run(box, dependency);
  assert.equal(failed, undefined);
  assert.deepEqual(steps, ["reach", "key", "signin", "system", "install", "bwrap", "start", "tools", "pair", "pair", "signout"]);
  assert.ok(done);
  assert.equal(dependency.saved.length, 1);
  assert.deepEqual(box.written, ["approve 123456\n"]);
  assert.equal(box.state.closed, true);
  assert.equal(ask.password, "");
  assert.equal(ask.key, null);
});

test("the sudo password goes over stdin and never into a command", async () => {
  const box = server();
  await run(box, deps(box));
  assert.ok(box.stdin.includes("hunter2\n"));
  assert.ok(box.ran.every((command) => !command.includes("hunter2")));
});

test("a code that doesn't match is never approved", async () => {
  const box = server();
  const dependency = deps(box, { machineCode: "999999" });
  const { failed } = await run(box, dependency);
  assert.equal(failed?.id, "pair");
  assert.deepEqual(box.written, []);
  assert.equal(dependency.saved.length, 0);
  assert.equal(box.state.closed, true);
});

test("a changed server key stops before anything is sent", async () => {
  const box = server();
  const dependency = deps(box, { deps: { connect: async () => { throw new ConnectFailure("key", "changed", "SHA256:new"); }, knownKey: () => "SHA256:old" } });
  const { failed, ask, steps } = await run(box, dependency, request());
  assert.equal(failed?.label, "Server key changed");
  assert.deepEqual(steps, ["reach"]);
  assert.deepEqual(box.ran, []);
  assert.deepEqual(dependency.keys, {});
  assert.equal(ask.password, "");
});

test("a server's key is saved as soon as it passes, so a failed try can't trust another", async () => {
  const box = server({ install: { code: 3, stdout: "checksum=bad\n" } });
  const dependency = deps(box);
  await run(box, dependency);
  assert.equal(dependency.keys["203.0.113.1:22"], box.session.fingerprint);
});

test("a key that passed before a refused sign-in is saved too", async () => {
  const box = server();
  const dependency = deps(box, { deps: { connect: async () => { throw new ConnectFailure("signin", "No.", "SHA256:seen"); } } });
  await run(box, dependency);
  assert.equal(dependency.keys["203.0.113.1:22"], "SHA256:seen");
});

test("a saved key is never replaced by a run", async () => {
  const box = server();
  const dependency = deps(box, { deps: { knownKey: () => box.session.fingerprint } });
  await run(box, dependency);
  assert.deepEqual(dependency.keys, {});
});

test("a changed key offers the new one to trust, and saves nothing itself", async () => {
  const box = server();
  const dependency = deps(box, { deps: { connect: async () => { throw new ConnectFailure("key", "changed", "SHA256:new"); }, knownKey: () => "SHA256:old" } });
  const { failed } = await run(box, dependency);
  assert.deepEqual(failed?.trust, { hostPort: "203.0.113.1:22", fingerprint: "SHA256:new" });
  assert.deepEqual(dependency.keys, {});
});

test("a test build reads the feed from its own tag", async () => {
  const box = server();
  await run(box, deps(box, { deps: { releaseTag: "v0.9.8" } }));
  assert.ok(box.ran.some((command) => command.includes("/download/v0.9.8/apex-deck-update.json")));
  assert.ok(box.ran.every((command) => !command.includes("/latest/download/apex-deck-update.json")));
});

test("a refused sign-in fails on its own line and still wipes", async () => {
  const box = server();
  const { failed, ask, steps } = await run(box, deps(box, { deps: { connect: async () => { throw new ConnectFailure("signin", "No."); } } }));
  assert.equal(failed?.id, "signin");
  assert.deepEqual(steps, ["reach", "key"]);
  assert.equal(ask.password, "");
});

const desktopResponses = [
  { os: "Darwin", arch: "arm64", platform: "darwin", home: "/Users/Darwin User", target: "/Users/Darwin User/.local/bin/apex-daemon", bin: "/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex Deck.app/Contents/Resources/bin/apex-daemon", asset: "apex-daemon-darwin-arm64", probe: { probe: { os: "Darwin" } } },
  { os: "Windows", arch: "AMD64", platform: "windows", home: "C:\\Users\\O'Neíl", target: "C:\\Users\\O''Neíl\\.local\\bin\\apex-daemon.exe", bin: "C:\\Program Files\\Apex Deck\\resources\\bin\\apex-daemon.exe", asset: "apex-daemon-windows-x86_64.exe", probe: { probeResult: { stdout: "os=$os\r\n" }, windowsProbe: { stdout: "\r\nWindows\r\n" } } },
];

for (const { os, arch, platform, home, target, bin, asset, probe } of desktopResponses) {
  const response = (path) => ({ stdout: `os=${os}\narch=${arch}\nhome=${home}\nbin=${path}\n` });
  const assetDescriptor = { os: platform, arch: os === "Windows" ? "x86_64" : arch, name: asset, sha256: SHA, size: 12345 };
  const releaseFeed = (...bootstrapDaemons) => ({ stdout: JSON.stringify({ schemaVersion: 1, version: "0.9.20", bootstrapDaemons }) });
  const feed = releaseFeed(assetDescriptor);

  test(`${os} SSH installs the signed account daemon and hands off to QR approval`, async () => {
    const box = server({ ...probe, desktopProbe: response(""), desktopFeed: feed });
    const dependency = deps(box, { deps: { keep: async () => assert.fail("unpaired SSH credentials must not be kept") } });
    const { failed, events, ask } = await run(box, dependency, request({ keep: true }));
    assert.equal(failed, undefined);
    assert.equal(events.at(-1)?.kind, "qr");
    assert.match(events.at(-1).message, /Settings → Machines → Phones → Pair phone/);
    assert.ok(events.some(event => event.id === "install" && event.text.includes("daemon installed")));
    const commands = box.invocations.map(({ command, stdin }) => {
      if (!stdin) return decodedCommand(command);
      assert.ok(command.length < 8000);
      assert.match(decodedCommand(command), /\[Console\]::ReadLine\(\)/);
      assert.match(stdin, /^[A-Za-z0-9+/]+=*\n$/);
      return Buffer.from(stdin, "base64").toString("utf8");
    });
    const installed = commands.find(command => command.includes("apex_hash"));
    assert.ok(installed.includes(target));
    assert.ok(installed.includes(`/download/v0.9.20/${asset}`));
    assert.ok(installed.includes(SHA));
    assert.ok(installed.includes(os === "Windows" ? "Get-AuthenticodeSignature" : "codesign --verify"));
    assert.ok(commands.slice(1).every(command => !/remote on|trust-host|pair --json|launchctl|ScheduledTask|\bsudo\b/.test(command)));
    assert.equal(box.state.onLine, undefined);
    assert.equal(dependency.saved.length, 0);
    assert.equal(ask.password, "");
    assert.equal(box.state.closed, true);
  });

  test(`${os} SSH reuses the installed daemon and leaves approval with Deck`, async () => {
    const box = server({ ...probe, desktopProbe: response(bin) });
    const dependency = deps(box);
    const { events } = await run(box, dependency);
    assert.equal(events.at(-1)?.kind, "qr");
    assert.ok(events.some(event => event.id === "install" && event.text.includes("daemon found")));
    assert.ok(box.ran.map(decodedCommand).every(command => !command.includes("apex_hash") && !/apex-deck-update(?:-windows)?\.json/.test(command)));
    assert.equal(box.state.onLine, undefined);
    assert.equal(dependency.saved.length, 0);
  });

  test(`${os} SSH stops on missing release assets or a broken native deployment`, async () => {
    for (const [desktopProbe, desktopFeed, message] of [
      [response(""), { stdout: FEED }, /No verified .* daemon/],
      [response(""), releaseFeed(assetDescriptor, assetDescriptor), /No verified .* daemon/],
      [{ code: 1, stderr: "Repair the installed Deck authority" }, feed, /Repair the installed Deck authority/],
    ]) {
      const box = server({ ...probe, desktopProbe, desktopFeed });
      const dependency = deps(box);
      const { failed, events } = await run(box, dependency);
      assert.match(failed.message, message);
      assert.match(failed.message, /Install the Deck desktop app/);
      assert.ok(events.every(event => event.kind !== "qr" && event.kind !== "paired"));
      assert.ok(box.ran.map(decodedCommand).every(command => !command.includes("apex_hash")));
      assert.equal(dependency.saved.length, 0);
    }
  });
}

test("managed Linux hands off to its installed authority without reconfiguring the host", async () => {
  const box = server({ probe: { managed: "yes" } });
  const dependency = deps(box, { deps: { keep: async () => assert.fail("unpaired SSH credentials must not be kept") } });
  const { events, ask } = await run(box, dependency, request({ keep: true }));
  assert.equal(events.at(-1)?.kind, "qr");
  assert.match(events.at(-1).message, /administrator-managed Deck/);
  assert.equal(box.ran.length, 1);
  assert.equal(dependency.saved.length, 0);
  assert.equal(ask.password, "");
});

test("unsupported or failed system probes cannot start the installer", async () => {
  for (const [response, label, commands] of [
    [{ probe: { os: "FreeBSD" } }, "Couldn't verify a supported host", 2],
    [{ probe: { arch: "riscv64" } }, "No Deck build for this system", 1],
    [{ probeResult: { code: -1, stdout: "os=Linux\narch=x86_64\n" } }, "Couldn't verify a supported host", 1],
  ]) {
    const box = server(response);
    const { failed } = await run(box, deps(box));
    assert.equal(failed?.label, label);
    assert.equal(box.ran.length, commands);
    assert.equal(box.state.closed, true);
  }
});

test("Linux setup ignores same-architecture downloads for other operating systems", async () => {
  const feed = JSON.parse(FEED);
  feed.daemons.unshift(
    { os: "windows", arch: "x86_64", name: "apex-daemon-windows-x86_64.exe", sha256: SHA },
    { os: "darwin", arch: "x86_64", name: "apex-daemon-darwin-x86_64", sha256: SHA },
  );
  const box = server({ feed: { stdout: JSON.stringify(feed) } });
  const { failed } = await run(box, deps(box));
  assert.equal(failed, undefined);
  assert.ok(box.ran.some((command) => command.includes("/apex-daemon-linux-x86_64")));
  assert.ok(box.ran.every((command) => !/apex-daemon-(darwin|windows)-x86_64/.test(command)));
});

test("a failed checksum stops at the install line and nothing pairs", async () => {
  const box = server({ install: { code: 3, stdout: "checksum=bad\n" } });
  const dependency = deps(box);
  const { failed } = await run(box, dependency);
  assert.equal(failed?.label, "Download failed its check");
  assert.equal(dependency.saved.length, 0);
});

test("a release with no Linux download says so", async () => {
  const box = server({ feed: { stdout: JSON.stringify({ version: "0.9.8", daemons: [] }) } });
  const { failed } = await run(box, deps(box));
  assert.equal(failed?.label, "No Deck download yet");
});

test("no password installs for the user and skips bubblewrap", async () => {
  const box = server();
  const { steps, failed, events } = await run(box, deps(box), request({ password: "", key: { name: "id", text: "k", type: "ed25519", locked: false } }));
  assert.equal(failed?.id ?? "start", "start");
  assert.ok(steps.includes("bwrap"));
  assert.ok(events.some((event) => event.text === "Bubblewrap skipped (needs admin)"));
  assert.ok(box.ran.some((command) => command.includes("$HOME/.local/bin") || command.includes("./.local/bin")));
});

test("a wrong sudo password falls back to the user install, it doesn't stop", async () => {
  const box = server({ badPassword: true });
  const { events } = await run(box, deps(box));
  assert.ok(events.some((event) => event.text === "Bubblewrap skipped (needs admin)"));
});

test("an update while bots work installs now and switches later", async () => {
  const box = server({ probe: { bin: "/usr/local/bin/apex-daemon", version: "apex-daemon 0.9.5 (x)", bwrap: "yes" }, running: "service=apex-daemon@demo.service\nscope=system\n", switched: "later" });
  const { done, failed } = await run(box, deps(box));
  assert.equal(failed, undefined);
  assert.match(done.message, /Updating Deck/);
});

test("a machine that updates itself isn't overwritten", async () => {
  const box = server({ probe: { bin: "/usr/local/bin/apex-daemon", version: "apex-daemon 0.9.5 (x)", updater: "yes" } });
  const { failed } = await run(box, deps(box));
  assert.equal(failed?.label, "Deck here is out of date");
  assert.ok(box.ran.every((command) => !command.includes("setup-new")));
});

test("the same version is left alone", async () => {
  const box = server({ probe: { bin: "/usr/local/bin/apex-daemon", version: "apex-daemon 0.9.8 (x)", bwrap: "yes" }, running: "service=apex-daemon@demo.service\nscope=system\n" });
  const { events } = await run(box, deps(box));
  assert.ok(events.some((event) => event.text === "Deck 0.9.8 is up to date"));
  assert.ok(box.ran.every((command) => !command.includes("setup-new")));
});

test("keeping the sign-in failing doesn't lose the machine", async () => {
  const box = server();
  const dependency = deps(box, { deps: { keep: async () => { throw new Error("No Face ID."); } } });
  const { done, failed } = await run(box, dependency, request({ keep: true }));
  assert.equal(failed, undefined);
  assert.match(done.message, /wasn't kept/);
  assert.equal(dependency.saved[0].request.keep, false);
});

test("the kept sign-in is saved before the wipe", async () => {
  const box = server();
  let seen = "";
  await run(box, deps(box, { deps: { keep: async (ask) => { seen = ask.password; } } }), request({ keep: true }));
  assert.equal(seen, "hunter2");
});

test("cancelling before pairing adds nothing and signs out", async () => {
  const box = server();
  let started;
  const dependency = deps(box, { deps: { connect: async () => { await null; started.cancel(); return box.session; } } });
  started = runSetup(request(), dependency, () => {});
  await started.done;
  assert.equal(dependency.saved.length, 0);
  assert.equal(box.state.closed, true);
});

/** Runs until `open` is called, then holds it. Returns the run and how to let `open` finish. */
function stopAtOpen() {
  const box = server();
  const realOpen = box.session.open;
  const paused = {};
  const opening = new Promise((reached) => {
    box.session.open = () => new Promise((resolve) => { paused.finish = () => resolve(realOpen()); reached(); });
  });
  const dependency = deps(box);
  const events = [];
  const started = runSetup(request(), dependency, (event) => events.push(event));
  return { box, dependency, events, started, opening, paused };
}

test("Stop while the pairing command opens never approves, even when it opens late", async () => {
  const { box, dependency, events, started, opening, paused } = stopAtOpen();
  await opening;
  started.cancel();
  await started.done;
  await paused.finish();
  await new Promise((settled) => setTimeout(settled, 0));
  assert.deepEqual(box.written, []);
  assert.equal(dependency.saved.length, 0);
  assert.equal(events.at(-1).label, "Stopped");
});

test("Stop after it opens but before the link settles at once and wipes", async () => {
  const box = server();
  box.session.open = async () => ({ listen() {}, async write(text) { box.written.push(text); }, async close() { box.state.streamClosed = true; } });
  const opened = new Promise((reached) => {
    const real = box.session.open;
    box.session.open = async () => { const stream = await real(); setTimeout(reached, 0); return stream; };
  });
  const ask = request();
  const started = runSetup(ask, deps(box), () => {});
  await opened;
  started.cancel();
  await started.done;
  assert.equal(ask.password, "");
  assert.equal(box.state.streamClosed, true);
});

test("Stop while connecting settles without waiting, and a late session is closed", async () => {
  const box = server();
  let answer;
  const dependency = deps(box, { deps: { connect: () => new Promise((resolve) => { answer = resolve; }) } });
  const ask = request();
  const started = runSetup(ask, dependency, () => {});
  started.cancel();
  await started.done;
  assert.equal(ask.password, "");
  answer(box.session);
  await new Promise((settled) => setTimeout(settled, 0));
  assert.equal(box.state.closed, true);
});

test("Stop mid-command reports Stopped, not a failed step", async () => {
  const box = server();
  const real = box.session.exec;
  let started;
  box.session.exec = async (command, options) => {
    if (command.includes("uname -s")) { started.cancel(); throw new Error("Signed out."); }
    return real(command, options);
  };
  const events = [];
  started = runSetup(request(), deps(box), (event) => events.push(event));
  await started.done;
  assert.equal(events.at(-1).label, "Stopped");
});

test("once approve is sent, Stop can't strand a machine that paired", async () => {
  const box = server();
  let started;
  const dependency = deps(box, { deps: { pair(link, onCode) {
    const done = onCode("123456").then(() => { started.cancel(); return { hostEndpointId: "b".repeat(64), addrs: [], name: "box" }; });
    box.state.onLine(JSON.stringify({ event: "claim", code: "123456" }));
    return { done, cancel() {} };
  } } });
  const events = [];
  started = runSetup(request(), dependency, (event) => events.push(event));
  await started.done;
  assert.equal(dependency.saved.length, 1);
  assert.equal(events.at(-1).kind, "done");
  const finishing = events.findIndex((event) => event.kind === "finishing");
  assert.ok(finishing >= 0 && finishing < events.findIndex((event) => event.kind === "paired"));
});

test("the release feed needs a real version and well-formed entries", () => {
  assert.throws(() => readFeed("nope"));
  assert.throws(() => readFeed(JSON.stringify({ version: "latest" })));
  assert.deepEqual(readFeed(JSON.stringify({ version: "1.2.3", daemons: [{ arch: "x86_64", name: "../evil", sha256: SHA }, { arch: "arm64", name: "ok", sha256: "short" }] })).daemons, []);
  assert.equal(readFeed(FEED).daemons.length, 1);
});

test("versions compare by number", () => {
  assert.equal(olderThan("apex-daemon 0.9.10 (x)", "0.9.9"), false);
  assert.equal(olderThan("0.9.7", "0.9.8"), true);
  assert.equal(olderThan(undefined, "0.9.8"), true);
  assert.equal(olderThan("0.9.8", "0.9.8"), false);
});

test("quoting and reports survive awkward text", () => {
  assert.equal(shellQuote("it's"), "'it'\\''s'");
  assert.deepEqual(report("a=1\nnoise\nb=x=y\n"), { a: "1", b: "x=y" });
});

const NIGHTLY_COMMIT = "11c1ade33ad9f6dc2d80ff32a68e159d501fde38";
const NIGHTLY_TAG = "nightly-20261124-11c1ade";
const NIGHTLY_ASSET_TAG = "nightly-linux-20261124-11c1ade";
const NIGHTLY_SHA = "b".repeat(64);
const STABLE_SHA = "c".repeat(64);
const STABLE_ENDPOINT = "1".repeat(64);
const NIGHTLY_ENDPOINT = "2".repeat(64);

const NIGHTLY_FEED = JSON.stringify({
  schemaVersion: 1,
  channel: "nightly",
  version: "0.9.19",
  buildNumber: 43,
  commit: NIGHTLY_COMMIT,
  tag: NIGHTLY_TAG,
  assetTag: NIGHTLY_ASSET_TAG,
  daemons: [{ arch: "x86_64", name: "apex-daemon-nightly-linux-x86_64", sha256: NIGHTLY_SHA }],
});
const STABLE_FEED_0919 = JSON.stringify({
  schemaVersion: 1,
  version: "0.9.19",
  daemons: [{ arch: "x86_64", name: "apex-daemon-linux-x86_64", sha256: STABLE_SHA }],
});

/**
 * Stateful two-channel VPS fixture where Stable and Nightly binaries, systemd
 * units, updater configs, data directories, trust files, and pairing endpoints
 * coexist on the same Linux host.
 */
function twoChannelVps(initial = {}) {
  const ran = [];
  const opened = [];
  const state = {
    closed: false,
    stable: {
      bin: "/usr/local/bin/apex-daemon",
      version: "apex-daemon 0.9.19 (aaaaaaaaaaaa)",
      sha256: STABLE_SHA,
      serviceActive: true,
      updater: true,
      hasDataFolder: true,
      trusted: true,
      restarts: 0,
      installs: 0,
      remoteOnCalls: 0,
      trustHostCalls: 0,
      pairCalls: 0,
      link: "apexdeck://pair?p=stable-token",
      endpointId: STABLE_ENDPOINT,
      ...(initial.stable ?? {}),
    },
    nightly: {
      bin: "",
      version: "",
      sha256: "",
      serviceActive: false,
      updater: false,
      hasDataFolder: false,
      trusted: false,
      restarts: 0,
      installs: 0,
      remoteOnCalls: 0,
      trustHostCalls: 0,
      pairCalls: 0,
      link: "apexdeck-nightly://pair?p=nightly-token",
      endpointId: NIGHTLY_ENDPOINT,
      ...(initial.nightly ?? {}),
    },
  };

  const session = {
    fingerprint: "SHA256:twochannelvpskeyfingerprint",
    async exec(command) {
      ran.push(command);
      if (command.includes("uname -s")) {
        const ch = command.includes("command -v apex-daemon-nightly") ? state.nightly : state.stable;
        const lines = [
          "os=Linux",
          "arch=x86_64",
          "user=demo",
          "uid=1000",
          "sudo=yes",
          "bwrap=yes",
          "sha256=yes",
          "fetch=curl",
          "systemd=yes",
          `bin=${ch.bin}`,
        ];
        if (ch.bin && ch.version) lines.push(`version=${ch.version}`);
        if (ch.bin && ch.sha256) lines.push(`sha256_bin=${ch.sha256}`);
        if (ch.updater) lines.push("updater=yes");
        return { code: 0, stdout: `${lines.join("\n")}\n`, stderr: "" };
      }
      if (command.includes("sudo -n true")) return { code: 0, stdout: "", stderr: "" };
      if (command.includes("apex-deck-nightly-update-linux.json")) {
        return { code: 0, stdout: initial.nightlyFeed ?? NIGHTLY_FEED, stderr: "" };
      }
      if (command.includes("apex-deck-update.json")) {
        return { code: 0, stdout: initial.stableFeed ?? STABLE_FEED_0919, stderr: "" };
      }
      if (command.includes("is-active \"apex-daemon-nightly@$user.service\"")) {
        return { code: 0, stdout: state.nightly.serviceActive ? "service=apex-daemon-nightly@demo.service\nscope=system\n" : "", stderr: "" };
      }
      if (command.includes("is-active \"apex-daemon@$user.service\"")) {
        return { code: 0, stdout: state.stable.serviceActive ? "service=apex-daemon@demo.service\nscope=system\n" : "", stderr: "" };
      }
      if (command.includes("sha256sum") && command.includes("setup-new")) {
        if (command.includes("/usr/local/bin/apex-daemon-nightly")) {
          state.nightly.installs += 1;
          state.nightly.bin = "/usr/local/bin/apex-daemon-nightly";
          state.nightly.version = `apex-daemon 0.9.19 (${NIGHTLY_COMMIT.slice(0, 12)})`;
          state.nightly.sha256 = NIGHTLY_SHA;
        } else if (command.includes("/usr/local/bin/apex-daemon")) {
          state.stable.installs += 1;
          state.stable.bin = "/usr/local/bin/apex-daemon";
          state.stable.version = "apex-daemon 0.9.19 (stabl1111111)";
          state.stable.sha256 = STABLE_SHA;
        }
        return { code: 0, stdout: "installed=yes\n", stderr: "" };
      }
      if (command.includes("__nodata__") && command.includes("dev.apexdeck.app.nightly")) {
        return { code: 0, stdout: state.nightly.hasDataFolder ? "/home/demo/.local/share/dev.apexdeck.app.nightly\n" : "__nodata__\n", stderr: "" };
      }
      if (command.includes("__nodata__") && command.includes("dev.apexdeck.app")) {
        return { code: 0, stdout: state.stable.hasDataFolder ? "/home/demo/.local/share/dev.apexdeck.app\n" : "__nodata__\n", stderr: "" };
      }
      if (command.includes("apex-daemon-nightly@demo.service") && command.includes("cat >")) {
        state.nightly.serviceActive = true;
        return { code: 0, stdout: "service=apex-daemon-nightly@demo.service\n", stderr: "" };
      }
      if (command.includes("apex-daemon@demo.service") && command.includes("cat >")) {
        state.stable.serviceActive = true;
        return { code: 0, stdout: "service=apex-daemon@demo.service\n", stderr: "" };
      }
      if (command.includes("show -p ControlGroup")) {
        if (command.includes("apex-daemon-nightly@demo.service")) state.nightly.restarts += 1;
        else if (command.includes("apex-daemon@demo.service")) state.stable.restarts += 1;
        return { code: 0, stdout: "switched=now\n", stderr: "" };
      }
      if (command.includes("command -v apex-daemon-nightly") && !command.includes("trust-host")) {
        return { code: 0, stdout: `${state.nightly.bin}\n`, stderr: "" };
      }
      if (command.includes("command -v apex-daemon") && !command.includes("apex-daemon-nightly") && !command.includes("trust-host")) {
        return { code: 0, stdout: `${state.stable.bin}\n`, stderr: "" };
      }
      if (command.includes("apex-daemon-nightly remote on")) {
        state.nightly.remoteOnCalls += 1;
        return { code: 0, stdout: "remote=on\n", stderr: "" };
      }
      if (command.includes("apex-daemon remote on")) {
        state.stable.remoteOnCalls += 1;
        return { code: 0, stdout: "remote=on\n", stderr: "" };
      }
      if (command.includes("host-trust.json") && command.includes("dev.apexdeck.app.nightly")) {
        return { code: 0, stdout: state.nightly.trusted ? JSON.stringify({ trusted: true, trusted_at_ms: 1700000000000 }) : "__notrust__\n", stderr: "" };
      }
      if (command.includes("host-trust.json") && command.includes("dev.apexdeck.app")) {
        return { code: 0, stdout: state.stable.trusted ? JSON.stringify({ trusted: true, trusted_at_ms: 1700000000000 }) : "__notrust__\n", stderr: "" };
      }
      if (command.includes("apex-daemon-nightly trust-host")) {
        state.nightly.trustHostCalls += 1;
        state.nightly.trusted = true;
        return { code: 0, stdout: "trusted\n", stderr: "" };
      }
      if (command.includes("apex-daemon trust-host")) {
        state.stable.trustHostCalls += 1;
        state.stable.trusted = true;
        return { code: 0, stdout: "trusted\n", stderr: "" };
      }
      if (command.includes("claude-login")) return { code: 0, stdout: "claude=installed\ncodex=installed\n", stderr: "" };
      return { code: 0, stdout: "", stderr: "" };
    },
    async open(command) {
      opened.push(command);
      const isNightly = command.includes("apex-daemon-nightly pair --json");
      const ch = isNightly ? state.nightly : state.stable;
      ch.pairCalls += 1;
      return {
        listen(onLine, onEnd) {
          state.onLine = onLine;
          state.onEnd = onEnd;
          onLine(JSON.stringify({ event: "link", link: ch.link }));
        },
        async write() {},
        async close() {},
      };
    },
    async close() { state.closed = true; },
  };

  return { session, ran, opened, state };
}

test("Nightly Add server over SSH on a two-channel VPS installs, trusts, starts, and pairs Nightly without touching Stable", async () => {
  const vps = twoChannelVps();
  const saved = [];
  let dialedLink = "";
  const prevCap = globalThis.Capacitor;
  globalThis.Capacitor = {
    Plugins: {
      ApexAppInfo: {
        async getInfo() {
          return { bundleId: "dev.apexdeck.phone.nightly", channel: "nightly", pushTopic: "dev.apexdeck.phone.nightly" };
        },
      },
    },
  };
  try {
    const events = [];
    const dependency = {
      connect: async () => vps.session,
      channel: resolveAppChannel,
      knownKey: () => null,
      rememberKey: () => {},
      keep: async () => {},
      save: (paired, req) => saved.push({ paired, req }),
      pair(link, onCode) {
        dialedLink = link;
        const endpointId = link.startsWith("apexdeck-nightly://") ? NIGHTLY_ENDPOINT : STABLE_ENDPOINT;
        const done = (async () => {
          const ack = onCode("654321");
          vps.state.onLine(JSON.stringify({ event: "claim", code: "654321", label: "iPhone" }));
          await ack;
          return { hostEndpointId: endpointId, addrs: [], name: "vps-nightly" };
        })();
        return { done, cancel() {} };
      },
    };
    const started = runSetup(request({ label: "VPS Nightly" }), dependency, (event) => {
      events.push(event);
      if (event.kind === "trust") started.decideTrust(true);
    });
    await started.done;

    assert.equal(events.find((e) => e.kind === "failed"), undefined, JSON.stringify(events));
    assert.ok(events.some((e) => e.kind === "trust"), "fresh Nightly data dir must prompt for trust even when Stable is trusted");
    assert.equal(dialedLink, "apexdeck-nightly://pair?p=nightly-token");
    assert.equal(saved.length, 1);
    assert.equal(saved[0].paired.hostEndpointId, NIGHTLY_ENDPOINT);
    assert.equal(saved[0].req.channel, "nightly");

    // Verify Nightly feed, immutable download URL, unit, trust, and pair commands ran.
    assert.ok(vps.ran.some((cmd) => cmd.includes("/download/nightly/apex-deck-nightly-update-linux.json")));
    assert.ok(vps.ran.every((cmd) => !cmd.includes("apex-deck-update.json")));
    assert.ok(vps.ran.some((cmd) => cmd.includes(`/download/${NIGHTLY_ASSET_TAG}/apex-daemon-nightly-linux-x86_64`)));
    assert.ok(vps.ran.some((cmd) => cmd.includes("/usr/local/bin/apex-daemon-nightly")));
    assert.ok(vps.ran.some((cmd) => cmd.includes("apex-daemon-nightly@.service")));
    assert.deepEqual(vps.opened.map((cmd) => cmd.trim().split("\n").at(-1)), ["exec apex-daemon-nightly pair --json"]);

    // Verify Stable state on the two-channel VPS was completely untouched.
    assert.equal(vps.state.nightly.installs, 1);
    assert.equal(vps.state.nightly.serviceActive, true);
    assert.equal(vps.state.nightly.remoteOnCalls, 1);
    assert.equal(vps.state.nightly.trustHostCalls, 1);
    assert.equal(vps.state.nightly.pairCalls, 1);
    assert.equal(vps.state.stable.installs, 0);
    assert.equal(vps.state.stable.restarts, 0);
    assert.equal(vps.state.stable.remoteOnCalls, 0);
    assert.equal(vps.state.stable.trustHostCalls, 0);
    assert.equal(vps.state.stable.pairCalls, 0);
  } finally {
    if (prevCap === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = prevCap;
  }
});

test("Nightly same-semver update on a two-channel VPS switches only Nightly while Stable stays untouched, and Stable stays isolated from Nightly", async () => {
  const vps = twoChannelVps({
    nightly: {
      bin: "/usr/local/bin/apex-daemon-nightly",
      version: "apex-daemon 0.9.19 (000000000000)",
      sha256: "0".repeat(64),
      serviceActive: true,
      hasDataFolder: true,
      trusted: true,
    },
  });
  const savedNightly = [];
  const makeDeps = (channel, out) => ({
    connect: async () => vps.session,
    channel,
    knownKey: () => null,
    rememberKey: () => {},
    keep: async () => {},
    save: (paired, req) => out.push({ paired, req }),
    pair(link, onCode) {
      const endpointId = link.startsWith("apexdeck-nightly://") ? NIGHTLY_ENDPOINT : STABLE_ENDPOINT;
      const done = (async () => {
        const ack = onCode("111222");
        vps.state.onLine(JSON.stringify({ event: "claim", code: "111222" }));
        await ack;
        return { hostEndpointId: endpointId, addrs: [], name: "vps" };
      })();
      return { done, cancel() {} };
    },
  });

  const nightlyEvents = [];
  const runNightly = runSetup(request(), makeDeps("nightly", savedNightly), (e) => nightlyEvents.push(e));
  await runNightly.done;
  assert.equal(nightlyEvents.find((e) => e.kind === "failed"), undefined);
  assert.equal(vps.state.nightly.installs, 1, "older same-semver Nightly commit should update");
  assert.equal(vps.state.nightly.restarts, 1, "only Nightly service should switch");
  assert.ok(vps.ran.some((cmd) => cmd.includes("--unit=apex-deck-nightly-switch")));
  assert.equal(vps.state.stable.installs, 0);
  assert.equal(vps.state.stable.restarts, 0);
  assert.equal(savedNightly[0].paired.hostEndpointId, NIGHTLY_ENDPOINT);

  // Now run Stable against the same two-channel VPS; it must pair with Stable and never restart or reinstall Nightly.
  const savedStable = [];
  const stableEvents = [];
  const runStable = runSetup(request(), makeDeps("stable", savedStable), (e) => stableEvents.push(e));
  await runStable.done;
  assert.equal(stableEvents.find((e) => e.kind === "failed"), undefined);
  assert.equal(savedStable[0].paired.hostEndpointId, STABLE_ENDPOINT);
  assert.equal(savedStable[0].req.channel, "stable");
  assert.equal(vps.state.stable.pairCalls, 1);
  assert.equal(vps.state.nightly.installs, 1, "Stable run must not reinstall Nightly");
  assert.equal(vps.state.nightly.restarts, 1, "Stable run must not restart Nightly");
});

test("readFeed rejects cross-channel and malformed Nightly feeds", () => {
  assert.equal(readFeed(NIGHTLY_FEED, "nightly").tag, NIGHTLY_TAG);
  assert.equal(readFeed(NIGHTLY_FEED, "nightly").assetTag, NIGHTLY_ASSET_TAG, "Nightly daemons download from the Linux-only release");
  assert.throws(() => readFeed(JSON.stringify({ ...JSON.parse(NIGHTLY_FEED), assetTag: undefined }), "nightly"), /Linux download release/);
  assert.throws(() => readFeed(JSON.stringify({ ...JSON.parse(NIGHTLY_FEED), assetTag: NIGHTLY_TAG }), "nightly"), /Linux download release/);
  assert.throws(() => readFeed(FEED, "nightly"), /not nightly/);
  assert.throws(() => readFeed(NIGHTLY_FEED, "stable"), /not stable/);
  assert.throws(() => readFeed(JSON.stringify({ ...JSON.parse(NIGHTLY_FEED), buildNumber: 0 }), "nightly"), /build number/);
  assert.throws(() => readFeed(JSON.stringify({ ...JSON.parse(NIGHTLY_FEED), tag: "v0.9.19" }), "nightly"), /immutable tag/);
  assert.throws(() => readFeed(JSON.stringify({ ...JSON.parse(NIGHTLY_FEED), tag: "nightly-20261124-0000000" }), "nightly"), /immutable tag/);
});

test("Nightly SSH helper scripts isolate user units, plain-process detection, and pairing commands", () => {
  assert.match(pairCommand("nightly"), /exec apex-daemon-nightly pair --json$/);
  assert.match(startUser("/home/demo/.local/bin/apex-daemon-nightly", "nightly"), /apex-daemon-nightly\.service/);
  assert.match(stopUserService("nightly"), /apex-daemon-nightly\.service/);
  assert.match(startPlain("/home/demo/.local/bin/apex-daemon-nightly", "nightly"), /pgrep -u "\$\(id -u\)" -f '\(\^\|\/\)apex-daemon-nightly serve/);
  assert.match(findService("nightly"), /pgrep -u "\$\(id -u\)" -f '\(\^\|\/\)apex-daemon-nightly serve/);
  assert.equal(channelFromAppInfo({ bundleId: "dev.apexdeck.phone.nightly" }), "nightly");
  assert.equal(channelFromAppInfo({ bundleId: "dev.apexdeck.phone", channel: "stable" }), "stable");
  assert.equal(channelFromAppInfo(null), "stable");

  // Saved machine setup preserves channel for later SSH repair.
  const machines = loadMachines(saveMachines([{
    id: "h-222222222222",
    name: "VPS Nightly",
    kind: "server",
    transport: "iroh",
    hostEndpointId: NIGHTLY_ENDPOINT,
    addrs: [],
    pairedAt: 100,
    setup: { host: "203.0.113.1", port: 22, user: "demo", kept: true, channel: "nightly" },
  }]));
  assert.equal(machines.length, 1);
  assert.equal(machines[0].setup?.channel, "nightly");
});

test("native iOS bridge failure stops SSH setup with zero remote commands and a retry selects Nightly", async () => {
  const vps = twoChannelVps();
  const saved = [];
  let connectCalls = 0;
  let infoCalls = 0;
  let failBridge = true;
  const plugin = {
    async getInfo() {
      infoCalls += 1;
      if (failBridge) throw new Error("native bridge unavailable");
      return { bundleId: "dev.apexdeck.phone.nightly", channel: "nightly", pushTopic: "dev.apexdeck.phone.nightly" };
    },
  };
  const prevCap = globalThis.Capacitor;
  globalThis.Capacitor = {
    isNativePlatform: () => true,
    Plugins: { ApexAppInfo: plugin },
  };
  try {
    const makeDeps = () => ({
      connect: async () => {
        connectCalls += 1;
        return vps.session;
      },
      channel: resolveAppChannel,
      knownKey: () => null,
      rememberKey: () => {},
      keep: async () => {},
      save: (paired, req) => saved.push({ paired, req }),
      pair(link, onCode) {
        const endpointId = link.startsWith("apexdeck-nightly://") ? NIGHTLY_ENDPOINT : STABLE_ENDPOINT;
        const done = (async () => {
          const ack = onCode("777888");
          vps.state.onLine(JSON.stringify({ event: "claim", code: "777888", label: "iPhone" }));
          await ack;
          return { hostEndpointId: endpointId, addrs: [], name: "vps-nightly" };
        })();
        return { done, cancel() {} };
      },
    });

    // Attempt 1: transient bridge rejection must fail closed before connecting or running any remote command.
    const firstEvents = [];
    const firstAsk = request({ label: "VPS Nightly" });
    const firstRun = runSetup(firstAsk, makeDeps(), (event) => firstEvents.push(event));
    await firstRun.done;

    const failed = firstEvents.find((event) => event.kind === "failed");
    assert.ok(failed, "bridge rejection must emit a failed event");
    assert.equal(failed.id, "channel");
    assert.equal(failed.label, "Couldn't verify app channel");
    assert.match(failed.message, /native bridge unavailable/);
    assert.equal(connectCalls, 0, "must not open an SSH connection when app channel cannot be verified");
    assert.deepEqual(vps.ran, [], "must issue zero remote exec commands on bridge failure");
    assert.deepEqual(vps.opened, [], "must issue zero remote open commands on bridge failure");
    assert.equal(saved.length, 0);
    assert.equal(firstAsk.password, "", "failed attempt still wipes secrets");

    // Attempt 2: same plugin instance recovers — rejection must NOT have been cached, so retry selects Nightly.
    failBridge = false;
    const retryEvents = [];
    const retryRun = runSetup(request({ label: "VPS Nightly" }), makeDeps(), (event) => {
      retryEvents.push(event);
      if (event.kind === "trust") retryRun.decideTrust(true);
    });
    await retryRun.done;

    assert.equal(retryEvents.find((event) => event.kind === "failed"), undefined, JSON.stringify(retryEvents));
    assert.equal(infoCalls, 2, "retry must re-query ApexAppInfo instead of using a cached rejection");
    assert.equal(connectCalls, 1);
    assert.equal(saved.length, 1);
    assert.equal(saved[0].req.channel, "nightly");
    assert.equal(saved[0].paired.hostEndpointId, NIGHTLY_ENDPOINT);
    assert.ok(vps.ran.some((cmd) => cmd.includes("/download/nightly/apex-deck-nightly-update-linux.json")));
    assert.ok(vps.ran.every((cmd) => !cmd.includes("apex-deck-update.json")));
    assert.equal(vps.state.stable.installs, 0);
    assert.equal(vps.state.stable.pairCalls, 0);
  } finally {
    if (prevCap === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = prevCap;
  }
});

test("missing or malformed ApexAppInfo on native iOS fails closed with zero remote commands and allows retry", async () => {
  const vps = twoChannelVps();
  let connectCalls = 0;
  const prevCap = globalThis.Capacitor;
  try {
    // 1. Plugin missing entirely on native iOS -> fails closed, zero remote commands.
    globalThis.Capacitor = {
      isNativePlatform: () => true,
      Plugins: {},
    };
    const missingEvents = [];
    const runMissing = runSetup(request(), {
      connect: async () => { connectCalls += 1; return vps.session; },
      channel: resolveAppChannel,
      knownKey: () => null,
      rememberKey: () => {},
      keep: async () => {},
      save: () => {},
      pair: () => { throw new Error("must not pair"); },
    }, (event) => missingEvents.push(event));
    await runMissing.done;

    assert.equal(missingEvents.find((e) => e.kind === "failed")?.id, "channel");
    assert.equal(connectCalls, 0);
    assert.deepEqual(vps.ran, []);
    assert.deepEqual(vps.opened, []);

    // 2. Malformed / contradictory payload fails closed and is not cached.
    assert.equal(verifiedChannelFromAppInfo(null), null);
    assert.equal(verifiedChannelFromAppInfo({}), null);
    assert.equal(verifiedChannelFromAppInfo({ channel: "preview" }), null);
    assert.equal(verifiedChannelFromAppInfo({ bundleId: "dev.apexdeck.phone.nightly", channel: "stable" }), null);
    assert.equal(verifiedChannelFromAppInfo({ bundleId: "dev.apexdeck.phone.nightly", channel: "nightly" }), "nightly");

    let badPayload = true;
    const flakyPlugin = {
      async getInfo() {
        return badPayload ? {} : { bundleId: "dev.apexdeck.phone.nightly", channel: "nightly" };
      },
    };
    globalThis.Capacitor = {
      isNativePlatform: () => true,
      Plugins: { ApexAppInfo: flakyPlugin },
    };
    await assert.rejects(() => resolveAppChannel(), /verify/);
    badPayload = false;
    assert.equal(await resolveAppChannel(), "nightly");
  } finally {
    if (prevCap === undefined) delete globalThis.Capacitor;
    else globalThis.Capacitor = prevCap;
  }
});

function runPosixShell(script, env) {
  const cleanEnv = { PATH: process.env.PATH ?? "/usr/bin:/bin", ...env };
  if (env.XDG_DATA_HOME === undefined) delete cleanEnv.XDG_DATA_HOME;
  const result = spawnSync("/bin/sh", ["-c", script], { env: cleanEnv, encoding: "utf8" });
  assert.equal(result.error, undefined);
  return { code: result.status ?? 1, stdout: result.stdout ?? "", stderr: result.stderr ?? "" };
}

test("generated dataFolderCheck and trustCheckScript resolve XDG_DATA_HOME once when unset, set, empty, or relative", { skip: process.platform === "win32" && "POSIX sh check" }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "apex-ssh-xdg-"));
  try {
    const home = path.join(root, "home with spaces");
    const xdg = path.join(root, "custom xdg");
    const homeStable = path.join(home, ".local", "share", "dev.apexdeck.app");
    const homeNightly = path.join(home, ".local", "share", "dev.apexdeck.app.nightly");
    const xdgNightly = path.join(xdg, "dev.apexdeck.app.nightly");
    fs.mkdirSync(homeStable, { recursive: true });
    fs.writeFileSync(path.join(homeStable, "host-trust.json"), JSON.stringify({ trusted: true, source: "home-stable" }));

    // 1. XDG_DATA_HOME unset: existing Stable dir must NOT make Nightly look existing.
    const missingNightly = runPosixShell(dataFolderCheck("nightly"), { HOME: home });
    assert.equal(missingNightly.code, 0);
    assert.equal(missingNightly.stdout.trim(), "__nodata__");
    const missingTrust = runPosixShell(trustCheckScript("nightly"), { HOME: home });
    assert.equal(missingTrust.code, 0);
    assert.equal(missingTrust.stdout.trim(), "__notrust__");

    // 2. XDG_DATA_HOME unset with existing Nightly dir: must print ONLY the directory (never __nodata__).
    fs.mkdirSync(homeNightly, { recursive: true });
    const existingHome = runPosixShell(dataFolderCheck("nightly"), { HOME: home });
    assert.equal(existingHome.code, 0);
    assert.equal(existingHome.stdout.trim(), homeNightly);
    assert.equal(existingHome.stdout.includes("__nodata__"), false, "existing dir with unset XDG_DATA_HOME must not print __nodata__");

    // Existing Nightly dir without host-trust.json reports __notrust__ (does not bleed from Stable).
    assert.equal(runPosixShell(trustCheckScript("nightly"), { HOME: home }).stdout.trim(), "__notrust__");
    fs.writeFileSync(path.join(homeNightly, "host-trust.json"), JSON.stringify({ trusted: true, source: "home-nightly" }));
    assert.deepEqual(JSON.parse(runPosixShell(trustCheckScript("nightly"), { HOME: home }).stdout), { trusted: true, source: "home-nightly" });

    // Stable with XDG_DATA_HOME unset also resolves cleanly with no __nodata__.
    const existingStable = runPosixShell(dataFolderCheck("stable"), { HOME: home });
    assert.equal(existingStable.stdout.trim(), homeStable);
    assert.equal(existingStable.stdout.includes("__nodata__"), false);
    assert.deepEqual(JSON.parse(runPosixShell(trustCheckScript("stable"), { HOME: home }).stdout), { trusted: true, source: "home-stable" });

    // 3. XDG_DATA_HOME set to absolute path where Nightly dir does NOT exist: must ignore $HOME/.local/share.
    fs.mkdirSync(xdg, { recursive: true });
    const xdgAbsent = runPosixShell(dataFolderCheck("nightly"), { HOME: home, XDG_DATA_HOME: xdg });
    assert.equal(xdgAbsent.code, 0);
    assert.equal(xdgAbsent.stdout.trim(), "__nodata__");
    const xdgTrustAbsent = runPosixShell(trustCheckScript("nightly"), { HOME: home, XDG_DATA_HOME: xdg });
    assert.equal(xdgTrustAbsent.stdout.trim(), "__notrust__");

    // 4. XDG_DATA_HOME set (with and without trailing slash) where Nightly dir + trust file DO exist.
    fs.mkdirSync(xdgNightly, { recursive: true });
    fs.writeFileSync(path.join(xdgNightly, "host-trust.json"), JSON.stringify({ trusted: true, source: "xdg-nightly" }));
    for (const xdgValue of [xdg, `${xdg}/`]) {
      const xdgFound = runPosixShell(dataFolderCheck("nightly"), { HOME: home, XDG_DATA_HOME: xdgValue });
      assert.equal(xdgFound.code, 0);
      assert.equal(xdgFound.stdout.trim(), xdgNightly);
      assert.equal(xdgFound.stdout.includes("__nodata__"), false);
      const xdgTrust = runPosixShell(trustCheckScript("nightly"), { HOME: home, XDG_DATA_HOME: xdgValue });
      assert.equal(xdgTrust.code, 0);
      assert.deepEqual(JSON.parse(xdgTrust.stdout), { trusted: true, source: "xdg-nightly" });
    }

    // 5. Empty or relative XDG_DATA_HOME falls back to $HOME/.local/share, matching apex-daemon paths.rs.
    for (const fallbackXdg of ["", "relative/xdg"]) {
      const fallbackDir = runPosixShell(dataFolderCheck("nightly"), { HOME: home, XDG_DATA_HOME: fallbackXdg });
      assert.equal(fallbackDir.stdout.trim(), homeNightly);
      assert.equal(fallbackDir.stdout.includes("__nodata__"), false);
      assert.deepEqual(
        JSON.parse(runPosixShell(trustCheckScript("nightly"), { HOME: home, XDG_DATA_HOME: fallbackXdg }).stdout),
        { trusted: true, source: "home-nightly" },
      );
    }
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("runSetup with real generated directory and trust shell avoids fresh trust reset on existing Nightly hosts with XDG unset or set", { skip: process.platform === "win32" && "POSIX sh check" }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "apex-ssh-run-xdg-"));
  try {
    const home = path.join(root, "home");
    const xdg = path.join(root, "xdg");
    fs.mkdirSync(path.join(home, ".local", "share", "dev.apexdeck.app"), { recursive: true });
    fs.mkdirSync(path.join(home, ".local", "share", "dev.apexdeck.app.nightly"), { recursive: true });
    fs.mkdirSync(path.join(xdg, "dev.apexdeck.app.nightly"), { recursive: true });
    fs.writeFileSync(
      path.join(xdg, "dev.apexdeck.app.nightly", "host-trust.json"),
      JSON.stringify({ trusted: true, trusted_at_ms: 1700000000000 }),
    );

    const runWithShellEnv = async (env) => {
      const vps = twoChannelVps({
        nightly: {
          bin: "/usr/local/bin/apex-daemon-nightly",
          version: `apex-daemon 0.9.19 (${NIGHTLY_COMMIT.slice(0, 12)})`,
          sha256: NIGHTLY_SHA,
          serviceActive: true,
        },
      });
      const baseExec = vps.session.exec;
      vps.session.exec = async (command, options) => {
        if (command.includes("__nodata__") || command.includes("__notrust__")) {
          vps.ran.push(command);
          return runPosixShell(command, env);
        }
        return baseExec(command, options);
      };
      const events = [];
      const started = runSetup(request({ label: "VPS Nightly" }), {
        connect: async () => vps.session,
        channel: "nightly",
        knownKey: () => null,
        rememberKey: () => {},
        keep: async () => {},
        save: () => {},
        pair(_link, onCode) {
          const done = (async () => {
            const ack = onCode("222333");
            vps.state.onLine(JSON.stringify({ event: "claim", code: "222333" }));
            await ack;
            return { hostEndpointId: NIGHTLY_ENDPOINT, addrs: [], name: "vps-nightly" };
          })();
          return { done, cancel() {} };
        },
      }, (event) => {
        events.push(event);
        if (event.kind === "trust") started.decideTrust(true);
      });
      await started.done;
      return { events, vps };
    };

    // Case 1: Existing Nightly dir (untrusted) with XDG_DATA_HOME unset -> MUST NOT prompt fresh trust reset.
    const unsetRun = await runWithShellEnv({ HOME: home });
    assert.equal(unsetRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(unsetRun.events));
    assert.equal(unsetRun.events.some((e) => e.kind === "trust"), false, "existing Nightly folder with XDG unset must not trigger fresh trust prompt");
    assert.equal(unsetRun.vps.state.nightly.trustHostCalls, 0);

    // Case 2: Existing Nightly dir (trusted) under XDG_DATA_HOME -> MUST NOT prompt fresh trust reset and logs existing trust.
    const xdgRun = await runWithShellEnv({ HOME: home, XDG_DATA_HOME: xdg });
    assert.equal(xdgRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(xdgRun.events));
    assert.equal(xdgRun.events.some((e) => e.kind === "trust"), false, "existing Nightly folder under XDG_DATA_HOME must not trigger fresh trust prompt");
    assert.ok(xdgRun.events.some((e) => e.kind === "step" && e.id === "trust" && e.text.startsWith("Host trusted on")));
    assert.equal(xdgRun.vps.state.nightly.trustHostCalls, 0);

    // Case 3: Fresh Nightly under a new XDG_DATA_HOME (even though $HOME has Stable + Nightly) -> DOES prompt fresh trust.
    const freshXdg = path.join(root, "fresh-xdg");
    fs.mkdirSync(freshXdg, { recursive: true });
    const freshRun = await runWithShellEnv({ HOME: home, XDG_DATA_HOME: freshXdg });
    assert.equal(freshRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(freshRun.events));
    assert.equal(freshRun.events.some((e) => e.kind === "trust" && e.fresh === true), true, "fresh Nightly host must still offer trust");
    assert.equal(freshRun.vps.state.nightly.trustHostCalls, 1);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("Stable dataFolderCheck and trustCheckScript recognize populated ~/.apex legacy stores while Nightly ignores them", { skip: process.platform === "win32" && "POSIX sh check" }, () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "apex-ssh-legacy-"));
  try {
    const home = path.join(root, "legacy user");
    const xdg = path.join(root, "custom xdg");
    const legacy = path.join(home, ".apex");
    const legacyChats = path.join(legacy, "saved-chats-v1");
    const desktop = path.join(home, ".local", "share", "dev.apexdeck.app");
    fs.mkdirSync(xdg, { recursive: true });

    // 1. An empty ~/.apex (without saved-chats-v1 entries) is NOT selected by shared_store::select.
    fs.mkdirSync(legacy, { recursive: true });
    assert.equal(runPosixShell(dataFolderCheck("stable"), { HOME: home }).stdout.trim(), "__nodata__");
    assert.equal(runPosixShell(trustCheckScript("stable"), { HOME: home }).stdout.trim(), "__notrust__");

    // 2. Populated ~/.apex with existing host-trust.json (no desktop dir yet): Stable selects ~/.apex, Nightly ignores it.
    fs.mkdirSync(legacyChats, { recursive: true });
    fs.writeFileSync(path.join(legacyChats, "session.json"), "{}");
    fs.writeFileSync(path.join(legacy, "host-trust.json"), JSON.stringify({ trusted: true, source: "legacy-apex" }));

    for (const env of [{ HOME: home }, { HOME: home, XDG_DATA_HOME: xdg }]) {
      const stableDir = runPosixShell(dataFolderCheck("stable"), env);
      assert.equal(stableDir.code, 0);
      assert.equal(stableDir.stdout.trim(), legacy);
      assert.equal(stableDir.stdout.includes("__nodata__"), false);
      const stableTrust = runPosixShell(trustCheckScript("stable"), env);
      assert.equal(stableTrust.code, 0);
      assert.deepEqual(JSON.parse(stableTrust.stdout), { trusted: true, source: "legacy-apex" });

      const nightlyDir = runPosixShell(dataFolderCheck("nightly"), env);
      assert.equal(nightlyDir.code, 0);
      assert.equal(nightlyDir.stdout.trim(), "__nodata__");
      const nightlyTrust = runPosixShell(trustCheckScript("nightly"), env);
      assert.equal(nightlyTrust.code, 0);
      assert.equal(nightlyTrust.stdout.trim(), "__notrust__");
    }

    // 3. Once apex-daemon writes shared-store-v1.json ("legacy-cli") inside desktop dir, Stable still resolves ~/.apex.
    fs.mkdirSync(desktop, { recursive: true });
    fs.writeFileSync(path.join(desktop, "shared-store-v1.json"), JSON.stringify({ store: "legacy-cli", version: 1 }));
    assert.equal(runPosixShell(dataFolderCheck("stable"), { HOME: home }).stdout.trim(), legacy);
    assert.deepEqual(JSON.parse(runPosixShell(trustCheckScript("stable"), { HOME: home }).stdout), { trusted: true, source: "legacy-apex" });

    // 4. Desktop-locked shared-store-v1.json ("desktop") stays on desktop even when ~/.apex is populated.
    fs.writeFileSync(path.join(desktop, "shared-store-v1.json"), JSON.stringify({ store: "desktop", version: 1 }));
    assert.equal(runPosixShell(dataFolderCheck("stable"), { HOME: home }).stdout.trim(), desktop);
    assert.equal(runPosixShell(trustCheckScript("stable"), { HOME: home }).stdout.trim(), "__notrust__");
    fs.writeFileSync(path.join(desktop, "host-trust.json"), JSON.stringify({ trusted: true, source: "desktop-store" }));
    assert.deepEqual(JSON.parse(runPosixShell(trustCheckScript("stable"), { HOME: home }).stdout), { trusted: true, source: "desktop-store" });

    // 5. Invalid marker version or symlinked marker never redirects to ~/.apex.
    fs.writeFileSync(path.join(desktop, "shared-store-v1.json"), JSON.stringify({ store: "legacy-cli", version: 2 }));
    assert.equal(runPosixShell(dataFolderCheck("stable"), { HOME: home }).stdout.trim(), desktop);
    const markerLink = path.join(desktop, "shared-store-v1.json");
    const targetMarker = path.join(root, "outside-marker.json");
    fs.writeFileSync(targetMarker, JSON.stringify({ store: "legacy-cli", version: 1 }));
    fs.rmSync(markerLink);
    fs.symlinkSync(targetMarker, markerLink);
    assert.equal(runPosixShell(dataFolderCheck("stable"), { HOME: home }).stdout.trim(), desktop);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("Stable runSetup skips the fresh-host trust prompt on a populated ~/.apex legacy store while Nightly still uses its own directory", { skip: process.platform === "win32" && "POSIX sh check" }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "apex-ssh-run-legacy-"));
  try {
    const runAgainstHome = async (home, channel, { writeMarkerOnStart = false } = {}) => {
      const vps = twoChannelVps({
        stable: {
          bin: "/usr/local/bin/apex-daemon",
          version: "apex-daemon 0.9.19 (aaaaaaaaaaaa)",
          sha256: STABLE_SHA,
          serviceActive: true,
        },
        nightly: {
          bin: "/usr/local/bin/apex-daemon-nightly",
          version: `apex-daemon 0.9.19 (${NIGHTLY_COMMIT.slice(0, 12)})`,
          sha256: NIGHTLY_SHA,
          serviceActive: true,
        },
      });
      const baseExec = vps.session.exec;
      vps.session.exec = async (command, options) => {
        if (command.includes("__nodata__") || command.includes("__notrust__")) {
          vps.ran.push(command);
          return runPosixShell(command, { HOME: home });
        }
        const result = await baseExec(command, options);
        if (writeMarkerOnStart && channel === "stable" && command.includes("apex-daemon remote on")) {
          // Simulate shared_store::select creating desktop/shared-store-v1.json when Stable starts.
          const desktop = path.join(home, ".local", "share", "dev.apexdeck.app");
          fs.mkdirSync(desktop, { recursive: true });
          fs.writeFileSync(path.join(desktop, "shared-store-v1.json"), JSON.stringify({ store: "legacy-cli", version: 1 }));
        }
        return result;
      };
      const events = [];
      const saved = [];
      const started = runSetup(request({ label: `VPS ${channel}` }), {
        connect: async () => vps.session,
        channel,
        knownKey: () => null,
        rememberKey: () => {},
        keep: async () => {},
        save: (paired, req) => saved.push({ paired, req }),
        pair(link, onCode) {
          const endpointId = link.startsWith("apexdeck-nightly://") ? NIGHTLY_ENDPOINT : STABLE_ENDPOINT;
          const done = (async () => {
            const ack = onCode("333444");
            vps.state.onLine(JSON.stringify({ event: "claim", code: "333444" }));
            await ack;
            return { hostEndpointId: endpointId, addrs: [], name: `vps-${channel}` };
          })();
          return { done, cancel() {} };
        },
      }, (event) => {
        events.push(event);
        if (event.kind === "trust") started.decideTrust(true);
      });
      await started.done;
      return { events, saved, vps };
    };

    // Case 1: Populated ~/.apex with existing host-trust.json (and no ~/.local/share/dev.apexdeck.app yet).
    const trustedHome = path.join(root, "trusted-legacy");
    fs.mkdirSync(path.join(trustedHome, ".apex", "saved-chats-v1"), { recursive: true });
    fs.writeFileSync(path.join(trustedHome, ".apex", "saved-chats-v1", "session.json"), "{}");
    fs.writeFileSync(
      path.join(trustedHome, ".apex", "host-trust.json"),
      JSON.stringify({ trusted: true, trusted_at_ms: 1700000000000, epoch: "e".repeat(64) }),
    );

    const stableTrusted = await runAgainstHome(trustedHome, "stable", { writeMarkerOnStart: true });
    assert.equal(stableTrusted.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(stableTrusted.events));
    assert.equal(stableTrusted.events.some((e) => e.kind === "trust"), false, "Stable must skip the fresh-host trust prompt for populated ~/.apex");
    assert.equal(stableTrusted.vps.state.stable.trustHostCalls, 0, "Stable must never run trust-host on an existing legacy store");
    assert.ok(stableTrusted.events.some((e) => e.kind === "step" && e.id === "trust" && e.text.startsWith("Host trusted on")));
    assert.equal(stableTrusted.saved[0]?.paired.hostEndpointId, STABLE_ENDPOINT);

    // Case 2: Populated ~/.apex without host-trust.json still skips the fresh-host trust prompt so existing devices aren't voided.
    const untrustedHome = path.join(root, "untrusted-legacy");
    fs.mkdirSync(path.join(untrustedHome, ".apex", "saved-chats-v1"), { recursive: true });
    fs.writeFileSync(path.join(untrustedHome, ".apex", "saved-chats-v1", "session.json"), "{}");

    const stableUntrusted = await runAgainstHome(untrustedHome, "stable");
    assert.equal(stableUntrusted.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(stableUntrusted.events));
    assert.equal(stableUntrusted.events.some((e) => e.kind === "trust"), false, "Stable must not offer a trust reset on an existing untrusted ~/.apex store");
    assert.equal(stableUntrusted.vps.state.stable.trustHostCalls, 0);

    // Case 3: Nightly on the exact same populated ~/.apex home still treats Nightly as fresh in its own directory.
    const nightlyRun = await runAgainstHome(trustedHome, "nightly");
    assert.equal(nightlyRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(nightlyRun.events));
    assert.equal(nightlyRun.events.some((e) => e.kind === "trust" && e.fresh === true), true, "Nightly must ignore ~/.apex and treat its own missing folder as fresh");
    assert.equal(nightlyRun.vps.state.nightly.trustHostCalls, 1);
    assert.equal(nightlyRun.vps.state.stable.trustHostCalls, 0);
    assert.equal(nightlyRun.saved[0]?.paired.hostEndpointId, NIGHTLY_ENDPOINT);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("runSetup skips the fresh-host trust prompt when directory or trust probes time out, fail, return empty, or are ambiguous", async () => {
  const runProbeCase = async ({ channel, dataProbe, trustProbe }) => {
    const vps = twoChannelVps({
      stable: {
        bin: "/usr/local/bin/apex-daemon",
        version: "apex-daemon 0.9.19 (aaaaaaaaaaaa)",
        sha256: STABLE_SHA,
        serviceActive: true,
        trusted: false,
      },
      nightly: {
        bin: "/usr/local/bin/apex-daemon-nightly",
        version: `apex-daemon 0.9.19 (${NIGHTLY_COMMIT.slice(0, 12)})`,
        sha256: NIGHTLY_SHA,
        serviceActive: true,
        trusted: false,
      },
    });
    const baseExec = vps.session.exec;
    vps.session.exec = async (command, options) => {
      if (command.includes("__nodata__")) {
        vps.ran.push(command);
        return typeof dataProbe === "function" ? await dataProbe(command) : dataProbe;
      }
      if (trustProbe !== undefined && command.includes("__notrust__")) {
        vps.ran.push(command);
        return typeof trustProbe === "function" ? await trustProbe(command) : trustProbe;
      }
      return baseExec(command, options);
    };
    const events = [];
    const saved = [];
    const started = runSetup(request({ label: `Probe ${channel}` }), {
      connect: async () => vps.session,
      channel,
      knownKey: () => null,
      rememberKey: () => {},
      keep: async () => {},
      save: (paired, req) => saved.push({ paired, req }),
      pair(link, onCode) {
        const endpointId = link.startsWith("apexdeck-nightly://") ? NIGHTLY_ENDPOINT : STABLE_ENDPOINT;
        const done = (async () => {
          const ack = onCode("444555");
          vps.state.onLine(JSON.stringify({ event: "claim", code: "444555" }));
          await ack;
          return { hostEndpointId: endpointId, addrs: [], name: `vps-${channel}` };
        })();
        return { done, cancel() {} };
      },
    }, (event) => {
      events.push(event);
      if (event.kind === "trust") started.decideTrust(true);
    });
    await started.done;
    return { events, saved, vps };
  };

  const skipDataProbes = [
    ["timeout rejection", async () => { throw new Error("Command timed out"); }],
    ["non-zero exit with marker", { code: 1, stdout: "__nodata__\n", stderr: "shell error" }],
    ["empty stdout", { code: 0, stdout: "", stderr: "" }],
    ["whitespace-only stdout", { code: 0, stdout: "   \n", stderr: "" }],
    ["banner before marker", { code: 0, stdout: "Welcome\n__nodata__\n", stderr: "" }],
    ["trailing tokens after marker", { code: 0, stdout: "__nodata__ extra\n", stderr: "" }],
    ["leading spaces before marker", { code: 0, stdout: " __nodata__\n", stderr: "" }],
    ["extra blank line after marker", { code: 0, stdout: "__nodata__\n\n", stderr: "" }],
    ["path plus marker on two lines", { code: 0, stdout: "/home/demo/.local/share/dev.apexdeck.app.nightly\n__nodata__\n", stderr: "" }],
  ];

  for (const channel of ["nightly", "stable"]) {
    for (const [label, dataProbe] of skipDataProbes) {
      const { events, saved, vps } = await runProbeCase({ channel, dataProbe });
      assert.equal(events.find((e) => e.kind === "failed"), undefined, `${channel} ${label}: ${JSON.stringify(events)}`);
      assert.equal(events.some((e) => e.kind === "trust"), false, `${channel} ${label} must not trigger fresh trust prompt`);
      assert.equal(vps.state[channel].trustHostCalls, 0, `${channel} ${label} must not invoke trust-host`);
      assert.equal(saved.length, 1, `${channel} ${label} should still finish pairing`);
    }
  }

  // Even when the directory probe confirms fresh (__nodata__), a failed, empty, or ambiguous trust probe must skip prompting.
  const skipTrustProbes = [
    ["trust timeout", async () => { throw new Error("Trust probe timed out"); }],
    ["trust non-zero exit", { code: 1, stdout: "__notrust__\n", stderr: "err" }],
    ["trust empty stdout", { code: 0, stdout: "", stderr: "" }],
    ["trust banner + marker", { code: 0, stdout: "banner\n__notrust__\n", stderr: "" }],
  ];
  for (const [label, trustProbe] of skipTrustProbes) {
    const { events, vps } = await runProbeCase({
      channel: "nightly",
      dataProbe: { code: 0, stdout: "__nodata__\n", stderr: "" },
      trustProbe,
    });
    assert.equal(events.find((e) => e.kind === "failed"), undefined, `${label}: ${JSON.stringify(events)}`);
    assert.equal(events.some((e) => e.kind === "trust"), false, `${label} must not trigger fresh trust prompt`);
    assert.equal(vps.state.nightly.trustHostCalls, 0);
  }

  // Exact marker outputs (LF, CRLF, or bare) on exit 0 still offer the fresh-host trust prompt.
  for (const exactStdout of ["__nodata__\n", "__nodata__\r\n", "__nodata__"]) {
    const { events, vps } = await runProbeCase({
      channel: "nightly",
      dataProbe: { code: 0, stdout: exactStdout, stderr: "" },
      trustProbe: { code: 0, stdout: "__notrust__\n", stderr: "" },
    });
    assert.equal(events.find((e) => e.kind === "failed"), undefined, JSON.stringify(events));
    assert.equal(events.some((e) => e.kind === "trust" && e.fresh === true), true, `exact ${JSON.stringify(exactStdout)} must offer fresh trust`);
    assert.equal(vps.state.nightly.trustHostCalls, 1);
  }
});

test("runSetup skips the fresh-host trust prompt when an existing data directory path contains __nodata__", { skip: process.platform === "win32" && "POSIX sh check" }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "apex-ssh-marker-path-"));
  try {
    const markerHome = path.join(root, "__nodata__", "home");
    const markerXdg = path.join(root, "xdg__nodata__root");
    const homeNightly = path.join(markerHome, ".local", "share", "dev.apexdeck.app.nightly");
    const homeStable = path.join(markerHome, ".local", "share", "dev.apexdeck.app");
    const xdgNightly = path.join(markerXdg, "dev.apexdeck.app.nightly");
    fs.mkdirSync(homeNightly, { recursive: true });
    fs.mkdirSync(homeStable, { recursive: true });
    fs.mkdirSync(xdgNightly, { recursive: true });
    fs.writeFileSync(
      path.join(xdgNightly, "host-trust.json"),
      JSON.stringify({ trusted: true, trusted_at_ms: 1700000000000 }),
    );

    const runWithRealProbe = async (channel, env) => {
      const observedDataOutputs = [];
      const vps = twoChannelVps({
        stable: {
          bin: "/usr/local/bin/apex-daemon",
          version: "apex-daemon 0.9.19 (aaaaaaaaaaaa)",
          sha256: STABLE_SHA,
          serviceActive: true,
        },
        nightly: {
          bin: "/usr/local/bin/apex-daemon-nightly",
          version: `apex-daemon 0.9.19 (${NIGHTLY_COMMIT.slice(0, 12)})`,
          sha256: NIGHTLY_SHA,
          serviceActive: true,
        },
      });
      const baseExec = vps.session.exec;
      vps.session.exec = async (command, options) => {
        if (command.includes("__nodata__") || command.includes("__notrust__")) {
          vps.ran.push(command);
          const result = runPosixShell(command, env);
          if (command.includes("__nodata__")) observedDataOutputs.push(result);
          return result;
        }
        return baseExec(command, options);
      };
      const events = [];
      const started = runSetup(request({ label: `Marker path ${channel}` }), {
        connect: async () => vps.session,
        channel,
        knownKey: () => null,
        rememberKey: () => {},
        keep: async () => {},
        save: () => {},
        pair(link, onCode) {
          const endpointId = link.startsWith("apexdeck-nightly://") ? NIGHTLY_ENDPOINT : STABLE_ENDPOINT;
          const done = (async () => {
            const ack = onCode("555666");
            vps.state.onLine(JSON.stringify({ event: "claim", code: "555666" }));
            await ack;
            return { hostEndpointId: endpointId, addrs: [], name: `vps-${channel}` };
          })();
          return { done, cancel() {} };
        },
      }, (event) => {
        events.push(event);
        if (event.kind === "trust") started.decideTrust(true);
      });
      await started.done;
      return { events, vps, observedDataOutputs };
    };

    // 1. Existing untrusted Nightly directory under HOME containing __nodata__ (XDG unset).
    const nightlyHomeRun = await runWithRealProbe("nightly", { HOME: markerHome });
    assert.equal(nightlyHomeRun.observedDataOutputs.length, 1);
    assert.equal(nightlyHomeRun.observedDataOutputs[0].code, 0);
    assert.equal(nightlyHomeRun.observedDataOutputs[0].stdout.trim(), homeNightly);
    assert.ok(nightlyHomeRun.observedDataOutputs[0].stdout.includes("__nodata__"), "test setup must exercise a path containing __nodata__");
    assert.equal(nightlyHomeRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(nightlyHomeRun.events));
    assert.equal(nightlyHomeRun.events.some((e) => e.kind === "trust"), false, "existing Nightly dir whose path contains __nodata__ must not offer trust reset");
    assert.equal(nightlyHomeRun.vps.state.nightly.trustHostCalls, 0);

    // 2. Existing trusted Nightly directory under XDG_DATA_HOME containing __nodata__.
    const nightlyXdgRun = await runWithRealProbe("nightly", { HOME: markerHome, XDG_DATA_HOME: markerXdg });
    assert.equal(nightlyXdgRun.observedDataOutputs[0].stdout.trim(), xdgNightly);
    assert.ok(nightlyXdgRun.observedDataOutputs[0].stdout.includes("__nodata__"));
    assert.equal(nightlyXdgRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(nightlyXdgRun.events));
    assert.equal(nightlyXdgRun.events.some((e) => e.kind === "trust"), false);
    assert.ok(nightlyXdgRun.events.some((e) => e.kind === "step" && e.id === "trust" && e.text.startsWith("Host trusted on")));
    assert.equal(nightlyXdgRun.vps.state.nightly.trustHostCalls, 0);

    // 3. Existing untrusted Stable directory under HOME containing __nodata__.
    const stableHomeRun = await runWithRealProbe("stable", { HOME: markerHome });
    assert.equal(stableHomeRun.observedDataOutputs[0].stdout.trim(), homeStable);
    assert.ok(stableHomeRun.observedDataOutputs[0].stdout.includes("__nodata__"));
    assert.equal(stableHomeRun.events.find((e) => e.kind === "failed"), undefined, JSON.stringify(stableHomeRun.events));
    assert.equal(stableHomeRun.events.some((e) => e.kind === "trust"), false);
    assert.equal(stableHomeRun.vps.state.stable.trustHostCalls, 0);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

// A throwaway Linux box for the start step: the generated scripts run for real
// against fake system tools. PATH is set inside every script to the box's own
// folder, so a Deck installed on the machine running the tests is never seen.
const POSIX_SH = process.env.APEX_POSIX_SH || "/bin/sh";
const BOX = { skip: process.platform === "win32" && !process.env.APEX_POSIX_SH && "POSIX sh check" };
const SYSTEM_BIN = "/usr/local/bin/apex-daemon";
const USER_BIN = "/home/demo/.local/bin/apex-daemon";
const TEMPLATE = "/etc/systemd/system/apex-daemon@.service";
const USER_UNIT = "/home/demo/.config/systemd/user/apex-daemon.service";
const USER_LINK = "/home/demo/.config/systemd/user/default.target.wants/apex-daemon.service";
const wants = (account) => `/etc/systemd/system/multi-user.target.wants/apex-daemon@${account}.service`;
const STANDARD_UNIT = fs.readFileSync(new URL("../packaging/systemd/apex-daemon@.service", import.meta.url), "utf8").replace(/\r/g, "");

const FAKES = {
  sudo: `while :; do case "$1" in -n|-S|-k) shift ;; -p) shift 2 ;; *) break ;; esac; done
FAKE_UID=0; export FAKE_UID; exec "$@"`,
  id: `case "$1 $2" in
"-u ") echo "\${FAKE_UID:-1000}" ;;
"-un ") if [ "\${FAKE_UID:-1000}" = 0 ]; then echo root; else echo demo; fi ;;
"-u root") echo 0 ;;
*) echo 1000 ;;
esac`,
  loginctl: `[ "$1" != show-user ] || echo yes`,
  pgrep: `[ -e "@STATE@/plain-running" ]`,
  setsid: `exec "$@"`,
  nohup: `echo "plain $1" >> "@STATE@/log"`,
  crontab: `if [ "$1" = -l ]; then cat "@STATE@/cron" 2>/dev/null; else cat > "@STATE@/cron"; fi`,
  sleep: `exit 0`,
  systemctl: `D="@ROOT@/etc/systemd/system"; S="@STATE@"; U="$HOME/.config/systemd/user"
kind=system
if [ "$1" = --user ]; then kind=user; shift; [ ! -e "$S/no-user-bus" ] || exit 1; fi
cmd=$1; shift; prop=; unit=
while [ $# -gt 0 ]; do case "$1" in -p) prop=$2; shift ;; -*) ;; *) unit=$1 ;; esac; shift; done
if [ $kind = user ]; then
  file="$U/$unit"; enabled="$U/default.target.wants/$unit"
else
  template="\${unit%@*}@.service"; instance="\${unit#*@}"; instance="\${instance%.service}"
  file="$D/$unit"; [ -f "$file" ] || file="$D/$template"
  enabled="$D/multi-user.target.wants/$unit"
fi
active="$S/$kind-$unit"
program() { sed -n 's/^ExecStart=\\([^ ]*\\).*/\\1/p' "$file" | head -n 1; }
start() { p=$(program); [ -x "$p" ] || return 0; : > "$active"; echo "$kind $p" >> "$S/log"; }
case "$cmd" in
is-enabled) if [ -e "$enabled" ]; then echo enabled; exit 0; fi; [ -f "$file" ] && echo disabled; exit 1 ;;
is-active) [ -e "$active" ] ;;
enable) mkdir -p "\${enabled%/*}"; : > "$enabled"; start ;;
start) start ;;
disable) rm -f "$enabled" "$active" ;;
list-units) cat "$S/loaded" 2>/dev/null; exit 0 ;;
show)
  case "$prop" in
  FragmentPath) [ ! -f "$file" ] || echo "$file" ;;
  DropInPaths) for f in "$D/$unit.d"/*.conf "$D/$template.d"/*.conf; do [ ! -f "$f" ] || printf '%s ' "$f"; done; echo ;;
  ExecStart) [ ! -f "$file" ] || echo "{ path=$(program) ; argv[]=$(sed -n 's/^ExecStart=//p' "$file" | head -n 1) ; ignore_errors=no }" ;;
  User) sed -n 's/^User=//p' "$file" | sed "s/%i/$instance/" ;;
  esac ;;
esac`,
};

/** `files` maps a path on the box to its text, or to true for a program. */
function linuxBox({ probe = {}, files = {} } = {}) {
  const real = fs.mkdtempSync(path.join(os.tmpdir(), "apex-box-"));
  const root = real.replace(/\\/g, "/").replace(/^([A-Za-z]):/, (_, drive) => `/${drive.toLowerCase()}`);
  const inBox = (text) => text.replace(/\/usr\/local\/bin|\/etc\/systemd|\/run\/systemd|\/home\/demo/g, (found) => `${root}${found}`);
  const at = (file) => path.join(real, file);
  const write = (file, text, mode = 0o644) => {
    fs.mkdirSync(path.dirname(at(file)), { recursive: true });
    fs.writeFileSync(at(file), text, { mode });
  };
  const program = (file) => write(file, "#!/bin/sh\n", 0o755);
  for (const folder of ["state", "home/demo", "usr/local/bin", "etc/systemd/system", "run/systemd/system"]) fs.mkdirSync(at(folder), { recursive: true });
  for (const tool of ["sh", "cat", "grep", "sed", "head", "find", "rm", "mkdir"]) {
    const found = spawnSync(POSIX_SH, ["-c", `PATH=/usr/bin:/bin command -v ${tool}`], { encoding: "utf8" }).stdout.trim();
    write(`fakes/${tool}`, `#!/bin/sh\nexec ${found} "$@"\n`, 0o755);
  }
  for (const [tool, body] of Object.entries({ ...FAKES, true: "exit 0" })) {
    write(`fakes/${tool}`, `#!/bin/sh\n${body.replaceAll("@ROOT@", root).replaceAll("@STATE@", `${root}/state`)}\n`, 0o755);
  }
  for (const [file, text] of Object.entries(files)) {
    if (text === true) program(file);
    else write(file, inBox(text));
  }

  const box = server({ probe: { bwrap: "yes", ...probe } });
  const mocked = box.session.exec;
  box.session.exec = async (command, options) => {
    if (command !== probeBin() && !/systemctl|nohup/.test(command)) {
      // The install itself is faked: put the program where the script would, however it was quoted for sudo.
      if (command.includes("setup-new")) program(/target=[^\n]*?(\.?\/[\w./-]+)/.exec(command)[1].replace(/^\./, "/home/demo"));
      return mocked(command, options);
    }
    const prefix = `export PATH='${root}/fakes' HOME='${root}/home/demo'${probe.uid === "0" ? " FAKE_UID=0" : ""}\n`;
    const result = spawnSync(POSIX_SH, ["-c", prefix + inBox(command)], { encoding: "utf8", input: options?.stdin ?? "" });
    assert.equal(result.error, undefined);
    return { code: result.status ?? 1, stdout: (result.stdout ?? "").replaceAll(root, ""), stderr: (result.stderr ?? "").replaceAll(root, "") };
  };

  const exists = (file) => fs.existsSync(at(file));
  const read = (file) => exists(file) ? fs.readFileSync(at(file), "utf8").replaceAll(root, "") : null;
  /** What was started, as "how program". A direct start lands just after its command returns. */
  const started = async () => {
    for (let tries = 0; tries < 200; tries += 1) {
      const lines = (read("state/log") ?? "").split("\n").filter(Boolean);
      if (lines.length) {
        for (const line of lines) assert.ok(exists(line.split(" ")[1]), `started a missing file: ${line}`);
        return lines;
      }
      await new Promise((later) => setTimeout(later, 25));
    }
    return [];
  };
  return { box, read, started, exists, remove: () => fs.rmSync(real, { recursive: true, force: true }) };
}

const userCopy = { bin: USER_BIN, version: "apex-daemon 0.9.8 (x)" };

async function onBox(setup, check, ask) {
  const linux = linuxBox(setup);
  try {
    await check(linux, await run(linux.box, deps(linux.box), request(ask)));
  } finally {
    linux.remove();
  }
}

test("a user-only copy with admin rights and nothing running starts a file that exists", BOX, async () => {
  await onBox({ probe: userCopy, files: { [USER_BIN]: true } }, async (linux, { failed }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.deepEqual(await linux.started(), [`user ${USER_BIN}`]);
    assert.equal(linux.exists(TEMPLATE), false);
  });
});

test("root signing in with its own copy gets its own service", BOX, async () => {
  await onBox({ probe: { ...userCopy, uid: "0", user: "root" }, files: { [USER_BIN]: true } }, async (linux, { failed }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.deepEqual(await linux.started(), [`user ${USER_BIN}`]);
    assert.equal(linux.exists(TEMPLATE), false);
  }, { user: "root" });
});

test("a new server and an old everyone copy still use the everyone service", BOX, async () => {
  for (const [probe, files] of [[{}, {}], [{ bin: SYSTEM_BIN, version: "apex-daemon 0.9.5 (x)" }, { [SYSTEM_BIN]: true }]]) {
    await onBox({ probe, files }, async (linux, { failed }) => {
      assert.equal(failed, undefined, failed?.message);
      assert.deepEqual(await linux.started(), [`system ${SYSTEM_BIN}`]);
      assert.equal(linux.exists(wants("demo")), true);
    });
  }
});

test("without user services the found copy is started directly and the old boot link goes", BOX, async () => {
  await onBox({ probe: userCopy, files: { [USER_BIN]: true, [USER_LINK]: "", "/state/no-user-bus": "" } }, async (linux, { failed }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.deepEqual(await linux.started(), [`plain ${USER_BIN}`]);
    assert.equal(linux.exists(USER_LINK), false);
    assert.match(linux.read("state/cron"), new RegExp(`@reboot ${USER_BIN} serve`));
  });
});

test("a user service pointing at a missing file is turned off and Deck starts directly", BOX, async () => {
  const unit = "[Service]\nExecStart=/home/demo/gone/apex-daemon serve\n";
  await onBox({ probe: userCopy, files: { [USER_BIN]: true, [USER_UNIT]: unit, [USER_LINK]: "" } }, async (linux, { failed }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.deepEqual(await linux.started(), [`plain ${USER_BIN}`]);
    assert.equal(linux.exists(USER_LINK), false);
    assert.equal(linux.read(USER_UNIT), unit);
  });
});

test("the standard everyone service is turned off, and its file removed only when nothing needs it", BOX, async () => {
  for (const [label, extra, kept] of [
    ["program missing", {}, false],
    ["program present", { [SYSTEM_BIN]: true }, true],
    ["another account enabled", { [wants("bob")]: "" }, true],
    ["another account loaded", { "/state/loaded": "apex-daemon@bob.service loaded active running\n" }, true],
  ]) {
    await onBox({ probe: userCopy, files: { [USER_BIN]: true, [TEMPLATE]: STANDARD_UNIT, [wants("demo")]: "", ...extra } }, async (linux, { failed }) => {
      assert.equal(failed, undefined, `${label}: ${failed?.message}`);
      assert.deepEqual(await linux.started(), [`user ${USER_BIN}`], label);
      assert.equal(linux.exists(wants("demo")), false, label);
      assert.equal(linux.exists(TEMPLATE), kept, label);
      assert.equal(linux.exists(wants("bob")), wants("bob") in extra, label);
    });
  }
});

test("without admin rights the everyone service is left alone and the person is told", BOX, async () => {
  await onBox({ probe: userCopy, files: { [USER_BIN]: true, [TEMPLATE]: STANDARD_UNIT, [wants("demo")]: "" } }, async (linux, { failed, done }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.match(done.message, /sudo systemctl disable apex-daemon@demo\.service/);
    assert.equal(linux.exists(wants("demo")), true);
    assert.equal(linux.exists(TEMPLATE), true);
  }, { password: "" });
});

test("an edited everyone service is never changed: started if it runs the found copy, else explained", BOX, async () => {
  const edited = (bin) => STANDARD_UNIT.replace("ExecStart=/usr/local/bin/apex-daemon", `Environment=A=1\nExecStart=${bin}`);
  await onBox({ probe: userCopy, files: { [USER_BIN]: true, [TEMPLATE]: edited(USER_BIN), [wants("demo")]: "" } }, async (linux, { failed }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.deepEqual(await linux.started(), [`system ${USER_BIN}`]);
    assert.equal(linux.read(TEMPLATE), edited(USER_BIN));
    assert.equal(linux.exists(wants("demo")), true);
  });
  await onBox({ probe: userCopy, files: { [USER_BIN]: true, [TEMPLATE]: edited(SYSTEM_BIN), [wants("demo")]: "" } }, async (linux, { failed }) => {
    assert.match(failed?.message, /changed by an administrator/);
    assert.equal(linux.read("state/log"), null);
    assert.equal(linux.read(TEMPLATE), edited(SYSTEM_BIN));
    assert.equal(linux.exists(wants("demo")), true);
  });
});

test("Deck already running is left as it is", BOX, async () => {
  const files = { [USER_BIN]: true, [TEMPLATE]: STANDARD_UNIT, [wants("demo")]: "", "/state/user-apex-daemon.service": "" };
  await onBox({ probe: userCopy, files }, async (linux, { failed }) => {
    assert.equal(failed, undefined, failed?.message);
    assert.equal(linux.read("state/log"), null);
    assert.equal(linux.exists(wants("demo")), true);
    assert.equal(linux.exists(TEMPLATE), true);
  });
});

test("setup stops with a clear message when no copy is found, whatever this machine has installed", BOX, async () => {
  const decoy = fs.mkdtempSync(path.join(os.tmpdir(), "apex-decoy-"));
  const before = process.env.PATH;
  fs.writeFileSync(path.join(decoy, "apex-daemon"), "#!/bin/sh\n", { mode: 0o755 });
  process.env.PATH = `${decoy}${path.delimiter}${before}`;
  try {
    // The probe names a copy that is gone by the time setup goes to start it.
    await onBox({ probe: userCopy }, async (linux, { failed }) => {
      assert.match(failed?.message, /wasn't found on this server/);
      assert.equal(linux.read("state/log"), null);
    });
  } finally {
    process.env.PATH = before;
    fs.rmSync(decoy, { recursive: true, force: true });
  }
});
