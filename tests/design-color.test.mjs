import test from "node:test";
import assert from "node:assert/strict";
import { colorSlot, colorValue, colorVariable, hexToHsv, hsvToHex, parseColor } from "../src/designLayerGeometry.ts";

test("computed colours of every notation come back as a hex and an alpha", () => {
  assert.deepEqual(parseColor("rgb(255, 0, 0)"), { hex: "#ff0000", alpha: 100 });
  assert.deepEqual(parseColor("rgba(0, 128, 255, 0.5)"), { hex: "#0080ff", alpha: 50 });
  assert.deepEqual(parseColor("rgb(10 20 30 / 25%)"), { hex: "#0a141e", alpha: 25 });
  assert.deepEqual(parseColor("#0af"), { hex: "#00aaff", alpha: 100 });
  assert.deepEqual(parseColor("#0af8"), { hex: "#00aaff", alpha: 53 });
  assert.deepEqual(parseColor("hsl(0, 100%, 50%)"), { hex: "#ff0000", alpha: 100 });
  assert.deepEqual(parseColor("hsl(210 100% 50% / 0.5)"), { hex: "#0080ff", alpha: 50 });
  assert.deepEqual(parseColor("hsl(-60, 100%, 50%)"), { hex: "#ff00ff", alpha: 100 });
});

test("missing and painted-nothing colours are fully clear, junk is rejected", () => {
  assert.deepEqual(parseColor("transparent"), { hex: "#000000", alpha: 0 });
  assert.deepEqual(parseColor("none"), { hex: "#000000", alpha: 0 });
  assert.equal(parseColor(""), null);
  assert.equal(parseColor("inherit"), null);
  assert.equal(parseColor("rgb(1, 2)"), null);
  assert.equal(parseColor("rgba(1, 2, 3, soon)"), null);
});

test("a hex and an alpha serialise to the value the field shows", () => {
  assert.equal(colorValue("#00AAFF", 100), "#00aaff");
  assert.equal(colorValue("#00aaff", 50), "rgba(0, 170, 255, 0.5)");
  assert.equal(colorValue("#00aaff", 33), "rgba(0, 170, 255, 0.33)");
  assert.equal(colorValue("#00aaff", 0), "rgba(0, 170, 255, 0)");
  // Out-of-range and malformed input is clamped, never NaN.
  assert.equal(colorValue("nope", 240), "#000000");
  assert.equal(colorValue("#ffffff", -10), "rgba(255, 255, 255, 0)");
});

test("round trip keeps the colour and the alpha", () => {
  for (const value of ["#123456", "rgba(1, 2, 3, 0.4)", "rgba(255, 255, 255, 0)"]) {
    const parsed = parseColor(value);
    assert.deepEqual(parseColor(colorValue(parsed.hex, parsed.alpha)), parsed);
  }
});

test("only colour properties get a swatch", () => {
  for (const property of [
    "color",
    "background-color",
    "border-color",
    "border-top-color",
    "text-decoration-color",
    "outline-color",
    "stop-color",
    "fill",
    "stroke",
  ])
    assert.equal(colorSlot(property), true, property);
  for (const property of ["font-size", "fill-opacity", "stroke-width", "color-scheme", "background", ""])
    assert.equal(colorSlot(property), false, property);
});

test("theme variable names hint at a colour without grabbing layout ones", () => {
  for (const name of ["--accent", "--background", "--foreground", "--ink", "--text-muted", "--brand-500", "--shadow-sm"])
    assert.equal(colorVariable(name), true, name);
  for (const name of ["--line", "--line-height", "--radius", "--font-sans", "--gap"])
    assert.equal(colorVariable(name), false, name);
});

test("HSV conversion round-trips exact hex colours and handles edge values", () => {
  for (const hex of ["#000000", "#ffffff", "#808080", "#ff0000", "#00ff00", "#0000ff", "#635bdb", "#80ceca", "#e0533d"]) {
    const { h, s, v } = hexToHsv(hex);
    assert.equal(hsvToHex(h, s, v), hex, hex);
  }
  assert.equal(hsvToHex(-60, 100, 100), "#ff00ff");
  assert.equal(hsvToHex(360, 100, 100), "#ff0000");
  assert.equal(hsvToHex(120, 150, -10), "#000000");
  assert.equal(hsvToHex(Number.NaN, 100, 100), "#ff0000");
});
