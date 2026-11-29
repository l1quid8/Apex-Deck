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

/**
 * Whether the Inspector should offer a colour picker for this property: every
 * `color` property (`color`, `background-color`, `border-top-color`, …) plus
 * the SVG paints `fill` and `stroke`. Opacity rides in the colour itself as
 * `rgba()`, so one pick writes one value and nothing else is recoloured.
 */
export function colorSlot(property: string) {
  const name = String(property || "").trim().toLowerCase();
  return /^(?:[a-z]+-)*colou?r$/.test(name) || name === "fill" || name === "stroke";
}

// Words that make a CSS custom property name look like a colour. Theme names are
// free-form (`--accent`, `--ink`), so this is only a hint: a variable whose value
// already parses as a colour gets the picker whatever it is called.
const colorWords = new Set([
  "accent",
  "color",
  "colour",
  "background",
  "foreground",
  "surface",
  "tint",
  "brand",
  "border",
  "outline",
  "ink",
  "fill",
  "stroke",
  "shadow",
  "fg",
  "bg",
  "text",
  "muted",
  "primary",
  "secondary",
  "danger",
  "success",
  "warning",
  "info",
]);

export function colorVariable(name: string) {
  return String(name || "")
    .replace(/^--/, "")
    .toLowerCase()
    .split(/[^a-z]+/)
    .filter(Boolean)
    .some((word) => colorWords.has(word));
}

const hexPair = (n: number) =>
  Math.max(0, Math.min(255, Math.round(n)))
    .toString(16)
    .padStart(2, "0");

function channel(token: string) {
  const n = Number.parseFloat(token);
  if (!Number.isFinite(n)) return null;
  return token.trim().endsWith("%") ? (n * 255) / 100 : n;
}

/**
 * Normalises any colour the browser computed into `#rrggbb` plus a 0-100 alpha,
 * or null when the value is not a colour a swatch can show. `none` and
 * `transparent` come back fully clear so the swatch can say so.
 */
export function parseColor(value: string) {
  const text = String(value || "").trim().toLowerCase();
  if (!text) return null;
  if (text === "none" || text === "transparent") return { hex: "#000000", alpha: 0 };
  const short = /^#([0-9a-f]{3,4})$/.exec(text);
  if (short) {
    const full = short[1]
      .split("")
      .map((c) => c + c)
      .join("");
    return {
      hex: "#" + full.slice(0, 6),
      alpha: full.length === 8 ? Math.round((Number.parseInt(full.slice(6), 16) / 255) * 100) : 100,
    };
  }
  const long = /^#([0-9a-f]{6})([0-9a-f]{2})?$/.exec(text);
  if (long)
    return {
      hex: "#" + long[1],
      alpha: long[2] ? Math.round((Number.parseInt(long[2], 16) / 255) * 100) : 100,
    };
  const fn = /^(rgba?|hsla?)\(([^)]*)\)$/.exec(text);
  if (!fn) return null;
  const parts = fn[2].split(/[\s,/]+/).filter(Boolean);
  if (parts.length < 3) return null;
  const alphaToken = parts[3];
  let alpha = 100;
  if (alphaToken !== undefined) {
    const a = Number.parseFloat(alphaToken);
    if (!Number.isFinite(a)) return null;
    alpha = alphaToken.trim().endsWith("%") ? a : a * 100;
  }
  let rgb: (number | null)[];
  if (fn[1].startsWith("rgb")) {
    rgb = parts.slice(0, 3).map(channel);
  } else {
    const hue = Number.parseFloat(parts[0]) / 360;
    const satRaw = Number.parseFloat(parts[1]) / 100;
    const lightRaw = Number.parseFloat(parts[2]) / 100;
    if (!Number.isFinite(hue) || !Number.isFinite(satRaw) || !Number.isFinite(lightRaw)) return null;
    const sat = Math.max(0, Math.min(1, satRaw));
    const light = Math.max(0, Math.min(1, lightRaw));
    const k = (n: number) => (((n + hue * 12) % 12) + 12) % 12;
    const a = sat * Math.min(light, 1 - light);
    rgb = [0, 8, 4].map((n) => (light - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1))) * 255);
  }
  if (rgb.some((c) => c === null || !Number.isFinite(c))) return null;
  const [r, g, b] = rgb as number[];
  // Alpha is kept whole: the slider only offers 0-100, and a rounded value keeps
  // the field text stable as the swatch and range are dragged.
  return {
    hex: "#" + hexPair(r) + hexPair(g) + hexPair(b),
    alpha: Math.round(Math.max(0, Math.min(100, alpha))),
  };
}

/** Turns a hex colour and 0-100 alpha back into the CSS value a field shows. */
export function colorValue(hex: string, alpha: number) {
  const clean = /^#[0-9a-f]{6}$/i.test(hex) ? hex.toLowerCase() : "#000000";
  const a = Math.max(0, Math.min(100, Math.round(alpha)));
  if (a === 100) return clean;
  const [r, g, b] = [1, 3, 5].map((i) => Number.parseInt(clean.slice(i, i + 2), 16));
  return `rgba(${r}, ${g}, ${b}, ${Number((a / 100).toFixed(3))})`;
}
