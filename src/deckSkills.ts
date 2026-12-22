import catalog from "./deckSkills.json" with { type: "json" };

export interface DeckSkill {
  id: string;
  title: string;
  description: string;
  /** Written or imported by the person, and kept on one machine. */
  mine?: boolean;
}

export type DeckSkillCategory = "Mine" | "Design" | "Engineering" | "Quality";

/** Matches apex-core::deck_skills::USER_SKILL_PREFIX. */
const MINE = "my-";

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
  return id.startsWith(MINE) ? "Mine" : CATEGORIES[id] ?? "Engineering";
}

/** `mine` is the person's own skills on the machine the thread runs on. */
export function getDeckSkill(id: string, mine: readonly DeckSkill[] = []): DeckSkill | undefined {
  const found = catalog.find(item => item.id === id) ?? mine.find(item => item.id === id);
  return found ? { ...found } : undefined;
}

/** A skill's title. One that was deleted, or is on another machine, is named from its ID. */
export function deckSkillTitle(id: string, mine: readonly DeckSkill[] = []): string {
  const words = id.replace(MINE, "").replaceAll("-", " ").trim();
  return getDeckSkill(id, mine)?.title ?? (words ? words[0].toUpperCase() + words.slice(1) : id);
}

export function normalizeDeckSkills(ids: readonly string[], mine: readonly DeckSkill[] = []): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of ids) {
    const id = raw.trim();
    if (!id || seen.has(id)) continue;
    if (!getDeckSkill(id, mine)) continue;
    seen.add(id);
    out.push(id);
    if (out.length >= MAX_MESSAGE_SKILLS) break;
  }
  return out;
}

/** The person's own skills come first. */
export function searchDeckSkills(query = "", mine: readonly DeckSkill[] = []): DeckSkill[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  return [...mine, ...catalog as DeckSkill[]].filter(({ id, title, description }) => {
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
