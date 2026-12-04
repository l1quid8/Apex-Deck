import assert from "node:assert/strict";
import test from "node:test";
import { machineBlocksReview, refreshReview, reviewSnapshot, reviewUnavailable, subscribeReview } from "../src/reviewQueue.ts";
import { LOCAL_HOST_NAME } from "../src/hostFacts.ts";

const OLD_HOST = "unknown variant `project_triage_queue`, expected one of `provenance_execute`";
const SSH = "Code Review needs this machine paired. This connection cannot prove the Apex Deck app is asking.";
const OLD_SSH = "A protected provenance receipt from the installed Apex UI is required; local socket and CLI access do not establish human origin.";

function remote(name) {
  let status = { kind: "connected" };
  const listeners = new Set();
  const connection = {
    get: () => ({ status }), subscribe(fn) { listeners.add(fn); return () => listeners.delete(fn); }, retryNow() {},
  };
  const backend = {
    refusal: OLD_HOST, reads: [],
    host: { id: name, name, connection },
    async call(cmd, args) {
      backend.reads.push(args.root);
      if (backend.refusal) throw new Error(backend.refusal);
      return { repository: "staging/api", items: [{ number: 41, needsAttention: true }], truncated: false };
    },
    setStatus(kind) { status = { kind }; listeners.forEach(fn => fn()); },
  };
  return backend;
}
const settle = () => new Promise(resolve => setTimeout(resolve, 0));

test("machine refusals name the machine", () => {
  assert.equal(machineBlocksReview(OLD_HOST, LOCAL_HOST_NAME), `${LOCAL_HOST_NAME} needs an Apex Deck update to use Code Review.`);
  assert.match(machineBlocksReview(SSH, "Staging Box"), /^Pair Staging Box to use Code Review/);
  assert.match(machineBlocksReview(OLD_SSH, "Staging Box"), /^Pair Staging Box to use Code Review/);
  assert.equal(machineBlocksReview("gh: rate limited", "Staging Box"), undefined);
});

test("a remote that reconnects after updating is read again at once and unblocked", async () => {
  const backend = remote("Staging Box");
  const off = subscribeReview(backend, "/srv/api", () => {});
  await refreshReview(backend, "/srv/api");
  assert.equal(reviewUnavailable(backend, "/srv/api"), "Staging Box needs an Apex Deck update to use Code Review.");
  assert.equal(reviewSnapshot(backend, "/srv/api").queue, undefined);

  backend.refusal = SSH;
  await refreshReview(backend, "/srv/api");
  assert.match(reviewUnavailable(backend, "/srv/api"), /^Pair Staging Box/);

  // The machine is updated and paired; well inside the two-minute throttle.
  backend.refusal = null;
  backend.setStatus("reconnecting");
  assert.equal(backend.reads.length, 2, "no read while it is away");
  backend.setStatus("connected");
  assert.equal(reviewUnavailable(backend, "/srv/api"), undefined, "the menu entry is enabled as soon as it is back");
  await settle(); await settle();
  assert.deepEqual(backend.reads, ["/srv/api", "/srv/api", "/srv/api"]);
  assert.equal(reviewSnapshot(backend, "/srv/api").queue.repository, "staging/api");
  off();
});

test("an unwatched project is not read on reconnect", async () => {
  const backend = remote("Idle Box");
  const off = subscribeReview(backend, "/srv/x", () => {});
  await refreshReview(backend, "/srv/x");
  off();
  backend.setStatus("reconnecting");
  backend.setStatus("connected");
  await settle();
  assert.equal(backend.reads.length, 1);
  assert.equal(reviewUnavailable(backend, "/srv/x"), undefined, "the stale block is still forgotten");
});
