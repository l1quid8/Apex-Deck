// Turns files a person picks into skill text and reference material. Nothing
// here runs a file: a skill is text, and anything else in its folder is left out.

export interface SkillResource { name: string; text: string }
/** A skill as the editor and `skill_save` hold it: instructions without the title line. */
export interface SkillInput { title: string; description: string; instructions: string; resources: SkillResource[] }
export interface PickedFile { path: string; size: number; text(): Promise<string> }

// These match apex-core::deck_skills.
export const SKILL_BODY_MAX = 24 * 1024;
export const SKILL_RESOURCE_MAX = 64 * 1024;
export const SKILL_RESOURCES_MAX = 12;

export const bytes = (text: string) => new TextEncoder().encode(text).length;

/** The `name` and `description` of a SKILL.md header: plain, quoted or folded over lines. */
function header(yaml: string, key: string): string {
  const lines = yaml.split("\n");
  const at = lines.findIndex((line) => line.startsWith(`${key}:`));
  if (at < 0) return "";
  const first = lines[at].slice(key.length + 1).trim();
  const more: string[] = [];
  for (const line of lines.slice(at + 1)) {
    if (line.trim() && !/^\s/.test(line)) break;
    more.push(line.trim());
  }
  const value = [/^[|>][+-]?$/.test(first) ? "" : first, ...more].join(" ").replace(/\s+/g, " ").trim();
  if (value.length > 1 && value.startsWith('"') && value.endsWith('"')) {
    try { return JSON.parse(value); } catch { return value.slice(1, -1); }
  }
  if (value.length > 1 && value.startsWith("'") && value.endsWith("'")) return value.slice(1, -1).replaceAll("''", "'");
  return value;
}

/** A skill's body without its `# Title` line. */
export function instructionsOf(body: string): { title: string; instructions: string } {
  const text = body.replaceAll("\r\n", "\n").trim();
  const found = /^# +(.+)(?:\n|$)/.exec(text);
  return found ? { title: found[1].trim(), instructions: text.slice(found[0].length).trim() } : { title: "", instructions: text };
}

export function parseSkillText(source: string): SkillInput {
  const file = source.replace(/^\uFEFF/, "").replaceAll("\r\n", "\n");
  const split = /^---\n([\s\S]*?)\n---(?:\n|$)([\s\S]*)$/.exec(file);
  const { title, instructions } = instructionsOf(split ? split[2] : file);
  const name = split ? header(split[1], "name").replace(/^my-/, "").replaceAll("-", " ") : "";
  if (!instructions) throw new Error("That file has no instructions in it.");
  return {
    title: (title || (name && name[0].toUpperCase() + name.slice(1))).slice(0, 80),
    description: (split ? header(split[1], "description") : "").slice(0, 1024),
    instructions,
    resources: [],
  };
}

/** Matches apex-core::deck_skills::is_resource_name, Windows' reserved names included. */
const reserved = (name: string) => /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(name);
export const isResourceName = (name: string) => /^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$/.test(name) && !name.endsWith(".") && !reserved(name);

/** A file name Deck can keep, close to the one it had. */
export function resourceName(name: string, taken: readonly string[]): string {
  const plain = (name.split(/[\\/]/).pop() ?? "").replace(/[^A-Za-z0-9._-]+/g, "-").slice(-60).replace(/^[._-]+|[.-]+$/g, "") || "reference.txt";
  const clean = reserved(plain) ? `file-${plain}` : plain;
  const used = new Set(taken.map((item) => item.toLowerCase()));
  if (!used.has(clean.toLowerCase())) return clean;
  const dot = clean.lastIndexOf(".");
  const [stem, end] = dot > 0 ? [clean.slice(0, dot), clean.slice(dot)] : [clean, ""];
  let n = 2;
  while (used.has(`${stem}-${n}${end}`.toLowerCase())) n += 1;
  return `${stem}-${n}${end}`;
}

/** A text file's contents, or an error a person can act on. */
export async function readTextFile(file: PickedFile, max = SKILL_RESOURCE_MAX): Promise<string> {
  const name = file.path.split("/").pop();
  if (file.size > max) throw new Error(`${name} is over ${max / 1024} KB.`);
  const text = await file.text();
  // A binary file read as text holds NULs or replacement characters.
  if (/[\0\uFFFD]/.test(text)) throw new Error(`${name} isn't a text file.`);
  return text.replaceAll("\r\n", "\n");
}

/** Read one skill from a picked SKILL.md or its folder. `notes` says what was left out. */
export async function importSkill(files: PickedFile[]): Promise<{ skill: SkillInput; notes: string[] }> {
  const depth = (file: PickedFile) => file.path.split("/").length;
  const named = files.filter((file) => /(^|\/)SKILL\.md$/i.test(file.path)).sort((a, b) => depth(a) - depth(b));
  if (named.length > 1 && depth(named[1]) === depth(named[0])) throw new Error("That folder holds several skills. Pick one skill's folder.");
  const main = named[0] ?? (files.length === 1 && /\.(md|markdown|txt)$/i.test(files[0].path) ? files[0] : undefined);
  if (!main) throw new Error("There's no SKILL.md in that folder.");
  const skill = parseSkillText(await readTextFile(main, 256 * 1024));
  const root = main.path.slice(0, main.path.lastIndexOf("/") + 1);
  const notes: string[] = [];
  const left: string[] = [];
  for (const file of files) {
    if (file === main || /(^|\/)\./.test(file.path)) continue;
    const inside = file.path.startsWith(root) ? file.path.slice(root.length) : file.path;
    const name = inside.split("/").pop() ?? "";
    // Only what an agent can be shown: text directly in references/.
    if (!/^references\/[^/]+$/.test(inside) || skill.resources.length >= SKILL_RESOURCES_MAX) {
      left.push(inside);
      continue;
    }
    try {
      const text = await readTextFile(file);
      if (!text.trim()) continue;
      const kept = resourceName(name, skill.resources.map((item) => item.name));
      if (kept !== name) notes.push(`Renamed ${name} to ${kept}. Update the instructions if they mention it.`);
      skill.resources.push({ name: kept, text });
    } catch { left.push(inside); }
  }
  if (left.length) notes.push(`Left out ${left.slice(0, 5).join(", ")}${left.length > 5 ? ` and ${left.length - 5} more` : ""}. Skills keep text files from references/ only, and never run scripts.`);
  if (bytes(skill.instructions) > SKILL_BODY_MAX) notes.push(`The instructions are over ${SKILL_BODY_MAX / 1024} KB. Shorten them before saving.`);
  return { skill, notes };
}

export interface Section { heading: string; text: string }

/** Instructions as one card per `## ` heading. Text before the first has no heading. */
export function splitSections(instructions: string): Section[] {
  const sections: Section[] = [{ heading: "", text: "" }];
  let fence = "";
  for (const line of instructions.split("\n")) {
    const mark = /^\s*(`{3,}|~{3,})/.exec(line)?.[1] ?? "";
    if (mark && !fence) fence = mark;
    else if (mark && mark[0] === fence[0] && mark.length >= fence.length) fence = "";
    const heading = fence ? null : /^## +(.+)$/.exec(line);
    if (heading) sections.push({ heading: heading[1].trim(), text: "" });
    else sections[sections.length - 1].text += `${line}\n`;
  }
  const trimmed = sections.map((s) => ({ heading: s.heading, text: s.text.trim() }));
  return trimmed[0].text || trimmed.length === 1 ? trimmed : trimmed.slice(1);
}

export function joinSections(sections: readonly Section[]): string {
  return sections.map((s) => (s.heading.trim() ? `## ${s.heading.trim()}\n\n${s.text.trim()}` : s.text.trim()).trim()).filter(Boolean).join("\n\n");
}

// Four of these, as base64, fit in the 8 MB a phone may send at once.
const PICTURE_BYTES = 1024 * 1024;

/** A picture as base64 PNG, scaled until it is small enough to send. */
export async function readPicture(file: Blob): Promise<string> {
  const image = await createImageBitmap(file).catch(() => { throw new Error("That picture couldn't be read."); });
  try {
    for (let side = Math.min(1568, Math.max(image.width, image.height)); side >= 64; side = Math.floor(side * 0.75)) {
      const scale = side / Math.max(image.width, image.height);
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(image.width * scale));
      canvas.height = Math.max(1, Math.round(image.height * scale));
      canvas.getContext("2d")!.drawImage(image, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL("image/png").split(",")[1] ?? "";
      if (data && data.length * 0.75 <= PICTURE_BYTES) return data;
    }
  } finally { image.close(); }
  throw new Error("That picture couldn't be made small enough.");
}
