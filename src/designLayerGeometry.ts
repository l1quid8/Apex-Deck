import type { LayerBox } from "./designLayerSource.ts";

export type MeasuredLayer = { id: string; box: LayerBox; translate: string };
export const arrangementActions = [
  "Align left",
  "Center X",
  "Align right",
  "Align top",
  "Center Y",
  "Align bottom",
  "Distribute X",
  "Distribute Y",
];

export function arrangeLayers(layers: MeasuredLayer[], action: string) {
  const vertical = ["Align top", "Center Y", "Align bottom", "Distribute Y"].includes(action);
  const start = vertical ? "y" : "x";
  const size = vertical ? "height" : "width";
  const ordered = [...layers].sort((a, b) => a.box[start] - b.box[start]);
  if (!ordered.length) return [];
  const min = ordered[0].box[start];
  const max = Math.max(...ordered.map((l) => l.box[start] + l.box[size]));
  const gap = (max - min - ordered.reduce((v, l) => v + l.box[size], 0)) / Math.max(1, ordered.length - 1);
  let cursor = min;
  return ordered.map((layer) => {
    let pos = min;
    if (action.startsWith("Distribute")) {
      pos = cursor;
      cursor += layer.box[size] + gap;
    } else if (action.startsWith("Center")) pos = (min + max - layer.box[size]) / 2;
    else if (action === "Align right" || action === "Align bottom") pos = max - layer.box[size];
    const diff = pos - layer.box[start];
    return { id: layer.id, dx: vertical ? 0 : diff, dy: vertical ? diff : 0, translate: layer.translate };
  });
}

export function snapPoint(value: number, step: number) {
  return Math.round(value / (step || 1)) * (step || 1);
}
