import { AssistantTeamRow } from "./AssistantTeamRow";
import { assistantStatus, type AssistantStatus } from "./assistantStatus";
import { assistantIdentityKey, type AssistantRef } from "./assistantIdentity";
import type { PersonalAssistantSummary } from "./usePersonalAssistants";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode, type KeyboardEvent as ReactKeyboardEvent } from "react";
import type { Backend, HostEntry } from "./backend";
import type { AppSection, Pane, PaneStatus, ThreadStatus, Workspace } from "./types";
import { label as flagLabel, workspaceFlag, type Signal } from "./attention";
import { workspaceHost } from "./hostSession.ts";
import type { HostConnectionStore } from "./hostConnections";
import { ageWords, hostTints, projectGroups, sidebarSections, twinPath, type ProjectBlock } from "./sidebarModel.ts";
import { cleanParentId, projectSubThreads, readSubThreadFolds, subThreadKey, writeSubThreadFolds } from "./subThreads.ts";
import { DOT_WORDS, dotState, LOCAL_HOST_NAME } from "./hostFacts.ts";
import { useReviewAttention } from "./reviewQueue";
import { MenuList, type MenuAnchor, type MenuEntry } from "./Menu";
import { HoverCard, ProjectCard, ThreadCard, useHoverCard } from "./HoverCards";
import { Glyph, ProjectFolder } from "./SidebarIcons";
import { DeckIcon } from "./DeckIcon";
import { PullMark } from "./PullMark";
import { pullWords, type ThreadPull } from "./pullRequest.ts";
import { ThreadName } from "./ThreadName";
import { WorkspaceHostMenu } from "./WorkspaceHostMenu";
import { shortcutList } from "./shortcuts";
import type { ScheduledLoop } from "./scheduledSidebar.ts";

// The rail, as in Codex: Pinned, Projects and Recents. Projects mixes This
// Mac's folders and servers' folders in host groups. App owns the data and the actions; this
// draws them and keeps the rail's own menus and hover cards.

export interface ProjectSidebarProps {
  assistants?: PersonalAssistantSummary[];
  assistantStatusFor?: (ref:AssistantRef) => AssistantStatus;
  selectedAssistant?: AssistantRef | null;
  rosterProblem?: string | null;
  assistantBackend?: (ref:AssistantRef) => Backend | undefined;
  onOpenAssistant?: (ref:AssistantRef) => void;
  floatingAssistant?: AssistantRef | null;
  onPopOutAssistant?: (ref:AssistantRef) => void;
  onCreateAssistant?: () => void;
  backend: Backend;
  section: AppSection;
  panes: Pane[];
  workspaces: Workspace[];
  deleting: ReadonlySet<string>;
  activeWorkspace: string | null;
  focusedPane: string | null;
  hosts: HostEntry[];
  attention: Record<string, Signal>;
  /** ApexAgent blockers per project; these stay until resolved, not until read. */
  monitorAttention?: Record<string, { blocking: boolean; signal: Signal | null }>;
  threadStatus: Record<string, ThreadStatus>;
  statusOf(pane: Pane): PaneStatus;
  programOf(pane: Pane): string;
  /** Bumped to rename a row in place. */
  paneRename: Record<string, number>;
  workspaceRename: Record<string, number>;
  paneMenu(pane: Pane): MenuEntry[];
  reviewBackend?(workspace: Workspace): Backend | null;
  onReview?(workspace: Workspace): void;
  projectMenu(workspace: Workspace): MenuEntry[];
  onOpenPane(pane: Pane): void;
  onTogglePin(pane: Pane): void;
  /** Whether a thread's pull request shows under its title, from Settings. */
  showPulls: boolean;
  onOpenPull(pull: ThreadPull): void;
  onRenamePane(id: string, title: string): void;
  onRenameWorkspace(id: string, name: string): void;
  onProjectClick(workspace: Workspace): void;
  onProjectPin(workspace: Workspace): void;
  onReorderProject(sourceId: string, targetId: string, after: boolean): void;
  onNewIn(workspace: Workspace): void;
  onAddWorkspace(hostId: string): Promise<void>;
  onManageHosts(): void;
  appearanceOpen: boolean;
  settingsOpen: boolean;
  onOpenAppearance(): void;
  /** Appearance changes waiting for Apply, shown on Settings while it's closed. */
  appearanceDraftCount?: number;
  onOpenSettings(): void;
  onLauncherError?(message: string): void;
  onRestore(pane: Pane): void;
  /** The Search Deck field, pinned above the lists. */
  search?: ReactNode;
  /** The Chats section, drawn above Projects. */
  chats?: ReactNode;
  /** Recurring loops still going, drawn above Pinned. The section hides when it is empty. */
  scheduled?: ScheduledLoop[];
  /** Open the thread a scheduled loop belongs to. */
  onOpenScheduled?(roomId: string): void;
  /** Host-owned recoverable thread Trash, distinct from the local archive. */
  trash?: ReactNode;
  style?: CSSProperties;
}

type OpenMenu = { kind: "pane" | "project" | "archived"; id: string; anchor: MenuAnchor; opener: HTMLElement | null };

const noStore = { subscribe: () => () => {}, get: () => null };

/** A server's name and connection dot, beside its project's name. */
function HostTag({ store, name }: { store?: HostConnectionStore; name: string }) {
  const source = store ?? noStore;
  const state = useSyncExternalStore(source.subscribe, source.get);
  const dot = state ? dotState(state.status) : "idle";
  return <span className="host-tag">
    <span className="host-name" title={name}>{name}</span>
    <span className={`hdot ${dot}`} role="img" aria-label={DOT_WORDS[dot]} title={`${name}: ${DOT_WORDS[dot]}`} />
  </span>;
}

/** Slide a long title along while the pointer is on its row. */
function marquee(row: HTMLElement) {
  const title = row.querySelector<HTMLElement>(".pane-row-clip > .pane-row-title");
  const clip = title?.parentElement;
  if (!title || !clip) return;
  const extra = title.scrollWidth - clip.clientWidth;
  row.style.setProperty("--shift", extra > 0 ? `${-extra - 2}px` : "0px");
}

const menuKey = (event: ReactKeyboardEvent) => event.key === "ContextMenu" || (event.shiftKey && event.key === "F10");

function ProjectReviewBadge({ backend, workspace, onOpen }: { backend: Backend | null; workspace: Workspace; onOpen(): void }) {
  const count = useReviewAttention(backend, workspace.path);
  if (!count) return null;
  const label = `${count} pull request${count === 1 ? "" : "s"} need${count === 1 ? "s" : ""} your attention in ${workspace.name}`;
  return <button type="button" className="project-review-count" title={label} aria-label={label} onClick={onOpen}>{count} {count === 1 ? "needs" : "need"} you</button>;
}

function ApexDriverLauncher({ onError }: { onError?: (message: string) => void }) {
  const [available, setAvailable] = useState(false);
  const [opening, setOpening] = useState(false);
  useEffect(() => {
    let active = true;
    void window.apexDeck?.apexDriver?.available().then(ok => {
      if (active) setAvailable(ok);
    }).catch(() => {});
    return () => { active = false; };
  }, []);

  if (!available) return null;
  async function reveal() {
    setOpening(true);
    try {
      if (!await window.apexDeck?.apexDriver?.reveal()) throw new Error();
    } catch {
      // The dev build's page comes from the Vite server, the installed one's from app://deck.
      onError?.(window.location.protocol === "http:"
        ? "Couldn’t open ApexDriver Dev. It may still be building. Check the terminal running desktop:dev."
        : "Couldn’t open ApexDriver. Check that the signed Preview is installed in Applications.");
    } finally {
      setOpening(false);
    }
  }
  return <button type="button" className="icon apex-driver-launcher" aria-label="Open ApexDriver"
    title="Open ApexDriver" onClick={reveal} disabled={opening}>
    <svg width="18" height="18" viewBox="0 0 64 64" aria-hidden="true">
      <path fill="none" stroke="currentColor" strokeWidth="4.7"
        d="M20 16L32 4 44 16M48 20L60 32 48 44M44 48L32 60 20 48M16 44L4 32 16 20" />
      <path d="M19 31L43 21 31 45 28 34Z" fill="currentColor" />
    </svg>
  </button>;
}

export function ProjectSidebar(props: ProjectSidebarProps) {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const settingsShortcut = shortcutList(mac).find(binding => binding.label === 'Settings')!.keys;
  const { backend, section, panes, workspaces, deleting, hosts } = props;
  const lists = useMemo(() => sidebarSections(panes, workspaces, section, deleting), [panes, workspaces, section, deleting]);
  const groups = useMemo(() => projectGroups(lists.projects, hosts.map(h => h.id)), [lists.projects, hosts]);
  const tints = useMemo(() => hostTints(hosts.filter((h) => h.remote).map((h) => h.id)), [hosts]);
  const [menu, setMenu] = useState<OpenMenu | null>(null);
  const [projectsOpen, setProjectsOpen] = useState(true);
  const [collapsedHosts, setCollapsedHosts] = useState<ReadonlySet<string>>(new Set());
  const [collapsedParents, setCollapsedParents] = useState<ReadonlySet<string>>(() => readSubThreadFolds());
  const toggleParentFold = (key: string) => {
    setCollapsedParents((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      writeSubThreadFolds(next);
      return next;
    });
  };
  const [dragging, setDragging] = useState<string | null>(null);
  const [dropTarget, setDropTarget] = useState<{ id: string; after: boolean } | null>(null);
  const dragSource = useRef<string | null>(null);
  const pendingDrop = useRef<{ id: string; after: boolean } | null>(null);
  const [moveStatus, setMoveStatus] = useState("");
  const hover = useHoverCard();
  const rail = useRef<HTMLElement>(null);
  const now = Date.now();

  const hostName = (hostId: string) => {
    if (hostId === "local") return LOCAL_HOST_NAME;
    const saved = hosts.find((h) => h.id === hostId)?.name;
    if (saved) return saved;
    try { return backend.machines?.connection(hostId).get().name ?? hostId; } catch { return hostId; }
  };
  const storeOf = (hostId: string): HostConnectionStore | undefined => {
    try { return backend.machines?.connection(hostId); } catch { return undefined; }
  };
  const open = (next: OpenMenu) => { hover.hide(); setMenu(next); };
  const toggle = (kind: OpenMenu["kind"], id: string, button: HTMLElement) =>
    menu?.kind === kind && menu.id === id ? setMenu(null) : open({ kind, id, anchor: { rect: button.getBoundingClientRect() }, opener: button });

  const clearDrop = () => { pendingDrop.current = null; setDropTarget(null); };
  const endDrag = () => { dragSource.current = null; setDragging(null); clearDrop(); };
  const reorder = (source: Workspace, target: Workspace, after: boolean) => {
    props.onReorderProject(source.id, target.id, after);
    setMoveStatus(`${source.name} moved ${after ? "after" : "before"} ${target.name} on ${hostName(workspaceHost(source))}.`);
  };
  const neighbors = (workspace: Workspace) => {
    const own = (groups.find(g => g.hostId === workspaceHost(workspace))?.projects ?? [])
      .filter(p => !!p.workspace.pinned === !!workspace.pinned);
    const i = own.findIndex(p => p.workspace.id === workspace.id);
    return { up: own[i - 1]?.workspace, down: own[i + 1]?.workspace };
  };
  const moveProject = (workspace: Workspace, direction: "up" | "down") => {
    const target = neighbors(workspace)[direction];
    if (target) reorder(workspace, target, direction === "down");
  };

  const row = (pane: Pane, where: "pinned" | "project" | "recent", sub?: { isChild?: boolean; childCount?: number; foldKey?: string; folded?: boolean; hasChildAttention?: boolean }) => {
    const flat = where !== "project";
    const workspace = workspaces.find((w) => w.id === pane.workspaceId);
    const hostId = workspace ? workspaceHost(workspace) : "local";
    const status = props.statusOf(pane);
    const flag = props.attention[pane.id];
    const program = props.programOf(pane);
    const lit = menu?.kind === "pane" && menu.id === pane.id;
    const more = (el: HTMLElement) => el.querySelector<HTMLElement>(".row-more");
    const kindName = pane.kind === "chat" ? "Thread name" : pane.kind === "preview" ? "Preview name" : "Terminal name";
    const title = <ThreadName className="pane-row-title" title={pane.title} onRename={(name) => props.onRenamePane(pane.id, name)} renameRequest={where === "recent" ? undefined : props.paneRename[pane.id]} label={kindName} />;
    const pull = props.showPulls && pane.kind === "chat" && pane.pr && (
      <button type="button" className="pane-row-pull" title={`${pullWords(pane.pr)}. Click to open it on GitHub.`} aria-label={`Open ${pullWords(pane.pr)}`}
        onClick={(event) => { event.stopPropagation(); props.onOpenPull(pane.pr!); }} onKeyDown={(event) => event.stopPropagation()}>
        <PullMark pull={pane.pr} />
      </button>
    );
    return (
      <div role="button" tabIndex={0} key={`${where}:${pane.id}`} data-pane-row={pane.id}
        data-sub-thread={sub?.isChild ? "true" : undefined}
        draggable={pane.kind === "chat" && !!workspace}
        onDragStart={(event) => {
          if (pane.kind !== "chat" || !workspace) return;
          event.dataTransfer.effectAllowed = "copy";
          event.dataTransfer.setData("application/x-apex-agent-source", JSON.stringify({ workspaceId: workspace.id, hostId, cwd: workspace.path, kind: "thread", sourceId: pane.id }));
        }}
        className={["pane-row", flat && "flat", sub?.isChild && "sub-thread-row", pull && "has-pull", pane.id === props.focusedPane && !pane.closed && "focused", pane.closed && "closed", !pane.closed && "on-canvas", pane.unread && "unread", lit && "lit"].filter(Boolean).join(" ")}
        title={pane.closed ? "Closed. Click to open it again." : undefined}
        onClick={() => props.onOpenPane(pane)}
        onContextMenu={(event) => { event.preventDefault(); event.stopPropagation(); open({ kind: "pane", id: pane.id, anchor: { x: event.clientX, y: event.clientY }, opener: more(event.currentTarget) }); }}
        onKeyDown={(event) => {
          if (event.target !== event.currentTarget) return;
          if (event.key === "Enter") { event.preventDefault(); props.onOpenPane(pane); }
          else if (menuKey(event)) {
            event.preventDefault();
            const button = more(event.currentTarget);
            if (button) open({ kind: "pane", id: pane.id, anchor: { rect: button.getBoundingClientRect() }, opener: button });
          }
        }}
        onMouseEnter={(event) => { marquee(event.currentTarget); if (pane.kind === "chat") hover.enter("thread", pane.id, event.currentTarget); }}
        onMouseLeave={hover.leave}>
        {sub?.childCount && sub.foldKey ? (
          <button
            type="button"
            className="sub-thread-toggle"
            aria-expanded={!sub.folded}
            aria-label={`${sub.folded ? "Show" : "Hide"} sub-threads of ${pane.title}`}
            onClick={(event) => { event.stopPropagation(); toggleParentFold(sub.foldKey!); }}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                event.stopPropagation();
                toggleParentFold(sub.foldKey!);
              }
            }}>
            <span aria-hidden="true">{sub.folded ? "▸" : "▾"}</span>
          </button>
        ) : null}
        {sub?.isChild && (
          <svg className="sub-thread-mark" aria-hidden="true" viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
            <path d="M2.5 2.5v4.5h6.5M6.5 4.5 9 7l-2.5 2.5" />
          </svg>
        )}
        <span className={`dot ${sub?.folded && sub?.hasChildAttention && status === "idle" ? "needs" : status}`} title={status} />
        {/* Pinned and Recents: a sub-thread sits away from its parent, so its ↳ goes between the dot and the title. */}
        {flat && !sub && pane.parentId && (
          <svg className="sub-thread-mark inline" aria-hidden="true" viewBox="0 0 12 12" width="11" height="11" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
            <path d="M2.5 2.5v4.5h6.5M6.5 4.5 9 7l-2.5 2.5" />
          </svg>
        )}
        {pane.kind === "chat" ? <span className="pane-row-main"><span className="pane-row-clip">{title}</span>{pull}</span> : title}
        {program && <span className="program-title">· {program}</span>}
        {flag && <span className={`flag ${flag.kind}`} title={flag.note}>{flagLabel(flag.kind)}</span>}
        {pane.unread && <span className="unread-mark" role="img" aria-label="Unread" title="Unread" />}
        {flat && hostId !== "local" && <span className="globe-end" title={hostName(hostId)} style={{ color: tints.get(hostId) }}><Glyph name="globe" size={14} /></span>}
        <span className="row-acts" onClick={(event) => event.stopPropagation()} onKeyDown={(event) => event.stopPropagation()}>
          <button className="act row-more" aria-label={`More for ${pane.title}`} aria-haspopup="menu" aria-expanded={lit} title="More"
            onClick={(event) => toggle("pane", pane.id, event.currentTarget)}><Glyph name="dots" size={15} /></button>
          <button className={`act ${pane.pinned ? "on" : ""}`} aria-label={pane.pinned ? `Unpin ${pane.title}` : `Pin ${pane.title}`} title={pane.pinned ? "Unpin" : "Pin"}
            onClick={() => props.onTogglePin(pane)}><Glyph name="pin" size={13} /></button>
        </span>
      </div>
    );
  };

  const project = ({ workspace, panes: own }: ProjectBlock) => {
    const hostId = workspaceHost(workspace);
    const remote = hostId !== "local";
    const twin = twinPath(workspace, workspaces);
    const folded = !!workspace.collapsed;
    const lit = menu?.kind === "project" && menu.id === workspace.id;
    const inside = panes
      .filter((p) => p.workspaceId === workspace.id && props.attention[p.id] && !deleting.has(p.id) && !p.archived)
      .map((p) => ({ where: p.kind === "chat" ? "Threads" as const : "Code" as const, signal: props.attention[p.id] }));
    const monitorSignal = props.monitorAttention?.[workspace.id]?.signal;
    if (monitorSignal) inside.push({ where: "Threads", signal: monitorSignal });
    const flag = workspaceFlag(inside, section === "code" ? "Code" : section === "threads" ? "Threads" : null);
    const more = (el: HTMLElement) => el.querySelector<HTMLElement>(".project-more");
    const newWhat = section === "code" ? "terminal" : "thread";
    return (
      <div key={workspace.id} className="ws">
        <div className={`ws-row ${workspace.id === props.activeWorkspace ? "active" : ""} ${lit ? "lit" : ""} ${dragging === workspace.id ? "project-dragging" : ""} ${dropTarget?.id === workspace.id ? dropTarget.after ? "project-drop-after" : "project-drop-before" : ""}`} data-host-id={hostId}
          onDragOver={(event) => {
            const source = workspaces.find(w => w.id === dragSource.current && !w.hidden);
            if (!source || source.id === workspace.id || workspaceHost(source) !== hostId || !!source.pinned !== !!workspace.pinned) { clearDrop(); return; }
            event.preventDefault();
            event.dataTransfer.dropEffect = "move";
            const rect = event.currentTarget.getBoundingClientRect();
            const next = { id: workspace.id, after: event.clientY > rect.top + rect.height / 2 };
            pendingDrop.current = next;
            if (dropTarget?.id !== next.id || dropTarget.after !== next.after) setDropTarget(next);
          }}
          onDragLeave={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) clearDrop(); }}
          onDrop={(event) => {
            const source = workspaces.find(w => w.id === dragSource.current && !w.hidden);
            const target = pendingDrop.current;
            if (source && target?.id === workspace.id && workspaceHost(source) === hostId && !!source.pinned === !!workspace.pinned) {
              event.preventDefault();
              event.stopPropagation();
              reorder(source, workspace, target.after);
            }
            endDrag();
          }}
          onMouseEnter={(event) => hover.enter("project", workspace.id, event.currentTarget)} onMouseLeave={hover.leave}
          onContextMenu={(event) => { event.preventDefault(); event.stopPropagation(); open({ kind: "project", id: workspace.id, anchor: { x: event.clientX, y: event.clientY }, opener: more(event.currentTarget) }); }}>
          {/* A div, not a button, so the name inside can be renamed in place. */}
          <div role="button" tabIndex={0} data-workspace={workspace.id} className="ws-name" title={workspace.path || workspace.name}
            draggable
            aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
            onDragStart={(event) => {
              if ((event.target as HTMLElement).closest("input, textarea")) { event.preventDefault(); return; }
              hover.hide(); setMenu(null); dragSource.current = workspace.id; setDragging(workspace.id);
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData("application/x-apex-project-order", workspace.id);
            }}
            onDragEnd={endDrag}
            aria-expanded={!folded}
            aria-label={[workspace.name, remote ? `on ${hostName(hostId)}` : "", flag?.title].filter(Boolean).join(", ")}
            onClick={() => props.onProjectClick(workspace)}
            onKeyDown={(event) => {
              if (event.target !== event.currentTarget) return;
              if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) { event.preventDefault(); moveProject(workspace, event.key === "ArrowUp" ? "up" : "down"); }
              else if (event.key === "Enter" || event.key === " ") { event.preventDefault(); props.onProjectClick(workspace); }
              else if (event.key === "F2") { event.preventDefault(); props.projectMenu(workspace).find((e) => e.key === "edit")?.onSelect?.(); }
              else if (menuKey(event)) {
                event.preventDefault();
                const button = more(event.currentTarget.parentElement!);
                if (button) open({ kind: "project", id: workspace.id, anchor: { rect: button.getBoundingClientRect() }, opener: button });
              }
            }}>
            <ProjectFolder open={!folded} tint={remote ? tints.get(hostId) : undefined} />
            <span className={`ws-label ${twin ? "two" : ""}`}>
              <ThreadName className="ws-title" title={workspace.name} label="Project name" tooltip={workspace.path || workspace.name} renameRequest={props.workspaceRename[workspace.id]} onRename={(name) => props.onRenameWorkspace(workspace.id, name)} />
              {twin && <span className="twin" title={workspace.path}>{twin}</span>}
            </span>
            {remote && <HostTag store={storeOf(hostId)} name={hostName(hostId)} />}
            {flag && <span className={`flag-count ${flag.worst ?? ""}`} title={flag.title} aria-label={flag.title}>{flag.text}</span>}
          </div>
          {workspace.path && props.onReview && <ProjectReviewBadge workspace={workspace} backend={props.reviewBackend?.(workspace) ?? null} onOpen={() => props.onReview?.(workspace)} />}
          <span className="row-acts">
            <button className="act project-more" aria-label={`More for ${workspace.name}`} aria-haspopup="menu" aria-expanded={lit} title="More"
              onClick={(event) => toggle("project", workspace.id, event.currentTarget)}><Glyph name="dots" size={15} /></button>
            {section !== "agents" && <button className="act" aria-label={`New ${newWhat} in ${workspace.name}`} title={`New ${newWhat} in ${workspace.name}`}
              onClick={() => props.onNewIn(workspace)}><Glyph name="newIn" size={14} /></button>}
          </span>
        </div>
        {!folded && (own.length > 0 ? (() => {
          const projected = projectSubThreads(own.map((p) => ({ ...p, hostId })));
          const out: ReactNode[] = [];
          for (const group of projected.groups) {
            const fKey = subThreadKey(hostId, group.root.id);
            const isCollapsed = collapsedParents.has(fKey);
            const hasChildAttention = group.children.some((c) => Boolean(props.attention[c.id]) || c.unread);
            out.push(row(group.root, "project", group.children.length > 0 ? { childCount: group.children.length, foldKey: fKey, folded: isCollapsed, hasChildAttention } : undefined));
            if (!isCollapsed) {
              for (const child of group.children) {
                out.push(row(child, "project", { isChild: true }));
              }
            }
          }
          for (const orphan of projected.orphans) {
            out.push(row(orphan, "project", { isChild: true }));
          }
          return out;
        })() : (section === "code" || section === "threads") ? <div className="no-threads">{section === "code" ? "No terminals" : "No threads"}</div> : null)}
      </div>
    );
  };

  const menuEntries = (): MenuEntry[] => {
    if (!menu) return [];
    if (menu.kind === "pane") { const pane = panes.find((p) => p.id === menu.id); return pane ? props.paneMenu(pane) : []; }
    if (menu.kind === "project") {
      const w = workspaces.find((x) => x.id === menu.id);
      if (!w) return [];
      const near = neighbors(w);
      return [...props.projectMenu(w),
        { key: "move-up", label: "Move up", keys: "⌥↑", separated: true, disabled: !near.up, onSelect: () => moveProject(w, "up") },
        { key: "move-down", label: "Move down", keys: "⌥↓", disabled: !near.down, onSelect: () => moveProject(w, "down") }];
    }
    return lists.archived.map((pane) => ({ key: pane.id, label: pane.title, side: workspaces.find((w) => w.id === pane.workspaceId)?.name ?? "", onSelect: () => props.onRestore(pane) }));
  };

  const card = () => {
    const target = hover.target;
    if (!target || menu) return null;
    const left = (rail.current?.getBoundingClientRect().right ?? 0) + 6;
    const frame = (children: React.ReactNode) => <HoverCard left={left} top={target.top} onEnter={hover.keep} onLeave={hover.leave}>{children}</HoverCard>;
    if (target.kind === "project") {
      const w = workspaces.find((x) => x.id === target.id);
      if (!w) return null;
      const hostId = workspaceHost(w);
      const remote = hostId !== "local";
      const threads = panes.filter((p) => p.workspaceId === w.id && p.kind === "chat" && !p.archived && !deleting.has(p.id) && !cleanParentId(p.id, p.parentId)).length;
      return frame(<ProjectCard name={w.name} path={w.path} remote={remote} hostName={hostName(hostId)} tint={tints.get(hostId) ?? ""} threads={threads}
        pinned={!!w.pinned} store={remote ? storeOf(hostId) : undefined} folder={<ProjectFolder tint={remote ? tints.get(hostId) : undefined} size={14} />}
        onPin={() => props.onProjectPin(w)} onRetry={() => storeOf(hostId)?.retryNow()} onConnect={() => { try { backend.machines?.get(hostId); } catch { /* removed meanwhile */ } }} />);
    }
    const pane = panes.find((p) => p.id === target.id);
    const w = pane && workspaces.find((x) => x.id === pane.workspaceId);
    if (!pane || !w) return null;
    const hostId = workspaceHost(w);
    const remote = hostId !== "local";
    return frame(<ThreadCard title={pane.title} project={w.name} hostName={hostName(hostId)} remote={remote} tint={tints.get(hostId) ?? ""} twin={twinPath(w, workspaces)}
      age={pane.activeAt ? ageWords(now - pane.activeAt) : ""} who={props.threadStatus[pane.id]?.who ?? []} folder={<ProjectFolder tint={remote ? tints.get(hostId) : undefined} size={14} />} />);
  };

  const showAssistantMachine = hosts.some(host => host.remote);
  return (
    <aside ref={rail} className="rail" style={props.style}>
      {props.search}
      {/* Only the lists scroll; the preferences row below stays at the bottom. */}
      <div className="rail-scroll" onScroll={hover.hide}>
      <div className="rail-sec"><span>Your team</span><button type="button" className="icon" aria-label="Add teammate" onClick={props.onCreateAssistant}>+</button></div>
      {props.assistants?.map(assistant => <AssistantTeamRow key={assistantIdentityKey(assistant.ref)} assistant={assistant} showMachine={showAssistantMachine} status={props.assistantStatusFor?.(assistant.ref) ?? assistantStatus({offline:assistant.offline,paused:assistant.paused,personalTasks:assistant.personalTasks,delegatedTasks:[]})} selected={!!props.selectedAssistant && assistantIdentityKey(props.selectedAssistant)===assistantIdentityKey(assistant.ref)} backend={props.assistantBackend?.(assistant.ref)} floated={!!props.floatingAssistant && assistantIdentityKey(props.floatingAssistant)===assistantIdentityKey(assistant.ref)} onPopOut={props.onPopOutAssistant} onOpen={ref=>props.onOpenAssistant?.(ref)}/>)}
      {!props.assistants?.length && <p className="assistant-team-empty">{props.rosterProblem ?? 'No assistants yet.'}</p>}
      {/* Loops live here, not in the composer: a quiet line per loop, nothing when there are none. */}
      {props.scheduled && props.scheduled.length > 0 && <>
        <div className="rail-sec" data-sec="scheduled">Scheduled</div>
        {props.scheduled.map((item) => (
          <button type="button" key={`scheduled:${item.roomId}`} className="scheduled-row" data-scheduled-room={item.roomId}
            title={`${item.title} · ${item.status}${item.cadence ? ` · every ${item.cadence}` : ""}`}
            onClick={() => props.onOpenScheduled?.(item.roomId)}>
            <span className={`scheduled-dot ${item.status.toLowerCase().replaceAll(" ", "-")}`} aria-hidden="true" />
            <span className="scheduled-title">{item.title}</span>
            {item.cadence && <span className="scheduled-cadence">{item.cadence}</span>}
            <span className="scheduled-status">{item.status}</span>
          </button>
        ))}
      </>}
      {lists.pinned.length > 0 && <>
        <div className="rail-sec" data-sec="pinned">Pinned</div>
        {lists.pinned.map((pane) => row(pane, "pinned"))}
      </>}
      {props.chats}
      <div className="rail-sec" data-sec="projects">
        <button className="rail-sec-toggle" aria-expanded={projectsOpen} onClick={() => setProjectsOpen((was) => !was)}>
          Projects <Glyph name={projectsOpen ? "chevDown" : "chevRight"} size={12} />
        </button>
        <WorkspaceHostMenu backend={backend} choose={props.onAddWorkspace} manage={props.onManageHosts} />
      </div>
      {projectsOpen && (lists.projects.length === 0 ? <p className="muted rail-empty">Add a folder to get started.</p> : groups.map(group => {
        const folded = collapsedHosts.has(group.hostId);
        return <section className="project-host-group" data-project-host={group.hostId} key={group.hostId} aria-label={`${hostName(group.hostId)} projects`}>
          <button type="button" className="project-host-toggle" aria-expanded={!folded} onClick={() => {
            hover.hide(); endDrag();
            setCollapsedHosts(old => { const next = new Set(old); if (next.has(group.hostId)) next.delete(group.hostId); else next.add(group.hostId); return next; });
          }}>
            <Glyph name={folded ? "chevRight" : "chevDown"} size={12} />
            <span className="project-host-name" title={hostName(group.hostId)}>{hostName(group.hostId)}</span>
            <span className="project-host-count">{group.projects.length}</span>
          </button>
          {!folded && group.projects.map(project)}
        </section>;
      }))}
      <span className="project-order-status" role="status">{moveStatus}</span>
      {lists.recents.length > 0 && <>
        <div className="rail-sec" data-sec="recents">Recents</div>
        {lists.recents.map((pane) => row(pane, "recent"))}
      </>}
      {lists.archived.length > 0 && (
        <div className="rail-foot">
          <span className="rail-foot-item">
            <span>Archived ({lists.archived.length})</span><span aria-hidden="true">·</span>
            <button className="ghost" aria-label="Show archived threads" aria-haspopup="menu" aria-expanded={menu?.kind === "archived"} onClick={(event) => toggle("archived", "archived", event.currentTarget)}>Show</button>
          </span>
        </div>
      )}
      {props.trash}
      </div>
      <div className="rail-controls" aria-label="Preferences">
        <ApexDriverLauncher onError={props.onLauncherError} />
        <span className="rail-version" title={`Apex Deck ${__APP_VERSION__}`}>Apex Deck <span>{__APP_VERSION__}</span></span>
        <button className={props.appearanceOpen ? "icon active" : "icon"} onClick={props.onOpenAppearance} aria-label="Appearance" title="Appearance" aria-pressed={props.appearanceOpen}>
          <DeckIcon name="moon" />
        </button>
        <button className={props.settingsOpen ? "icon active" : "icon"} onClick={props.onOpenSettings} aria-label={props.appearanceDraftCount ? `Settings, ${props.appearanceDraftCount} unapplied appearance change${props.appearanceDraftCount === 1 ? "" : "s"}` : "Settings"} title={`Settings (${settingsShortcut})`} aria-pressed={props.settingsOpen}>
          <DeckIcon name="settings" />
          {props.appearanceDraftCount ? <span className="appearance-draft-count" aria-hidden="true">{props.appearanceDraftCount}</span> : null}
        </button>
      </div>
      {menu && <MenuList id={`${menu.kind}:${menu.id}`} entries={menuEntries()} anchor={menu.anchor} opener={menu.opener}
        label={menu.kind === "archived" ? "Archived threads" : undefined} onClose={() => setMenu(null)} />}
      {card()}
    </aside>
  );
}
