import catalog from "./deckSkills.json" with { type: "json" };

export function searchDeckSkills(query = "") {
  const words = query.trim().toLowerCase().split(/\s+/);
  return catalog.filter(({ id, title, description }) => {
    const text = [id, title, description].join(" ").toLowerCase();
    return words.every(word => text.includes(word));
  }).map(skill => ({ ...skill }));
}

/** Only bundled ids are eligible. Never send a fallback HTML page as instructions. */
export async function loadDeckSkill(id: string, request = fetch): Promise<string> {
  const skill = catalog.find(item => item.id === id);
  if (!skill) throw Error("Unknown Deck skill");
  const response = await request(`/skills/${id}/SKILL.md`);
  if (!response.ok) throw Error(`Cannot load ${id} (${response.status})`);
  const file = (await response.text()).replaceAll("\r\n", "\n");
  const header = `---\nname: ${id}\ndescription: ${skill.description}\n---\n`;
  const body = file.slice(header.length).trim();
  const heading = `# ${skill.title}\n`;
  if (!file.startsWith(header) || !body.startsWith(heading) || !body.slice(heading.length).trim())
    throw Error(`Invalid Deck skill: ${id}`);
  return body;
}
