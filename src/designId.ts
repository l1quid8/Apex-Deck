import { pathBase, pathDir, splitPathName, trimTrailingSlash } from "./paths.ts";

/** A design's own name: its folder, or the file name when it is not a canvas. */
export function designName(designPath: string): string {
  const trimmed = trimTrailingSlash(designPath);
  if (pathBase(trimmed).toLowerCase() === "canvas.json") return splitPathName(trimmed).folder || "Design";
  return pathBase(trimmed) || "Design";
}

/** The part of the path above the design, for the line under its name. */
export function designWhere(designPath: string): string {
  const trimmed = trimTrailingSlash(designPath);
  return pathBase(trimmed).toLowerCase() === "canvas.json" ? pathDir(pathDir(trimmed)) : pathDir(trimmed);
}
