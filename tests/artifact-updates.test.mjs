import test from "node:test";
import assert from "node:assert/strict";
import { updateArtifacts } from "../src/artifactUpdates.ts";
import { EMPTY_ARTIFACTS, pinMedia, removeArtifact } from "../src/artifacts.ts";

const phone = { kind: "audio", path: "/work/phone.mp3", by: null };
const mac = { kind: "video", path: "/work/mac.mp4", by: null };

test("a Mac save that races a phone pin retries without losing either pin", async () => {
  let disk = { revision: "missing", file: null };
  const revisions = [];
  const store = {
    artifactsLoadVersioned: async () => disk,
    artifactsSaveVersioned: async (room, file, revision) => {
      assert.equal(room, "thread");
      revisions.push(revision);
      if (revisions.length === 1) {
        disk = { revision: "phone", file: pinMedia(EMPTY_ARTIFACTS, phone, 1, "phone").file };
      }
      if (revision !== disk.revision) return { status: "conflict", ...disk };
      disk = { revision: "both", file };
      return { status: "saved", ...disk };
    },
  };
  const result = await updateArtifacts(store, "thread", (file) => {
    const pin = pinMedia(file, mac, 2, "mac");
    return { file: pin.file, value: pin.artifactId };
  });
  assert.deepEqual(revisions, ["missing", "phone"]);
  assert.deepEqual(disk.file.artifacts.map((artifact) => artifact.id), ["phone", "mac"]);
  assert.equal(result.value, "mac");
});

test("a removal that races the same removal does not write again", async () => {
  const original = pinMedia(EMPTY_ARTIFACTS, phone, 1, "phone").file;
  const remaining = pinMedia(EMPTY_ARTIFACTS, mac, 2, "mac").file;
  let attempts = 0;
  const result = await updateArtifacts({
    artifactsLoadVersioned: async () => ({ revision: "old", file: original }),
    artifactsSaveVersioned: async () => {
      assert.equal(++attempts, 1);
      return { status: "conflict", revision: "new", file: remaining };
    },
  }, "thread", (file) => ({ file: removeArtifact(file, "phone"), value: undefined }));
  assert.equal(attempts, 1);
  assert.deepEqual(result.file, remaining);
});

test("legacy and unreadable loads never fall back to an unconditional save", async () => {
  for (const raw of [null, EMPTY_ARTIFACTS, { revision: "damaged", file: { broken: true } }]) {
    let saves = 0;
    await assert.rejects(updateArtifacts({
      artifactsLoadVersioned: async () => raw,
      artifactsSaveVersioned: async () => { saves++; },
    }, "thread", (file) => ({ file: pinMedia(file, phone, 1, "phone").file, value: undefined })));
    assert.equal(saves, 0);
  }
});
