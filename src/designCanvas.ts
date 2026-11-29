// src/designCanvas.ts
// Reading a design folder into something the panel can draw. Pure: no React, no
// backend, no DOM. This decides what is on the canvas; the panel decides how it
// looks. Kept separate so the format can be tested without a renderer.
//
// The format is ours, not Claude's, and it is deliberately small: a design is a
// folder holding canvas.json plus one file per artboard, so an agent can write
// it with the same write_file tool it writes everything else with.

import { pathBase, pathDir } from "./paths.ts";

export type DesignArtboard = {
  id: string;
  file: string;
  page: string;
  x: number;
  y: number;
  w: number;
  h: number;
  interactive: boolean;
};

/** Resolve only local prototype links within this design folder. */
export function resolveArtboardLink(from: string, href: string): string | null {
  if (!/\.html?$/i.test(href)) return null;
  if (/^\/|[\\:?#\x00-\x1f]/.test(href)) return null;
  const parts = from.replaceAll("\\", "/").split("/").slice(0, -1);
  for (const segment of href.split("/")) {
    if (segment === ".") continue;
    if (!segment) return null;
    if (segment === "..") {
      if (!parts.length) return null;
      parts.pop();
    } else {
      parts.push(segment);
    }
  }
  return parts.join("/");
}

export type DesignPage = { id: string; name: string };

export type DesignCanvas = {
  name: string;
  pages: DesignPage[];
  artboards: DesignArtboard[];
  problems: string[];
};

export type Bounds = { x: number; y: number; w: number; h: number };

const MAX_SIDE = 8000;
const MIN_SIDE = 1;
export const ZOOM_MIN = 0.1;
export const ZOOM_MAX = 2;

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function offset(value: unknown): number {
  const n = typeof value === "number" ? value : Number(value);
  return Number.isFinite(n) ? Math.round(n) : 0;
}

/** A board side in design pixels. Out-of-range values are clamped rather than
 * rejected: a rounded or missing number should not hide a whole artboard. */
function side(value: unknown, fallback: number): number {
  const n = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(MAX_SIDE, Math.max(MIN_SIDE, Math.round(n)));
}

function record(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

export const EMPTY_CANVAS: DesignCanvas = { name: "", pages: [], artboards: [], problems: [] };

/** Never throws: a broken canvas.json is a message in the panel, not a crash in
 * the sidebar. Everything recoverable is recovered. */
export function parseCanvas(source: string): DesignCanvas {
  let raw: unknown = null;
  try {
    raw = JSON.parse(source);
  } catch {
    return { ...EMPTY_CANVAS, problems: ["canvas.json is not valid JSON."] };
  }
  const root = record(raw);
  if (!root) return { ...EMPTY_CANVAS, problems: ["canvas.json is not an object."] };

  const problems: string[] = [];
  const pages: DesignPage[] = [];
  for (const entry of Array.isArray(root.pages) ? root.pages : []) {
    const page = record(entry);
    if (!page) continue;
    const id = text(page.id) || `page-${pages.length + 1}`;
    if (pages.some((q) => q.id === id)) {
      problems.push(`Two pages are both called "${id}"; the second was ignored.`);
      continue;
    }
    pages.push({ id, name: text(page.name) || id });
  }

  const artboards: DesignArtboard[] = [];
  const listed = Array.isArray(root.artboards) ? root.artboards : Array.isArray(root.frames) ? root.frames : [];
  listed.forEach((entry, index) => {
    const board = record(entry);
    if (!board) return;
    const file = text(board.file) || text(board.src);
    if (!file) {
      problems.push(`Artboard ${index + 1} has no file; it was skipped.`);
      return;
    }
    const id = text(board.id) || `board-${index + 1}`;
    if (artboards.some((b) => b.id === id)) {
      problems.push(`Two artboards are both called "${id}"; the second was ignored.`);
      return;
    }
    artboards.push({
      id,
      file,
      page: text(board.page),
      x: offset(board.x),
      y: offset(board.y),
      w: side(board.w, 1280),
      h: side(board.h, 800),
      interactive: board.is_interactive === true || board.interactive === true,
    });
  });

  // A design with no pages still has a page: the canvas the boards sit on.
  if (!pages.length) {
    for (const board of artboards) {
      if (board.page && !pages.some((p) => p.id === board.page)) {
        pages.push({ id: board.page, name: board.page });
      }
    }
    if (!pages.length) pages.push({ id: "default", name: "Canvas" });
  }
  const first = pages[0].id;
  for (const board of artboards) if (!board.page) board.page = first;

  return { name: text(root.name), pages, artboards, problems };
}

export function artboardsOnPage(canvas: DesignCanvas, pageId: string): DesignArtboard[] {
  return canvas.artboards.filter((board) => board.page === pageId);
}

/** The rectangle the whole page occupies, so the view can be fitted to it.
 * Empty pages get a unit box rather than a zero one, to keep zoom finite. */
export function canvasBounds(boards: DesignArtboard[]): Bounds {
  if (!boards.length) return { x: 0, y: 0, w: 1, h: 1 };
  let left = Infinity;
  let top = Infinity;
  let right = -Infinity;
  let bottom = -Infinity;
  for (const board of boards) {
    left = Math.min(left, board.x);
    top = Math.min(top, board.y);
    right = Math.max(right, board.x + board.w);
    bottom = Math.max(bottom, board.y + board.h);
  }
  return { x: left, y: top, w: Math.max(1, right - left), h: Math.max(1, bottom - top) };
}

/** Zoom that shows the whole page with padding, never enlarging past 1:1 so a
 * single small board does not open at 400%. */
/** Zoom after one pinch or ⌘/Ctrl+wheel step. Large mouse-wheel notches are
 * capped so a single notch changes zoom by about 26%, while trackpad pinch
 * deltas of a few pixels give smooth, small steps. */
export function wheelZoom(zoom: number, deltaY: number): number {
  if (!Number.isFinite(zoom) || !Number.isFinite(deltaY)) return zoom;
  const step = Math.max(-30, Math.min(30, deltaY));
  return Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, zoom * Math.exp(-step / 100)));
}

export function fitZoom(bounds: Bounds, view: { w: number; h: number }, pad = 32): number {
  if (!(view.w > 0) || !(view.h > 0)) return 0.5;
  const fit = Math.min((view.w - pad) / bounds.w, (view.h - pad) / bounds.h);
  if (!Number.isFinite(fit) || fit <= 0) return ZOOM_MIN;
  return Math.min(1, Math.max(ZOOM_MIN, fit));
}

/** The folder a design lives in: its artboards sit beside its canvas.json.
 * A path naming a folder is already the answer; only a canvas.json is stepped
 * up out of, or `design/Draft/` would come back as `design`. */
export function designFolder(designPath: string): string {
  const trimmed = designPath.replace(/[\\/]+$/, "");
  return pathBase(trimmed).toLowerCase() === "canvas.json" ? pathDir(trimmed) : trimmed;
}

/** A board's path inside that folder, with the folder's own separator, so a
 * Windows checkout is not handed mixed slashes. */
export function artboardPath(folder: string, file: string): string {
  const trimmed = file.replace(/^[\\/]+/, "");
  if (!folder) return trimmed;
  const separator = folder.includes("\\") && !folder.includes("/") ? "\\" : "/";
  return `${folder}${separator}${trimmed}`;
}
