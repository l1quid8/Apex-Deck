import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { load } from "js-yaml";

const root = new URL("../public/skills/", import.meta.url);

export function indexSkills() {
  return readdirSync(root).sort().map(id => {
    if (!/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(id) || id.length > 64) throw Error(`Invalid skill folder: ${id}`);
    const text = readFileSync(new URL(`${id}/SKILL.md`, root), "utf8").replaceAll("\r\n", "\n");
    const parts = /^---\n([\s\S]+?)\n---\n\s*# ([^\n]+)\n([\s\S]+)$/.exec(text);
    if (!parts || !parts[3].trim()) throw Error(`Missing metadata, title or instructions: ${id}`);
    const { name, description } = load(parts[1]);
    if (name !== id || typeof description !== "string" || !description.trim() || description.length > 1024)
      throw Error(`Invalid skill metadata: ${id}`);
    return { id, title: parts[2].trim(), description };
  });
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  writeFileSync(new URL("../src/deckSkills.json", import.meta.url), JSON.stringify(indexSkills(), null, 2) + "\n");
}
