import { useEffect, useReducer, useRef, useState } from "react";
import type { MergedHit } from "../globalSearch";
import {
  financeTileSummary,
  getCachedFinance,
  getCachedUsage,
  refreshFinanceIfStale,
  refreshUsageIfStale,
  subscribeFinance,
  subscribeUsage,
  usageTileSummary,
} from "../moreDataStore";
import type { PhoneHost } from "../phoneBackend";
import { getCachedReviewQueue, refreshReviewIfStale, reviewUnavailable } from "../reviewQueue";
import type { Workspace } from "../types";
import { CheckCircle, Clock, Command, CreditCard, Folder, GitBranch, Terminal } from "./icons";
import { ReviewAttentionSubscription, reviewProjects } from "./PhoneCodeReview";
import { PhoneThreadSearch } from "./PhoneThreadSearch";
import { readClosed } from "./phoneTerminals";
import "./phone-more.css";

export type MoreItem = "agents" | "code" | "tasks" | "library" | "review" | "finance" | "usage";

/** More: everything that left the bottom bar (Alfred Dot v39 board 5) plus Usage and Finance.
 *  Each tile opens its section screen; attention dots stay strictly reserved for actual blockers. */
export function PhoneMore({ covered, taskAttention = false, terminalNeedsAnswer = false, hosts, workspaces = [], agentCount, taskCount = 0, voiceBusy, onOpen, onCodeHold, onOpenSearchHit }: {
  covered: boolean;
  taskAttention?: boolean;
  terminalNeedsAnswer?: boolean;
  hosts: PhoneHost[];
  workspaces?: Workspace[];
  agentCount?: number;
  taskCount?: number;
  voiceBusy?: boolean;
  onOpenSearchHit?: (hit: MergedHit) => void;
  onOpen: (item: MoreItem) => void;
  /** Holding Code opens the terminal switcher, as holding the old Code tab did. */
  onCodeHold?: () => void;
}) {
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const held = useRef(false);
  const clearHold = () => { if (holdTimer.current) clearTimeout(holdTimer.current); holdTimer.current = null; };
  const [, reviewChanged] = useReducer(value => value + 1, 0);
  const [, moreDataChanged] = useReducer(value => value + 1, 0);
  const onlineHosts = hosts.filter(host => !host.connection || host.connection.get().status.kind === "connected");
  const connectedKey = JSON.stringify(hosts.flatMap(host => {
    const identity = host.connection?.get().status;
    return !identity ? [[host.machine.id, "connected"]] : identity.kind === "connected" ? [[host.machine.id, identity.hostId]] : [];
  }));
  const [terminalList, setTerminalList] = useState<{ owners: string; count: number } | null>(null);
  useEffect(() => {
    let active = true;
    const online = hosts.filter(host => (!host.connection || host.connection.get().status.kind === "connected") && typeof host.backend.ptyList === "function");
    if (online.length) {
      void Promise.all(online.map(async host => {
        const hidden = readClosed(host.machine.id);
        const terminals = await host.backend.ptyList();
        return terminals.filter(item => item.state === "running" && !hidden.has(item.id)).length;
      })).then(counts => {
        if (active) setTerminalList({ owners: connectedKey, count: counts.reduce((a, b) => a + b, 0) });
      }).catch(() => { if (active) setTerminalList(null); });
    }
    return () => { active = false; };
  }, [hosts, connectedKey]);
  const onlineRef = useRef(onlineHosts);
  onlineRef.current = onlineHosts;
  useEffect(() => {
    const unsubs: Array<() => void> = [];
    for (const host of onlineRef.current) {
      if (host.supports?.("usage_v1") && typeof host.backend.usageSnapshot === "function") {
        unsubs.push(subscribeUsage(host.backend, moreDataChanged));
        if (!covered) void refreshUsageIfStale(host.backend, 15000);
      }
      if (host.supports?.("finance_v1") && typeof host.backend.financeSnapshot === "function") {
        unsubs.push(subscribeFinance(host.backend, moreDataChanged));
        if (!covered) void refreshFinanceIfStale(host.backend, 30000);
      }
    }
    return () => { for (const off of unsubs) off(); };
  }, [covered, connectedKey]);
  const count = terminalList?.owners === connectedKey ? terminalList.count : undefined;
  const codeDetail = terminalNeedsAnswer ? "A terminal needs you" : count === undefined ? "Tap to open · hold to switch"
    : `${count} open ${count === 1 ? "terminal" : "terminals"}`;
  const projects = reviewProjects(onlineHosts, workspaces);
  const projectKeys = JSON.stringify(projects.map(project => project.key));
  const projectsRef = useRef(projects);
  projectsRef.current = projects;
  useEffect(() => {
    if (covered) return;
    for (const { host, workspace } of projectsRef.current) {
      if (!reviewUnavailable(host.backend, workspace.path)) void refreshReviewIfStale(host.backend, workspace.path, 5000);
    }
  }, [covered, projectKeys, connectedKey]);
  const awaiting = new Set<string>();
  let reviewPartial = false;
  for (const { host, workspace } of projects) {
    if (reviewUnavailable(host.backend, workspace.path)) continue;
    const queue = getCachedReviewQueue(host.backend, workspace.path);
    if (!queue || queue.truncated) reviewPartial = true;
    if (!queue) continue;
    for (const pr of queue.items) {
      if (pr.needsAttention) awaiting.add(`${queue.repository.toLowerCase()}#${pr.number}`);
    }
  }
  const reviewTotal = awaiting.size;
  const reviewAttention = reviewTotal > 0;
  const reviewDetail = reviewAttention ? `${reviewPartial ? "At least " : ""}${reviewTotal} awaiting review` : "Project pull requests";
  const usageSnapshots = onlineHosts
    .filter(host => host.supports?.("usage_v1") && typeof host.backend.usageSnapshot === "function")
    .map(host => getCachedUsage(host.backend));
  const financeSnapshots = onlineHosts
    .filter(host => host.supports?.("finance_v1") && typeof host.backend.financeSnapshot === "function")
    .map(host => getCachedFinance(host.backend));
  const usageDetail = usageTileSummary(usageSnapshots);
  const financeDetail = financeTileSummary(financeSnapshots);
  const tiles = [
    { item: "agents", title: "Agents", detail: agentCount === undefined ? "Agents and assistants" : `${agentCount} ${agentCount === 1 ? "agent" : "agents"}`, Icon: Command, tone: "mint", attention: false, keywords: "agents assistants" },
    { item: "code", title: "Code", detail: codeDetail, Icon: Terminal, tone: "cyan", attention: terminalNeedsAnswer, keywords: "code terminal terminals" },
    { item: "tasks", title: "Tasks", detail: taskCount ? `${taskCount} ${taskCount === 1 ? "needs" : "need"} you` : "Nothing needs you", Icon: CheckCircle, tone: "amber", attention: taskAttention, keywords: "tasks todos" },
    { item: "library", title: "Library", detail: "Files and images", Icon: Folder, tone: "plain", attention: false, keywords: "library files images" },
    { item: "review", title: "Code Review", detail: reviewDetail, Icon: GitBranch, tone: "review", attention: reviewAttention, keywords: "code review awaiting review needs attention pull requests" },
    { item: "finance", title: "Finance", detail: financeDetail, Icon: CreditCard, tone: "mint", attention: false, keywords: "finance bank cards spending purchases transactions plaid" },
    { item: "usage", title: "Usage", detail: usageDetail, Icon: Clock, tone: "amber", attention: false, keywords: "usage plan limits quota resets balance credits" },
  ] as const;
  const renderGrid = (list: ReadonlyArray<(typeof tiles)[number]>) => (
    <div className="ph-more-grid">
      {list.map(({ item, title, detail, Icon, tone, attention }) => (
        <button key={item} type="button" className={`ph-more-tile ph-more-${tone}`}
          aria-label={item === "code" ? `Code. ${detail}. Hold to switch terminals.` : `${title}. ${detail}`}
          onPointerDown={item === "code" && onCodeHold ? () => { held.current = false; clearHold(); holdTimer.current = setTimeout(() => { held.current = true; onCodeHold(); }, 500); } : undefined}
          onPointerUp={item === "code" && onCodeHold ? clearHold : undefined}
          onPointerLeave={item === "code" && onCodeHold ? clearHold : undefined}
          onClick={() => { if (item === "code" && held.current) { held.current = false; return; } onOpen(item); }}>
          <span className="ph-more-words"><strong>{title}</strong><small className={attention ? "ph-more-needs" : undefined}>{detail}</small></span>
          <Icon size={26} />
          {attention && <i className="ph-tabs-amber-dot ph-more-dot" aria-hidden="true" />}
        </button>
      ))}
    </div>
  );
  return (
    <main className="ph-content ph-more" inert={covered}>
      <PhoneThreadSearch hosts={hosts} onOpen={onOpenSearchHit ?? (() => {})} covered={covered} voiceBusy={voiceBusy}
        renderSections={(query) => {
          const needle = query.trim().toLowerCase();
          const matched = tiles.filter(tile => `${tile.title} ${tile.keywords}`.toLowerCase().includes(needle));
          return { count: matched.length, content: matched.length ? renderGrid(matched) : null };
        }}>
        {renderGrid(tiles)}
      </PhoneThreadSearch>
      {projects.map(project => <ReviewAttentionSubscription key={project.key} project={project} changed={reviewChanged} interval={covered ? 60000 : 15000} />)}
    </main>
  );
}
