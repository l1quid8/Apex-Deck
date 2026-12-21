import catalog from "./deckSkills.json" with { type: "json" };

export interface DeckSkill {
  id: string;
  title: string;
  description: string;
}

export type DeckSkillCategory = "Design" | "Engineering" | "Quality";

/** Hard cap matching apex-core::deck_skills::MAX_MESSAGE_SKILLS. */
export const MAX_MESSAGE_SKILLS = 8;

const CATEGORIES: Record<string, DeckSkillCategory> = {
  "ui-101": "Design",
  "advanced-ui": "Design",
  "ux-design": "Design",
  "mobile-design": "Design",
  "animation": "Design",
  "architecture": "Engineering",
  "backend-engineering": "Engineering",
  "feature-development": "Engineering",
  "refactoring": "Engineering",
  "performance": "Engineering",
  "deep-debugging": "Quality",
  "code-review": "Quality",
  "qa-testing": "Quality",
  "security-review": "Quality",
  "visual-inspection": "Quality",
};

export function deckSkillCategory(id: string): DeckSkillCategory {
  return CATEGORIES[id] ?? "Engineering";
}

export function getDeckSkill(id: string): DeckSkill | undefined {
  const found = catalog.find(item => item.id === id);
  return found ? { ...found } : undefined;
}

export function normalizeDeckSkills(ids: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of ids) {
    const id = raw.trim();
    if (!id || seen.has(id)) continue;
    if (!catalog.some(item => item.id === id)) continue;
    seen.add(id);
    out.push(id);
    if (out.length >= MAX_MESSAGE_SKILLS) break;
  }
  return out;
}

export function searchDeckSkills(query = ""): DeckSkill[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  return catalog.filter(({ id, title, description }) => {
    if (words.length === 0) return true;
    const text = [id, title, description, deckSkillCategory(id)].join(" ").toLowerCase();
    return words.every(word => text.includes(word));
  }).map(skill => ({ ...skill }));
}

// Intentionally expects single-line `name: <id>` frontmatter so the client bundle stays
// free of a YAML parser; folded or multi-line `name:` shapes are deliberately unsupported.
function hasExactSkillName(frontmatter: string, id: string): boolean {
  const nameLines = frontmatter.split("\n").filter(line => /^\s*name\s*:/.test(line));
  if (nameLines.length !== 1) return false;
  const raw = nameLines[0].replace(/^\s*name\s*:\s*/, "").trim();
  const unquoted = (raw.startsWith('"') && raw.endsWith('"')) || (raw.startsWith("'") && raw.endsWith("'"))
    ? raw.slice(1, -1)
    : raw;
  return unquoted === id;
}

/** Parse a fetched SKILL.md for a known catalog entry. Never accepts fallback HTML or mismatched headers. */
export function parseDeckSkillBody(skill: DeckSkill, raw: string): string {
  const file = raw.replaceAll("\r\n", "\n");
  const split = /^---\n([\s\S]*?)\n---\n([\s\S]+)$/.exec(file);
  if (!split || !hasExactSkillName(split[1], skill.id)) {
    throw Error(`Invalid Deck skill: ${skill.id}`);
  }
  const body = split[2].trim();
  const heading = `# ${skill.title}\n`;
  if (!body.startsWith(heading) || !body.slice(heading.length).trim()) {
    throw Error(`Invalid Deck skill: ${skill.id}`);
  }
  return body;
}

/** Only bundled ids are eligible. Never send a fallback HTML page as instructions. */
export async function loadDeckSkill(id: string, request = fetch): Promise<string> {
  const skill = catalog.find(item => item.id === id);
  if (!skill) throw Error("Unknown Deck skill");
  const response = await request(`/skills/${id}/SKILL.md`);
  if (!response.ok) throw Error(`Cannot load ${id} (${response.status})`);
  return parseDeckSkillBody(skill, await response.text());
}
