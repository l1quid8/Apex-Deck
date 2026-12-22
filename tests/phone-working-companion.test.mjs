import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";

register(new URL("./helpers/tsx-loader.mjs", import.meta.url), { parentURL: import.meta.url });
const React = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const { phoneCompanionMode } = await import("../src/phone/phoneCompanion.ts");
const { PhoneWorkingTurn } = await import("../src/phone/PhoneWorkingTurn.tsx");

const noop = () => {};
const turn = (over = {}) => renderToStaticMarkup(React.createElement(PhoneWorkingTurn, {
  name: "Null",
  doing: "Null is thinking…",
  header: React.createElement("span", null, "Null"),
  open: false,
  progressId: "ph-progress-null",
  onToggle: noop,
  time: "4s",
  stepCount: 2,
  asking: false,
  companion: "full",
  onStop: noop,
  ...over,
}));

test("phoneCompanionMode picks full, gentle, waiting and the offline fallback", () => {
  // Thinking and running tools get the full bouncy companion.
  assert.equal(phoneCompanionMode({ asking: false, planning: false, phase: "thinking" }), "full");
  assert.equal(phoneCompanionMode({ asking: false, planning: false, phase: "tool" }), "full");

  // Writing and Plan mode keep the quiet gentle moves.
  assert.equal(phoneCompanionMode({ asking: false, planning: false, phase: "writing" }), "gentle");
  assert.equal(phoneCompanionMode({ asking: false, planning: true, phase: "thinking" }), "gentle");
  assert.equal(phoneCompanionMode({ asking: false, planning: true, phase: "writing" }), "gentle");

  assert.equal(phoneCompanionMode({ asking: false, planning: false, phase: "tool", toolOutsideWindow: true }), "gentle");

  // Waiting for an answer wins over writing and planning.
  assert.equal(phoneCompanionMode({ asking: true, planning: false, phase: "thinking" }), "waiting");
  assert.equal(phoneCompanionMode({ asking: true, planning: false, phase: "writing" }), "waiting");
  assert.equal(phoneCompanionMode({ asking: true, planning: true, phase: "writing" }), "waiting");

  // Offline wins over everything and falls back to the three dots.
  assert.equal(phoneCompanionMode({ asking: true, planning: true, phase: "writing", offline: true }), null);
  assert.equal(phoneCompanionMode({ asking: false, planning: false, phase: "thinking", offline: true }), null);
});

test("the working line shows one particle instead of the three dots", () => {
  const html = turn();
  assert.match(html, /class="lc"/);
  assert.match(html, /data-mode="full"/);
  assert.equal(html.match(/class="thinking-glyph"/g)?.length, 1);
  assert.doesNotMatch(html, /working-dots/);
  assert.match(html, /role="status">Null is thinking…<\/span>/);
  assert.match(html, /aria-label="Null: Null is thinking\. Show progress, 2 steps"/);
  assert.match(html, /class="ph-time">4s</);
  assert.match(html, /aria-label="Stop Null"/);
  assert.match(html, /ph-working-chevron/);
});

test("asking keeps the particle, the amber waiting line and its wording", () => {
  const html = turn({ doing: "Null is waiting for you…", asking: true, companion: "waiting" });
  assert.match(html, /class="ph-working asking"/);
  assert.match(html, /data-mode="waiting"/);
  assert.match(html, /class="thinking-glyph"/);
  assert.match(html, /class="lc-phrase" aria-hidden="true">Null is waiting for you…</);
  assert.doesNotMatch(html, /working-dots/);
});

test("writing keeps the particle beside the truthful wording", () => {
  const html = turn({ doing: "Null is writing…", companion: "gentle" });
  assert.match(html, /data-mode="gentle"/);
  assert.match(html, /class="thinking-glyph"/);
  assert.match(html, /class="lc-phrase" aria-hidden="true">Null is writing…</);
  assert.doesNotMatch(html, /working-dots/);
});

test("work builds up above the working line, as on desktop, and what is queued stays below it", () => {
  const html = turn({
    open: true,
    children: React.createElement("div", { id: "ph-progress-null" }, "Read a file"),
    footer: React.createElement("p", null, "1 queued"),
  });
  const at = (text) => {
    const index = html.indexOf(text);
    assert.ok(index >= 0, `${text} is on the page`);
    return index;
  };
  assert.ok(at("<span>Null</span>") < at("Read a file"), "the name comes first");
  assert.ok(at("Read a file") < at('class="ph-working"'), "then the work, with the working line under it");
  assert.ok(at('class="ph-working"') < at("1 queued"), "then what comes next");
});

test("the arrow points up to where the work opens, and down to fold it away", () => {
  const phone = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");
  assert.match(phone, /\n\.ph-working-chevron \{[^}]*transform: rotate\(180deg\)/);
  assert.match(phone, /\n\.ph-live\.open \.ph-working-chevron \{ transform: none; \}/);
});

test("a turn without a companion keeps the original three-dot fallback", () => {
  for (const companion of [undefined, null]) {
    const html = turn({ companion });
    assert.match(html, /class="working-dots"/);
    assert.match(html, /class="ph-grow ph-ellipsis" role="status">Null is thinking…</);
    assert.doesNotMatch(html, /class="lc"/);
  }
});

test("the particle stays tied to the wording size on phone as on desktop", () => {
  const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  const glyph = readFileSync(new URL("../src/thinkingGlyph.css", import.meta.url), "utf8");
  const phone = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");

  assert.match(styles.match(/\n\.lc\s*\{[^}]*\}/s)?.[0] ?? "", /font-size:\s*13px/);
  assert.match(glyph, /\.thinking-glyph \{[^}]*width: 1\.7em;\s*height: 1\.7em;/);
  assert.doesNotMatch(phone, /\.thinking-glyph/, "the phone must not resize the particle on its own");

  // The phone working line takes the free space and lets the words ellipsize.
  assert.match(phone, /\.ph-working\s+\.lc\s*\{[^}]*flex:\s*1 1 auto/);
  assert.match(phone, /\.ph-working\s+\.lc\s*\{[^}]*min-width:\s*0/);
});
