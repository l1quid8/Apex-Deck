import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { modelSetting, modelWords, readReplyNames, replyHeading } from "../src/replyNames.ts";
import { loadPhoneReplyNames, savePhoneReplyNames } from "../src/phone/appearance.ts";
import { planRefreshEvery } from "../src/plans.ts";

test("a reply is headed by its agent, its model or both", () => {
  assert.deepEqual(replyHeading("name", "Muck", "Latest Opus"), { title: "Muck", subtitle: null });
  assert.deepEqual(replyHeading("model", "Muck", "Latest Opus"), { title: "Latest Opus", subtitle: null });
  assert.deepEqual(replyHeading("both", "Muck", "Latest Opus"), { title: "Muck", subtitle: "Latest Opus" });
});

test("a reply that names no model shows its agent whatever is chosen", () => {
  for (const shown of ["name", "model", "both"]) assert.deepEqual(replyHeading(shown, "Muck", modelWords(undefined)), { title: "Muck", subtitle: null });
});

test("models read in words, and an unknown one as it was typed", () => {
  assert.equal(modelWords("opus"), "Latest Opus");
  assert.equal(modelWords("grok-4.7"), "Grok 4.7", "found without the agent's own groups, as after it changed tools");
  assert.equal(modelWords("some/new-model"), "some/new-model");
  assert.equal(modelWords("x", [{ label: "Yours", models: [{ id: "x", label: "Model X" }] }]), "Model X");
  assert.equal(modelWords(""), "Default model");
  assert.equal(modelWords(null), null);
});

test("an agent's setting reads the way its replies record it", () => {
  assert.equal(modelSetting({ backend: { kind: "agent", tool: "claude_code", model: " opus " } }), "opus");
  assert.equal(modelSetting({ backend: { kind: "agent", tool: "codex", model: null } }), "");
  assert.equal(modelSetting({ backend: { kind: "cli", program: "x", args: [] } }), null);
  assert.equal(modelSetting(undefined), null);
});

test("the phone keeps its own choice and falls back to agent names", () => {
  const saved = new Map();
  const storage = { getItem: (key) => saved.get(key) ?? null, setItem: (key, value) => saved.set(key, value) };
  assert.equal(loadPhoneReplyNames(storage), "name");
  assert.equal(savePhoneReplyNames(storage, "both"), true);
  assert.equal(loadPhoneReplyNames(storage), "both");
  assert.equal(readReplyNames("everything"), "name");
  assert.equal(savePhoneReplyNames({ setItem: () => { throw new Error("full"); } }, "model"), false);
});

const phone = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
const pane = readFileSync(new URL("../src/ChatPane.tsx", import.meta.url), "utf8");
const css = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");
const themes = readFileSync(new URL("../src/phone/phone-themes.css", import.meta.url), "utf8");

test("plans are read again while a chat is on screen, on the desktop and the phone", () => {
  assert.equal(planRefreshEvery(true), 60_000);
  assert.equal(planRefreshEvery(false), 300_000);
  assert.match(pane, /setInterval\(refresh, planRefreshEvery\(busy\)\)/);
  assert.match(phone, /backend\.roomRefreshPlans\(plansFor\)/);
  assert.match(phone, /setInterval\(refresh, planRefreshEvery\(plansBusy\)\)/);
});

test("reloading a thread on the phone keeps the usage already shown", () => {
  const applied = phone.slice(phone.indexOf("const applyState"), phone.indexOf("const holdRefresh"));
  assert.match(applied, /plans: current\.plans, credits: current\.credits/);
});

test("an agent's menu on the phone is outlined in its color all the way round, in every theme", () => {
  const sheet = css.slice(css.indexOf(".ph-agent-pull-sheet {"));
  assert.match(sheet.slice(0, sheet.indexOf("}")), /border: 1px solid var\(--agent-color, var\(--line\)\);/);
  assert.match(themes, /\[data-deck-theme="glass"\] \.ph-app \.ph-sheet\.ph-agent-pull-sheet \{ border-color: var\(--agent-color/);
});

test("an agent's menu on the phone hides its scrollbar and prevents sideways overflow", () => {
  const body = css.slice(css.indexOf(".ph-agent-pull-sheet > .ph-sheet-body {"));
  const block = body.slice(0, body.indexOf("}"));
  assert.match(block, /overflow-x:\s*hidden;/);
  assert.match(block, /scrollbar-width:\s*none;/);
  assert.match(block, /overflow-wrap:\s*anywhere;/);
  assert.match(css, /\.ph-agent-pull-sheet > \.ph-sheet-body::-webkit-scrollbar\s*\{\s*display:\s*none;\s*\}/);
  assert.match(css, /\.ph-meters\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\);/);
  assert.match(css, /\.ph-speed\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\);/);
});

test("an agent's menu on the phone shows a short status instead of raw command text", () => {
  const start = phone.indexOf("<BotSheet ");
  const end = phone.indexOf("/>", start);
  const block = phone.slice(start, end);
  assert.match(block, /status=\{asking \? "Waiting for you" : turn \? `\$\{room\.plan \? "Planning" : "Working"\} · \$\{elapsed\(/);
  assert.doesNotMatch(block, /toolLine\(turnWords\(/);
});

test("agent and model names sit side by side with a dot separator", () => {
  const desktopCss = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  assert.match(pane, /className="speaker-sep"[^>]*>·<\/span><small className="speaker-model">\{subtitle\}<\/small>/);
  assert.match(phone, /className="ph-by-sep"[^>]*>·<\/span><small>\{subtitle\}<\/small>/);
  assert.match(desktopCss, /\.speaker\s*\{[^}]*display:\s*flex;/);
  assert.match(desktopCss, /\.speaker-model\s*\{[^}]*color:\s*var\(--muted\);/);
  assert.match(phone, /<span className="ph-by-text"><span className="ph-by-name">\{title\}<\/span>/);
  assert.match(css, /\.ph-by-text\s*\{[^}]*display:\s*flex;/);
  assert.match(css, /\.ph-by small\s*\{[^}]*text-overflow:\s*ellipsis;/);
});

// The avatar beside a reply's name is a <span class="identicon"> too, the first child of .ph-by. A rule
// for `.ph-by > span` reaches it and beats `.identicon-pattern { display: grid }`, so its squares collapse
// to nothing and the avatar draws as an empty box (build 80). Name and model have their own class.
test("nothing styles every span in a reply heading, so the avatar keeps its squares", () => {
  for (const sheet of [css, themes]) assert.doesNotMatch(sheet, /\.ph-by\s*>?\s*span\b/);
});

// Every reply heading on the phone, the agent's working turn included, puts its name in .ph-by-text,
// or the name loses its agent colour (default and Clay themes) once `.ph-by > span` is gone.
test("every phone reply heading puts the name in ph-by-text", () => {
  const sources = ["../src/phone/PhoneApp.tsx", "../src/phone/AssistantWorkingTurn.tsx"].map((file) => readFileSync(new URL(file, import.meta.url), "utf8"));
  for (const source of sources) {
    const headings = source.match(/className="ph-by"[^\n]*?<\/div>/g) ?? [];
    assert.ok(headings.length > 0);
    for (const heading of headings) assert.match(heading, /<(?:Avatar|AssistantWorkspaceAvatar) [^>]*\/><span className="ph-by-text">/);
  }
});
