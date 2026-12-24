import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  EDGE_GUARD, SWIPE_BLOCKERS, edgeSwipe, neighbour, roomFits, stripPlace, swipeBlocked, swipeLostCapture, swipeRelease,
} from "../src/phone/threadSwipe.ts";

// The strip itself — which threads a swipe moves through, and in what order — is the phone's open set:
// opening adds, ⋯ → Close thread removes, iOS shutting the app keeps it. That lives in openThreads.ts
// and is tested in phoneOpenThreads.test.mjs. What is here is the gesture, and where a thread sits.

test("where a thread sits among the open ones, for the dots over the title", () => {
  const strip = ["mac:a", "mac:b", "mac:c", "mac:d"];
  assert.deepEqual(stripPlace(strip, "mac:c"), { at: 2, of: 4 });
  assert.deepEqual(stripPlace(strip, "mac:a"), { at: 0, of: 4 });
  assert.equal(stripPlace(["mac:a"], "mac:a"), null, "one open thread has nothing to sit among");
  assert.equal(stripPlace(strip, "draft-7"), null, "a thread that isn't in the strip has no place in it");
  assert.equal(stripPlace(strip, null), null);
});

test("swiping moves one thread, and stops at either end", () => {
  const strip = ["mac:a", "mac:b", "mac:c"];
  assert.equal(neighbour(strip, "mac:b", "next"), "mac:c");
  assert.equal(neighbour(strip, "mac:b", "previous"), "mac:a");
  assert.equal(neighbour(strip, "mac:c", "next"), null);
  assert.equal(neighbour(strip, "mac:a", "previous"), null);
  assert.equal(neighbour([], "mac:a", "next"), null);
});

test("a thread with unsent text has no place in the strip, so the first thread is where a swipe goes", () => {
  assert.equal(neighbour(["mac:a", "mac:b"], "draft-9", "next"), "mac:a");
  assert.equal(neighbour(["mac:a", "mac:b"], "draft-9", "previous"), "mac:a");
  assert.equal(neighbour(["mac:a", "mac:b"], null, "next"), "mac:a");
});

test("a slow drag springs back until it passes a quarter of the screen", () => {
  const width = 400;
  assert.equal(swipeRelease({ dx: -60, dy: 2, width, ms: 1200 }), "back");
  assert.equal(swipeRelease({ dx: -101, dy: 2, width, ms: 1200 }), "next");
  assert.equal(swipeRelease({ dx: 140, dy: 4, width, ms: 1200 }), "previous");
});

test("a quick flick switches however short it is", () => {
  assert.equal(swipeRelease({ dx: -30, dy: 1, width: 400, ms: 60 }), "next");
  assert.equal(swipeRelease({ dx: 30, dy: 1, width: 400, ms: 60 }), "previous");
});

test("a drag that is mostly up or down belongs to the messages, not the swipe", () => {
  assert.equal(swipeRelease({ dx: -300, dy: 260, width: 400, ms: 200 }), "back");
  assert.equal(swipeRelease({ dx: -4, dy: 0, width: 400, ms: 100 }), "back");
});

test("a swipe that starts on something that scrolls sideways is theirs", () => {
  const insideBotRow = { closest: (selectors) => selectors.includes(".ph-crew-row") ? {} : null };
  const plain = { closest: () => null };
  assert.equal(swipeBlocked(insideBotRow), true);
  const onNextSteps = { closest: (selectors) => selectors.includes(".reply-next-steps-links") ? {} : null };
  assert.equal(swipeBlocked(onNextSteps), true);
  assert.equal(swipeBlocked(plain), false);
  assert.equal(swipeBlocked(null), false);
  assert.equal(swipeBlocked(undefined), false);
});

// Android Parity on build 80: one reply was the 20-row parity scorecard, four screens tall. Every touch
// on it landed on a table, so no swipe ever left the thread, though the table hardly scrolled at all.
// Code and tables now keep a swipe only when they really scroll sideways.
test("code and tables keep a swipe only when they really scroll sideways", () => {
  const scrolls = () => "auto";
  const element = (width, room, parentElement) => ({ closest: () => null, clientWidth: width, scrollWidth: width + room, parentElement });
  const box = element(402, 0, null);
  const chat = element(402, 0, box);
  const fits = element(370, 0, chat);
  assert.equal(swipeBlocked(element(120, 0, fits), box, scrolls), false, "a table that fits is the thread's");
  const wide = element(370, 33, chat);
  assert.equal(swipeBlocked(element(120, 0, wide), box, scrolls), true, "a table wider than the screen scrolls itself");
  assert.equal(swipeBlocked(element(120, 0, wide), box, () => "hidden"), false, "clipped, it can't scroll");
  assert.equal(swipeBlocked(element(370, 1, chat), box, scrolls), false, "a rounding pixel is not room to scroll");
  // Only what lies between the finger and the swipe box counts.
  const outside = element(402, 50, null);
  const inner = element(402, 0, outside);
  assert.equal(swipeBlocked(element(120, 0, inner), inner, scrolls), false);
});

test("code wraps and a table heading wraps on the phone, so neither scrolls sideways when its words fit", () => {
  const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  const phone = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");
  assert.match(styles, /\.md-code pre code\s*\{[^}]*white-space:\s*pre-wrap;/);
  assert.match(phone, /\.ph-md \.md-table th\s*\{[^}]*white-space:\s*normal;/);
  assert.doesNotMatch(SWIPE_BLOCKERS, /(^|,\s*)(pre|table)(\s*,|$)/);
});

test("the left edge stays iOS's back gesture", () => {
  assert.equal(edgeSwipe(0), true);
  assert.equal(edgeSwipe(EDGE_GUARD - 1), true);
  assert.equal(edgeSwipe(EDGE_GUARD), false);
  assert.equal(edgeSwipe(120), false);
});

test("several fast swipes never draw the old thread's messages under the new title", () => {
  // Swiping from the first thread to the fourth in one go: each swipe opens the next thread at once,
  // but the messages of the thread we left are still the only ones loaded. Every frame between the
  // swipe and the new messages arriving has to show nothing rather than the wrong thread's replies.
  const strip = ["mac:a", "mac:b", "mac:c", "mac:d"];
  const paneOf = (key) => key.slice("mac:".length);  // the strip names threads by machine and id
  let open = "mac:a";
  let room = { id: "a", hostId: "mac" };  // the last room that finished loading
  const shown = [];
  for (let step = 0; step < 3; step++) {
    open = neighbour(strip, open, "next");
    // The frames right after the swipe: the new title, the old room still in hand.
    for (let frame = 0; frame < 2; frame++) shown.push(roomFits(room, paneOf(open), "mac") ? `${open}:${room.id}` : null);
    room = { id: paneOf(open), hostId: "mac" };  // what lands when the new thread's room loads
  }
  assert.deepEqual(shown, [null, null, null, null, null, null]);
  assert.equal(open, "mac:d");
  assert.equal(roomFits(room, paneOf(open), "mac"), true, "the thread's own replies do show");
});

test("a reply is drawn only under its own thread's title, on its own machine", () => {
  const room = { id: "t1", hostId: "mac" };
  assert.equal(roomFits(room, "t1", "mac"), true);
  assert.equal(roomFits(room, "t2", "mac"), false, "another thread's room must not show");
  assert.equal(roomFits({ id: "t1", hostId: "studio" }, "t1", "mac"), false, "a same-id thread on another machine must not show");
  assert.equal(roomFits(null, "t1", "mac"), false);
  assert.equal(roomFits(room, null, "mac"), false);
});

// On iOS a finger already belongs to whatever it touched (implicit pointer capture). When the swipe
// box takes it over, the message text underneath loses it, and that "lost capture" event bubbles up to
// the box. Treating it as the end of the swipe threw every swipe away before the finger lifted:
// seen on the simulator as got-capture P → got-capture DIV → lost-capture P → pointerup ignored.
test("only the swipe box losing the finger ends a swipe, not the text it took the finger from", () => {
  const box = { name: "ph-swap" };
  const text = { name: "p" };
  assert.equal(swipeLostCapture({ target: text, currentTarget: box }), false, "the message text handing over the finger is how a swipe starts");
  assert.equal(swipeLostCapture({ target: box, currentTarget: box }), true, "the box itself losing the finger ends the swipe");
});

test("the thread's swipe box ends a swipe only on its own lost capture", async () => {
  const { readFileSync } = await import("node:fs");
  const source = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
  assert.doesNotMatch(source, /onLostPointerCapture=\{swipeDrop\}/, "a bubbled lost-capture from a child must not drop the swipe");
  assert.match(source, /onLostPointerCapture=\{\(event\) => \{ if \(swipeLostCapture\(event\)\) swipeDrop\(\); \}\}/);
});

test("a phone on its side asks for the same slow drag as one held upright", () => {
  // 874pt landscape frame: a quarter would be ~218pt; capped at a 440pt screen it stays 110pt.
  assert.equal(swipeRelease({ dx: -105, dy: 2, width: 874, ms: 1200 }), "back");
  assert.equal(swipeRelease({ dx: -115, dy: 2, width: 874, ms: 1200 }), "next");
  assert.equal(swipeRelease({ dx: -115, dy: 2, width: 390, ms: 1200 }), "next");
});
