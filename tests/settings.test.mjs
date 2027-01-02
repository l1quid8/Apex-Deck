import test from "node:test";
import assert from "node:assert/strict";
import { DEFAULT_SETTINGS, readSettings, keyNamesIn, keyNameFor } from "../src/settings.ts";
import { BUILTIN_SKINS, DEFAULT_APPEARANCE } from "../src/themes.ts";

test("no settings file gives the defaults", () => {
  assert.deepEqual(readSettings(null), DEFAULT_SETTINGS);
  assert.deepEqual(readSettings("broken"), DEFAULT_SETTINGS);
});

test("saved values are kept", () => {
  const saved = { version: 1, disabledProviders: ["grok"], newThread: { policy: "round_robin", max_bot_hops: 5, status_emojis: true }, newBotAccess: "ask", userName: "Tyler", userNickname: "Ty", terminal: { fontSize: 15, scrollback: 10000 }, preview: { openExternally: ["github.com"] }, confirmSteer: false, statusEmojis: true, codeRunButtons: false, replyNames: "both", threadPulls: false, botChips: { tool: false, effort: true, usage: false }, thinkingIndicator: { shape: "torus", random: true, hex: "#00FF88", cycle: false } };
  assert.deepEqual(readSettings(saved), { ...saved, apexCodeMode: "auto", reasoningIcon: "chess" });
});

test("Apex Code Mode defaults to Auto and preserves only Auto or Off", () => {
  assert.equal(readSettings(null).apexCodeMode, "auto");
  assert.equal(readSettings({ apexCodeMode: "off" }).apexCodeMode, "off");
  assert.equal(readSettings({ apexCodeMode: "auto" }).apexCodeMode, "auto");
  for (const apexCodeMode of [false, "prefer", null, 0]) {
    assert.equal(readSettings({ apexCodeMode }).apexCodeMode, "auto");
  }
});

test("values that make no sense fall back one by one", () => {
  const read = readSettings({ disabledProviders: ["codex", 4], newThread: { policy: "loudest", max_bot_hops: 99 }, newBotAccess: "root", terminal: { fontSize: 3, scrollback: 123 } });
  assert.deepEqual(read.disabledProviders, ["codex"]);
  assert.equal(read.newThread.policy, "mention");
  assert.equal(read.newThread.max_bot_hops, 10);
  assert.equal(read.newBotAccess, "read");
  assert.equal(read.terminal.fontSize, 10);
  assert.equal(read.terminal.scrollback, 5000);
});

test("unlimited rounds are kept as null", () => {
  assert.equal(readSettings({ newThread: { policy: "mention", max_bot_hops: null } }).newThread.max_bot_hops, null);
  assert.equal(readSettings({ newThread: { policy: "mention", max_bot_hops: 5 } }).newThread.max_bot_hops, 5);
});

test("the provider list older versions kept in the session file is carried over once", () => {
  assert.deepEqual(readSettings(null, ["aider"]).disabledProviders, ["aider"]);
  // A settings file, once saved, wins over the old copy.
  assert.deepEqual(readSettings({ disabledProviders: [] }, ["aider"]).disabledProviders, []);
});

test("key names are collected from saved agents, once each and sorted", () => {
  const api = (env) => ({ backend: { kind: "open_ai_compatible", base_url: "", model: "", api_key_env: env } });
  const names = keyNamesIn([api("OPENROUTER_API_KEY"), api("ANTHROPIC_API_KEY"), api("OPENROUTER_API_KEY"), api(null), api("  "), { backend: { kind: "scripted" } }]);
  assert.deepEqual(names, [{ name: "ANTHROPIC_API_KEY", uses: 1 }, { name: "OPENROUTER_API_KEY", uses: 2 }]);
});

test("hosts to open in the browser are kept lower case, once each", () => {
  assert.deepEqual(readSettings({ preview: { openExternally: ["GitHub.com", "github.com", 4, " "] } }).preview.openExternally, ["github.com"]);
  assert.deepEqual(readSettings({ preview: "broken" }).preview.openExternally, []);
});

test("bot chips show everything until a part is turned off", () => {
  assert.deepEqual(DEFAULT_SETTINGS.botChips, { tool: true, effort: true, usage: true });
  assert.deepEqual(readSettings({ botChips: { tool: false } }).botChips, { tool: false, effort: true, usage: true });
  assert.deepEqual(readSettings({ botChips: { tool: "no", usage: 0 } }).botChips, { tool: true, effort: true, usage: true }, "only true or false count");
});

test("run buttons on code blocks are on until turned off", () => {
  assert.equal(DEFAULT_SETTINGS.codeRunButtons, true);
  assert.equal(readSettings({}).codeRunButtons, true, "an older file without the key keeps them on");
  assert.equal(readSettings({ codeRunButtons: false }).codeRunButtons, false);
  assert.equal(readSettings({ codeRunButtons: "no" }).codeRunButtons, true, "only true or false count");
  assert.equal(readSettings({}).replyNames, "name", "an older file keeps showing agent names");
  assert.equal(readSettings({ replyNames: "model" }).replyNames, "model");
  assert.equal(readSettings({ replyNames: "loud" }).replyNames, "name");
});

test("pull requests under thread titles show until turned off", () => {
  assert.equal(DEFAULT_SETTINGS.threadPulls, true);
  assert.equal(readSettings({}).threadPulls, true, "an older file without the key keeps them");
  assert.equal(readSettings({ threadPulls: false }).threadPulls, false);
  assert.equal(readSettings({ threadPulls: "no" }).threadPulls, true, "only true or false count");
});

test("status emojis are off by default and survive a read", () => {
  assert.equal(DEFAULT_SETTINGS.statusEmojis, false);
  assert.equal(DEFAULT_SETTINGS.newThread.status_emojis, false);
  assert.equal(readSettings({}).statusEmojis, false, "an older file without the key keeps emojis off");
  assert.equal(readSettings({}).newThread.status_emojis, false);
  const on = readSettings({ statusEmojis: true, newThread: { policy: "mention", max_bot_hops: null, status_emojis: true } });
  assert.equal(on.statusEmojis, true);
  assert.equal(on.newThread.status_emojis, true);
  assert.equal(readSettings({ statusEmojis: true }).newThread.status_emojis, true, "the default copies into new threads");
  assert.equal(readSettings({ newThread: { status_emojis: true } }).statusEmojis, true, "an older per-thread copy is read");
  assert.equal(readSettings({ statusEmojis: "yes", newThread: { status_emojis: "yes" } }).statusEmojis, false, "junk falls back to off");
  assert.equal(readSettings({ statusEmojis: true, confirmSteer: false }).confirmSteer, false, "other settings are untouched");
});

test("a provider's key name comes from its address", () => {
  assert.equal(keyNameFor("https://api.venice.ai/api/v1"), "VENICE_API_KEY");
  assert.equal(keyNameFor("https://openrouter.ai/api/v1"), "OPENROUTER_API_KEY");
  assert.equal(keyNameFor("https://api.openai.com/v1"), "OPENAI_API_KEY");
  assert.equal(keyNameFor("https://api.x.ai/v1"), "XAI_API_KEY");
  assert.equal(keyNameFor("https://api.together-ai.com/v1"), "TOGETHER_AI_API_KEY");
  for (const local of ["http://localhost:11434/v1", "http://127.0.0.1:1234/v1", "http://[::1]:8080", "http://box.local/v1", "", "not a url"]) assert.equal(keyNameFor(local), "", local);
});

const userSkin = { format: "apex-glass-playground", version: 2, name: "Saved tide", appearance: { ...BUILTIN_SKINS[2].appearance } };
const savedAppearance = { current: userSkin, saved: [userSkin] };

test("defaults keep the pre-appearance settings shape and appearance is opt-in", () => {
  assert.equal("appearance" in DEFAULT_SETTINGS, false);
  assert.deepEqual(readSettings(null), DEFAULT_SETTINGS);
  const read = readSettings({ ...DEFAULT_SETTINGS, appearance: savedAppearance }).appearance;
  assert.deepEqual(read.current, savedAppearance.current);
  assert.deepEqual(read.saved, savedAppearance.saved);
  // migration adds colorMode
  assert.ok(read.colorMode);
});

test("invalid current appearance falls back while valid saved skins are salvaged", () => {
  const read = readSettings({ appearance: { current: { ...userSkin, appearance: { ...userSkin.appearance, hue: 900 } }, saved: [userSkin, null, { ...userSkin, appearance: { ...userSkin.appearance, flat: "yes" } }] } });
  assert.deepEqual(read.appearance.current, { format: "apex-glass-playground", version: 2, name: "Classic", appearance: DEFAULT_APPEARANCE });
  assert.deepEqual(read.appearance.saved, [userSkin]);
  // colorMode migration adds explicit field but must not break fallback
  assert.ok(['light','dark','system'].includes(read.appearance.colorMode));
});

test("saved skin gallery is capped at 50 valid normalized skins", () => {
  const skins = Array.from({ length: 55 }, (_, i) => ({ ...userSkin, name: `Skin ${i}` }));
  const read = readSettings({ appearance: { current: userSkin, saved: skins } });
  assert.equal(read.appearance.saved.length, 50);
  assert.equal(read.appearance.saved[0].name, "Skin 0");
  assert.equal(read.appearance.saved.at(-1).name, "Skin 49");
});

test("malformed appearance containers are ignored without changing other settings", () => {
  for (const appearance of [null, "bad", [], { current: "bad", saved: "bad" }]) {
    const read = readSettings({ confirmSteer: false, appearance });
    assert.equal(read.confirmSteer, false);
    if (appearance && appearance.current === "bad") assert.deepEqual(read.appearance.current.appearance, DEFAULT_APPEARANCE);
    else assert.equal("appearance" in read, false);
  }
});

test("a leftover interactive-answers flag is ignored; cards are always on", () => {
  assert.equal("interactiveAnswers" in readSettings(null), false);
  assert.equal("interactiveAnswers" in readSettings({ interactiveAnswers: true }), false);
});

test("all twelve chip styles survive saving and loading without losing display preferences", () => {
  for (const style of ['dashed', 'tinted', 'stamp', 'stack', 'mono', 'ticket', 'keycap', 'tab', 'ledger', 'terminal', 'tiles', 'two-line']) {
    const settings = readSettings({ botChips: { style, tool: false, effort: false, usage: false } });
    assert.equal(settings.botChips.style, style);
    assert.deepEqual(readSettings(JSON.parse(JSON.stringify(settings))), settings);
    assert.equal(settings.botChips.usage, false);
  }
});

test("unknown chip styles fall back to Classic without resetting other preferences", () => {
  for (const style of ['whisper', 'signal', '__proto__', '', null, 12, {}, []]) {
    const chips = readSettings({ botChips: { style, usage: false } }).botChips;
    assert.equal(chips.style, undefined);
    assert.equal(chips.usage, false);
  }
  assert.equal(readSettings({ botChips: { style: 'classic' } }).botChips.style, 'classic');
});
