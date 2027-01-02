// The optional roles the person gives a saved agent. They suggest who suits a job
// and never change access or block anything. Keep the names and order in step
// with crates/apex-host/src/agent_roles.rs.

export const AGENT_ROLES = [
  { id: "orchestrator", name: "Orchestrator", description: "Plans and assigns work" },
  { id: "designer", name: "Designer", description: "Creates mock-ups" },
  { id: "worker", name: "Worker", description: "Builds and tests changes" },
  { id: "auditor", name: "Auditor", description: "Checks the spec, code and safety" },
] as const;

export type AgentRole = (typeof AGENT_ROLES)[number]["id"];

export const ROLES_TITLE = "Roles (optional)";
export const ROLES_HINT = "Pick any roles to help Deck suggest this agent for jobs. Roles don’t change access.";

/** The known roles in `value`, in the list's order and without duplicates. Anything else is dropped. */
export function cleanRoles(value: unknown): AgentRole[] {
  if (!Array.isArray(value)) return [];
  return AGENT_ROLES.map((role) => role.id).filter((id) => value.includes(id));
}

/** Whether two values hold the same roles, whatever their order. */
export const sameRoles = (a: unknown, b: unknown): boolean => cleanRoles(a).join() === cleanRoles(b).join();

/** `agent` with these roles. With none, the field is left out. */
export function withRoles<T extends object>(agent: T, roles: unknown): T & { roles?: AgentRole[] } {
  const next: T & { roles?: AgentRole[] } = { ...agent };
  const held = cleanRoles(roles);
  if (held.length) next.roles = held;
  else delete next.roles;
  return next;
}
