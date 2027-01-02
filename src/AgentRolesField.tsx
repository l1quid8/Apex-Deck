// The four role tick boxes, shared by the desktop agent page (cards) and the
// phone's agent sheet (rows).

import type { ReactNode } from "react";
import { AGENT_ROLES, ROLES_HINT, ROLES_TITLE, cleanRoles, type AgentRole } from "./agentRoles";

const ICONS: Record<AgentRole, ReactNode> = {
  orchestrator: <><rect x="16" y="16" width="6" height="6" rx="1" /><rect x="2" y="16" width="6" height="6" rx="1" /><rect x="9" y="2" width="6" height="6" rx="1" /><path d="M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3" /><path d="M12 12V8" /></>,
  designer: <><circle cx="13.5" cy="6.5" r=".5" /><circle cx="17.5" cy="10.5" r=".5" /><circle cx="8.5" cy="7.5" r=".5" /><circle cx="6.5" cy="12.5" r=".5" /><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.93 0 1.65-.75 1.65-1.69 0-.44-.18-.84-.44-1.13-.29-.29-.44-.65-.44-1.13a1.64 1.64 0 0 1 1.67-1.67h2c3.05 0 5.56-2.5 5.56-5.55C21.97 6.01 17.46 2 12 2z" /></>,
  worker: <><path d="m15 12-8.5 8.5a2.12 2.12 0 1 1-3-3L12 9" /><path d="M17.64 15 22 10.64" /><path d="m20.91 11.7-1.25-1.25c-.6-.6-.93-1.4-.93-2.25v-.86L16.01 4.6a5.56 5.56 0 0 0-3.94-1.64H9l.92.82A6.18 6.18 0 0 1 12 8.4v1.56l2 2h2.47l2.26 1.91" /></>,
  auditor: <><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z" /><path d="m9 12 2 2 4-4" /></>,
};

function line(children: ReactNode, size: number) {
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{children}</svg>;
}

export function AgentRolesField({ value, onChange, variant }: {
  value: readonly AgentRole[] | undefined;
  onChange: (roles: AgentRole[]) => void;
  /** Cards sit in the Provider cards' grid; rows are the phone's full-width list. */
  variant: "cards" | "rows";
}) {
  const held = cleanRoles(value);
  const cards = variant === "cards";
  return (
    <div className={cards ? "wide agent-roles-field" : "ph-roles-field"}>
      <span className={cards ? "field-title" : "ph-roles-title"}>{ROLES_TITLE}</span>
      <div role="group" aria-label="Roles" className={cards ? "agent-providers" : "ph-roles"}>
        {AGENT_ROLES.map((role) => {
          const on = held.includes(role.id);
          return (
            <button
              key={role.id}
              type="button"
              role="checkbox"
              aria-checked={on}
              className={cards ? `agent-provider agent-role${on ? " on" : ""}` : "ph-role"}
              onClick={() => onChange(cleanRoles(on ? held.filter((id) => id !== role.id) : [...held, role.id]))}
            >
              <span className="agent-role-icon">{line(ICONS[role.id], 20)}</span>
              <span className="agent-role-text">
                <strong>{role.name}</strong>
                <small>{role.description}</small>
              </span>
              <span className="agent-role-box" aria-hidden="true">{on && line(<path d="M20 6 9 17l-5-5" />, 12)}</span>
            </button>
          );
        })}
      </div>
      <span className={cards ? "hint" : "ph-roles-hint"}>{ROLES_HINT}</span>
    </div>
  );
}
