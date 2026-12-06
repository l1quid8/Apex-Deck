import test from "node:test";
import assert from "node:assert/strict";
import { lastReply, folderCopyText, COPIED } from "../src/threadCopy.ts";
import { threadStatusOf } from "../src/composerStatus.ts";

const msg = (seq, speaker, text) => ({ seq, speaker, text });

test("the last reply is the newest bot message, not yours", () => {
  const t = [msg(1, { kind: "human" }, "hi"), msg(2, { kind: "bot", id: "a" }, "first"), msg(3, { kind: "bot", id: "b" }, "second"), msg(4, { kind: "human" }, "thanks")];
  assert.equal(lastReply(t), "second");
  assert.equal(lastReply([msg(1, { kind: "human" }, "hi")]), "");
});

test("a server folder copies with its SSH destination; a Mac folder copies as is", () => {
  assert.equal(folderCopyText("/root/apex-deck", "root@hetzner-eu"), "root@hetzner-eu:/root/apex-deck");
  assert.equal(folderCopyText("/Users/t/apex-deck"), "/Users/t/apex-deck");
  assert.equal(folderCopyText("", "root@hetzner-eu"), "");
});

test("the copy labels name what was copied", () => {
  assert.equal(COPIED.markdown, "the thread as Markdown");
  assert.equal(COPIED.path, "the folder path");
});

test("a thread's status names who is in it", () => {
  const s = threadStatusOf([{ id: "a", display_name: "Jigga" }, { id: "b", display_name: "Codex" }], [], []);
  assert.deepEqual(s.who, ["Jigga", "Codex"]);
});

test("Copy › last reply leaves out the Git receipt, as the screen does", () => {
  const t = [msg(1, { kind: "bot", id: "a" }, "Fixed.\nDeck built 45e28cc.")];
  assert.equal(lastReply(t), "Fixed.");
});
