import { useMemo } from "react";
import { Avatar } from "./Avatar";
import { createAssistantAvatarApi } from "./assistantAvatar";
import { assistantAppearance } from "./assistantIdentity";
import type { AssistantRef } from "./assistantIdentity";
import type { AssistantStatus } from "./assistantStatus";
import type { Backend } from "./backend";
import type { PersonalAssistantSummary } from "./usePersonalAssistants";

export function AssistantTeamRow({ assistant, status, selected, backend, onOpen, floated = false, onPopOut, showMachine = false }: { assistant: PersonalAssistantSummary; showMachine?: boolean; status: AssistantStatus; selected: boolean; backend?: Backend; onOpen: (ref: AssistantRef) => void; floated?: boolean; onPopOut?: (ref: AssistantRef) => void }) {
  const machine = showMachine || assistant.shared ? assistant.hostName : undefined;
  const label = machine ? `${assistant.name} on ${machine}` : assistant.name;
  const state = status.state === "offline" || status.state === "paused" ? status.label : undefined;
  const subtitle = [machine, state, assistant.shared && "Default"].filter(Boolean).join(" · ");
  const description = [label, assistant.shared && "Default", state].filter(Boolean).join(", ");
  const look = assistantAppearance(assistant.ref, assistant.look);
  const api = useMemo(() => backend ? createAssistantAvatarApi(backend) : undefined, [backend]);
  return <div className={`assistant-team-group${selected ? " selected" : ""}`} data-status={state ? status.state : "ready"}><button type="button" className="assistant-team-row" aria-current={selected ? "page" : undefined} aria-label={description} title={machine ? description : undefined} onClick={() => onOpen(assistant.ref)}>
    <Avatar seed={look.seed} color={look.color} size="sm" image={look.kind === "image" ? look.image : undefined} assistant={assistant.ref} avatarApi={api} />
    <span>{assistant.name}{subtitle && <span className="assistant-team-subtitle" data-state={state ? status.state : undefined}><span>{subtitle}</span></span>}</span>
  </button>{!floated && onPopOut && !(assistant.shared && !assistant.lastSeen) && <button type="button" className="assistant-team-popout" aria-label={`Pop out ${label}`} title={`Show floating ${label}`} onClick={() => onPopOut(assistant.ref)}><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M13 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-8M14 3h7v7M21 3l-11 11"/></svg></button>}</div>;
}
