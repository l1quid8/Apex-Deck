import test from "node:test";
import assert from "node:assert/strict";
import { EMPTY_ARTIFACTS, MAX_SOURCE, addArtifact, codeChoices, pinMedia, readArtifacts, readMediaRef, removeArtifact } from "../src/artifacts.ts";
import { readArtifacts as readBeforeMedia } from "./fixtures/artifacts-before-media.ts";
import { pinOnHost, removeOnHost } from "../src/media/artifactPins.ts";
import { outputsFromArtifacts } from "../src/assistantOutputs.ts";
import { artifactRows, versionLook, versionWords } from "../src/phone/artifactList.ts";

const song = { kind: "audio", path: "/work/out/theme.mp3", by: "forge" };
const clip = { kind: "video", url: "https://cdn.example.com/clip.mp4" };
const tube = { kind: "embed", url: "https://www.youtube.com/watch?v=abc" };
const page = { source: "<title>Page</title>", by: "ada", seq: 2, at: 1000 };

/** Saved and read back, the way a restart sees it. */
const roundTrip = (file) => readArtifacts(JSON.parse(JSON.stringify(file)));

test("a pin keeps a reference and a title, never the file", () => {
  const out = pinMedia(EMPTY_ARTIFACTS, song, 5000, "p1");
  assert.equal(out.added, true);
  assert.deepEqual(out.file.artifacts[0], {
    id: "p1", title: "theme.mp3", kind: "audio",
    versions: [{ n: 1, source: "/work/out/theme.mp3", by: "forge", seq: null, at: 5000, media: song }],
  });
  assert.ok(JSON.stringify(out.file).length < 400, "the saved file stays small");
});

test("pinned media survives a restart, beside code artifacts", () => {
  let file = addArtifact(EMPTY_ARTIFACTS, "code", "html", page).file;
  for (const [i, item] of [song, clip, tube, { kind: "image", path: "/a/shot.png", by: null }].entries()) file = pinMedia(file, item, 2000 + i, `p${i}`).file;
  const back = roundTrip(file);
  assert.deepEqual(back, file);
  assert.deepEqual(back.artifacts.map((a) => a.kind), ["html", "audio", "video", "embed", "image"]);
  assert.equal(back.artifacts[4].versions[0].media.by, null, "the person's own attachment has no agent");
});

test("pinning the same media twice opens the one already there", () => {
  const first = pinMedia(EMPTY_ARTIFACTS, song, 1, "p1");
  const again = pinMedia(first.file, { ...song }, 2, "p2");
  assert.equal(again.added, false);
  assert.equal(again.file, first.file, "nothing is written");
  assert.deepEqual([again.artifactId, again.n], ["p1", 1]);
});

test("the same file reached another way is a new version of the same artifact", () => {
  let out = pinMedia(EMPTY_ARTIFACTS, song, 1, "p1");
  out = pinMedia(out.file, { ...song, by: "thadious" }, 2, "p2");
  assert.deepEqual([out.added, out.artifactId, out.n], [true, "p1", 2]);
  assert.equal(out.file.artifacts.length, 1);
  assert.deepEqual(out.file.artifacts[0].versions.map((v) => v.by), ["forge", "thadious"]);
  // Pinning the first again opens v1 rather than adding a third.
  const back = pinMedia(out.file, song, 3, "p3");
  assert.deepEqual([back.added, back.n], [false, 1]);
  // A different kind, or an address instead of a path, is not the same artifact.
  assert.equal(pinMedia(out.file, { kind: "video", path: song.path, by: "forge" }, 4, "p4").artifactId, "p4");
});

test("an embed and a direct link to the same address are two pins", () => {
  const a = pinMedia(EMPTY_ARTIFACTS, { kind: "video", url: tube.url }, 1, "a");
  const b = pinMedia(a.file, tube, 2, "b");
  assert.equal(b.file.artifacts.length, 2);
});

test("removing a pin only takes the entry out", () => {
  const file = pinMedia(addArtifact(EMPTY_ARTIFACTS, "code", "html", page).file, song, 1, "p1").file;
  const next = removeArtifact(file, "p1");
  assert.deepEqual(next.artifacts.map((a) => a.id), ["code"]);
  assert.equal(removeArtifact(next, "missing"), next, "an unknown id changes nothing");
});

test("a damaged or unsafe pin is left out when read, and the rest still load", () => {
  const raw = { version: 1, artifacts: [
    { id: "ok", kind: "audio", title: "Theme", versions: [{ source: "x", media: song }] },
    { id: "wrong-kind", kind: "image", title: "x", versions: [{ source: "", media: song }] },
    { id: "script", kind: "video", title: "x", versions: [{ source: "", media: { kind: "video", url: "javascript:alert(1)" } }] },
    { id: "file-url", kind: "embed", title: "x", versions: [{ source: "", media: { kind: "embed", url: "file:///etc/passwd" } }] },
    { id: "no-ref", kind: "image", title: "x", versions: [{ source: "/a.png" }] },
    { id: "huge", kind: "image", title: "x", versions: [{ source: "", media: { kind: "image", path: `/${"a".repeat(5000)}.png` } }] },
    { id: "code", kind: "html", title: "Page", versions: [{ source: "<p>" }] },
  ] };
  const file = readArtifacts(raw);
  assert.deepEqual(file.artifacts.map((a) => a.id), ["ok", "code"]);
  // A pin's source is always its place, whatever the file said.
  assert.equal(file.artifacts[0].versions[0].source, song.path);
  assert.equal(readMediaRef({ kind: "embed", path: "/x" }), null, "an embed is always an address");
  assert.deepEqual(readMediaRef({ kind: "image", path: "/x.png", by: "", bytes: "AAAA" }), { kind: "image", path: "/x.png", by: null }, "extra fields are not kept");
});

test("an older Deck reads a file with pins: code still opens, pins are skipped, nothing throws", () => {
  let file = addArtifact(EMPTY_ARTIFACTS, "code", "html", page).file;
  file = pinMedia(file, song, 1, "p1").file;
  file = pinMedia(file, tube, 2, "p2").file;
  const older = readBeforeMedia(JSON.parse(JSON.stringify(file)));
  assert.deepEqual(older.artifacts.map((a) => a.id), ["code"]);
  assert.equal(older.artifacts[0].versions[0].source, page.source);
});

test("this build reads a file an older Deck wrote, unchanged", () => {
  const old = { version: 1, artifacts: [
    { id: "a", kind: "html", title: "Page", versions: [{ n: 1, source: "<p>1</p>", by: "ada", seq: 1, at: 1 }] },
    { id: "d", kind: "design", title: "Board", path: "designs/x/canvas.json", versions: [{ n: 1, source: "{}", by: null, seq: null, at: 2 }] },
    { id: "m", kind: "markdown", title: "Notes", versions: [{ n: 1, source: "# Notes", by: null, seq: null, at: 3 }] },
  ] };
  assert.deepEqual(readArtifacts(old), readBeforeMedia(old));
  assert.deepEqual(readArtifacts(old), old);
});

test("pins never become code targets, and code never matches a pin", () => {
  const file = pinMedia(EMPTY_ARTIFACTS, { kind: "image", path: "/a/x.svg.png", by: null }, 1, "p1").file;
  assert.deepEqual(codeChoices(file, 4, "html", "<p>").targets, []);
  assert.equal(MAX_SOURCE, 512 * 1024, "the source cap is untouched");
});

test("Outputs leave pins out; the phone list names them and where they point", () => {
  let file = addArtifact(EMPTY_ARTIFACTS, "code", "html", page).file;
  file = pinMedia(file, song, 9000, "p1").file;
  assert.deepEqual(outputsFromArtifacts(file, "room").map((o) => o.id), ["artifact:code"]);
  const [row] = artifactRows(file, 9000);
  assert.deepEqual([row.id, row.kind, row.path, row.versions], ["p1", "Audio", song.path, "1 version"]);
  assert.equal(versionLook("audio"), "media");
  assert.equal(versionLook("html"), "frame");
  assert.equal(versionWords(file.artifacts[1], file.artifacts[1].versions[0], 9000), "Audio · pinned · just now");
});

test("the phone pins against a fresh read of the thread's file, so the Mac's changes are kept", async () => {
  const saved = [];
  let disk = addArtifact(EMPTY_ARTIFACTS, "mac", "html", page).file;
  const snapshot = () => ({ revision: String(saved.length), file: structuredClone(disk) });
  const store = {
    artifactsLoadVersioned: async () => snapshot(),
    artifactsSaveVersioned: async (room, next, revision) => {
      if (revision !== snapshot().revision) return { status: "conflict", ...snapshot() };
      saved.push(room);
      disk = next;
      return { status: "saved", ...snapshot() };
    },
  };
  const first = await pinOnHost(store, "room-1", song);
  assert.deepEqual(disk.artifacts.map((a) => a.id), ["mac", first.artifactId]);
  const again = await pinOnHost(store, "room-1", song);
  assert.equal(again.artifactId, first.artifactId);
  assert.deepEqual(saved, ["room-1"], "pinning twice writes once");
  await removeOnHost(store, "room-1", first.artifactId);
  assert.deepEqual(disk.artifacts.map((a) => a.id), ["mac"]);
  const broken = { artifactsLoadVersioned: async () => { throw new Error("offline"); }, artifactsSaveVersioned: async () => { assert.fail("must not write"); } };
  await assert.rejects(pinOnHost(broken, "room-1", song), /offline/);
});
