import test from "node:test";
import assert from "node:assert/strict";
import { arrangeLayers, snapPoint } from "../src/designLayerGeometry.ts";
const sample = [
  { id: "a", box: { x: 20, y: 10, width: 10, height: 30 } },
  { id: "b", box: { x: 100, y: 45, width: 10, height: 15 } },
  { id: "c", box: { x: 40, y: 15, width: 20, height: 10 } },
];
test("distribution preserves outside edges and equalizes the free space between uneven siblings", () => {
  const d = arrangeLayers(sample, "Distribute X");
  assert.deepEqual(
    d.map((item) => [item.id, item.dx, item.dy]),
    [
      ["a", 0, 0],
      ["c", 15, 0],
      ["b", 0, 0],
    ],
  );
});
test("centering respects individual layer heights", () => {
  const d = arrangeLayers(sample, "Center Y");
  assert.deepEqual(
    d.map((item) => [item.id, item.dx, item.dy]),
    [
      ["a", 0, 10],
      ["c", 0, 15],
      ["b", 0, -17.5],
    ],
  );
});
test("grid snapping accepts fractional zoom coordinates and can be bypassed", () => {
  assert.equal(snapPoint(21.5, 8), 24);
  assert.equal(snapPoint(21.5, 0), 22);
});
