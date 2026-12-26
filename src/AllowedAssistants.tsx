import { useEffect, useState } from "react";

import type { Backend, HostEntry } from "./backend";
import { ConfirmDialog, type Question } from "./ConfirmDialog";
import { ipcWords as words } from "./electronShell";
import { LOCAL_HOST_REFERENCE } from "./hostFacts.ts";
import type { DisallowReceipt, MachineAllow, MachineAllows } from "./personalAssistant.ts";

/** Assistants on other computers that may work on this one. Read from this computer's own settings,
 *  so it can be turned off here even when the assistant's computer can't be reached. */
export function AllowedAssistants({ backend, hosts }: { backend: Backend; hosts: HostEntry[] }) {
  const [allows, setAllows] = useState<MachineAllow[]>([]);
  const [asking, setAsking] = useState<Question | null>(null);
  const [problem, setProblem] = useState("");
  const load = () => backend.call<MachineAllows>("personal_machine_allowed", {}).then((saved) => setAllows(saved?.allows ?? []));
  useEffect(() => {
    // An older service has no such list, and nothing to turn off.
    if (!backend.demo) load().catch(() => setAllows([]));
  }, [backend]);
  if (!allows.length) return null;
  const nameOf = (allow: MachineAllow) => hosts.find((host) => host.hostEndpointId && host.hostEndpointId === allow.alfredEndpointId)?.name;
  const off = (allow: MachineAllow, name: string) => {
    setProblem("");
    setAsking({
      title: `Turn off ${name} on ${LOCAL_HOST_REFERENCE}?`,
      body: `It won't be able to start new work on ${LOCAL_HOST_REFERENCE}. Any job already running carries on as a normal thread.`,
      action: "Turn off",
      onConfirm: () => {
        setAsking(null);
        backend.call<DisallowReceipt>("personal_machine_disallow", { assistantId: allow.assistantId, assistantHostId: allow.assistantHostId })
          .then(load).catch((error) => setProblem(`Couldn't turn it off. ${words(error)}`));
      },
    });
  };
  return (<>
    <div className="settings-card hosts" aria-label={`Assistants that can work on ${LOCAL_HOST_REFERENCE}`}>
      {allows.map((allow) => {
        const host = nameOf(allow), name = host ? `the assistant on ${host}` : "the assistant on another computer";
        const projects = (allow.projects ?? []).map((project) => project.name?.trim() || project.cwd);
        return <div className="hosts-item" key={`${allow.assistantHostId}/${allow.assistantId}`}>
          <div className="hosts-text">
            <span className="hosts-name">{name[0].toUpperCase() + name.slice(1)}</span>
            <span className="hosts-state">{projects.length ? `Can start threads in ${projects.join(", ")}` : `Can run single commands on ${LOCAL_HOST_REFERENCE}`}</span>
          </div>
          <div className="hosts-buttons"><button className="sm" aria-label={`Turn off ${name}`} onClick={() => off(allow, name)}>Turn off</button></div>
        </div>;
      })}
      {problem && <div className="hosts-problem" role="alert">{problem}</div>}
    </div>
    {asking && <ConfirmDialog question={asking} onCancel={() => setAsking(null)} />}
  </>);
}
