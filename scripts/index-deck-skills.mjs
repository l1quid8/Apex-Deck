import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { load } from "js-yaml";

const root = new URL("../public/skills/", import.meta.url);

export function indexSkills() {
  return readdirSync(root).sort().map(id => {
    if (!/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(id) || id.length > 64) throw Error(`Invalid skill folder: ${id}`);
    return skillMetadata(id, readFileSync(new URL(`${id}/SKILL.md`, root), "utf8"));
  });
}

export function skillMetadata(id, source) {
  // The runtime checks the literal header without shipping a YAML parser.
  const text = source.replaceAll("\r\n", "\n");
  const parts = /^---\nname: ([^\n]+)\ndescription: ([^\n]+)\n---\n\s*# ([^\n]+)\n([\s\S]+)$/.exec(text);
  if (!parts || !parts[4].trim() || !parts[3].trim() || parts[3] !== parts[3].trim())
    throw Error(`Invalid skill header, title or instructions: ${id}`);
  const { name, description } = load(`name: ${parts[1]}\ndescription: ${parts[2]}`);
  if (name !== id || parts[1] !== id || description !== parts[2] || description.length > 1024)
    throw Error(`Invalid skill metadata: ${id}`);
  return { id, title: parts[3], description };
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  writeFileSync(new URL("../src/deckSkills.json", import.meta.url), JSON.stringify(indexSkills(), null, 2) + "\n");
}
