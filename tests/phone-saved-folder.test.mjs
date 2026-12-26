import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createFolderUnsupported, plainListing } from "../src/typedPath.ts";
import { namedPlace, placeInThread } from "../src/transcriptPlace.ts";
import { addFolders } from "../src/workspaces.ts";

// The phone app's own code for a picked folder, a new one, and where a thread opens, over small stand-ins.
const { transform } = createRequire(import.meta.url)("sucrase");
const phone = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const between = (from, to) => { const at = phone.indexOf(from), end = phone.indexOf(to, at); assert.ok(at > 0 && end > at, from); return phone.slice(at, end); };
const build = (source, scope, name) => new Function(...Object.keys(scope), `${transform(source, { transforms: ["typescript"] }).code}\nreturn ${name};`)(...Object.values(scope));
const hostOf = (workspace) => workspace.hostId ?? "local";

/** Save D:\new for `pane`, on a Mac whose saved list holds `panes`. */
async function save({ pane, then, panes = [] }) {
  const log = [];
  const scope = {
    phoneHost: () => ({ backend: {} }), folderName: () => "new", workspaceHost: hostOf, addFolders,
    changeProject: async (_backend, project) => ({ ...project, path: `\\\\?\\${project.path}` }),
    saveSession: async (change) => change({ workspaces: [], panes }),
    setBrowse: () => log.push("closed"), setNotice: (words) => log.push(["notice", words]),
    forkTo: async (source, target) => log.push(["fork", source.title, target.path]), choose: (source) => log.push(["ask", source.title]),
    startIn: () => log.push("start"), pointDraft: () => log.push("draft"),
  };
  await build(between("  async function saveFolder(", "  /** An unsent draft has no room yet"), scope, "saveFolder")({ hostId: "pc", projectName: null, pane, then }, "D:\\new");
  return log;
}

test("a new folder forks the thread it was picked for, also one the Mac's list lacks or has twice", async () => {
  const mine = { id: "t", title: "Mine", workspaceId: "w" };
  const forked = ["closed", ["fork", "Mine", "\\\\?\\D:\\new"]];
  assert.deepEqual(await save({ pane: mine, then: "fork" }), forked);
  assert.deepEqual(await save({ pane: mine, then: "fork", panes: [{ id: "t", title: "Another computer's", workspaceId: "v" }] }), forked);
  assert.deepEqual(await save({ pane: mine }), ["closed", ["ask", "Mine"]]);
  assert.deepEqual(await save({ pane: null, then: "start" }), ["closed", "start"]);
  assert.deepEqual(await save({ pane: null }), ["closed", "draft"]);
});

test("a folder made on one machine never shows in the sheet for another", async () => {
  let browse = { hostId: "pc", listing: { path: "D:\\" }, error: "" }, answer;
  const browseAsk = { current: 0 }, state = { creating: true, busy: false };
  const make = build(between("  async function makeFolder(", "  async function openBrowse("), {
    browseAsk, createFolderBusy: false, createFolderUnsupported, plainListing, linkOf: () => null, words: String, setCreateFolderUnsupportedHost() {}, setNewFolderName() {},
    phoneHost: () => ({ backend: { createFolder: () => new Promise((resolve) => { answer = resolve; }) } }),
    setBrowse: (change) => { browse = change(browse); }, setCreatingFolder: (on) => { state.creating = on; }, setCreateFolderBusy: (on) => { state.busy = on; },
  }, "makeFolder");
  const made = { path: "\\\\?\\D:\\new", parent: "\\\\?\\D:\\", folders: [], files: [] };
  const first = make(browse, "new");
  assert.equal(state.busy, true);
  answer(made); await first;
  assert.deepEqual([browse.path, state], ["D:\\new", { creating: false, busy: false }]);
  const second = make(browse, "new");
  browseAsk.current++;
  const other = browse = { hostId: "mac", listing: { path: "/Users/me" }, error: "" };
  answer(made); await second;
  assert.deepEqual([browse, state.busy], [other, false]);
});

test("a place found in the phone's kept copy is checked again once the machine's own copy is here", () => {
  const code = between("  const restoredFor = useRef", "  // Reply decision cards (");
  const said = (seq, originSeq = seq) => ({ seq, originSeq });
  const open = (kept, fresh) => {
    const places = new Map([["mac\u0000t", namedPlace({ seq: 5, gap: 10 }, [said(4), said(5)])]]), refs = [], followed = [], moved = [];
    const draw = (props) => {
      let at = 0;
      const scope = {
        useRef: (value) => refs[at++] ??= { current: value }, useLayoutEffect: (run) => { run(); }, chatRef: { current: {} }, jumpingRef: { current: false },
        placeKey: "mac\u0000t", places, placeInThread, namedPlace, readReadingPlace: () => null, applyReadingPlace: (_box, place) => moved.push(place.seq) > 0,
        props: { load: null, onScrolled: (end) => followed.push(end), ...props },
      };
      build(code, scope, "0");
    };
    draw({ loaded: true, stale: true, messages: kept });
    draw({ loaded: true, stale: false, messages: fresh });
    draw({ loaded: true, stale: false, messages: [...fresh, said(9, 20)] });
    return { moved, followed };
  };
  const kept = [said(4), said(5), said(6)];
  assert.deepEqual(open(kept, kept), { moved: [5], followed: [false] }, "the same reply is still there");
  assert.deepEqual(open(kept, [said(4), said(5, 9)]), { moved: [5], followed: [false, true] }, "another reply took its number");
  assert.deepEqual(open(kept, [said(4)]), { moved: [5], followed: [false, true] }, "it was taken back");
});
