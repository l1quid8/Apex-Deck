import { useEffect, useReducer, useState } from "react";
import { CodeReview } from "../CodeReview";
import { workspaceHost } from "../hostSession";
import type { PhoneHost } from "../phoneBackend";
import { getCachedReviewQueue, getReviewAttention, refreshReview, reviewUnavailable, useReviewQueue } from "../reviewQueue";
import type { Workspace } from "../types";
import { ChevronRight } from "./icons";

export type ReviewProject = { key: string; host: PhoneHost; workspace: Workspace };

export function reviewProjects(hosts: PhoneHost[], workspaces: Workspace[]): ReviewProject[] {
  const projects: ReviewProject[] = [];
  for (const workspace of workspaces) {
    if (workspace.hidden || !workspace.path) continue;
    const host = hosts.find(host => host.machine.id === workspaceHost(workspace));
    if (!host) continue;
    const key = JSON.stringify([host.machine.id, workspace.path]);
    if (!projects.some(project => project.key === key)) projects.push({ key, host, workspace });
  }

  return projects;
}

export function ReviewAttentionSubscription({ project, changed, interval }: { project: ReviewProject; changed(): void; interval?: number }) {
  const snapshot = useReviewQueue(project.host.backend, project.workspace.path, interval);
  useEffect(changed, [snapshot, changed]);
  return null;
}

export function ReviewAttentionWatch({ hosts, workspaces, onAttention }: {
  hosts: PhoneHost[]; workspaces: Workspace[]; onAttention(needsAttention: boolean): void;
}) {
  const [tick, changed] = useReducer(value => value + 1, 0);
  const projects = reviewProjects(hosts, workspaces);
  const needsAttention = projects.some(({ host, workspace }) => {
    const queue = getCachedReviewQueue(host.backend, workspace.path);
    return queue ? queue.items.some(pr => pr.needsAttention) : (getReviewAttention(host.backend, workspace.path) ?? 0) > 0;
  });
  useEffect(() => { onAttention(needsAttention); }, [needsAttention, onAttention, tick]);
  return <>{projects.map(project => <ReviewAttentionSubscription key={project.key} project={project} changed={changed} interval={30000} />)}</>;
}

function ProjectRow({ project, onOpen }: { project: ReviewProject; onOpen(): void }) {
  const { queue, error } = useReviewQueue(project.host.backend, project.workspace.path);
  const unavailable = reviewUnavailable(project.host.backend, project.workspace.path);
  const needs = queue?.items.filter(pr => pr.needsAttention).length ?? 0;
  let detail = "Checking pull requests…";
  if (unavailable) detail = unavailable;
  else if (error) detail = "Couldn’t refresh · Open to retry";
  else if (queue) {
    const total = queue.items.length;
    detail = total ? `${total}${queue.truncated ? "+" : ""} open · ${needs}${queue.truncated ? "+" : ""} need${needs === 1 && !queue.truncated ? "s" : ""} attention` : "No open pull requests";
  }
  return <button type="button" className="ph-srow" disabled={!!unavailable} onClick={onOpen}>
    <span className="ph-grow"><strong>{project.workspace.name}</strong><small>{project.workspace.path}</small><small>{detail}</small></span>
    {!unavailable && <ChevronRight size={16} />}
  </button>;
}

export function PhoneCodeReview({ hosts, workspaces, covered, onClose, onOpenRoom }: {
  hosts: PhoneHost[];
  workspaces: Workspace[];
  covered: boolean;
  onClose(): void;
  onOpenRoom(hostId: string, roomId: string): void;
}) {
  const projects = reviewProjects(hosts, workspaces);
  // Choose once on entry. A late queue response must never dismiss a visible chooser.
  const [selection, setSelection] = useState<string | null>(() => {
    if (projects.length === 1) return projects[0].key;
    const cached = projects.map(project => ({ project, queue: getCachedReviewQueue(project.host.backend, project.workspace.path) }));
    return (cached.find(({ queue }) => queue?.items.some(pr => pr.needsAttention))
      ?? cached.find(({ queue }) => queue?.items.length))?.project.key ?? null;
  });
  const selected = projects.find(project => project.key === selection) ?? (!selection && projects.length === 1 ? projects[0] : undefined);
  useEffect(() => {
    if (!selection && selected) setSelection(selected.key);
  }, [selection, selected?.key]);
  if (selected) {
    return <div className="ph-content ph-review" inert={covered}>
      <CodeReview key={selected.key} mobile backend={selected.host.backend} cwd={selected.workspace.path}
        onClose={onClose} onSwitchProject={projects.length > 1 ? () => setSelection(null) : undefined}
        onOpenRoom={roomId => onOpenRoom(selected.host.machine.id, roomId)} />
    </div>;
  }

  return <main className="ph-content ph-review-projects" inert={covered}>
    <button type="button" className="ph-back" onClick={onClose}>‹ More</button>
    <h2>Code Review</h2>
    {selection && <p role="status">The selected project is unavailable. Reconnect its machine to resume review.</p>}
    {hosts.length === 0 && <p className="ph-intro">Connect a machine to see its project queues.</p>}
    {hosts.map(host => {
      const group = projects.filter(project => project.host === host);
      return <section key={host.machine.id} aria-label={host.machine.name}>
        <h3 className="ph-section">{host.machine.name}</h3>
        {group.length ? <div className="ph-list">{group.map(project =>
          <ProjectRow key={project.key} project={project} onOpen={() => { setSelection(project.key); void refreshReview(project.host.backend, project.workspace.path); }} />
        )}</div> : <p className="ph-intro">No active projects.</p>}
      </section>;
    })}
  </main>;
}
