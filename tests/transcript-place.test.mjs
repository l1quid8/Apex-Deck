import test from "node:test";
import assert from "node:assert/strict";
import {
  AT_BOTTOM_PX,
  applyReadingPlace,
  nestedScrollTakesWheelUp,
  cardsOutOfView,
  firstUnseen,
  isAtBottom,
  stillFollowing,
  newPill,
  owners,
  pickReadingPlace,
  placeToRestore,
  readReadingPlace,
  restoreScrollTop,
  seenList,
  seenMark,
  unseenCount,
  waitingLine,
} from "../src/transcriptPlace.ts";

test("within 80px of the bottom counts as at the bottom", () => {
  assert.equal(AT_BOTTOM_PX, 80);
  assert.equal(isAtBottom(1000, 1500, 500), true);
  assert.equal(isAtBottom(920, 1500, 500), true);
  assert.equal(isAtBottom(919, 1500, 500), false);
  assert.equal(isAtBottom(0, 1500, 500), false);
});

test("a pane that shrinks under a transcript doesn't stop it following; moving up does", () => {
  // The side panel opens: the pane loses 200px in one frame, before the transcript could catch up.
  assert.equal(stillFollowing(true, 1000, 1000, 1500, 300), true);
  // A long reply arrives in one piece.
  assert.equal(stillFollowing(true, 1000, 1000, 2400, 500), true);
  assert.equal(stillFollowing(true, 1000, 700, 1500, 500), false, "scrolled up past the bottom's margin");
  assert.equal(stillFollowing(true, 1000, 940, 1500, 500), true, "still within the margin");
  // Someone reading further up stays there, whatever the pane does, until they reach the end.
  assert.equal(stillFollowing(false, 400, 400, 1500, 300), false);
  assert.equal(stillFollowing(false, 400, 1000, 1500, 500), true);
});

test("a transcript that is not laid out counts as at the bottom", () => {
  // A hidden pane (display: none) measures all zeros. It must stay "at the
  // bottom" so it opens at the latest message when it is shown.
  assert.equal(isAtBottom(0, 0, 0), true);
});

test("the new-replies pill counts what arrived", () => {
  assert.equal(newPill(1), "1 new · Jump to latest");
  assert.equal(newPill(3), "3 new · Jump to latest");
});

test("only cards wholly outside the view count, oldest first", () => {
  const cards = [
    { by: "null", request: "ask-1", top: -300, bottom: -100 },
    { by: "jigga", request: "ask-2", top: 50, bottom: 250 },
    { by: "null", request: "ask-3", top: 380, bottom: 600 },
    { by: "ada", request: "ask-4", top: 400, bottom: 640 },
    { by: "null", request: "ask-5", top: 700, bottom: 900 },
  ];
  const away = cardsOutOfView(cards, 0, 400);
  assert.deepEqual(away.map((c) => c.request), ["ask-1", "ask-4", "ask-5"]);
  assert.deepEqual(owners(away), ["null", "ada"]);
});

test("the waiting pill names who is waiting", () => {
  assert.equal(waitingLine(["Null"]), "Null is waiting for you");
  assert.equal(waitingLine(["Null", "Jigga"]), "Null and Jigga are waiting for you");
});

const msgs = [{ seq: 0, bot: false }, { seq: 1, bot: true }, { seq: 2, bot: false }, { seq: 3, bot: true }, { seq: 4, bot: true }];

test("the divider goes above the first reply after the last one you saw", () => {
  assert.equal(firstUnseen(msgs, 1), 3);
  assert.equal(firstUnseen(msgs, 2), 3);
  assert.equal(firstUnseen(msgs, 4), null);
  assert.equal(unseenCount(msgs, 3), 2);
  assert.equal(unseenCount(msgs, null), 0);
});

test("threads saved before marks existed show no divider", () => {
  assert.equal(firstUnseen(msgs, undefined), null);
  assert.equal(firstUnseen(msgs, "3"), null);
});

test("a mark from before /clear does not hide new replies", () => {
  // Messages count from 0 again after /clear; an old mark of 40 is past them all.
  assert.equal(firstUnseen([{ seq: 0, bot: false }, { seq: 1, bot: true }], 40), 1);
  assert.equal(firstUnseen([{ seq: 0, bot: false }, { seq: 1, bot: true }], -1), 1);
});

test("the saved mark moves to the newest message only when it changes", () => {
  assert.equal(seenMark(msgs, 2), 4);
  assert.equal(seenMark(msgs, 4), null);
  assert.equal(seenMark(msgs, undefined), 4);
  assert.equal(seenMark([], -1), null);
});

test("transcript messages are read as bot or not", () => {
  assert.deepEqual(
    seenList([{ seq: 0, speaker: { kind: "human" }, text: "hi" }, { seq: 1, speaker: { kind: "bot", id: "null" }, text: "hello" }]),
    [{ seq: 0, bot: false }, { seq: 1, bot: true }],
  );
});

test("placeToRestore restores a present seq, waits while loading, and falls back to end when gone", () => {
  const kept = { seq: 5, gap: 40 };
  assert.equal(placeToRestore(undefined, [1, 2, 3]), "end");
  assert.deepEqual(placeToRestore(kept, [3, 4, 5, 6]), kept);
  assert.equal(placeToRestore(kept, []), "wait");
  assert.equal(placeToRestore(kept, [1, 2, 3]), "wait");
  assert.equal(placeToRestore(kept, [1, 2, 3, 4, 6]), "end");
});

test("pickReadingPlace picks the first message visible below the top edge", () => {
  const boxes = [
    { seq: 1, top: -120, bottom: 100 }, // wholly above viewTop (100)
    { seq: 2, top: 20, bottom: 101 }, // only 1px sliver showing
    { seq: 3, top: 64, bottom: 220 }, // first visible message, 36px scrolled into it
    { seq: 4, top: 236, bottom: 340 },
  ];
  assert.deepEqual(pickReadingPlace(boxes, 100), { seq: 3, gap: -36 });
  assert.equal(pickReadingPlace([{ seq: Number.NaN, top: 100, bottom: 200 }], 100), null);
  assert.equal(pickReadingPlace([], 100), null);
});

test("restoreScrollTop aligns nested or flat elements relative to the scroller viewport", () => {
  // Desktop scroller sits at viewport y=120, scrolled to 400. Saved gap was -36.
  // Target bubble currently sits at y=200 (80px below scroller top), so scroll down 116px.
  assert.equal(restoreScrollTop(400, 200, 120, -36), 516);
  // Target sits above the saved spot: scroll back up.
  assert.equal(restoreScrollTop(516, 40, 120, -36), 472);
});

test("readReadingPlace returns null at bottom or unlaid-out, and anchors when scrolled up", () => {
  const elements = [
    { dataset: { seq: "0" }, getBoundingClientRect: () => ({ top: 20, bottom: 90 }) },
    { dataset: { seq: "bad" }, getBoundingClientRect: () => ({ top: 100, bottom: 150 }) },
    { dataset: { seq: "1" }, getBoundingClientRect: () => ({ top: 130, bottom: 260 }) },
  ];
  const makeScroller = (scrollTop, scrollHeight, clientHeight) => ({
    scrollTop,
    scrollHeight,
    clientHeight,
    getBoundingClientRect: () => ({ top: 100 }),
    querySelectorAll: () => elements,
  });
  assert.equal(readReadingPlace(makeScroller(0, 0, 0)), null);
  assert.equal(readReadingPlace(makeScroller(920, 1500, 500)), null);
  assert.deepEqual(readReadingPlace(makeScroller(400, 1500, 500)), { seq: 1, gap: 30 });
});

test("applyReadingPlace moves scrollTop when the seq exists and returns false when missing", () => {
  const scroller = {
    scrollTop: 300,
    getBoundingClientRect: () => ({ top: 100 }),
    querySelector: (selector) =>
      selector === '[data-seq="7"]' ? { getBoundingClientRect: () => ({ top: 210 }) } : null,
  };
  assert.equal(applyReadingPlace(scroller, { seq: 9, gap: 20 }), false);
  assert.equal(scroller.scrollTop, 300);
  assert.equal(applyReadingPlace(scroller, { seq: 7, gap: 20 }), true);
  assert.equal(scroller.scrollTop, 390);
});

test("nestedScrollTakesWheelUp lets a scrolled inner box take the wheel, not the transcript", () => {
  const scroller = { scrollTop: 900, scrollHeight: 2000, clientHeight: 600, parentElement: null };
  const bubble = { scrollTop: 0, scrollHeight: 300, clientHeight: 300, parentElement: scroller };
  const output = { scrollTop: 120, scrollHeight: 800, clientHeight: 240, parentElement: bubble };
  const line = { scrollTop: 0, scrollHeight: 20, clientHeight: 20, parentElement: output };
  const style = (overflow) => (node) => (node === output ? overflow : "visible");
  // Wheel over command output that can still scroll up: the output takes it.
  assert.equal(nestedScrollTakesWheelUp(line, scroller, style("auto")), true);
  // Output already at its top: the wheel scrolls the transcript.
  output.scrollTop = 0;
  assert.equal(nestedScrollTakesWheelUp(line, scroller, style("auto")), false);
  // Clipped but not scrollable (overflow hidden) never takes the wheel.
  output.scrollTop = 120;
  assert.equal(nestedScrollTakesWheelUp(line, scroller, style("hidden")), false);
  // The transcript itself is never treated as a nested box.
  assert.equal(nestedScrollTakesWheelUp(scroller, scroller, () => "auto"), false);
  assert.equal(nestedScrollTakesWheelUp(null, scroller, () => "auto"), false);
});
