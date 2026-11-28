import { parseCanvas } from "./designCanvas.ts";

// Keep author-defined fields, including those from older manifests which call boards "frames".
export function designManifest(text: string) {
  const root = JSON.parse(text);
  if (!root || typeof root !== "object" || Array.isArray(root))
    throw new Error("Expected a canvas object.");
  const parsed = parseCanvas(text);
  const key =
    !Array.isArray(root.artboards) && Array.isArray(root.frames)
      ? "frames"
      : "artboards";
  const pages: { id: string; name: string }[] =
    Array.isArray(root.pages) && root.pages.length
      ? root.pages.map((p: object, i: number) => ({
          ...p,
          id: parsed.pages[i]?.id,
          name: parsed.pages[i]?.name,
        }))
      : parsed.pages.map((p) => ({ ...p }));
  const boards: Record<string, unknown>[] = Array.isArray(root[key])
    ? root[key]
    : [];
  return {
    pages,
    boards,
    serialize: () =>
      JSON.stringify({ ...root, pages, [key]: boards }, null, 2) + "\n",
  };
}

export const designTools = [
  ["select", "Select", "V"],
  ["hand", "Hand", "H"],
  ["text", "Text", "T"],
  ["artboard", "Artboard", "A"],
  ["note", "Sticky note", "N"],
  ["pencil", "Pencil", "P"],
  ["rectangle", "Rectangle", "R"],
  ["oval", "Oval", "O"],
  ["line", "Line", "L"],
  ["arrow", "Arrow", "⇧L"],
  ["comment", "Comment", "C"],
] as const;
