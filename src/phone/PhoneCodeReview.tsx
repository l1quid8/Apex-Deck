import { useEffect, useReducer, useState } from "react";
import { CodeReview } from "../CodeReview";
import { workspaceHost } from "../hostSession";
import type { PhoneHost } from "../phoneBackend";
import { getCachedReviewQueue, getReviewAttention, useReviewAttention } from "../reviewQueue";
import type { Workspace } from "../types";
import { CheckCircle, ChevronRight, Command, Folder, GitBranch, Terminal } from "./icons";

type Project = { key: string; host: PhoneHost; workspace: Workspace };

function reviewProjects(hosts: PhoneHost[], workspaces: Workspace[]): Project[] {
  const projects: Project[] = [];
  for (const workspace of workspaces) {
    if (workspace.hidden || !workspace.path) continue;
    const host = hosts.find(host => host.machine.id === workspaceHost(workspace));
    if (!host) continue;
    const key = JSON.stringify([host.machine.id, workspace.path]);
    if (!projects.some(project => project.key === key)) projects.push({ key, host, workspace });
  }

  return projects;
}

function AttentionSubscription({ project, changed }: { project: Project; changed(): void }) {
  const count = useReviewAttention(project.host.backend, project.workspace.path);
  useEffect(changed, [count, changed]);
  return null;
}

const destinations = [
  ["agents", "Agents", Command],
  ["code", "Code", Terminal],
  ["tasks", "Tasks", CheckCircle],
  ["library", "Library", Folder],
  ["review", "Code Review", GitBranch],
] as const;

export function PhoneMore({ hosts, workspaces, covered, onOpen }: {
  hosts: PhoneHost[]; workspaces: Workspace[]; covered: boolean;
  onOpen(tab: typeof destinations[number][0]): void;
}) {
  const [query, setQuery] = useState("");
  const [, changed] = useReducer(value => value + 1, 0);
  const projects = reviewProjects(hosts, workspaces);
  const counts = projects.map(({ host, workspace }) => getReviewAttention(host.backend, workspace.path));
  const total = counts.reduce<number>((sum, count) => sum + (count ?? 0), 0);
  const partial = counts.includes(undefined);
  const queryText = query.trim().toLowerCase();
  const tiles = destinations.filter(([tab, name]) => {
    const words = tab === "review" ? name + " awaiting review needs attention pull requests" : name;
    return words.toLowerCase().includes(queryText);
  });
  return <main className="ph-content ph-more" inert={covered}>
    <input type="search" className="ph-search" placeholder="Search More" aria-label="Search More" value={query}
      onChange={event => setQuery(event.target.value)} />
    <div className="ph-more-grid">
      {tiles.map(([tab, label, Icon]) =>
        <button type="button" key={tab} onClick={() => onOpen(tab)}>
          <Icon size={22} /><strong>{label}</strong>
          {tab === "review" && <small>{total > 0 ? `${partial ? "At least " : ""}${total} awaiting review` : "Project pull requests"}</small>}
        </button>)}
    </div>
    {!tiles.length && <p className="ph-intro">No matching sections.</p>}
    {projects.map(project => <AttentionSubscription key={project.key} project={project} changed={changed} />)}
  </main>;
}

function ProjectRow({ project, onOpen, changed }: { project: Project; onOpen(): void; changed(): void }) {
  const count = useReviewAttention(project.host.backend, project.workspace.path);
  useEffect(changed, [count, changed]);
  return <button type="button" className="ph-srow" onClick={onOpen}>
    <span className="ph-grow"><strong>{project.workspace.name}</strong><small>{project.workspace.path}</small></span>
    {count !== undefined && count > 0 && <span>{count} {count === 1 ? "needs" : "need"} attention</span>}
    <ChevronRight size={16} />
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
  const [, changed] = useReducer(value => value + 1, 0);
  // Undefined follows the first available queue; null keeps an explicitly opened chooser visible.
  const [selection, setSelection] = useState<string | null>();
  const known = projects.map(project => ({ project, queue: getCachedReviewQueue(project.host.backend, project.workspace.path) }));
  const automatic = projects.length === 1 ? projects[0]
    : (known.find(({ queue }) => queue?.items.some(pr => pr.needsAttention))
      ?? known.find(({ queue }) => queue?.items.length))?.project;
  const selectedKey = selection === undefined ? automatic?.key : selection;
  const selected = projects.find(project => project.key === selectedKey);
  useEffect(() => {
    if (selection === undefined && selectedKey) setSelection(selectedKey);
  }, [selection, selectedKey]);
  if (selected) {
    return <div className="ph-content ph-review" inert={covered}>
      <div className="ph-section">{selected.host.machine.name} · {selected.workspace.name}</div>
      {projects.length > 1 && <button type="button" className="ph-srow" onClick={() => setSelection(null)}>Switch project</button>}
      <CodeReview key={selected.key} mobile backend={selected.host.backend} cwd={selected.workspace.path}
        onClose={projects.length === 1 ? onClose : () => setSelection(null)}
        onOpenRoom={roomId => onOpenRoom(selected.host.machine.id, roomId)} />
    </div>;
  }

  return <main className="ph-content" inert={covered}>
    <h2>Code Review</h2>
    {selection && <p role="status">The selected project is unavailable. Reconnect its machine to resume review.</p>}
    {hosts.length === 0 && <p className="ph-intro">Connect a machine to see its project queues.</p>}
    {hosts.map(host => {
      const group = projects.filter(project => project.host === host);
      return <section key={host.machine.id} aria-label={host.machine.name}>
        <h3 className="ph-section">{host.machine.name}</h3>
        {group.length ? <div className="ph-list">{group.map(project =>
          <ProjectRow key={project.key} project={project} changed={changed} onOpen={() => setSelection(project.key)} />
        )}</div> : <p className="ph-intro">No active projects.</p>}
      </section>;
    })}
  </main>;
}
