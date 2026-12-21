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

test("the working line shows the companion instead of the three dots", () => {
  const html = turn();
  assert.match(html, /class="lc"/);
  assert.match(html, /data-mode="full"/);
  assert.doesNotMatch(html, /working-dots/);
  assert.match(html, /<span class="lc-phrase"[^>]*role="status">Null is thinking…<\/span>/);
  assert.match(html, /aria-label="Null: Null is thinking\. Show progress, 2 steps"/);
  assert.match(html, /class="ph-time">4s</);
  assert.match(html, /aria-label="Stop Null"/);
  assert.match(html, /ph-working-chevron/);
});

test("asking keeps the amber waiting line and its wording", () => {
  const html = turn({ doing: "Null is waiting for you…", asking: true, companion: "waiting" });
  assert.match(html, /class="ph-working asking"/);
  assert.match(html, /data-mode="waiting"/);
  assert.match(html, /Null is waiting for you…/);
  assert.doesNotMatch(html, /working-dots/);
});

test("gentle mode shows the truthful wording beside the companion", () => {
  const html = turn({ doing: "Null is writing…", companion: "gentle" });
  assert.match(html, /data-mode="gentle"/);
  assert.match(html, /Null is writing…/);
  assert.doesNotMatch(html, /working-dots/);
});

test("a turn without a companion keeps the original three-dot fallback", () => {
  for (const companion of [undefined, null]) {
    const html = turn({ companion });
    assert.match(html, /class="working-dots"/);
    assert.match(html, /class="ph-grow ph-ellipsis" role="status">Null is thinking…</);
    assert.doesNotMatch(html, /class="lc"/);
  }
});

test("the icon stays tied to the wording size on phone as on desktop", () => {
  const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  const phone = readFileSync(new URL("../src/phone/phone.css", import.meta.url), "utf8");

  const lc = styles.match(/\.lc\s*\{[^}]*\}/s)?.[0] ?? "";
  assert.match(lc, /--lc-art:\s*1\.08em/);
  assert.match(lc, /--lc-slot:\s*1\.54em/);
  assert.match(lc, /font-size:\s*13px/);

  // Phone rules must not replace the em sizing with an oversized fixed-pixel icon.
  const rules = [...phone.matchAll(/([^{}]+)\{([^{}]*)\}/g)];
  for (const [, selector, body] of rules) {
    if (!/\.lc(?:-art|-slot|-mover|-rotor)?\b/.test(selector)) continue;
    for (const [, value] of body.matchAll(/(?:width|height)\s*:\s*([\d.]+)px/g)) {
      assert.ok(Number(value) <= 16, `${selector.trim()} sets a ${value}px companion box; keep it em-based`);
    }
  }

  // The phone working line takes the free space and lets the words ellipsize.
  assert.match(phone, /\.ph-working\s+\.lc\s*\{[^}]*flex:\s*1 1 auto/);
  assert.match(phone, /\.ph-working\s+\.lc\s*\{[^}]*min-width:\s*0/);
});
