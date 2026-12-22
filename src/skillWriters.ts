// Which AIs on a machine can write or test a skill.
import type { Backend } from "./backend.ts";
import { personaWriters, type PersonaWriter } from "./personaDraft.ts";
import { parseBackends } from "./phone/personaDrafter.ts";
import { TOOL_LABELS } from "./phoneRules.ts";
import type { ParticipantConfig } from "./types.ts";

/** The coding agents signed in on `backend`'s machine, then `profiles` saved there. */
export async function skillWriters(backend: Pick<Backend, "call">, profiles: ParticipantConfig[], disabled: readonly string[]): Promise<PersonaWriter[]> {
  const rows = await backend.call<unknown>("chat_profiles", {}).then(parseBackends, () => []);
  const presets = rows.filter((row) => row.chatOk).map((row) => ({ key: row.tool, label: TOOL_LABELS[row.tool], tool: row.tool, installed: true }));
  return personaWriters(presets, profiles, disabled);
}
