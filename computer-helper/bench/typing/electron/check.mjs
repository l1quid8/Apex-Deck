// The typing bench's check on itself. Before a run trusts its own grading, this
// replays known sequences in the real page, and the real fixture server grades
// each one. run.mjs stops if any is graded differently from how it should be, so
// a bench that would pass typing the app never received prints no numbers at all.
//
// Started only by run.mjs, from its private copy of Electron, on a throwaway
// profile. Its window is never shown, and nothing here goes through the helper or
// the keyboard: the sequences are the page's own events, fired from inside it.

import { app, BrowserWindow } from "electron";
import { createHash } from "node:crypto";

const [url, profile] = process.argv.slice(2);
if (!url || !profile) {
  console.error("usage: check.mjs <fixture-url> <profile-dir>");
  app.exit(2);
}
app.setPath("userData", profile);
app.commandLine.appendSwitch("disable-features", "MediaRouter");

// run.mjs holds the other end of stdin. When it goes away for any reason, so does this.
process.stdin.on("end", () => app.exit(0));
process.stdin.on("error", () => app.exit(0));
process.stdin.resume();

const TEXT = "Deck-check-1-sample-🌍é";
const PART = TEXT.slice(0, 16);

// What can happen to a field, from inside the page.
const IN_PAGE = `window.__bench = {
  field: (name) => document.getElementById(name),
  // Puts text in a field and tells nobody: no event fires. (Set this way, React is not told either.)
  write(name, text) { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(this.field(name), text); },
  // The field's input event, as the browser fires it after a key.
  say(name) { this.field(name).dispatchEvent(new Event("input", { bubbles: true })); },
  // Typing: the field takes one more character and says so, until it holds all of the text.
  type(name, text, from) {
    let held = text.slice(0, from);
    for (const char of text.slice(from)) { held += char; this.write(name, held); this.say(name); }
  },
  submit() { document.querySelector("form").requestSubmit(); },
}; true`;
const q = JSON.stringify;
const type = (field, text = TEXT, from = 0) => `type(${q(field)}, ${q(text)}, ${from})`;
const write = (field, text = TEXT) => `write(${q(field)}, ${q(text)})`;
const say = (field) => `say(${q(field)})`;
const submit = "submit()";

// [field, what happens to it, the steps, the reasons its grade must give]. No reasons is a pass.
const CASES = [
  ...["native", "react", "search"].flatMap((field) => {
    const search = field === "search";
    const sent = search ? [submit] : [];
    const stale = field === "react" ? ["react_state_stale"] : [];
    // The form went while the field's events had not carried the text.
    const unheard = search ? ["submit_before_input"] : [];
    return [
      [field, "typed in full", [type(field), ...sent], []],
      [field, "written with no event", [write(field), ...sent], ["no_input_events", ...stale, ...unheard]],
      [field, "part typed, the rest written with no event", [type(field, PART), write(field), ...sent], ["input_value_mismatch", ...stale, ...unheard]],
      // Straight after text the page never heard about: the next trial still has to start clean.
      [field, "left alone", [], ["no_input_events", "dom_value_mismatch", ...stale, ...(search ? ["no_submit"] : [])]],
    ];
  }),
  ["native", "written with no event, while another field fires one", [write("native"), write("search", "x"), say("search")], ["no_input_events", "other_field_changed"]],
  ["native", "typed in full, and the form was submitted", [type("native"), submit], ["unexpected_submit"]],
  ["search", "typed in full, never submitted", [type("search")], ["no_submit"]],
  ["search", "submitted before the last of the text", [type("search", PART), submit, type("search", TEXT, PART.length)], ["submitted_value_mismatch", "submit_before_input"]],
  // Everything ends up right, but the form went while the app had heard nothing.
  ["search", "written with no event and submitted, and only then heard", [write("search"), submit, say("search")], ["submit_before_input"]],
  ["search", "typed in full, submitted twice", [type("search"), submit, submit], ["submit_repeated"]],
];

async function ask(path, body) {
  const res = await fetch(`${url}${path}`, body && { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const reply = await res.json();
  if (res.status !== 200) throw new Error(`${path.split("?")[0]} answered ${res.status} ${reply.error ?? ""}`.trim());
  return reply;
}

app.whenReady().then(async () => {
  const win = new BrowserWindow({
    width: 400,
    height: 400,
    show: false,
    webPreferences: { contextIsolation: true, nodeIntegration: false, spellcheck: false, backgroundThrottling: false },
  });
  await win.loadURL(url);
  await win.webContents.executeJavaScript(IN_PAGE);
  const expected = { len: TEXT.length, hash: createHash("sha256").update(TEXT, "utf8").digest("hex") };
  const graded = [];
  for (const [field, what, steps, want] of CASES) {
    try {
      const { trial } = await ask("arm", { field, expected });
      await win.webContents.executeJavaScript(`${steps.map((step) => `__bench.${step};`).join(" ")} true`);
      graded.push({ field, what, want, got: (await ask(`score?trial=${trial}`)).reasons });
    } catch (error) {
      // A case that cannot be run is as wrong as one graded wrongly, and the page is in no
      // known state after it, so the check ends here.
      graded.push({ field, what, want, got: null, error: String(error?.message ?? error) });
      break;
    }
  }
  console.log(`checked ${JSON.stringify(graded)}`);
  app.exit(0);
}).catch((error) => {
  console.error(String(error?.stack ?? error));
  app.exit(1);
});
