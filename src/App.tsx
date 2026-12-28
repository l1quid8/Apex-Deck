import { completeCommand } from "./daemon/requests.ts";
import { skillStudio } from "./skillStudio";
import { dockTarget } from "./composerTarget";
import { useMultiDraft } from "./useMultiDraft";
import { StillWhileTyping, useTyping } from "./StillWhileTyping";
import { useSendApis, ownerRefusal, leaveRefusal } from './threadSendApi';
import type { PendingFile } from './threadSendApi';
import { useMultiBatches } from './useMultiBatches';
import { MultiComposer, replaceDraftRange, type ComposerThread } from './MultiComposer';
import { MultiBatchBar } from './MultiBatchBar';
import type { Caret } from './sliceDraft';
import { singleToMultiDoc } from './sliceDraft';
import { planSend } from './slicePlan';
import { mentionTarget, mentionedWords } from './recipients';
import { ComposerDock } from "./ComposerDock";
import { nextSettingsSaveSequence } from "./settingsSaveSequence";
import { assistantSidebarPanes, assistantThreadKey } from './assistantSidebar';
import { AssistantBrowser, type AssistantBrowserPresentation } from './AssistantBrowser';
import { chatFolder, designOrigin } from "./worktreeMount";
import { useWorktreeMount } from "./useWorktreeMount";
import { canvasPanes } from "./canvasPanes.ts";
import { normalizeWorkspaces, prepareHostSession, mergeHostSession, migrateCanvasLayouts, workspaceFamily, workspaceHost, macHostIds } from "./hostSession.ts";
import { paneDestination } from "./paneHost.ts";
import { HostPane, HostAgents, HostMonitors } from "./HostPane";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { getBackend, type Backend, type HostEntry } from "./backend";
import { connection, statusWords } from "./connection";
import { SettingsPage, type SettingsSection } from "./lazyViews";
import { DEFAULT_LANDING_TEXTURE, DEFAULT_SETTINGS, effectiveLandingTexture, readSettings, type AppSettings } from "./settings";
import { DEFAULT_APPEARANCE } from "./themes";
import { useAppearance, useSystemDark } from "./useAppearance";
import { useAppearanceDraft } from "./useAppearanceDraft";
import { AppearanceDraftBar } from "./AppearanceDraftBar";
import { providerEnabled } from "./providers";
import { detailsOverlay, detailsThread, noteFocus, type DetailsSection } from "./detailsLayout";
import type { ArtifactsHost } from "./ArtifactsPanel";
import type { DetailsHost } from "./ThreadDetails";
import { ChatPane, type PlanFeed, type ThreadMenuRequest } from "./ChatPane";
import { PlanTab } from "./PlanPanel";
import { planStacks } from "./planRunModel";
import { ModOverlays, ModStatuses, OPEN_SETTINGS_EVENT } from "./ModView";
import { modHost } from "./mods/host";
import { startHub } from "./hub";
import { voiceController } from "./voice/coordinator";
import { loadStartupState } from "./startupState.ts";
import { SectionNavigation, type AttentionItem, type SectionFlag } from "./SectionNavigation";
import { AgentsSection } from "./AgentsSection";
import { addRenames, renamedAgents, renameNotes, type CopyOutcome, type CopyRename } from "./agentRenames";
import { ApexAgentSources } from "./ApexAgentSources";
import { assistantDisplayName } from "./assistantName.ts";
import { ApexAgentTasks } from "./lazyViews";
import { overviewOwner, overviewOwnerKey, loadHandoffBatches, saveHandoffBatches, visibleHandoffChildren } from "./apexAgentOverview.ts";
import { ApexAgentAll, type MonitorCommand, type MonitorMutation } from "./ApexAgentAll";
import { PairedAlfred, UnavailableAlfred } from "./alfred/SharedAlfred";
import { sameAssistant } from "./alfred/sharedOwner";
import { usePersonalAssistants } from "./usePersonalAssistants";
import { assistantViewContext } from "./assistantViewContext.ts";
import { deriveCompanionCatalog, reconcileCompanionSelection, companionFloatContext, companionViewContext, companionNewThreadTarget, loadCompanionSelection, saveCompanionSelection, type CompanionCatalog, type CompanionSelection } from "./assistantCompanionContext.ts";
import { AssistantProjects } from './AssistantProjects';
import { AssistantCreationDialog } from './AssistantCreationDialog';
import { AssistantWorkspaceAvatar } from "./AssistantWorkspaceAvatar";
import { AssistantWorkspace, AssistantEditor } from "./AssistantWorkspace";
import type { Place } from "./alfred/useAlfred";
import { assistantCallCandidate } from "./assistantFloat";
import { useAssistantFloat, type AssistantFloatHandle } from "./useAssistantFloat";
import { assistantVoiceKeeperOwner } from "./voice/assistantVoiceOwner";
import { AssistantVoiceKeeper } from "./voice/AssistantVoiceKeeper";
import { AssistantDetails } from "./AssistantDetails";
import { useAssistantOutputs } from "./useAssistantOutputs";
import { assistantIdentityKey, type AssistantRef, type ProjectRef } from "./assistantIdentity";
import { splitFirstBrief, rosterMessage, loadMainView, saveMainView, assistantNavigation, assistantSettingsSaved, resolveAssistantProject, resolveAssistantProjectFolder, discoverAssistantProjectFolder, assistantProjectCanvasDestination, assistantWorkerThreadDestination, type AssistantSection, type MainView } from "./assistantWorkspaceModel";
import { subscribeToImports } from "./legacyImportRefresh.ts";
import "./apex-agent-dock.css";
import { LibraryView } from "./lazyViews";
import { DeckIcon } from "./DeckIcon";
import { LayoutPicker } from "./LayoutPicker";
import { NewMenu } from "./NewMenu";
import { TerminalPane } from "./TerminalPane";
import { PreviewPane, type ServerChoice } from "./PreviewPane";
import { leaveRunning } from "./terminalEnd";
import { isRunning, ptyIdFor, stateWord, terminalStatus, toolInstalled, toolName, type TerminalRun } from "./terminalRun";
import { nextTitle, programTitle } from "./terminalTitle";
import { hostLabel } from "./previewAddress";
import { CodeReview } from "./CodeReview";
import { getReviewAttention, reviewUnavailable } from "./reviewQueue";
import { copyMenuItems, paneMenuItems, projectMenuItems, type CopyKind, type PaneMenuAction, type ProjectMenuAction } from "./paneMenu";
import type { ReplyQuote } from "./reply.ts";
import { canNavigateThreadCitation, cleanParentId, formatDeleteFamilyTitle, noteStartedHere, ONE_LEVEL_MAX, parentThread, readSubThreadFolds, startedAtPlace, type StartedHere, SUB_THREADS_ANCHOR_CAPABILITY, SUB_THREADS_CAPABILITY, subThreadKey, subThreadTargets, type SubThreadRequest, type SubThreadRow, writeSubThreadFolds, type ParsedThreadCitationLink, type SubThreadDeletePreview } from "./subThreads.ts";
import { ProjectSidebar } from "./Sidebar";
import { scheduledLoops } from "./scheduledSidebar.ts";
import { runnerAttention } from "./runner/desktopHost.ts";
import { RunnerEmptyTab } from "./runner/RunnerEmptyTab.tsx";
import { runnerAsk } from "./runner/ask.ts";
import { runThreadName } from "./runner/talk.ts";
import type { RunnerKind, RunnerSnapshot } from "./runner/types.ts";
import { ConnectionDialog, type ConnectionMode } from "./ConnectionDialog";
import { MenuList, type MenuAnchor, type MenuEntry } from "./Menu";
import { archiveThreads, hostTints, noteActive, reorderProject, setCollapsed, setUnread, toggleProjectPin, twinPath, unarchiveThreads } from "./sidebarModel.ts";
import { COPIED, folderCopyText } from "./threadCopy.ts";
import { copyText } from "./copyText.ts";
import { chooseOutcome, pickerRows, workInRows } from "./destinations.ts";
import type { WorkContext } from "./WorkBar";
import { dotState, LOCAL_HOST_NAME } from "./hostFacts.ts";
import { MoveRefused, forkThread as importThreadFork, historyHasAttachments, placeThread, unsupported } from "./threadMove.ts";
import { flushAnswerStores } from "./interactiveAnswers/answerStore.ts";
import { loadRoomState } from "./roomRecovery.ts";
import { placeInOrder, validArrangement, type Arrangement, type PaneLayoutMode } from "./paneArrangement.ts";
import { PaneMap, type PaneMapHandle } from "./PaneMap";
import { PaneHead } from "./PaneHead";
import { dockPoppedDesign, followedTabPane, orphanedPopouts, popoutRefusal, restoreOrder, restoreTab, retargetPoppedTab, takeTabOut, upsertProfiles, type ChatBundle, type PaneSpot, type PopoutAction, type PopoutSnapshot, type PopoutUpdate, type TabSpot } from "./popoutModel.ts";
import { useRestorePopouts, type PopoutIdentity } from "./useRestorePopouts.ts";
import { TAB_LABEL } from "./RightPanel";
import type { PanelTab } from "./rightPanelModel";
import { badgeCount, clearReady, label, seenFlags, summarize, urgency, withApprovals, withPaneSignal, type Attention, type Signal } from "./attention";
import { cyclePane, shortcutFor } from "./shortcuts";
import { SearchDeck } from "./SearchDeck.tsx";
import type { MessageTarget, RecentPlace, SearchPort } from "./globalSearch.ts";
import { CATALOG_ENTRIES, CATALOG_SECTIONS, entryPlace, searchSettings } from "./settingsCatalog.ts";
import { monitorAttentionEntries, reconcileMonitorHost, withMonitorSnapshot, type MonitorAttentionState } from "./monitorAttention.ts";
import { assistantTaskAttentionCount, assistantTaskAttentionSignal } from "./monitorAttention.ts";
import { currentAssistantRegistry as selectCurrentAssistantRegistry, emptyAssistantRegistry, jobThreadProps, mergeAssistantPanes, reduceAssistantSnapshot, type AssistantRegistryState } from "./assistantRegistry.ts";
import { assistantMessageArgs, clearPendingRequest, loadPendingRequest, savePendingRequest, type AssistantTaskOwner, type AssistantTaskSnapshot, type PendingAssistantRequest, type AssistantTask, type HandoffBatch, handoffPreparationArgs, taskChatRemovalBlock } from "./assistantTaskModel.ts";
import { assistantStatus, assistantWorkItems, delegatedTasksForAssistant, type WorkItem } from "./assistantStatus";
import { personalTaskKey, projectTaskKey } from "./apexAgentTaskView";
import { prefillAssistantComposer } from "./assistantComposerDrafts";
import type { MonitorEvidence, ProjectMonitor } from "./apexAgentModel.ts";
import { ConfirmDialog, type Ask, type Question } from "./ConfirmDialog";
import { discardQuestion, unsavedEditName } from "./unsavedEdits";
import { PathPrompt } from "./PathPrompt";
import { SidebarHandle } from "./SidebarHandle";
import { SIDEBAR_DEFAULT, loadWidths, saveWidths, type Sidebar, type SidebarWidths } from "./sidebars";
import { hostOfRoomKey, hostRoomKey, replaceHostBackgroundCommands, threadPaneStatus, workingFor } from "./composerStatus";
import { approvalSnapshot, dueEscalations, escalationKey, openCards, subscribeApprovals } from "./approvals";
import { AutoResetNotices } from "./AutoResetNotices";
import { UNDO_MS, closeAllPlan, closeNeedsConfirm, closeQuestion, loadedPanes, paneSection, quitQuestions, reconnectedCloseQuestion, removeCounts, removeProjectQuestion, removeQuestion, restoredArrangements, savedArrangements, savedPanes, stayedOpen, stillRunning, assistantsRunning, unreachableCloseQuestion } from "./closing";
import { remoteProfileEdit, remoteSessionEdit } from "./sessionSync";
import { activeAfter, addFolders, listedPanes, openThreadIds, removeWorkspacePanes, reopenThreads, shownWorkspaces } from "./workspaces";
import { RightPanel } from "./RightPanel";
import { RightDashboard } from "./RightDashboard";
import { WorkspaceTasks } from "./WorkspaceTasksScreen";
import { WorkspaceTaskDetails } from "./WorkspaceTaskDetails";
import { guardWorkspaceTaskBackend, collectWorkspaceTasks, delegatedDecisionRow, workspaceTaskHostMatches, type WorkspaceTaskRow } from "./workspaceTasks";
import type { DashboardDestination } from "./dashboardModel";
import { SharedBrowser } from "./SharedBrowser";
import { browserHostFor } from "./browserTabs";
import { RightBrowser } from "./RightBrowser";
import { RightPhone } from "./RightPhone";
import { RightFilesTab } from "./RightFiles";
import { RightWorktreesTab } from "./RightWorktrees";
import { RightTerminalTab } from "./RightTerminal";
import { isWindows, pathBase, pathParts } from "./paths";
import { activate, closeTab, closePanel, defaultPanel, designPlaceOf, loadPanel, openTab, parsePanel, savePanel, setFull, sideTerminalProject, type RightPanelState, type SideProject } from "./rightPanelModel";
import { publishDesignContext } from "./designContext";
import { DesignPanel } from "./DesignPanel";
import type { AgentInfo, AppSection, AppSession, BackgroundCommand, Pane, PaneStatus, ParticipantConfig, ThreadStatus, ToolServer, Workspace } from "./types";
import { restartQuestions, updateActions, useUpdates } from "./updates.ts";
import { UpdateNotices } from "./UpdateNotices.tsx";
import { ipcWords } from "./electronShell";
import { readOpenChat, restoredChat, saveOpenChat, useDesktopChats, chatKey, workThreadPlace, reconcileWorkPanes, type ChatPlace } from "./desktopChats.ts";
import { ChatRail, NewChatDialog } from "./DesktopChatsUI.tsx";
import { TalkOnlyChat } from "./TalkOnlyChat.tsx";
import { ThreadTrash } from "./ThreadTrashPanel";
import { closeTrashedPanes, withoutTrashedPanes } from "./threadTrash.ts";
import { findRoom, type ChatEntry } from "./chatCatalog.ts";
import { pullUrl } from "./pullRequest.ts";
import { discoverWorkspaces, workPresentation } from "./workThreadMetadata.ts";
import { changeProject } from "./projectLifecycle.ts";

const STORAGE_KEY = "apex-deck.workspaces.v1";
/** A terminal counts as working if it produced output this recently. */
const WORKING_WINDOW_MS = 1500;

let counter = 0;
const newId = (prefix: string) => `${prefix}-${Date.now().toString(36)}-${(counter++).toString(36)}`;

/** macOS prints ⌘ shortcuts; elsewhere Ctrl+Shift. */
const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

function loadWorkspaces(): Workspace[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    const parsed = raw ? (JSON.parse(raw) as Workspace[]) : [];
    return Array.isArray(parsed) ? parsed.filter((w) => w && w.id && w.name) : [];
  } catch {
    return [];
  }
}

function saveWorkspaces(workspaces: Workspace[]) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(workspaces));
  } catch {
    // Storage can be unavailable; the list then lasts for this session only.
  }
}

/** The last part of a folder path, for display. */
export function folderName(path: string): string {
  const parts = pathParts(path);
  return parts[parts.length - 1] ?? path;
}

/** The layout of one section of one workspace is saved under this name. */
const layoutKey = (workspace: string | null, section: AppSection) => `${workspace ?? ""}:${section}`;

/** Keep return positions in the session; desktop placement restores external windows separately. */
function withPoppedOut(all: Record<string, Arrangement>, out: { id: string; layoutKey: string; spot: PaneSpot }[]): Record<string, Arrangement> {
  if (out.length === 0) return all;
  const next = { ...all };
  for (const rec of [...out].reverse()) {
    const arrangement = next[rec.layoutKey] ?? validArrangement(null, []);
    next[rec.layoutKey] = { ...arrangement, order: restoreOrder(arrangement.order, rec.id, rec.spot) };
  }
  return next;
}

/** Keep external tabs in the saved strip so startup can rebuild their live snapshots. */
function withPoppedTabs(state: RightPanelState, out: { tab: PanelTab; spot: TabSpot }[]): RightPanelState {
  if (out.length === 0) return state;
  let next = state;
  for (const rec of out) next = restoreTab(next, rec.tab, rec.spot);
  return next;
}

/** A side-panel tab's title: a browser shows its site, the rest their fixed name. */
function tabTitle(tab: PanelTab): string {
  if (tab.kind === "browser" && tab.url) {
    try {
      return new URL(tab.url).host || "Preview";
    } catch {
      return "Preview";
    }
  }
  return TAB_LABEL[tab.kind];
}

/** How long a toast without Undo stays up. */
const TOAST_MS = 4000;

// Quotes waiting for a thread's message box, oldest batch first, keyed by machine and room.
type WaitingQuotes = Record<string, { id: string; quotes: ReplyQuote[] }[]>;
function addWaitingQuote(all: WaitingQuotes, hostId: string, roomId: string, id: string, quote: ReplyQuote): WaitingQuotes {
  const key = subThreadKey(hostId, roomId);
  return { ...all, [key]: [...(all[key] ?? []), { id, quotes: [quote] }] };
}
function dropWaitingQuotes(all: WaitingQuotes, id: string): WaitingQuotes {
  return Object.fromEntries(Object.entries(all).map(([key, batches]) => [key, batches.filter((batch) => batch.id !== id)] as const).filter(([, batches]) => batches.length > 0));
}
// End of waiting quotes.

export function App() {
  const [section, setSection] = useState<AppSection>("threads");
  const [mainView, updateMainView] = useState<MainView>(()=>loadMainView());
  const [reviewProject, setReviewProject] = useState<Workspace | null>(null);
  const setMainView = useCallback((view: Parameters<typeof updateMainView>[0]) => {
    setReviewProject(null);
    updateMainView(view);
  }, []);
  useEffect(()=>{saveMainView(mainView);},[mainView]);
  const [assistantProjectAliases,setAssistantProjectAliases]=useState<Record<string,{route:Backend;project:ProjectRef}>>({});
  const [assistantProjectDiscoveryProblems,setAssistantProjectDiscoveryProblems]=useState<Record<string,string>>({});
  const [creatingAssistant, setCreatingAssistant] = useState(false);
  const [restoringAssistant,setRestoringAssistant]=useState<string|null>(null);
  const [assistantNotebookProject,setAssistantNotebookProject]=useState<ProjectRef>();
  const [creationHost, setCreationHost] = useState("local");
  /** Bumped by the title bar's + New agent button. */
  const [newAgentRequest, setNewAgentRequest] = useState(0);
  /** What each thread reports: its head's words, and who is replying or stopped on a card. */
  const [threadStatus, setThreadStatus] = useState<Record<string, ThreadStatus>>({});
  const onThreadStatus = useCallback((paneId: string, status: ThreadStatus) => {
    setThreadStatus((all) => (JSON.stringify(all[paneId]) === JSON.stringify(status) ? all : { ...all, [paneId]: status }));
    // The newest message's time, saved with the thread, orders Recents.
    if (status.lastAt) setPanes((list) => noteActive(list, paneId, status.lastAt!));
  }, []);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const appearanceSettings = settings.appearance;
  const appearance = appearanceSettings?.current.appearance ?? DEFAULT_APPEARANCE;
  // Pass full settings when available so System mode can react to OS changes; fallback to raw appearance for legacy boot
  useAppearance(appearanceSettings ?? appearance);
  const disabledProviders = settings.disabledProviders;
  /** The settings section shown, or null while the deck is. */
  const [settingsOpen, setSettingsOpen] = useState<SettingsSection | null>(null);
  /** Search Deck: the setting to mark, the message to land on, and a counter that focuses the field. */
  /** The machine whose skills Settings shows. */
  const [skillsHost, setSkillsHost] = useState("local");
  const [settingsJump, setSettingsJump] = useState<{ id: string; nonce: number } | undefined>();
  const [reveal, setReveal] = useState<{ id: string; hostId: string; room: string; target: MessageTarget } | null>(null);
  const [citationReveal, setCitationReveal] = useState<{ id: string; hostId: string; room: string; messageRef: string | null } | null>(null);
  const [searchFocus, setSearchFocus] = useState(0);
  /** False until settings.json has been read, so a file that can't be read is never overwritten. */
  const settingsRead = useRef(false);
  const settingsQueue = useRef<Promise<void>>(Promise.resolve());
  const closeSettings = useCallback(() => setSettingsOpen(null), []);
  // The mod panel's Options button opens Settings → Skills & extensions.
  useEffect(() => {
    const open = (e: Event) => setSettingsOpen((e as CustomEvent<SettingsSection>).detail);
    window.addEventListener(OPEN_SETTINGS_EVENT, open);
    return () => window.removeEventListener(OPEN_SETTINGS_EVENT, open);
  }, []);
  const [profiles, setProfiles] = useState<ParticipantConfig[]>([]);
  const [profileRevision, setProfileRevision] = useState(0);
  const profileRevisionRef = useRef(0);
  const [storageError, setStorageError] = useState("");
  const saveQueue = useRef(Promise.resolve());
  const [backend, setBackend] = useState<Backend | null>(null);
  const [agents, setAgents] = useState<AgentInfo[]>([]);
  /** Saved machines, for the sidebar's server names and Copy folder path. */
  const [hostList, setHostList] = useState<HostEntry[]>([]);
  const [pairedRoute, setPairedRoute] = useState<string | null>(null);
  /** Short notes at the bottom: what was copied, archived, saved. Some offer Undo. */
  const [toasts, setToasts] = useState<{ id: number; text: string; undo?: () => void }[]>([]);
  const toastSeq = useRef(0);
  const toast = useCallback((text: string, undo?: () => void) => {
    const id = ++toastSeq.current;
    setToasts((all) => [...all.slice(-2), { id, text, undo }]);
    setTimeout(() => setToasts((all) => all.filter((t) => t.id !== id)), undo ? UNDO_MS : TOAST_MS);
  }, []);
  // Catalog availability is needed before restoring saved projects into the UI.
  const chatMachines = useMemo(() => backend ? [{ id: "local", name: LOCAL_HOST_NAME }, ...hostList.filter((h) => h.remote && h.id !== "local").map((h) => ({ id: h.id, name: h.name }))] : [], [hostList, backend]);
  const chats = useDesktopChats({
    machines: chatMachines,
    backendOf: (id) => { if (!backend) return null; try { return hostBackend(id); } catch { return null; } },
    connectionOf: (id) => { try { return backend?.machines?.connection(id) ?? null; } catch { return null; } },
    onError: (text) => toast(text),
    newThread: settings.newThread,
  });
  const [records, setRecords] = useState<{ workspaces: Workspace[]; panes: Pane[]; importedHostSessions: string[] }>({workspaces: loadWorkspaces(), panes: [], importedHostSessions: []});
  const { workspaces: savedWorkspaces, panes: savedPanesForSession, importedHostSessions } = records;
  const panes = savedPanesForSession;
  // Presentation is derived, never saved over the complete session. Restoring
  // a folder (or reconnecting an unknown host) must retain its original records.
  const workOnlineKey = chats.machines.filter(machine => chats.online(machine.id)).map(machine => machine.id).join('\n');
  const presentation = useMemo(() => workPresentation(savedWorkspaces, panes, chats.catalog, chats.online), [savedWorkspaces, panes, chats.catalog, workOnlineKey]);
  const workspaces = presentation.workspaces;
  const [assistantRegistry, setAssistantRegistry] = useState<AssistantRegistryState>(() => emptyAssistantRegistry());
  const globalTaskFeed = useRef<{ rows: WorkspaceTaskRow[]; problems: string[]; personalSources: import('./workspaceTasks.ts').PersonalTaskSource[]; delegationTargets: import('./taskManagerDelegation.ts').TaskDelegationTarget[] }>({ rows: [], problems: [], personalSources: [], delegationTargets: [] });
  const [assistantOwners, setAssistantOwners] = useState<Record<string, AssistantTaskOwner>>({});
  const [pendingAdminThread,setPendingAdminThread]=useState<{id:string;owner:string;host:string}|null>(null);
  const [assignmentRequest,setAssignmentRequest] = useState<{assistantId:string;hostId:string;nonce:number} | null>(null);
  const [assistantTaskSignals, setAssistantTaskSignals] = useState<Record<string, Signal>>({});
  const [, setAssistantTaskNeedsDetails] = useState<Record<string, string[]>>({});
  const [, setAssistantTaskCounts] = useState<Record<string, number>>({});
  // Why each project task's worker chat can't be deleted yet (null when it can), keyed by project and task, for its menu.
  const [taskChatBlocks, setTaskChatBlocks] = useState<Record<string, string | null>>({});
  const [assistantTaskErrors, setAssistantTaskErrors] = useState<Record<string, string>>({});
  const currentAssistantRegistry = useMemo(() => selectCurrentAssistantRegistry(
    assistantRegistry,
    Object.fromEntries(Object.entries(assistantOwners).filter(([workspaceId, owner]) => {
      const workspace = workspaces.find((item) => item.id === workspaceId && !item.hidden);
      return !!workspace && workspace.path === owner.cwd && workspaceHost(workspace) === owner.hostId;
    })),
  ), [assistantRegistry, assistantOwners, workspaces]);
  // Task worker panes are host-owned, so × is remembered here on this Mac.
  const [closedTaskPanes, setClosedTaskPanes] = useState<string[]>(() => { try { const ids = JSON.parse(localStorage.getItem("apex-agent-closed-task-panes") ?? "[]"); return Array.isArray(ids) ? ids.filter((id) => typeof id === "string") : []; } catch { return []; } });
  const setTaskPaneClosed = (id: string, closed: boolean) => setClosedTaskPanes((ids) => {
    if (ids.includes(id) === closed) return ids;
    const next = closed ? [...ids, id] : ids.filter((other) => other !== id);
    try { localStorage.setItem("apex-agent-closed-task-panes", JSON.stringify(next)); } catch { /* Lasts for this window. */ }
    return next;
  });
  // A task pane's name is also this Mac's own; the task keeps its name on the host.
  const [taskPaneTitles, setTaskPaneTitles] = useState<Record<string, string>>(() => { try { const saved = JSON.parse(localStorage.getItem("apex-agent-task-pane-titles") ?? "{}"); return saved && typeof saved === "object" && !Array.isArray(saved) ? Object.fromEntries(Object.entries(saved).filter(([, title]) => typeof title === "string")) as Record<string, string> : {}; } catch { return {}; } });
  const setTaskPaneTitle = (id: string, title: string) => setTaskPaneTitles((all) => {
    const name = title.trim();
    const { [id]: _old, ...rest } = all;
    const next = name ? { ...rest, [id]: name } : rest;
    try { localStorage.setItem("apex-agent-task-pane-titles", JSON.stringify(next)); } catch { /* Lasts for this window. */ }
    return next;
  });
  const [keptAssistantThreads,setKeptAssistantThreads]=useState<Set<string>>(()=>{try{return new Set(JSON.parse(localStorage.getItem('apex-assistant-kept-threads')??'[]'));}catch{return new Set();}});
  const keepAssistantThread=(pane:Pane&{hostId?:string})=>setKeptAssistantThreads(old=>{const next=new Set(old);next.add(assistantThreadKey(pane));localStorage.setItem('apex-assistant-kept-threads',JSON.stringify([...next]));return next;});
  const allViewPanes = useMemo(() => {
    const closed = new Set(closedTaskPanes);
    return mergeAssistantPanes(presentation.panes, currentAssistantRegistry).map((pane) => {
      if (!pane.assistantTaskId) return pane;
      const title = taskPaneTitles[pane.id];
      return { ...pane, ...(title ? { title } : {}), ...(closed.has(pane.id) ? { closed: true } : {}) };
    });
  }, [presentation.panes, currentAssistantRegistry, closedTaskPanes, taskPaneTitles]);
  /** The newest lists, for work that finishes after a folder picker or a host call. */
  const latest = useRef({ workspaces: savedWorkspaces, panes });
  const saveTag = useRef(Math.random().toString(36).slice(2));
  const saveSeq = useRef(0);
  latest.current = { workspaces: savedWorkspaces, panes };
  const setWorkspaces = useCallback((next: Workspace[] | ((old: Workspace[]) => Workspace[])) => setRecords(r => ({ ...r, workspaces: typeof next === "function" ? next(r.workspaces) : next })), []);
  const setPanes = useCallback((next: Pane[] | ((old: Pane[]) => Pane[])) => setRecords(r => ({ ...r, panes: typeof next === "function" ? next(r.panes) : next })), []);
  const setChatFolder = useCallback((id: string, cwd: string) => setPanes(all => all.map(p => p.id === id && p.mount !== cwd ? {...p, mount:cwd} : p)), [setPanes]);
  const mounts = useWorktreeMount({panes, workspaces, status:threadStatus, options:settings.newThread, setFolder:setChatFolder, error:message => toast(message)});

  const sessionRef = useRef<AppSession | null>(null);
  const [migrationNotice, setMigrationNotice] = useState("");
  const [activeWorkspace, setActiveWorkspace] = useState<string | null>(null);
  const [apexAgentWorkspace, setApexAgentWorkspace] = useState<string | ProjectRef | null>(null);
  /** ApexAgent opens on one conversation across every project; a single project opens only for its setup and sources. */
  const [apexAgentAllOpen, setApexAgentAllOpen] = useState(false);
  /** The project picked from the avatar's project list; null shows every project's conversation. */
  const [, refreshAssistantRequests] = useState(0);
  // Requests this window is sending right now; they show as your chat message, not as an unconfirmed card.
  const assistantSending = useRef(new Set<string>());
  /** Clearing hides earlier messages on this Mac only; each project's assistant keeps its memory and open findings. */
  const [apexAgentClearedAt] = useState(() => { try { return Number(localStorage.getItem("apex-agent-cleared-at")) || 0; } catch { return 0; } });
  const [handoffBatches, setHandoffBatches] = useState<HandoffBatch[]>(() => loadHandoffBatches(localStorage));
  const handoffHistory = useRef(handoffBatches);
  const handoffBusy = useRef(new Set<string>());
  const [handoffWorking, setHandoffWorking] = useState<string[]>([]);
  const [assistantTaskContext, setAssistantTaskContext] = useState<{ id: string; project: string; label: string; owner: AssistantTaskOwner; send: (text: string) => Promise<void> } | null>(null);

  // Only an explicit project pick (project list, notification jump) filters the conversation; ⌘K opens it unfiltered.
  const openApexAgent = (workspaceId: string, _filterToProject = false) => {
    if (!latest.current.workspaces.some((workspace) => workspace.id === workspaceId && !workspace.hidden)) return;
    setApexAgentWorkspace(null);
    setApexAgentAllOpen(true);
    try { localStorage.setItem("apex-agent-selected-project", workspaceId); } catch { /* Selection still lasts for this window. */ }
  };
  const openApexAgentProject = (workspaceId: string) => {
    if (!latest.current.workspaces.some((workspace) => workspace.id === workspaceId && !workspace.hidden)) return;
    setApexAgentWorkspace(workspaceId);
    setApexAgentAllOpen(true);
  };
  const closeApexAgent = () => { setApexAgentWorkspace(null); setApexAgentAllOpen(false); };
  const closeApexAgentAndReturnFocus = () => {
    closeApexAgent();
    requestAnimationFrame(() => document.querySelector<HTMLButtonElement>(".assistant-team-row[aria-current=page]")?.focus());
  };

  /** Where you stopped reading each thread, saved with it for "New since you looked". */
  const onThreadSeen = useCallback((paneId: string, seq: number) => setPanes((list) => (
    list.some((p) => p.id === paneId && p.lastSeenSeq !== seq) ? list.map((p) => (p.id === paneId ? { ...p, lastSeenSeq: seq } : p)) : list
  )), []);
  const [focusedPane, setFocusedPane] = useState<string | null>(null);
  const multiDraft = useMultiDraft();
  // A key in the message to several threads redraws the app, but nothing inside the threads.
  const multiTyping = useTyping(multiDraft.doc);
  const outside = useRef(new Set<string>());
  const [outsideIds, setOutsideIds] = useState<Set<string>>(new Set());
  const sendApis = useSendApis(id => outside.current.has(id));
  const batches = useMultiBatches(sendApis);
  const [apiRevision, setApiRevision] = useState(0);
  useEffect(() => sendApis.subscribe(() => setApiRevision(n => n + 1)), [sendApis]);
  const [multiDefaults, setMultiDefaults] = useState(new Map<string, string[]>());
  const [multiFiles, setMultiFiles] = useState(new Map<string, PendingFile>());
  const filesLive = useRef(multiFiles);
  const updateFiles = (next: Map<string, PendingFile>) => { filesLive.current = next; setMultiFiles(next); };
  const [multiFlashes, setMultiFlashes] = useState<string[]>([]);
  const [routeRequest, setRouteRequest] = useState<{paneId:string;anchor:DOMRect;seq:number}>();
  const flashTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const flashPanes = (ids: string[]) => {
    setMultiFlashes(ids); if (flashTimer.current) clearTimeout(flashTimer.current);
    flashTimer.current = setTimeout(() => setMultiFlashes([]), 1200);
  };
  useEffect(() => () => { if (flashTimer.current) clearTimeout(flashTimer.current); }, []);
  const previousMulti = useRef(false);
  const dockSince = useRef(0);
  useEffect(() => {
    // Send has already frozen all bytes into the batch before this runs.
    for (const file of filesLive.current.values()) if (file.previewUrl) URL.revokeObjectURL(file.previewUrl);
    updateFiles(new Map());
  }, [multiDraft.draftId]);
  const attachMultiFiles = (files: File[], at: Caret) => {
    const draftId = multiDraft.current().draftId;
    let next = new Map(filesLive.current);
    const accepted = files.filter(file => file.size <= 20 * 1024 * 1024);
    if (accepted.length !== files.length) toast('Files must be 20 MB or smaller.');
    const tokens = accepted.map(file => {
      const id = crypto.randomUUID();
      const entry: PendingFile = { id, label: `Image${next.size + 1}`, name: file.name, bytes: null, previewUrl: null };
      next.set(id, entry);
      void file.arrayBuffer().then(buffer => {
        if (multiDraft.current().draftId !== draftId || !filesLive.current.has(id)) return;
        updateFiles(new Map(filesLive.current).set(id, { ...entry, bytes: new Uint8Array(buffer) }));
      }).catch(() => {
        if (multiDraft.current().draftId !== draftId) return;
        const remaining = new Map(filesLive.current); remaining.delete(id); updateFiles(remaining);
        multiDraft.setDoc(multiDraft.current().doc.map(line => line.filter(token => token.kind !== 'file' || token.fileId !== id)));
        toast(`Could not read ${file.name}. Add it again to retry.`);
      });
      return { kind: 'file' as const, fileId: id };
    });
    updateFiles(next);
    multiDraft.setDoc(replaceDraftRange(multiDraft.current().doc, at, 0, tokens));
  };
  const multiDrop = useRef<(paths: string[], x: number, y: number) => void>(() => {});
  multiDrop.current = (paths, x, y) => {
    if (!multiDraft.current().on || targetOnly || !backend?.snapshotDrop) return;
    const region = document.elementFromPoint(x, y)?.closest('.composer-dock, [data-pane-map-region]');
    if (!region) return;
    const before = multiDraft.current(); const draftId = before.draftId;
    const line = Math.max(0, before.doc.length - 1);
    let at = {line, offset:(before.doc[line]??[]).reduce((n,token)=>n+(token.kind==='text'?token.text.length:1),0)};
    const editor = document.querySelector<HTMLElement>('.multi-composer .rich-draft-editor');
    const range = document.caretRangeFromPoint(x,y);
    const row = (range?.startContainer instanceof Element ? range.startContainer : range?.startContainer.parentElement)?.closest<HTMLElement>('[data-line]');
    if (editor && row && editor.contains(row) && range) {
      const prefix = document.createRange(); prefix.selectNodeContents(row); prefix.setEnd(range.startContainer,range.startOffset);
      const fragment = prefix.cloneContents();
      for(const chip of fragment.querySelectorAll('[data-token]'))chip.textContent='\uFFFC';
      at={line:Number(row.dataset.line),offset:fragment.textContent?.length??0};
    }
    const next = new Map(filesLive.current);
    const tokens = paths.map(path => {
      const id=crypto.randomUUID(); const name=path.split(/[\\/]/).at(-1)??'File';
      const entry:PendingFile={id,label:`Image${next.size+1}`,name,bytes:null,previewUrl:null};next.set(id,entry);
      void backend.snapshotDrop!(path).then(result=>{
        if(multiDraft.current().draftId!==draftId||!filesLive.current.has(id))return;
        if(result.kind==='folder')throw new Error('Folders belong in a single-thread composer.');
        if(result.kind==='too-big')throw new Error(`${result.name} is larger than 20 MB.`);
        updateFiles(new Map(filesLive.current).set(id,{...entry,name:result.name,bytes:new Uint8Array(result.bytes)}));
      }).catch(error=>{
        if(multiDraft.current().draftId!==draftId)return;
        const remaining=new Map(filesLive.current);remaining.delete(id);updateFiles(remaining);
        multiDraft.setDoc(multiDraft.current().doc.map(line=>line.filter(token=>token.kind!=='file'||token.fileId!==id)));
        toast(String(error).replace(/^Error: /,''));
      });
      return {kind:'file' as const,fileId:id};
    });
    updateFiles(next);multiDraft.setDoc(replaceDraftRange(before.doc,at,0,tokens));
  };
  useEffect(()=>{
    if(!backend)return;let live=true;let stop:(()=>void)|undefined;
    void backend.onFileDrop((paths,x,y)=>multiDrop.current(paths,x,y)).then(off=>{if(live)stop=off;else off();});
    return()=>{live=false;stop?.();};
  },[backend]);
  const setOutside = (id: string, value: boolean) => {
    if (value) outside.current.add(id); else outside.current.delete(id);
    setOutsideIds(new Set(outside.current));
    sendApis.refresh();
  };
  /** Threads in the order they were last focused, most recent first. */
  const [recentThreads, setRecentThreads] = useState<string[]>([]);
  const [composerBorrowed, setComposerBorrowed] = useState(0);
  const [composerSlot, setComposerSlot] = useState<HTMLDivElement | null>(null);
  const [maximized, setMaximized] = useState<string | null>(null);
  /** How the panes of each workspace section are arranged. */
  const [arrangements, setArrangements] = useState<Record<string, Arrangement>>({});
  const paneMap = useRef<PaneMapHandle>(null);
  const [mapTargetOnly, setMapTargetOnly] = useState<string | null>(null);
  const [onScreenPanes, setOnScreenPanes] = useState<string[]>([]);
  const onVisiblePanes = useCallback((ids: string[]) => setOnScreenPanes(previous => previous.length === ids.length && previous.every((id, i) => id === ids[i]) ? previous : ids), []);
  const [revealRequest, setRevealRequest] = useState<{ id: string; n: number } | null>(null);
  const revealPane = useCallback((id: string) => setRevealRequest(previous => ({ id, n: (previous?.n ?? 0) + 1 })), []);
  /** Runtime tokens and return positions; desktop placement persists the external identities. */
  const [poppedOut, setPoppedOut] = useState<{ token: string; id: string; layoutKey: string; spot: PaneSpot }[]>([]);
  /** Runtime tab tokens and their return positions. */
  const [poppedTabs, setPoppedTabs] = useState<{ token: string; id: string; tab: PanelTab; spot: TabSpot }[]>([]);
  const [externalPopouts, setExternalPopouts] = useState<PopoutIdentity[] | null>(null);
  /** True while either sidebar resize handle is being dragged. */
  const [resizing, setResizing] = useState(false);
  const [picking, setPicking] = useState(false);
  /** A question waiting for Cancel or go ahead. */
  const [question, setQuestion] = useState<Question | null>(null);
  /** Automatic updates, from Electron's main process; null where Deck can't update itself. */
  const updates = useUpdates();
  /** Threads deleted but still inside their undo time, by pane id. */
  const [deleting, setDeleting] = useState<Set<string>>(new Set());
  const deleteTimers = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  /** The latest delete, offered for undo. */
  const [undoable, setUndoable] = useState<{ id: string; title: string; memberIds?: string[] } | null>(null);
  /** The latest workspace removed from the list, offered for undo with the threads that were open. */
  const [undoableRemove, setUndoableRemove] = useState<{ id: string; name: string; reopen: string[] } | null>(null);
  const removeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  /** The pane head whose ⋯ menu is open. The sidebar keeps its own menus. */
  const [headMenu, setHeadMenu] = useState<{ id: string; anchor: MenuAnchor; opener: HTMLElement | null } | null>(null);
  /** Agents renamed in the Agents tab, for every thread to rename its copy of. */
  const [copyRenames, setCopyRenames] = useState<CopyRename[]>([]);
  const renameSeq = useRef(0);
  const renameNote = useRef<ReturnType<typeof renameNotes> | null>(null);
  renameNote.current ??= renameNotes(toast);
  const systemDark = useSystemDark();
  const appearanceStudio = useAppearanceDraft(settings, setSettings, toast, systemDark);
  const resumeAppearance = useCallback(() => {
    const count = appearanceStudio.pending.length;
    setSettingsOpen("appearance");
    toast(`Draft restored. ${count} change${count === 1 ? "" : "s"} not applied.`);
    // Settings loads lazily, so wait for the status row before moving focus to it.
    const focusStatus = (tries: number) => requestAnimationFrame(() => {
      const row = document.querySelector<HTMLElement>(".studio-pending-btn");
      if (row) row.focus();
      else if (tries > 0) focusStatus(tries - 1);
    });
    focusStatus(120);
  }, [appearanceStudio.pending.length, toast]);
  const onCopyRenamed = useCallback((seq: number, outcome: CopyOutcome) => renameNote.current?.heard(seq, outcome), []);
  /** Agents whose name changed from `before` to `after`, for every thread to rename its copy of. */
  const noteRenames = (before: ParticipantConfig[], after: ParticipantConfig[]) => {
    const renamed = renamedAgents(before, after).map((rename) => ({ ...rename, seq: ++renameSeq.current }));
    if (renamed.length === 0) return;
    for (const rename of renamed) renameNote.current?.started(rename);
    // Every rename, in order, so a chat that was offline through a swap replays it step by step.
    setCopyRenames((list) => addRenames(list, renamed));
  };
  /** The Agents tab saved. Renaming an agent there renames its copies in chats too. */
  const saveAgents = (next: ParticipantConfig[]) => {
    noteRenames(profiles, next);
    setProfiles(next);
  };
  /** Saved Agents changed in a pop-out: only the changed ones arrive, folded in by id so
   *  saves made here meanwhile survive. A new name renames the chat copies, as saveAgents does. */
  const upsertAgents = (changed: ParticipantConfig[]) => {
    noteRenames(profiles, changed);
    setProfiles((list) => upsertProfiles(list, changed));
  };
  /** Edit connection… (or Add a server), while open. */
  const [connectionDialog, setConnectionDialog] = useState<ConnectionMode | null>(null);
  /** A started thread pointed somewhere else: it asks New thread or Fork there. With `why`, it couldn't move and only New thread is offered. */
  const [moveAsk, setMoveAsk] = useState<{ paneId: string; to: Workspace; why?: string } | null>(null);
  /** Bumped by ⌥⇧⌘O to open a thread's project picker. */
  const [pickerRequests, setPickerRequests] = useState<Record<string, number>>({});
  /** Threads being moved or forked right now, so a second choice waits. */
  const moving = useRef(new Set<string>());
  /** Bumped by ⌘T to open the + New menu. */
  const [newMenuRequest, setNewMenuRequest] = useState(0);
  /** Bumped to start renaming from the pane head's ⋯ menu. */
  const [renameRequests, setRenameRequests] = useState<Record<string, number>>({});
  /** Bumped to start renaming from the sidebar row, so the head editor stays closed. */
  const [railRename, setRailRename] = useState<Record<string, number>>({});
  /** Bumped to start a terminal again from its ⋯ menu. */
  const [startRequests, setStartRequests] = useState<Record<string, number>>({});
  /** Text to type, not run, into a main terminal pane (kept for restored sessions). */
  const [typeIns] = useState<Record<string, string>>({});
  /** Code block -> right sidebar terminal tool. */
  const [rightTypeIn, setRightTypeIn] = useState<string | undefined>(undefined);
  const [rightTypeInSeq, setRightTypeInSeq] = useState(0);
  /** Fork, Export, Share or Copy chosen in a ⋯ menu. Cleared once the thread takes it. */
  const [threadRequests, setThreadRequests] = useState<Record<string, { id: string; action: ThreadMenuRequest } | undefined>>({});
  const menuSeq = useRef(0);
  const [railOpen, setRailOpen] = useState(true);
  const [panel, setPanel] = useState<RightPanelState>(loadPanel);
  /** Plan runs by chat pane; the Plan tab shows the focused pane's. */
  const [planFeeds, setPlanFeeds] = useState<Record<string, PlanFeed>>({});
  const onPlanRuns = useCallback((id: string, feed: PlanFeed) => setPlanFeeds((all) => ({ ...all, [id]: feed })), []);
  /** Which run a chip asked for, so the tab opens on it in the chip's own pane. */
  const [planWant, setPlanWant] = useState<{ pane: string; request: string; n: number } | null>(null);
  const openPlan = useCallback((paneId: string, request: string) => {
    setFocusedPane(paneId);
    revealPane(paneId);
    setPlanWant((old) => ({ pane: paneId, request, n: (old?.n ?? 0) + 1 }));
    setPanel((p) => openTab(p, "plan", Date.now()));
  }, []);
  /** Runs that have already opened the tab, so closing it leaves just the chip. */
  const openedPlans = useRef(new Set<string>());
  useEffect(() => {
    const fresh = (focusedPane ? planFeeds[focusedPane]?.runs ?? [] : []).filter((run) => run.state === "waiting" && !openedPlans.current.has(`${run.request}:${run.version}`));
    if (!fresh.length) return;
    fresh.forEach((run) => openedPlans.current.add(`${run.request}:${run.version}`));
    if (focusedPane) openPlan(focusedPane, fresh[fresh.length - 1].request);
  }, [focusedPane, planFeeds, openPlan]);
  useEffect(() => savePanel(withPoppedTabs(panel, poppedTabs)), [panel, poppedTabs]);
  const detailsOpen = panel.open;
  const setDetailsOpen = (open: boolean) => setPanel((p) => open ? { ...p, open } : closePanel(p));
  /** One open action: a design from chat, Artifacts or the tool menu lands in the same tab.
   *  A popped-out Design window docks first, so there is never a detached canvas and a second one. */
  /** The worktree and host of the room in front, for a design opened without one. */
  const roomPlace = () => {
    const pane = listed.find((item) => item.id === focusedPane);
    const workspace = workspaces.find((item) => item.id === (pane?.workspaceId ?? activeWorkspace)) ?? null;
    return designOrigin(pane, workspace);
  };
  const openDesign = (designPath: string, place?: { cwd?: string | null; host?: string | null }) => {
    // Pin where this design lives. Two rooms can both hold design/Draft, so the tab
    // carries the worktree and host it was opened from instead of following focus.
    // Worktree and host are one pair: take both from the caller or both from the room in front.
    if (designPath && place && (!place.cwd || !place.host)) {
      toast("The design’s originating thread needs a connected worktree.");
      return;
    }
    const pinned = place ?? roomPlace();
    const next = dockPoppedDesign(popoutLive.current.poppedTabs, designPath, Date.now(), pinned);
    if (next.closeToken !== null) {
      setPoppedTabs(next.popped);
      // The close handler restores whatever is still listed. This tab is docked here, so keep it out of that path.
      popoutLive.current = { ...popoutLive.current, poppedTabs: next.popped };
      void window.apexDeck?.popout?.close(next.closeToken).catch(() => {});
    }
    setPanel(next.apply);
  };
  /** Full screen for the side panel. It opens the panel if needed and collapses ApexAgent's full screen. */
  const setSidePanelFull = (full: boolean) => {
    setPanel((p) => setFull(p, full));

  };
  // Only one of the two fills the window: ApexAgent going full collapses the side panel.
  const sidePanelFull = detailsOpen && panel.full;
  const asideRef = useRef<HTMLElement | null>(null);
  const [detailsCollapsed, setDetailsCollapsed] = useState<Partial<Record<DetailsSection, boolean>>>({});
  const [detailsSlot, setDetailsSlot] = useState<HTMLElement | null>(null);
  const [artifactsSlot, setArtifactsSlot] = useState<HTMLElement | null>(null);
  const [goalSlot, setGoalSlot] = useState<HTMLElement | null>(null);
  const [loopSlot, setLoopSlot] = useState<HTMLElement | null>(null);
  /** Every thread's goal or loop, by thread id, for the Goal and Loop tabs and the Scheduled rail section. */
  const [roomRunners, setRoomRunners] = useState<Record<string, RunnerSnapshot>>({});
  const [roomBackgroundCommands, setRoomBackgroundCommands] = useState<Record<string, BackgroundCommand[]>>({});
  /** The same for threads on screen, as each chat reads it from its own machine. */
  const [openRunners, setOpenRunners] = useState<Record<string, RunnerSnapshot | null>>({});
  const onRunner = useCallback((id: string, snapshot: RunnerSnapshot | null) => setOpenRunners((all) => (all[id] ?? null) === snapshot ? all : { ...all, [id]: snapshot }), []);
  const openRunnerControls = (paneId: string, kind: RunnerKind) => {
    setFocusedPane(paneId);
    setPanel((p) => openTab({ ...p, open: true }, kind, Date.now()));
  };
  const frontTab = panel.tabs.find((t) => t.id === panel.active)?.kind;
  const artifactsTabActive = frontTab === "artifacts";
  const detailsTabActive = frontTab === "details";
  const frontRunnerSlot = frontTab === "goal" ? goalSlot : frontTab === "loop" ? loopSlot : null;
  const bodyRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLElement>(null);
  const [availableWidth, setAvailableWidth] = useState(0);
  const [, setBodyWidth] = useState(0);
  const railVisible = railOpen;
  /** Sidebar widths the user dragged to; null keeps the default. */
  const [sidebarWidths, setSidebarWidths] = useState<SidebarWidths>(loadWidths);
  const setSidebarWidth = (which: Sidebar) => (width: number | null) => setSidebarWidths((old) => ({ ...old, [which]: width }));
  useEffect(() => saveWidths(sidebarWidths), [sidebarWidths]);
  const detailsToggle = useRef<HTMLButtonElement>(null);
  const focusDetails = useRef(false);
  /** Whether a thread is on screen for the sidebar; read by the Escape handler. */
  const detailsTargetRef = useRef<string | null>(null);
  const pendingSection = useRef<DetailsSection | undefined>(undefined);
  const detailsWidth = sidebarWidths.details ?? SIDEBAR_DEFAULT.details;
  // Full screen fills the work area, so it never floats over the canvas as an overlay.
  // Assistant views reflow below the Threads pane minimum. Keep their controls visible beside a docked panel.
  const planInFront = panel.tabs.find((t) => t.id === panel.active)?.kind === "plan";
  // The Plan tab never floats over the chat; only Expand may cover it.
  const planStacked = detailsOpen && planInFront && !sidePanelFull && availableWidth > 0 && planStacks(availableWidth, detailsWidth);
  const overlayDetails = !sidePanelFull && !planStacked && detailsOverlay(availableWidth, detailsWidth, mainView.kind === "assistant" ? 400 : 560);
  /** Runs `action` now, or after the user agrees to drop unsaved edits in the Files tab. */
  const guardUnsavedEdits = (action: () => void) => {
    const file = unsavedEditName();
    if (!file) { action(); return; }
    setQuestion({ ...discardQuestion(file), onConfirm: action });
  };
  const closeDetails = () => guardUnsavedEdits(() => { setDetailsOpen(false); detailsToggle.current?.focus(); });
  const changePanel = (next: RightPanelState) => {
    const closesFiles = panel.tabs.some((tab) => tab.kind === "files") && !next.tabs.some((tab) => tab.kind === "files");
    // Closing the assistant's browser tab goes back to Details. It never touches
    // who controls the page, so closing the view cannot hand it back silently.
    const closesAssistantBrowser = panel.tabs.some((tab) => tab.kind === "assistantbrowser") && !next.tabs.some((tab) => tab.kind === "assistantbrowser");
    const settled = closesAssistantBrowser && mainView.kind === "assistant" ? activate(next, "details", Date.now()) : next;
    if (closesFiles) guardUnsavedEdits(() => setPanel(settled)); else setPanel(settled);
  };
  // Esc leaves full screen. It never hides the panel, and it leaves typing and open menus or dialogs alone.
  useEffect(() => {
    if (!sidePanelFull) return;
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest("input, textarea, select, [contenteditable]:not([contenteditable='false']), .cm-editor")) return;
      if (document.querySelector('[role="menu"]:not([hidden]), [role="dialog"]:not([hidden]), [aria-modal="true"]')) return;
      event.preventDefault();
      setSidePanelFull(false);
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [sidePanelFull]);
  const showDetails = (target?: DetailsSection) => {
    pendingSection.current = target;
    focusDetails.current = true;
    if (target) setDetailsCollapsed(old => ({ ...old, [target]: false }));
    setPanel((p) => openTab({ ...p, open: true }, "details", Date.now()));
  };
  /** The session strip's avatar: open the one side panel on Details, switch it to Details, or close it. */
  const toggleAssistantDetails = () => {
    if (panel.open && detailsTabActive) { closeDetails(); return; }
    showDetails();
  };
  const detailsHostBase = { slot: detailsSlot, open: panel.open && detailsTabActive && (section === "threads" || mainView.kind === "assistant"), overlay: overlayDetails, collapsed: detailsCollapsed,
    toggle: (target: DetailsSection) => setDetailsCollapsed(old => ({ ...old, [target]: !old[target] })), show: showDetails, close: closeDetails };
  useEffect(() => {
    const body = bodyRef.current;
    if (!body) return;
    const measure = () => {
      // Measure available pane space with the rail accounted for, before docking.
      const rail = body.querySelector<HTMLElement>(".rail");
      setBodyWidth(body.clientWidth);
      setAvailableWidth(body.clientWidth - (rail?.getBoundingClientRect().width ?? 0));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(body);
    if (canvasRef.current) observer.observe(canvasRef.current);
    measure();
    return () => observer.disconnect();
  }, [backend, railOpen, section]);
  useEffect(() => {
    if (!detailsOpen || !detailsSlot) return;
    if (focusDetails.current) {
      const target = pendingSection.current ? detailsSlot.querySelector<HTMLElement>(`#details-${pendingSection.current}`) : detailsSlot;
      target?.scrollIntoView({ block: "nearest" });
      (target?.querySelector<HTMLElement>("input, button, select, textarea") ?? detailsSlot).focus();
      focusDetails.current = false;
    }
  }, [detailsOpen, detailsSlot, detailsCollapsed]);
  // Opening the Goal or Loop tab puts focus in it, so its controls are reachable without a tab hunt.
  useEffect(() => {
    if (panel.open) frontRunnerSlot?.focus();
  }, [panel.open, frontRunnerSlot]);
  useEffect(() => {
    if (!detailsOpen || section !== "threads" || !overlayDetails || !detailsTargetRef.current) return;
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); closeDetails(); } };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [detailsOpen, section, overlayDetails]);
  /** Where each terminal's program is: stopped, running or exited. TerminalPane reports it. */
  const [runs, setRuns] = useState<Record<string, TerminalRun>>({});
  /** The title each terminal's program gives itself, cleaned. TerminalPane reports it. */
  const [programTitles, setProgramTitles] = useState<Record<string, string>>({});
  const [tick, setTick] = useState(0);
  /** Panes that want attention, by pane id. */
  const [attention, setAttention] = useState<Record<string, Signal>>({});
  /** ApexAgent findings belong to a workspace folder and host, not to a pane visit. */
  const [monitorAttention, setMonitorAttention] = useState<MonitorAttentionState>({});
  const monitorVersions = useRef(new Map<string, { signature: string; backend?: unknown; connection?: unknown; status?: unknown; revision?: number; version: number }>());
  const monitorVersionSequence = useRef(0);
  const lastOutput = useRef(new Map<string, number>());
  /** Terminals read back from the session file. They wait, Stopped, until started. */
  const restored = useRef(new Set<string>());
  /** When each terminal's current run of output began, for "Working 4m". */
  const runStart = useRef(new Map<string, number>());
  /** Every open approval card, app-wide (approvals.ts). */
  const approvalState = useSyncExternalStore(subscribeApprovals, approvalSnapshot);
  /** The Electron app's connection to its host, for the loading screen. */
  const link = useSyncExternalStore(connection.subscribe, connection.get);
  const [, countdown] = useState(0);
  useEffect(() => {
    // Count down to the next try.
    if (link.status.kind !== "reconnecting") return;
    const timer = setInterval(() => countdown((n) => n + 1), 1000);
    return () => clearInterval(timer);
  }, [link.status]);

  useEffect(() => {
    let alive = true;
    getBackend().then(async (b) => {
      await startHub(b);
      if (!b.demo) modHost.start();
      const { folders, saved, savedSettings } = await loadStartupState(b, agents => {
        if (alive) setAgents(agents);
      });
      if (!alive) return;
      if ("raw" in savedSettings) {
        setSettings(readSettings(savedSettings.raw, saved?.disabledProviders));
        settingsRead.current = true;
      } else {
        setSettings(readSettings(null, saved?.disabledProviders));
        setStorageError(`Could not read settings: ${String(savedSettings.error)}. Defaults are in use and the file has been kept.`);
      }
      const known = normalizeWorkspaces(saved?.workspaces ?? loadWorkspaces());
      const loaded = loadedPanes(saved?.panes ?? [], known.map((w) => w.id));
      const savedPanel = saved?.rightPanel ?? (saved?.threadDetailsOpen ? { ...defaultPanel(), open: true, active: "details" } : loadPanel());
      // Claim desktop identities before parsing: external browsers must survive
      // the docked browser cap so they can be taken back out after startup.
      const external = await window.apexDeck?.popout?.restore?.({
        panes: listedPanes(loaded, known).filter(pane => !pane.closed && !pane.archived && !popoutRefusal(pane)).map(pane => pane.id),
        tabs: Array.isArray(savedPanel.tabs) ? savedPanel.tabs.filter(tab => tab && typeof tab.id === "string").map(tab => tab.id) : [],
      }).catch(error => {
        toast(`Could not restore external windows: ${String(error)}`);
        return [];
      }) ?? [];
      if (!alive) return;
      setExternalPopouts(external);
      setWorkspaces(known);
      restored.current = new Set(loaded.filter((p) => p.kind === "terminal").map((p) => p.id));
      setPanes(loaded);
      setProfiles(saved?.profiles ?? []);
      profileRevisionRef.current = saved?.profileRevision ?? 0;
      setProfileRevision(profileRevisionRef.current);
      setSection(saved?.section ?? "threads");
      setPanel(parsePanel(JSON.stringify(savedPanel), external.filter(rec => rec.kind === "tab").map(rec => rec.id)));
      setDetailsCollapsed(saved?.threadDetailsCollapsed ?? {});
      // A layout that cannot be read is dropped and rebuilt from the panes,
      // and panes that didn't load are taken out of the rest.
      const migrated = migrateCanvasLayouts({ version: 1, workspaces: known, panes: loaded, profiles: [], activeWorkspace: saved?.activeWorkspace ?? null, focusedPane: saved?.focusedPane ?? null, section: saved?.section ?? "threads", layout: saved?.layout, layouts: saved?.layouts, arrangements: saved?.arrangements, canvasVersion: saved?.canvasVersion });
      setArrangements(restoredArrangements(migrated.arrangements, loaded));
      setRecords(r => ({ ...r, importedHostSessions: saved?.importedHostSessions ?? [] }));
      setActiveWorkspace(saved?.activeWorkspace ?? known[0]?.id ?? null);
      setFocusedPane(saved?.focusedPane ?? null);
      if (folders.length > 0) {
        // Open folders named on the command line, reusing any already listed
        // and bringing back any removed from the list.
        for (const path of folders) await changeProject(b,{id:'',name:folderName(path),path},'add');
        const { list, ids } = addFolders(known, folders, () => newId("ws"), folderName);
        setWorkspaces(list);
        setActiveWorkspace(ids[0] ?? null);
      }
      setBackend(b);
    }).catch((error) => {
      if (alive) setStorageError(`Could not open saved chats: ${String(error)}. Your saved files have been kept.`);
    });
    return () => {
      alive = false;
    };
  }, []);

  // For the phone: which daemon each saved server is, so a server it paired by
  // QR code lines up with the projects filed under this Mac's id for it.
  const hostIds = useMemo(() => macHostIds(hostList), [hostList]);
  const currentSession: AppSession = { version: 1, workspaces: savedWorkspaces, panes: savedPanes(panes), profiles, profileRevision, activeWorkspace, focusedPane, section, arrangements: savedArrangements(withPoppedOut(arrangements, poppedOut), savedWorkspaces.map(w => w.id)), rightPanel: withPoppedTabs(panel, poppedTabs), threadDetailsOpen: detailsOpen, threadDetailsCollapsed: detailsCollapsed, importedHostSessions, canvasVersion: 1, hostIds };
  sessionRef.current = currentSession;
  useEffect(() => {
    if (!backend?.machines || !backend.hosts) return;
    let alive = true;
    void backend.hosts.list().then(hosts => Promise.allSettled(hosts.filter(h => h.remote && !sessionRef.current?.importedHostSessions?.includes(h.id)).map(async host => {
      try {
        const remote = prepareHostSession(await backend.machines!.legacySession(host.id));
        if (!alive) return;
        setRecords(old => {
          const merged = mergeHostSession({ ...sessionRef.current!, ...old }, host.id, remote);
          merged.session.panes.filter(p => p.kind === "terminal").forEach(p => restored.current.add(p.id));
          if (merged.conflicts.length) queueMicrotask(() => setMigrationNotice(`Imported ${host.name}; remapped/skipped conflicting IDs: ${merged.conflicts.join(", ")}`));
          return { workspaces: merged.session.workspaces, panes: merged.session.panes, importedHostSessions: merged.session.importedHostSessions! };
        });
      } catch (error) {
        const reason = error instanceof Error ? error.message : typeof error === "string" ? error : "";
        if (alive) setMigrationNotice([`Couldn’t import saved chats from ${host.name}.`, reason, "Deck will try again next time it opens."].filter(Boolean).join(" "));
      }
    })));
    return () => { alive = false; };
  }, [backend]);

  // Every thread's goal or loop, read once on connect and kept current by the host's
  // changes. Hosts without the list command simply leave the map empty.
  useEffect(() => {
    if (!backend) { setRoomRunners({}); return; }
    let alive = true;
    let off: (() => void) | undefined;
    const put = (room: string, snapshot: RunnerSnapshot | null) => setRoomRunners((all) => {
      if (snapshot ? all[room] === snapshot : !(room in all)) return all;
      if (snapshot) return { ...all, [room]: snapshot };
      const { [room]: _gone, ...rest } = all;
      return rest;
    });
    void (async () => {
      try {
        const list = await backend.roomRunnersList?.();
        if (alive && list) setRoomRunners(list);
      } catch { /* an older host: no Scheduled section */ }
      try {
        const stop = await backend.onRoomRunnerChanged?.((room, snapshot) => { if (alive) put(room, snapshot); });
        if (alive) off = stop; else stop?.();
      } catch { /* no live runner events */ }
    })();
    return () => { alive = false; off?.(); };
  }, [backend]);

  // Every thread's active `task run` background commands, read once on connect
  // and kept current by host events so closed threads also light up in the sidebar.
  const backgroundCommandHostsKey = useMemo(() => {
    const ids = new Set<string>(["local"]);
    for (const workspace of savedWorkspaces) {
      const hostId = workspaceHost(workspace);
      if (hostId !== "local" && hostList.some((host) => host.id === hostId && host.remote)) ids.add(hostId);
    }
    return [...ids].sort().join("\n");
  }, [savedWorkspaces, hostList]);
  useEffect(() => {
    if (!backend) { setRoomBackgroundCommands({}); return; }
    let alive = true;
    const stops: (() => void)[] = [];
    const hostIds = backgroundCommandHostsKey ? backgroundCommandHostsKey.split("\n") : ["local"];
    const activeSet = new Set(hostIds);
    setRoomBackgroundCommands((all) => {
      let changed = false;
      const next: Record<string, BackgroundCommand[]> = {};
      for (const [key, value] of Object.entries(all)) {
        const hostId = hostOfRoomKey(key);
        if (hostId !== null && activeSet.has(hostId)) next[key] = value;
        else changed = true;
      }
      return changed ? next : all;
    });
    const setHostAll = (hostId: string, byRoom: Record<string, BackgroundCommand[]>) =>
      setRoomBackgroundCommands((all) => replaceHostBackgroundCommands(all, hostId, byRoom));
    const putRoom = (hostId: string, room: string, commands: BackgroundCommand[]) => setRoomBackgroundCommands((all) => {
      const key = hostRoomKey(hostId, room);
      if (commands.length === 0) {
        if (!(key in all)) return all;
        const { [key]: _gone, ...rest } = all;
        return rest;
      }
      return { ...all, [key]: commands };
    });
    for (const hostId of hostIds) {
      let route: Backend | null = null;
      try { route = hostId === "local" ? backend : backend.machines?.get(hostId) ?? null; } catch { route = null; }
      if (!route) continue;
      const load = async () => {
        try {
          const list = await route!.roomBackgroundCommandsList?.();
          if (alive && list) setHostAll(hostId, list.commands);
        } catch { /* older host or disconnected */ }
      };
      void load();
      void route.onRoomBackgroundCommandsChanged?.((room, commands) => {
        if (alive) putRoom(hostId, room, commands);
      }).then((stop) => { if (alive) stops.push(stop); else stop(); }).catch(() => {});
      const offRecover = route.host?.connection.recover?.(load);
      if (offRecover) stops.push(offRecover);
    }
    return () => { alive = false; stops.forEach((stop) => stop()); };
  }, [backend, backgroundCommandHostsKey]);

  useEffect(() => {
    if (!backend) return;
    void backend.hosts?.references?.(savedWorkspaces.map(workspaceHost)).catch(() => {});
    saveWorkspaces(savedWorkspaces);
    // Tagged so its echo from the helper is told apart from the phone's edits.
    const session = { ...sessionRef.current!, savedBy: `${saveTag.current}:${++saveSeq.current}` };
    // Keep writes in order so a slow old save cannot overwrite newer state.
    saveQueue.current = saveQueue.current.catch(() => {}).then(() => backend.sessionSave(session));
    saveQueue.current.then(() => setStorageError(""), (error) => setStorageError(`Could not save changes: ${String(error)}`));
  }, [backend, savedWorkspaces, panes, profiles, profileRevision, activeWorkspace, focusedPane, section, arrangements, panel, poppedOut, poppedTabs, detailsOpen, detailsCollapsed, importedHostSessions, hostIds]);

  // The phone saves threads straight to the Mac's session. Take its edits in
  // before the next save here writes over them.
  useEffect(() => {
    if (!backend?.onSessionChanged) return;
    let off: (() => void) | undefined;
    let alive = true;
    backend.onSessionChanged((remote) => {
      const profileEdit = remoteProfileEdit(profileRevisionRef.current, remote, saveTag.current);
      if (profileEdit) {
        profileRevisionRef.current = profileEdit.revision;
        setProfileRevision(profileEdit.revision);
        // Acknowledging our save must not undo edits made while it was queued.
        // The new revision triggers another save of the latest local state.
        if (!profileEdit.ownSave) setProfiles(profileEdit.profiles);
      }
      const edit = remoteSessionEdit({ workspaces: latest.current.workspaces, panes: savedPanes(latest.current.panes) }, remote, { tag: saveTag.current, seq: saveSeq.current });
      if (!edit) return;
      const known = normalizeWorkspaces(edit.workspaces);
      setRecords((r) => ({ ...r, workspaces: known, panes: loadedPanes(edit.panes, known.map((w) => w.id)) }));
    }).then((stop) => { if (alive) off = stop; else stop(); }, () => {});
    return () => { alive = false; off?.(); };
  }, [backend]);

  // The saved machines, for server names in the sidebar. Settings can change them.
  useEffect(() => {
    if (!backend?.hosts || settingsOpen) return;
    let alive = true;
    backend.hosts.list().then((list) => { if (alive) setHostList(list); }, () => {});
    return () => { alive = false; };
  }, [backend, settingsOpen]);

  // settings.json, beside the session file. Written in order, like the session.
  // Preservation: failed saves retain local value for retry (queue keeps pending value), stale completions not shown as success due to versioned operation tracking.
  useEffect(() => {
    if (!backend || !settingsRead.current) return;
    const seq = nextSettingsSaveSequence();
    try { window.dispatchEvent(new CustomEvent('settings-save-pending', { detail: { seq, source: 'settings' } })); } catch {}
    settingsQueue.current = settingsQueue.current.catch(() => {}).then(async () => {
      // Code Mode is patched through its own acknowledged control. Whole-file
      // preference saves must not overwrite a newer phone/device decision.
      const { apexCodeMode: _codeMode, ...preferences } = settings;
      await backend.settingsSave(preferences);
      try { window.dispatchEvent(new CustomEvent('settings-saved', { detail: { seq, source: 'settings' } })); } catch {}
    });
    settingsQueue.current.catch((error) => {
      const msg = `Could not save settings: ${String(error)}`;
      setStorageError(msg);
      try { window.dispatchEvent(new CustomEvent('settings-save-error', { detail: { seq, source: 'settings', error: msg } })); } catch {}
    });
  }, [backend, settings]);

  // The workspace in view is always a listed one: removing it moves on to the first listed.
  useEffect(() => {
    const next = activeAfter(workspaces, activeWorkspace);
    if (next !== activeWorkspace) setActiveWorkspace(next);
  }, [workspaces, activeWorkspace]);

  // A global state update rebuilds every mounted transcript. Tick only while
  // terminal output is recent, once more when it expires, or on a snooze deadline.
  const clockInputs = useRef({ panes, monitorAttention });
  clockInputs.current = { panes, monitorAttention };
  useEffect(() => {
    let previous = Date.now();
    const timer = setInterval(() => {
      const now = Date.now();
      const { panes, monitorAttention } = clockInputs.current;
      const terminalChanged = panes.some(pane => pane.kind === "terminal" &&
        (lastOutput.current.get(pane.id) ?? 0) + WORKING_WINDOW_MS > previous);
      const woke = Object.values(monitorAttention).some(({ monitor }) =>
        monitor.findings.some(({ snoozedUntil: at }) => at != null && at > previous && at <= now));
      previous = now;
      if (terminalChanged || woke) setTick(t => t + 1);
    }, 1000);
    return () => clearInterval(timer);
  }, []);

  const onActivity = useCallback((paneId: string) => {
    lastOutput.current.set(paneId, Date.now());
  }, []);
  /** The newest local server address each running terminal printed, and each open thread's bots mentioned. */
  const [servers, setServers] = useState<Record<string, string>>({});
  /** An empty address means the pane no longer has one, as after /clear. */
  const onServer = useCallback((paneId: string, address: string) => {
    setServers((all) => {
      if (!address) {
        if (!(paneId in all)) return all;
        const rest = { ...all };
        delete rest[paneId];
        return rest;
      }
      return all[paneId] === address ? all : { ...all, [paneId]: address };
    });
  }, []);
  const forgetServer = useCallback((paneId: string) => {
    setServers((all) => {
      if (!(paneId in all)) return all;
      const rest = { ...all };
      delete rest[paneId];
      return rest;
    });
  }, []);

  const onRun = useCallback((paneId: string, run: TerminalRun) => {
    setRuns((all) => (all[paneId] === run ? all : { ...all, [paneId]: run }));
    // A terminal's server chip goes when its program stops or ends.
    if (run.state !== "running") forgetServer(paneId);
  }, [forgetServer]);
  const onTitle = useCallback((paneId: string, title: string) => {
    setProgramTitles((all) => ((all[paneId] ?? "") === title ? all : { ...all, [paneId]: title }));
  }, []);
  /** What a terminal's program says it is doing, shown muted after its name; "" for threads and when it only repeats a name. */
  const programOf = (pane: Pane): string => {
    if (pane.kind === "preview") return pane.url ? hostLabel(pane.url) : "";
    if (pane.kind !== "terminal") return "";
    const tool = agents.find((a) => a.key === pane.agent);
    return programTitle(programTitles[pane.id] ?? "", [pane.title, tool?.label ?? "", tool?.program ?? ""]);
  };
  const onRunStart = useCallback((paneId: string, startedAt: number) => {
    runStart.current.set(paneId, startedAt);
  }, []);

  /** The muted words each Preview shows in its pane head. */
  const [previewStatus, setPreviewStatus] = useState<Record<string, string>>({});
  /** The preview filling the window, over every other pane. */
  const [fullPreview, setFullPreview] = useState<string | null>(null);
  const onFullWindow = useCallback((paneId: string, full: boolean) => setFullPreview((now) => (full ? paneId : now === paneId ? null : now)), []);
  const onPreviewStatus = useCallback((paneId: string, text: string) => {
    setPreviewStatus((all) => (all[paneId] === text ? all : { ...all, [paneId]: text }));
  }, []);

  /** The workspace and machine of a pane, for its status and menus. */
  const hostOfPane = (pane: Pane) => {
    const workspace = workspaces.find((w) => w.id === pane.workspaceId);
    return { workspace, hostId: (pane as Pane & { hostId?: string }).hostId ?? (workspace ? workspaceHost(workspace) : "local") };
  };

  const statusOf = (pane: Pane): PaneStatus => {
    if (pane.kind === "preview") return "idle";
    // A stopped or exited terminal reads "exited": it never asks before closing.
    if (pane.kind === "terminal") {
      const working = Date.now() - (lastOutput.current.get(pane.id) ?? 0) < WORKING_WINDOW_MS;
      return terminalStatus(runs[pane.id], attention[pane.id]?.kind ?? null, working);
    }
    const base = threadStatus[pane.id];
    const bg = roomBackgroundCommands[hostRoomKey(hostOfPane(pane).hostId, pane.id)];
    const effective = bg?.length && !base?.watching?.length
      ? { ...(base ?? { text: "", replying: [], waiting: [] }), watching: bg.map((cmd) => cmd.bot) }
      : base;
    return threadPaneStatus(effective, attention[pane.id]);
  };

  const priorWorkCatalog=useRef(chats.catalog);
  useEffect(()=>{
    const previous=priorWorkCatalog.current;priorWorkCatalog.current=chats.catalog;
    setRecords(before => {
      const projects = discoverWorkspaces(before.workspaces, chats.catalog, chats.online, () => newId("ws"), folderName);
      const panes = reconcileWorkPanes(before.panes, projects, chats.catalog, previous, chats.online);
      return projects === before.workspaces && panes === before.panes ? before : { ...before, workspaces: projects, panes };
    });
  },[chats.catalog,workspaces,chats.online,setPanes]);
  const viewPanes = useMemo(() => withoutTrashedPanes(allViewPanes, workspaces, chats.catalog), [allViewPanes, workspaces, chats.catalog]);
  // Keep the saved layout, but Restore never reopens a thread that was put away.
  useEffect(() => {
    setPanes(before => closeTrashedPanes(before, workspaces, chats.catalog));
    for (const pane of allViewPanes) if (pane.assistantTaskId && !viewPanes.includes(pane)) setTaskPaneClosed(pane.id, true);
  }, [workspaces, chats.catalog, setPanes, allViewPanes, viewPanes]);

  /** Panes of listed workspaces. A removed workspace's threads are not mounted, so their rooms close. */
  const listed = useMemo(() => listedPanes(viewPanes, workspaces), [viewPanes, workspaces]);
  // Do not hydrate closed history at startup. Once opened in this session, keep
  // the pane alive across closes so drafts, queues and live calls stay intact.
  const openedPaneIds = useRef(new Set<string>());
  for (const pane of listed) if (!pane.closed) openedPaneIds.current.add(pane.id);
  const mountedPanes = listed.filter(pane => openedPaneIds.current.has(pane.id));
  useEffect(() => {
    let stopped = false;
    for (const pane of listed) {
      const api = sendApis.get(pane.id); if (!api) continue;
      void api.defaultTargets().then(ids => {
        if (stopped || sendApis.get(pane.id) !== api) return;
        setMultiDefaults(previous => JSON.stringify(previous.get(pane.id)) === JSON.stringify(ids) ? previous : new Map(previous).set(pane.id, ids));
      }).catch(() => {});
    }
    return () => { stopped = true; };
  }, [apiRevision, listed, threadStatus, sendApis]);
  const multiThreads = new Map<string, ComposerThread>(listed.filter(p => p.kind === 'chat').map(pane => {
    const workspace = workspaces.find(w => w.id === pane.workspaceId);
    const api = sendApis.get(pane.id);
    return [pane.id, {paneId:pane.id,hostId:api?.hostId ?? (pane as Pane & {hostId?:string}).hostId ?? (workspace ? workspaceHost(workspace) : 'missing'),title:pane.title,project:workspace?.name,
      previewImages: api?.previewImages, open:!!api && !pane.closed && !pane.archived && !outside.current.has(pane.id), outside:outside.current.has(pane.id), agents:api?.agents()??[], defaultAgentIds:multiDefaults.get(pane.id)??[]}];
  }));
  const multiPlan = planSend({doc:multiDraft.doc,threads:multiThreads,overrides:multiDraft.overrides,files:new Map([...multiFiles].map(([id,file])=>[id,{...file,reading:!file.bytes}]))});
  const routeFor = (id: string) => {
    if(!multiOn || !multiDraft.selected.includes(id))return undefined;
    const thread=multiThreads.get(id);const api=sendApis.get(id);const slice=multiPlan.slices.find(s=>s.paneId===id);
    const names=mentionedWords(slice?.routing??'');
    const typed=mentionTarget(slice?.routing??'',thread?.agents.map(a=>({id:a.id,display_name:a.handle}))??[]);
    const ids=names.length?(typed==='everyone'?thread?.agents.map(a=>a.id)??[]:typed):multiDraft.overrides.has(id)?[multiDraft.overrides.get(id)!]:multiDefaults.get(id)??[];
    return {label:slice?.command?`/${slice.command.replace('_',' ')}`:thread?.agents.filter(a=>ids.includes(a.id)).map(a=>a.name).join(', ')||(names.length?'Unknown agent':'No agents yet'),
      problem:multiPlan.problems.some(p=>'paneId' in p&&p.paneId===id),disabled:!api?.canPickAgent||!!slice?.command,
      title:!api?.canPickAgent?`Update ${thread?.hostId??'this machine'} to pick an agent for one send. Typing @name still works.`:undefined,
      onOpen:(anchor:DOMRect)=>setRouteRequest({paneId:id,anchor,seq:Date.now()})};
  };
  const currentMonitorAttention = useMemo(() => monitorAttentionEntries(monitorAttention, workspaces, Date.now()), [monitorAttention, workspaces, tick]);
  const poppedIds = useMemo(() => new Set([...outsideIds, ...poppedOut.map((p) => p.id)]), [poppedOut, outsideIds]);
  // A popped-out pane leaves the layout but stays mounted and hidden, so its session keeps running.
  const visiblePanes = useMemo(() => canvasPanes(viewPanes, workspaces, deleting, section).filter((p) => !poppedIds.has(p.id)), [viewPanes, workspaces, deleting, section, poppedIds]);
  const shown = maximized && visiblePanes.some((p) => p.id === maximized) ? visiblePanes.filter((p) => p.id === maximized) : visiblePanes;
  useEffect(() => {
    if (focusedPane && viewPanes.some((p) => p.id === focusedPane && p.kind === "chat")) setRecentThreads((recent) => (recent[0] === focusedPane ? recent : noteFocus(recent, focusedPane)));
  }, [focusedPane, viewPanes]);
  // Suspend presentation only: the multi document, routing, files and selection
  // remain authoritative until the multi-pane layout returns.
  const targetOnly = (maximized && shown.some(p => p.id === maximized) ? maximized : null)
    ?? (mapTargetOnly && shown.some(p => p.id === mapTargetOnly) ? mapTargetOnly : null)
    ?? (shown.length === 1 ? shown[0].id : null);
  const multiAllowed = !targetOnly && shown.length > 1;
  const multiOn = multiDraft.on && multiAllowed;
  if (previousMulti.current && !multiOn) dockSince.current = Date.now();
  previousMulti.current = multiOn;
  const multiWaiting = multiAllowed && !multiDraft.on && multiDraft.doc.some(line => line.some(token => token.kind !== "text" || token.text.trim()));
  const openMulti = () => { if (multiAllowed) multiDraft.open(); };
  const composerCandidates = (targetOnly ? shown.filter(p => p.id === targetOnly) : visiblePanes).filter(p => p.kind === "chat" && !poppedIds.has(p.id));
  const composerTargetId = dockTarget({ focused: targetOnly ?? focusedPane, recent: recentThreads, candidates: composerCandidates.map(p => p.id), popped: poppedIds });
  const composerTarget = composerCandidates.find(p => p.id === composerTargetId) ?? null;
  useEffect(() => {
    if (!multiOn) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || picking || maximized || headMenu || sidePanelFull) return;
      if ([...document.querySelectorAll<HTMLElement>('[role="menu"], [role="dialog"], [role="listbox"], [aria-modal="true"]')].some(el => el.getClientRects().length > 0)) return;
      event.preventDefault();
      multiDraft.exit();
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [multiOn, multiDraft.exit, picking, maximized, headMenu, sidePanelFull]);
  const onWantComposer = useCallback((id: string) => {
    if (poppedIds.has(id)) {
      toast("That thread is open in its own window.");
      return false;
    }
    if (!listed.some(p => p.id === id && p.kind === "chat")) return false;
    if (targetOnly && targetOnly !== id) return false;
    if (!targetOnly) multiDraft.exit();
    setFocusedPane(id);
    return true;
  }, [poppedIds, listed, toast, targetOnly, multiDraft.exit]);
  const onTagThread = (fromPaneId: string, picked: {paneId:string;hostId:string}, draft: {text:string;tldr:boolean}, start: number, end: number) => {
    if (!multiAllowed) return;
    if (batches.failed.length) { toast('Retry or discard the failed batch first. Your own draft is kept.'); return; }
    if (multiDraft.current().doc.some(line => line.some(token => token.kind !== 'text' || token.text.trim()))) return;
    const source = sendApis.get(fromPaneId); const own = source?.draft();
    if (!source || !own || own.attachments || own.quotes || !sendApis.get(picked.paneId)) return;
    multiDraft.setDoc(singleToMultiDoc(draft.text,start,end,picked));
    multiDraft.setTldr(draft.tldr); multiDraft.open(); source.clearDraft();
  };
  /** The thread the details sidebar shows; null when no thread is on screen. */
  const detailsTarget = section === "threads" && !picking ? detailsThread(focusedPane, shown.filter((p) => p.kind === "chat").map((p) => p.id), recentThreads) : null;
  detailsTargetRef.current = detailsTarget;
  // The Goal and Loop tabs follow the thread in front, which has one run at a time.
  const runnerSnapshot = detailsTarget ? openRunners[detailsTarget] ?? roomRunners[detailsTarget] ?? null : null;
  /** The thread draws its own run into the tab that matches; the other tab says how to start one. */
  const runnerTab = (kind: RunnerKind, slot: (element: HTMLElement | null) => void, visible: boolean) => {
    const run = runnerSnapshot && !runnerSnapshot.dismissed ? runnerSnapshot : null;
    return <div ref={slot} tabIndex={-1} className="right-runner-slot" hidden={!visible}>
      {!detailsTarget ? <p className="muted right-panel-empty">Open a thread to see its {kind}.</p>
        : run?.kind !== kind && <RunnerEmptyTab kind={kind} other={!!run && run.phase !== "completed" && run.phase !== "ended"} onOpenOther={() => openRunnerControls(detailsTarget, kind === "goal" ? "loop" : "goal")} />}
    </div>;
  };
  /** The rail's Scheduled section: only loops that are still going, named by their thread. */
  const scheduled = useMemo(() => scheduledLoops(roomRunners, (roomId) => viewPanes.find((p) => p.id === roomId && p.kind === "chat")?.title), [roomRunners, viewPanes]);
  const artifactsHost: ArtifactsHost = {
    slot: artifactsSlot,
    open: panel.open && artifactsTabActive && section === "threads",
    target: detailsTarget,
    overlay: overlayDetails,
    full: sidePanelFull,
    free: !panel.open || artifactsTabActive,
    show: () => setPanel((p) => openTab({ ...p, open: true }, "artifacts", Date.now())),
    close: () => setPanel((p) => closeTab(p, p.tabs.find((t) => t.kind === "artifacts")?.id ?? "artifacts")),
    setFull: setSidePanelFull,
  };
  const detailsHost: DetailsHost = { ...detailsHostBase, target: detailsTarget };

  // The arrangement of the panes in view. Panes that were added or closed
  // since it was last stored are worked in here, so it always matches.
  const key = layoutKey(null, section);
  const visibleIds = visiblePanes.map((p) => p.id).join("\n");
  const arrangement = useMemo(() => validArrangement(arrangements[key], visibleIds ? visibleIds.split("\n") : []), [arrangements, key, visibleIds]);
  useEffect(() => {
    if (section === "agents" || JSON.stringify(arrangements[key]) === JSON.stringify(arrangement)) return;
    setArrangements((all) => ({ ...all, [key]: arrangement }));
  }, [arrangement, arrangements, key, section]);
  const setArrangement = useCallback((next: Arrangement) => setArrangements((all) => ({ ...all, [key]: next })), [key]);
  useLayoutEffect(() => {
    if (!revealRequest || picking || !arrangement.order.includes(revealRequest.id)) return;
    paneMap.current?.reveal(revealRequest.id);
    setRevealRequest(null);
  }, [revealRequest, arrangement, picking]);
  /** The side panel's Dashboard rows, shared with popped-out dashboards. */
  const dashboardPanes = (targetSection: "code" | "threads") => canvasPanes(viewPanes, workspaces, deleting, targetSection).filter((pane) => !poppedIds.has(pane.id));
  const dashboardArrangements = {
    code: validArrangement(arrangements[layoutKey(null, "code")], dashboardPanes("code").map((pane) => pane.id)),
    threads: validArrangement(arrangements[layoutKey(null, "threads")], dashboardPanes("threads").map((pane) => pane.id)),
  };
  const dashboardArrangement = (targetSection: "code" | "threads") => dashboardArrangements[targetSection];
  const dashboardRows = listed.filter((pane) => pane.kind === "chat" || pane.kind === "terminal").map((pane) => {
    const projectNeeds = listed.filter((candidate) => candidate.workspaceId === pane.workspaceId && attention[candidate.id]?.kind === "needs_input");
    const inDeckReason = poppedIds.has(pane.id) ? "Close its external pane to return it to Deck." : deleting.has(pane.id) ? "This item is being deleted." : undefined;
    const targets = dashboardArrangement(paneSection(pane)).order.flatMap((id, index) => {
      const target = listed.find((candidate) => candidate.id === id);
      return target && id !== pane.id ? [{ id, title: `Pane ${index + 1} · ${target.title}` }] : [];
    });
    const externalReason = inDeckReason || popoutRefusal(pane) || (!window.apexDeck?.popout ? "Pop-outs need the Deck app." : undefined);
    return { id: pane.id, title: pane.title, project: workspaces.find((workspace) => workspace.id === pane.workspaceId)?.name ?? "", kind: pane.kind as "chat" | "terminal", status: statusOf(pane), note: attention[pane.id]?.note ?? "", ready: attention[pane.id]?.kind === "done", readyCount: listed.filter((candidate) => candidate.workspaceId === pane.workspaceId && attention[candidate.id]?.kind === "done").length, needsCount: attention[pane.id]?.kind === "needs_input" ? projectNeeds.length : undefined, needsDetails: projectNeeds.map((candidate) => `${candidate.title}: ${attention[candidate.id]?.note ?? "Waiting for you"}`).join("; "), navigation: { targets, inDeckReason, externalReason } };
  });

  /** Rearrange the panes in view into one of the ready-made layouts. */
  const arrange = (mode: PaneLayoutMode) => {
    const ids = arrangement.order;
    if (ids.length < 2 || mode === arrangement.mode) return;
    // The pane in use becomes the large one.
    const main = focusedPane && ids.includes(focusedPane) ? focusedPane : ids[0];
    const focus = mode === "left" || mode === "right";
    setArrangement({ ...arrangement, mode, order: focus ? [main, ...ids.filter(id => id !== main)] : ids, zoom: focus ? arrangement.zoom : 1 });
    setMaximized(null);
  };
  const shownList = shownWorkspaces(workspaces);
  const current = shownList.find((w) => w.id === activeWorkspace) ?? null;

  const hostNameFor = (hostId: string) => { try { return backend?.machines?.connection(hostId).get().name ?? hostId; } catch { return hostId; } };
  const backendFor = (pane: Pane): Backend => {
    if (!backend) throw new Error("The backend is not ready yet.");
    const { hostId: workspaceHostId } = paneDestination(pane, workspaces);
    const hostId = (pane as Pane & { hostId?: string }).hostId ?? workspaceHostId;
    if (backend.machines) return backend.machines.get(hostId);
    if (hostId !== "local") throw new Error("This server is unavailable.");
    return backend;
  };
  const addWorkspace = async (_event?: unknown, hostId = "local") => {
    if (!backend) return;
    if (backend.demo) {
      // The preview has no folders to pick, so every workspace is new.
      const workspace = { id: newId("ws"), name: `workspace-${workspaces.length + 1}`, path: "" };
      setWorkspaces((list) => [...list, workspace]);
      setActiveWorkspace(workspace.id);
      return;
    }
    const route = backend.machines?.get(hostId) ?? backend;
    try {
      const path = await route.pickFolder();
      if (!path) return;
      const saved = await changeProject(route,{id:newId('ws'),name:folderName(path),path},'add');
      setWorkspaces(list => {
        const added = addFolders(list,[saved.path],()=>saved.id,()=>saved.name,hostId);
        queueMicrotask(()=>setActiveWorkspace(added.ids[0]));
        return added.list.map(w => w.id === added.ids[0] ? {...w,name:saved.name,hidden:false,hostProjectRevision:saved.hostProjectRevision} : w);
      });
      void chats.refresh(hostId);
    } catch (error) { toast(String(error)); }
  };

  const renameProject = async (id: string, name: string) => {
    const workspace = latest.current.workspaces.find(w => w.id === id);
    if (!workspace || !name.trim()) return;
    try {
      const saved = await changeProject(hostBackend(workspaceHost(workspace)),workspace,'rename',name);
      setWorkspaces(list => list.map(w => w.id === id ? {...w,...saved} : w));
      void chats.refresh(workspaceHost(workspace));
    } catch (error) { toast(String(error)); }
  };

  /** Take a workspace out of the app, with a few seconds to Undo. Its folder
   *  on disk is never deleted, and its terminals end. Asks first only while something in it runs. */
  const removeWorkspace = (workspace: Workspace, always = false) => {
    const own = panes.filter((p) => p.workspaceId === workspace.id && !deleting.has(p.id));
    const counts = removeCounts(
      own.filter((p) => p.kind === "terminal").map((p) => statusOf(p)),
      own.filter((p) => p.kind === "chat").map((p) => threadStatus[p.id]),
    );
    const reopen = openThreadIds(own, workspace.id);
    const remove = async () => {
      let saved: Workspace;
      try { saved = await changeProject(hostBackend(workspaceHost(workspace)),workspace,'remove'); }
      catch (error) { toast(String(error)); return; }
      for (const pane of own) if (pane.kind === "terminal") lastOutput.current.delete(pane.id);
      setPanes((list) => removeWorkspacePanes(list, workspace.id));
      setWorkspaces((list) => list.map(w => w.id === workspace.id ? {...w,...saved} : w));
      setFocusedPane((id) => (id && own.some((p) => p.id === id) ? null : id));
      setMaximized((id) => (id && own.some((p) => p.id === id) ? null : id));
      clearTimeout(removeTimer.current);
      setUndoableRemove({ id: workspace.id, name: workspace.name, reopen });
      removeTimer.current = setTimeout(() => setUndoableRemove((u) => (u?.id === workspace.id ? null : u)), UNDO_MS);
      void chats.refresh(workspaceHost(workspace));
    };
    // The sidebar's Remove project… always asks; other removals ask only while something runs.
    const asked = always ? removeProjectQuestion(workspace.name, counts) : removeQuestion(workspace.name, counts);
    if (asked) setQuestion({ ...asked, onConfirm: remove });
    else remove();
  };

  // Keep removal records after Undo expires so discovery cannot add them back.

  /** Undo a removal: the row and its threads come back. Its terminals can't. */
  const undoRemove = async () => {
    if (!undoableRemove) return;
    const { id, reopen } = undoableRemove;
    const workspace = latest.current.workspaces.find(w => w.id === id);
    if (!workspace) return;
    let saved: Workspace;
    try { saved = await changeProject(hostBackend(workspaceHost(workspace)),workspace,'add'); }
    catch (error) { toast(String(error)); return; }
    clearTimeout(removeTimer.current);
    setWorkspaces((list) => list.map(w => w.id === id ? {...w,...saved} : w));
    setPanes((list) => reopenThreads(list, reopen));
    setActiveWorkspace(id);
    setUndoableRemove(null);
  };

  /** New panes lead their section, including those made from a sample or fork. */
  const placeNewPaneFirst = (pane: Pane) => {
    const targetKey = layoutKey(null, paneSection(pane));
    setArrangements(all => {
      const existing = validArrangement(all[targetKey], all[targetKey]?.order ?? []);
      return { ...all, [targetKey]: { ...existing, order: [pane.id, ...existing.order.filter(id => id !== pane.id)] } };
    });
  };

  /** A workspace with no folder and a thread of two scripted bots, to try a room without keys. */
  const trySample = () => {
    const workspace = { id: newId("ws"), name: "Sample", path: "" };
    const pane: Pane = { id: newId("pane"), workspaceId: workspace.id, kind: "chat", title: "Sample thread", sample: true };
    setWorkspaces((list) => [...list, workspace]);
    setActiveWorkspace(workspace.id);
    setPanes((list) => [...list, pane]);
    placeNewPaneFirst(pane);
    setFocusedPane(pane.id);
    setSection("threads");
    setMaximized(null);
    setPicking(false);
    revealPane(pane.id);
  };

  const workTitleRequests=useRef(new Map<string,symbol>());
  const syncWorkMeta=async(pane:Pane,change:{title?:string;archived?:boolean})=>{
    if(pane.kind!=='chat'||(pane as Pane & {assistantTaskId?:string}).assistantTaskId)return;
    const titleRequest=change.title!==undefined?Symbol():undefined;
    if(titleRequest)workTitleRequests.current.set(pane.id,titleRequest);
    const host=(pane as Pane & {hostId?:string}).hostId??workspaceHost(workspaces.find(w=>w.id===pane.workspaceId)??{id:'',name:'',path:''});
    if(change.archived!==undefined)setPanes(list=>list.map(p=>p.id===pane.id?{...p,hostArchivePending:true}:p));
    try {
      const row=findRoom(chats.catalog,host,pane.id);
      if(row) await chats.updateMeta(row,change);
      else await hostBackend(host).call('chat_update_meta',{id:pane.id,...change});
      await chats.refresh(host);
      setPanes(list=>list.map(p=>p.id===pane.id?{...p,...(titleRequest&&workTitleRequests.current.get(pane.id)===titleRequest&&p.hostTitlePending===change.title?{hostTitlePending:undefined}:{}),...(change.archived!==undefined?{hostArchivePending:undefined}:{})}:p));
    } catch(error) {
      setPanes(list=>list.map(p=>p.id===pane.id?{...p,
        ...(titleRequest&&workTitleRequests.current.get(pane.id)===titleRequest&&p.hostTitlePending===change.title?{title:pane.title,hostTitlePending:undefined}:{}),
        ...(change.archived!==undefined?{archived:pane.archived,closed:pane.closed,hostArchivePending:undefined}:{})}:p));
      toast(`Could not save thread metadata: ${String(error)}`);
    }
  };
  const renamePane = (id: string, title: string) => {
    const pane=panes.find(p=>p.id===id);if(!pane)return;
    setPanes(list=>list.map(p=>p.id===id?{...p,title,...(p.kind==='chat'?{hostTitlePending:title}:{})}:p));
    void syncWorkMeta(pane,{title});
  };

  const [browserAddress, setBrowserAddress] = useState<{ url: string; anyPage?: boolean; hostId?: string } | null>(null);
  const [browserPin, setBrowserPin] = useState<{ hostId: string; focus: string } | null>(null);
  const addPane = (kind: Pane["kind"], title: string, agent?: string, workspaceId = activeWorkspace) => {
    if (!workspaceId) return;
    // A second terminal or preview of the same name in a workspace is numbered: "Codex 2", "Preview 2".
    const name = kind === "chat" ? title : nextTitle(title, panes.filter((p) => p.workspaceId === workspaceId && p.kind === kind).map((p) => p.title));
    const pane: Pane = { id: newId("pane"), workspaceId, kind, title: name, agent };
    if (workspaceId !== activeWorkspace) setActiveWorkspace(workspaceId);
    // A Preview stays on the deck it was added from.
    if (kind === "preview" && section === "threads") pane.deck = "threads";
    setPanes((list) => [...list, pane]);
    placeNewPaneFirst(pane);
    setFocusedPane(pane.id);
    setSection(paneSection(pane));
    setMaximized(null);
    setPicking(false);
    revealPane(pane.id);
    return pane.id;
  };

  /** A code block's Open in terminal: typed into the right sidebar terminal tool, not run. */
  const openTerminalWith = (_workspaceId: string, command: string) => {
    setRightTypeIn(command);
    setRightTypeInSeq((n) => n + 1);
    setPanel((p) => openTab({ ...p, open: true }, "terminal", Date.now()));
  };

  /** The sidebar's New thread (or terminal) in a project. */
  const newIn = (workspace: Workspace) => {
    setReviewProject(null);
    if (section === "code") {
      // A terminal needs a tool chosen, so the project's picker opens.
      setActiveWorkspace(workspace.id);
      setPicking(true);
      setMaximized(null);
      return;
    }
    addPane("chat", "Group chat", undefined, workspace.id);
  };

  /** A Preview's address changed. A typed address has no source terminal or thread. */
  const setPreviewAddress = useCallback((paneId: string, address: string, servedBy?: string) => {
    setPanes((list) => list.map((p) => {
      if (p.id !== paneId) return p;
      const next: Pane = { ...p, url: address };
      if (servedBy) next.servedBy = servedBy;
      else delete next.servedBy;
      return next;
    }));
  }, []);

  /** The terminal or thread a Preview's address came from, while it is open. */
  const sourceOf = (pane: Pane) => {
    const source = pane.servedBy ? panes.find((p) => p.id === pane.servedBy && !p.closed && (p.kind === "terminal" || p.kind === "chat")) : undefined;
    if (!source) return null;
    const kind: "terminal" | "chat" = source.kind === "chat" ? "chat" : "terminal";
    return { pane: source, title: source.title, kind, running: kind === "chat" || isRunning(runs[source.id]) };
  };

  const openInBrowser = useCallback((address: string) => {
    backend?.openTarget(address, null, false).catch(() => {});
  }, [backend]);

  /** Servers from a workspace's terminals and open threads, for a Preview's empty page. */
  const serversFor = (workspaceId: string): ServerChoice[] =>
    Object.entries(servers).flatMap(([id, address]) => {
      const source = panes.find((p) => p.id === id && p.workspaceId === workspaceId && !p.closed);
      return source ? [{ address, source: source.title, sourceId: id }] : [];
    });

  /** Where the person is. A link's machine stays in the side panel until this changes. */
  const browserFocus = `${mainView.kind}:${focusedPane ?? ""}:${activeWorkspace ?? ""}`;
  /**
   * A local server or link opens in the side panel's Browser, on the tab already showing it if
   * there is one. `auto` is a thread's bot naming a new server: any page of it counts as showing it.
   */
  const openPreview = (address: string, sourceId: string, auto = false) => {
    const source = panes.find((item) => item.id === sourceId);
    const home = workspaces.find((item) => item.id === source?.workspaceId);
    // "localhost" means the machine the thread runs on, whichever thread is in front now.
    const hostId = home ? workspaceHost(home) : undefined;
    setBrowserAddress({ url: address, anyPage: auto, hostId });
    if (hostId) setBrowserPin({ hostId, focus: browserFocus });
    setPanel((current) => openTab({ ...current, open: true }, "assistantbrowser", Date.now()));
  };

  // A link for a machine that's offline has nowhere to open. The panel says so while the person stays put.
  useEffect(() => {
    if (!browserAddress?.hostId) return;
    try { hostBackend(browserAddress.hostId); } catch { setBrowserAddress(null); }
  }, [browserAddress]); // eslint-disable-line react-hooks/exhaustive-deps

  const forkThread = async (source: Pane, title: string, upto: number | null, at: number) => {
    const id = newId("pane");
    if (!backend) throw new Error("The backend is not ready yet.");
    await backendFor(source).roomFork(source.id, id, upto);
    const sourceHost = workspaces.find((w) => w.id === source.workspaceId);
    const fork = { from: source.id, title: source.title, host: hostNameFor(sourceHost ? workspaceHost(sourceHost) : "local"), at };
    const pane: Pane = { id, workspaceId: source.workspaceId, kind: "chat", title, fork };
    setPanes((list) => [...list, pane]);
    placeNewPaneFirst(pane);
    setActiveWorkspace(source.workspaceId);
    setFocusedPane(id);
    setSection("threads");
    setMaximized(null);
    setPicking(false);
    revealPane(id);
    return title;
  };

  // A pane the person is looking at right now does not need flagging,
  // except a terminal that is blocked on a question: its dot should say so.
  const watched = useRef<(paneId: string) => boolean>(() => false);
  watched.current = (paneId) => focusedPane === paneId && !picking && onScreenPanes.includes(paneId) && visiblePanes.some((p) => p.id === paneId) && (!maximized || maximized === paneId) && document.hasFocus();
  const kindOf = useRef<(paneId: string) => Pane["kind"] | undefined>(() => undefined);
  kindOf.current = (paneId) => panes.find((p) => p.id === paneId)?.kind;

  const onSignal = useCallback((paneId: string, kind: Attention | null, note = "") => {
    if (kind && watched.current(paneId) && !(kind === "needs_input" && kindOf.current(paneId) === "terminal")) return;
    setAttention((all) => withPaneSignal(all, paneId, kind ? { kind, note, at: Date.now() } : null));
  }, []);

  // A thread's open approval cards flag it until the last one is answered,
  // whether or not it is being looked at. See approvals.ts.
  const onApprovals = useCallback((paneId: string, signal: Signal | null) => setAttention((all) => withApprovals(all, paneId, signal)), []);

  // Looking at a pane settles its flag. A terminal that is still waiting on
  // an answer keeps its flag until something is typed into it, and a thread
  // stopped on an approval card keeps its flag until the card is answered.
  const [windowFocus, setWindowFocus] = useState(0);
  useEffect(() => {
    const seen = () => setWindowFocus((n) => n + 1);
    window.addEventListener("focus", seen);
    return () => window.removeEventListener("focus", seen);
  }, []);
  useEffect(() => {
    if (!focusedPane || !watched.current(focusedPane)) return;
    setAttention((all) => seenFlags(all, focusedPane, kindOf.current(focusedPane) === "terminal"));
  }, [focusedPane, activeWorkspace, section, picking, maximized, windowFocus, attention, onScreenPanes]);

  // Flags for panes that no longer exist, or whose workspace was removed
  // from the list, are dropped, and the app's icon shows how many are left.
  // A new flag raised while the app is in the background also draws the
  // eye to the icon.
  const flagged = useRef(0);
  useEffect(() => {
    // Archived threads are put away: they don't flag the app either.
    const live = Object.keys(attention).filter((id) => listed.some((p) => p.id === id && !p.archived));
    if (live.length !== Object.keys(attention).length) {
      setAttention((all) => Object.fromEntries(Object.entries(all).filter(([id]) => listed.some((p) => p.id === id && !p.archived))));
      return;
    }
    // The icon counts what needs you or failed; Ready shows only in the title bar and rail.
    const urgent = badgeCount([...live.map((id) => attention[id]), ...currentMonitorAttention.map((entry) => entry.signal), ...Object.values(assistantTaskSignals)]);
    const grew = urgent > flagged.current;
    flagged.current = urgent;
    backend?.flagAttention(urgent, grew && !document.hasFocus()).catch(() => {});
  }, [attention, listed, currentMonitorAttention, assistantTaskSignals, backend]);

  // An approval left waiting for 2 minutes while the window is in the
  // background asks for Critical attention, once per card. Ready flags and
  // terminal flags never escalate.
  const escalated = useRef(new Set<string>());
  useEffect(() => {
    if (!backend) return;
    const threads = listed.filter((p) => p.kind === "chat" && attention[p.id]?.blocking).map((p) => openCards(p.id, approvalState));
    if (!threads.length) return;
    const check = () => {
      const due = dueEscalations(threads, escalated.current, document.hasFocus(), Date.now());
      if (!due.length) return;
      for (const card of due) escalated.current.add(escalationKey(card));
      backend.requestCriticalAttention().catch(() => {});
    };
    check();
    const timer = setInterval(check, 1000);
    return () => clearInterval(timer);
  }, [attention, approvalState, listed, backend]);

  /** Every project gets an entry, so the sidebar can tell "no blocker" from "not loaded". */
  const monitorSignalsByWorkspace = Object.fromEntries(workspaces.map((workspace) => {
    const monitorSignal = currentMonitorAttention.find((entry) => entry.workspaceId === workspace.id)?.signal ?? null;
    const taskSignal = assistantTaskSignals[workspace.id] ?? null;
    const signal = taskSignal?.kind === "needs_input" || !monitorSignal ? taskSignal ?? monitorSignal : monitorSignal;
    return [workspace.id, { blocking: !!signal?.blocking, signal }];
  }));
  const attentionItems: (AttentionItem & { monitor?: ProjectMonitor })[] = [...listed
    .filter((pane) => attention[pane.id] && !pane.archived)
    .map((pane) => ({
      paneId: pane.id,
      title: pane.title,
      workspace: workspaces.find((w) => w.id === pane.workspaceId)?.name ?? "",
      where: pane.kind === "chat" ? "Threads" : "Code",
      program: programOf(pane),
      signal: attention[pane.id],
      cards: pane.kind === "chat" ? openCards(pane.id, approvalState) : undefined,
      hostName: hostNameFor(workspaces.find(w => w.id === pane.workspaceId)?.hostId ?? "local"),
      available: (() => { try { return !backendFor(pane).host || backendFor(pane).host!.connection.get().status.kind === "connected"; } catch { return false; } })(),
    })), ...currentMonitorAttention.map((entry) => {
      const workspace = workspaces.find((item) => item.id === entry.workspaceId)!;
      return {
        paneId: `apex-monitor:${entry.workspaceId}`,
        title: entry.monitor.responsibility || workspace.name,
        workspace: workspace.name,
        where: "Threads",
        signal: entry.signal,
        hostName: hostNameFor(entry.hostId),
        available: (() => { try { return reachable(entry.hostId); } catch { return false; } })(),
        monitor: entry.monitor,
      };
    }), ...Object.entries(assistantTaskSignals).flatMap(([workspaceId, signal]) => {
      const workspace = workspaces.find((item) => item.id === workspaceId && !item.hidden);
      return workspace ? [{
        paneId: `apex-task:${workspaceId}`,
        title: signal.note,
        workspace: workspace.name,
        where: "Threads" as const,
        signal,
        hostName: hostNameFor(workspaceHost(workspace)),
        available: (() => { try { return reachable(workspaceHost(workspace)); } catch { return false; } })(),
      }] : [];
    }), ...Object.entries(assistantTaskErrors).flatMap(([workspaceId, error]) => {
      const workspace = workspaces.find((item) => item.id === workspaceId && !item.hidden);
      return workspace ? [{
        paneId: `apex-task:${workspaceId}`,
        title: `Assistant tasks unavailable: ${error}`,
        workspace: workspace.name,
        where: "Threads" as const,
        signal: { kind: "failed" as const, note: "Assistant task status unavailable", at: Date.now() },
        hostName: hostNameFor(workspaceHost(workspace)),
        available: (() => { try { return reachable(workspaceHost(workspace)); } catch { return false; } })(),
      }] : [];
    })];
  /** What each section tab shows on hover: its waiting items, most urgent first. */
  const flagFor = (where: "Code" | "Threads"): SectionFlag => {
    const mine = attentionItems.filter((item) => item.where === where);
    return {
      ...summarize(mine.map((item) => item.signal)),
      rows: [...mine].sort((a, b) => urgency(a.signal.kind) - urgency(b.signal.kind) || b.signal.at - a.signal.at).map((item) => ({
        key: item.paneId,
        title: item.title,
        note: item.signal.note || label(item.signal.kind),
        meta: `${item.workspace} · ${item.where}`,
        kind: item.signal.kind,
        at: item.signal.at,
        paneId: item.paneId,
        cards: item.cards,
        hostName: item.hostName,
        available: item.available,
      })),
    };
  };
  const sectionFlags: Record<"agents" | "code" | "threads", SectionFlag> = {
    agents: {count:0,worst:null,rows:[]},
    code: flagFor("Code"),
    threads: flagFor("Threads"),
  };

  /** Allow once / Deny from a section tab's hover list. */
  const decideApproval = async (room: string, request: string, approve: boolean) => {
    const pane = panes.find(p => p.id === room); const card = openCards(room).find(c => c.request === request);
    if (!pane || !card) throw new Error("That approval is no longer available.");
    const b = backendFor(pane);
    if ((card.hostId ?? "local") !== (b.host?.id ?? "local") || (card.action.expires_at != null && card.action.expires_at <= Date.now())) throw new Error("That approval is no longer available.");
    await b.roomDecide(room, request, approve, false);
  };

  /** Go to whatever a section tab's hover list names. */
  const openAttention = (paneId: string) => {
    if (paneId.startsWith("apex-monitor:")) { openApexAgent(paneId.slice("apex-monitor:".length), true); return; }
    if (paneId.startsWith("apex-task:")) { openApexAgent(paneId.slice("apex-task:".length), true); return; }
    const pane = viewPanes.find((p) => p.id === paneId); if (pane) focusPane(pane);
  };

  /** Take a pane off the deck. */
  const takeOff = (id: string) => {
    if (maximized === id) setMaximized(null);
    if (focusedPane === id) setFocusedPane(null);
  };

  /** End a terminal or preview pane for good. Its program, if any, stops with it. */
  const endPane = (id: string) => {
    setPanes((list) => list.filter((p) => p.id !== id));
    lastOutput.current.delete(id);
    forgetServer(id);
    runStart.current.delete(id);
    setRuns(({ [id]: _ended, ...rest }) => rest);
    setProgramTitles(({ [id]: _gone, ...rest }) => rest);
    setPreviewStatus(({ [id]: _shown, ...rest }) => rest);
    takeOff(id);
  };

  /** A terminal whose program is running on a machine that isn't connected: nothing can end it from here. */
  const cantEnd = (pane: Pane) => pane.kind === "terminal" && isRunning(runs[pane.id]) && !reachable(hostOfPane(pane).hostId);

  /** × on a pane head. It never deletes: a thread is closed and stays in the rail. */
  const closePane = (id: string) => {
    if (viewPanes.find((pane) => pane.id === id && (pane as Pane & { assistantTaskId?: string }).assistantTaskId)) {
      setTaskPaneClosed(id, true);
      takeOff(id);
      return;
    }
    const pane = panes.find((p) => p.id === id);
    if (!pane) return;
    if (pane.kind === "chat") {
      setPanes((list) => list.map((p) => (p.id === id ? { ...p, closed: true } : p)));
      // The thread reports its server again when it is opened.
      forgetServer(id);
      takeOff(id);
      return;
    }
    endOrAsk(id);
  };
  /**
   * Close a terminal or preview. `told` is what the person was last told closing it does
   * to its program, and in which run. If that no longer holds as they answer, they are
   * asked again: its machine can connect, or drop, while the question is open.
   */
  const endOrAsk = (id: string, told?: { run: TerminalRun | undefined; does: "leaves" | "ends" }) => {
    const pane = panes.find((p) => p.id === id);
    if (!pane) return;
    const run = runs[id], status = statusOf(pane);
    const held = told && told.run === run ? told.does : undefined;
    const does = cantEnd(pane) ? "leaves" : held === "leaves" || closeNeedsConfirm(pane.kind, status) ? "ends" : undefined;
    if (!does || does === held) {
      if (does === "leaves") leaveRunning(id);
      endPane(id);
      return;
    }
    const words = does === "leaves" ? unreachableCloseQuestion(pane.title) : held === "leaves" ? reconnectedCloseQuestion(pane.title) : closeQuestion(pane.title, status);
    setQuestion({ ...words, onConfirm: () => endOrAskNow.current(id, { run, does }) });
  };
  const endOrAskNow = useRef(endOrAsk);
  endOrAskNow.current = endOrAsk;

  /** Highlighted text waiting for a sub-thread's message box. It is only put there, never sent. */
  const [waitingQuotes, setWaitingQuotes] = useState<WaitingQuotes>({});
  const queueQuote = (hostId: string, roomId: string, quote: ReplyQuote) => {
    const id = crypto.randomUUID();
    setWaitingQuotes((all) => addWaitingQuote(all, hostId, roomId, id, quote));
  };
  const onIncomingQuotesTaken = useCallback((id: string) => setWaitingQuotes((all) => dropWaitingQuotes(all, id)), []);

  /** Open a thread on its own machine, whether on the deck, closed or only in the machine's list. */
  const openListedThread = (hostId: string, id: string, label = "thread") => {
    const pane = viewPanes.find((p) => p.id === id && p.kind === "chat" && hostOfPane(p).hostId === hostId);
    if (deleting.has(id)) throw new Error(`That ${label} is being deleted.`);
    if (pane) {
      if (poppedIds.has(id)) throw new Error(`Close that ${label}'s external window first.`);
      setOpenChat(null);
      focusPane(pane);
      return;
    }
    const row = findRoom(chats.catalog, hostId, id);
    if (!row || row.trashedAt || row.movedTo) throw new Error(`That ${label} is no longer available on this machine.`);
    if (row.kind === "work") {
      const place = workThreadPlace(savedWorkspaces, panes, hostId, row, () => newId("ws"), folderName);
      if (place === "clash") throw new Error("A thread with the same id from another machine is open. Close it to open this one.");
      if (place === "unlisted") throw new Error(`${chats.machineName(hostId)} hasn't listed that ${label} yet. Try again once it's connected.`);
      openWorkThread(row, row.id);
      return;
    }
    setMainView({ kind: "workspace" });
    setCreatingAssistant(false);
    setOpenChat({ hostId, room: row.id });
  };
  const openSubThread = (hostId: string, id: string) => openListedThread(hostId, id, "sub-thread");

  /** Where each sub-thread started in this window came from, until its machine lists it. */
  const startedHere = useRef<StartedHere>(new Map());
  /**
   * Create an explicit one-level sub-thread under `parent`. The thread menu passes no `request` and is told by toast.
   * A message's action passes one, and gets a rejection to show itself.
   */
  const createSubThread = async (parent: Pane, request?: SubThreadRequest) => {
    const { hostId } = hostOfPane(parent);
    const refuse = (reason: string) => {
      if (request) throw new Error(reason);
      toast(reason);
    };
    if (cleanParentId(parent.id, parent.parentId)) return refuse("Sub-threads are limited to one level deep (1-level max).");
    if (request?.into) {
      openSubThread(hostId, request.into);
      const folds = readSubThreadFolds();
      if (folds.delete(subThreadKey(hostId, parent.id))) writeSubThreadFolds(folds);
      if (request.quote) queueQuote(hostId, request.into, request.quote);
      return;
    }
    if (offlineHost(hostId)) return refuse("Connect to this machine first.");
    const backend = backendFor(parent);
    if (backend.supports?.(SUB_THREADS_CAPABILITY) !== true) return refuse("This machine doesn't support sub-threads yet.");
    const id = crypto.randomUUID();
    const anchor = backend.supports?.(SUB_THREADS_ANCHOR_CAPABILITY) === true ? request?.anchor : undefined;
    try {
      await backend.call("sub_thread_create", { parentId: parent.id, id, ...(anchor ? { fromSeq: anchor.fromSeq, fromOriginSeq: anchor.fromOriginSeq } : {}) });
      noteStartedHere(startedHere.current, hostId, id, anchor);
      // Expand parent fold so the new child is visible immediately.
      const folds = readSubThreadFolds();
      const fKey = subThreadKey(hostId, parent.id);
      if (folds.delete(fKey)) writeSubThreadFolds(folds);
      const child: Pane = {
        id,
        workspaceId: parent.workspaceId,
        kind: "chat",
        title: "New sub-thread",
        parentId: parent.id,
        activeAt: Date.now(),
      };
      setPanes((list) => (list.some((p) => p.id === id) ? list : [...list, child]));
      if (request?.quote) queueQuote(hostId, id, request.quote);
      focusPane(child);
      void chats.refresh(hostId).catch(() => {});
    } catch (error) {
      if (request) throw error;
      toast(`Could not create sub-thread: ${String(error)}`);
    }
  };

  /** The sub-threads of a deck thread, and its parent: what its machine lists, overlaid with what's saved here. */
  const threadRows = (hostId: string): SubThreadRow[] => {
    const rows = new Map<string, SubThreadRow>(
      (chats.catalog.hosts[hostId]?.rooms ?? []).map((row) => [row.id, row]),
    );
    for (const pane of viewPanes) {
      if (pane.kind !== "chat" || (pane as Pane & { assistantTaskId?: string }).assistantTaskId || hostOfPane(pane).hostId !== hostId) continue;
      const row = rows.get(pane.id);
      rows.set(pane.id, { ...row, id: pane.id, hostId, title: pane.title, parentId: pane.parentId ?? row?.parentId, archived: pane.archived, activeAt: pane.activeAt ?? row?.updatedAt, ...startedAtPlace(row, startedHere.current, hostId, pane.id) });
    }
    return [...rows.values()].filter((row) => !deleting.has(row.id));
  };

  /** Delete a thread once the undo time runs out. Quitting before then keeps it. */
  const deleteThread = (pane: Pane) => {
    void (async () => {
      const backend = backendFor(pane);
      let preview: SubThreadDeletePreview | null = null;
      if (pane.kind === "chat" && backend.supports?.(SUB_THREADS_CAPABILITY) === true) {
        try {
          preview = await backend.call<SubThreadDeletePreview>("room_delete_preview", { id: pane.id });
        } catch (error) {
          setStorageError(`Could not check sub-threads for ${pane.title}: ${String(error)}`);
          return;
        }
      }
      const childCount = preview?.count ?? 0;
      const memberIds = preview?.memberIds ?? [];
      const token = preview?.token;
      const title = formatDeleteFamilyTitle(pane.title, childCount);
      const body = childCount > 0
        ? `Its messages, ${childCount} sub-thread${childCount === 1 ? "" : "s"}, pins and temp files are removed. This can't be undone after a few seconds.`
        : "Its messages, pins and temp files are removed. This can't be undone after a few seconds.";
      setQuestion({
        title,
        body,
        action: childCount > 0 ? "Delete family" : "Delete thread",
        onConfirm: () => {
          setDeleting((set) => {
            const next = new Set(set);
            next.add(pane.id);
            for (const cid of memberIds) next.add(cid);
            return next;
          });
          takeOff(pane.id);
          for (const cid of memberIds) takeOff(cid);
          setUndoable({ id: pane.id, title: pane.title, memberIds });
          deleteTimers.current.set(pane.id, setTimeout(async () => {
            deleteTimers.current.delete(pane.id);
            try {
              await backend.roomDelete(pane.id, token);
              const removed = new Set([pane.id, ...memberIds]);
              setPanes((list) => list.filter((p) => !removed.has(p.id)));
            } catch (error) {
              setStorageError(`Could not delete ${pane.title}: ${String(error)}`);
            }
            setDeleting((set) => {
              const next = new Set(set);
              next.delete(pane.id);
              for (const cid of memberIds) next.delete(cid);
              return next;
            });
            setUndoable((u) => (u?.id === pane.id ? null : u));
          }, UNDO_MS));
        },
      });
    })();
  };

  /** Delete a task's worker chat. The task and its result stay in Tasks; the host marks the chat deleted so it can't come back. */
  const deleteTaskThread = (pane: Pane) => {
    setQuestion({
      title: `Delete ${pane.title}?`,
      body: "The worker's chat is removed from every device and won't come back. The task and its result stay in Tasks. This can't be undone.",
      action: "Delete chat",
      onConfirm: () => {
        setDeleting((set) => new Set(set).add(pane.id));
        takeOff(pane.id);
        void (async () => {
          try {
            await backendFor(pane).roomDelete(pane.id);
            setTaskPaneClosed(pane.id, false);
            setTaskPaneTitle(pane.id, "");
            setAssistantRegistry((state) => ({ owners: Object.fromEntries(Object.entries(state.owners).map(([key, entry]) => {
              const { [pane.id]: _gone, ...rest } = entry.panes;
              return [key, { ...entry, panes: rest, tombstonedChildIds: [...new Set([...entry.tombstonedChildIds, pane.id])] }];
            })) }));
            toast(`Deleted ${pane.title}. Its task is still in Tasks.`);
          } catch (error) {
            setStorageError(`Could not delete ${pane.title}: ${String(error)}`);
          }
          setDeleting((set) => { const next = new Set(set); next.delete(pane.id); return next; });
        })();
      },
    });
  };

  const undoDelete = () => {
    if (!undoable) return;
    clearTimeout(deleteTimers.current.get(undoable.id));
    deleteTimers.current.delete(undoable.id);
    const restoreIds = [undoable.id, ...(undoable.memberIds ?? [])];
    setDeleting((set) => {
      const next = new Set(set);
      for (const id of restoreIds) next.delete(id);
      return next;
    });
    setUndoable(null);
  };

  /** Show a workspace's folder in Finder. */
  const revealWorkspace = (workspace: Workspace) => {
    try {
      const destination = backendFor({ workspaceId: workspace.id } as Pane);
      void destination.openTarget(workspace.path, null, true).catch(error => setStorageError(`Could not show ${workspace.name}: ${String(error)}`));
    } catch (error) { setStorageError(String(error)); }
  };

  /** Agents found on a pane's machine; a server's never borrow the Mac's. */
  const agentsOn = (hostId: string): AgentInfo[] => {
    if (hostId === "local" || !backend?.machines) return agents;
    try { return backend.machines.connection(hostId).get().agents; } catch { return []; }
  };
  /** Put text on the clipboard and say what happened; never claims a copy that didn't happen. */
  const copyOut = (text: string, kind: CopyKind) => {
    void copyText(text).then((ok) => toast(ok ? `Copied ${COPIED[kind]}.` : "Couldn't reach the clipboard, so nothing was copied."));
  };
  const onThreadCopy = useCallback((text: string, kind: "markdown" | "reply") => {
    if (!text) { toast("There's nothing to copy yet."); return; }
    copyOut(text, kind);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const copyFromThread = (pane: Pane, kind: CopyKind) => {
    const { workspace, hostId } = hostOfPane(pane);
    if (kind === "path") copyOut(folderCopyText(chatFolder(pane, workspace), hostId === "local" ? undefined : hostList.find((h) => h.id === hostId)?.ssh), "path");
    else if (kind === "id") copyOut(pane.id, "id");
    else {
      // The thread builds its own text, open or closed; it stays where it is.
      const id = `${++menuSeq.current}`;
      setThreadRequests((all) => ({ ...all, [pane.id]: { id, action: kind === "markdown" ? "copy_markdown" : "copy_reply" } }));
    }
  };
  /** Archive threads, take them off the deck, and offer Undo. */
  const archive = (list: Pane[], words: string) => {
    const ids = list.map((p) => p.id);
    if (ids.length === 0) return;
    setPanes((all) => archiveThreads(all, ids));
    for(const pane of list)void syncWorkMeta(pane,{archived:true});
    for (const id of ids) { forgetServer(id); takeOff(id); }
    toast(words, () => {setPanes((all) => unarchiveThreads(all, ids));for(const pane of list)void syncWorkMeta(pane,{archived:false});});
  };
  const restoreArchived = (pane: Pane) => {
    void syncWorkMeta(pane,{archived:false});
    setPanes((all) => unarchiveThreads(all, [pane.id]));
    focusPane({ ...pane, archived: undefined, closed: true });
  };

  /** Run what was chosen in a pane's ⋯ menu. */
  /** A popped thread's agents, saved Agents and settings, from this window: the pop-out
   *  runs discovery nowhere, so the machine's found agents travel with the bundle. */
  const chatConfigOf = (workspace: { name: string } | null | undefined, hostId: string, roomId?: string): ChatBundle => ({
    agents: agentsOn(hostId),
    workingPhrases: roomId ? findRoom(chats.catalog, hostId, roomId)?.workingPhrases : undefined,
    profiles,
    disabledProviders,
    workspaceName: workspace?.name ?? "",
    newThread: settings.newThread,
    newBotAccess: settings.newBotAccess,
    confirmSteer: settings.confirmSteer,
    chipParts: settings.botChips,
    landingTexture: effectiveLandingTexture(settings.landingTexture ?? DEFAULT_LANDING_TEXTURE, appearance),
    thinkingIndicator: settings.thinkingIndicator,
    codeRunButtons: settings.codeRunButtons,
    replyNames: settings.replyNames,
    voice: settings.voice,
  });

  /** A preview's source without the pane itself, for snapshots and updates. */
  const previewSourceOf = (pane: Pane) => {
    const source = sourceOf(pane);
    return source ? { title: source.title, kind: source.kind, running: source.running } : null;
  };

  /** Open a pane in its own window. The leaf leaves the layout (remembered for return) but stays mounted and hidden, so its session keeps running. */
  const popOutPane = (paneId: string, bounds?: { x: number; y: number; width: number; height: number }) => {
    const bridge = window.apexDeck?.popout;
    if (!bridge) {
      toast("Pop-outs need the Deck app.");
      return;
    }
    if (outside.current.has(paneId)) return;
    const pane = listed.find((p) => p.id === paneId);
    if (!pane || (pane.kind !== "terminal" && pane.kind !== "chat" && pane.kind !== "preview")) return;
    // The menu hides this door from task threads; drag-out reaches here too, so the refusal lives here.
    const refusal = popoutRefusal(pane);
    if (refusal) {
      toast(refusal);
      return;
    }
    const queueRefusal = ownerRefusal("pop out", pane.title, { outside: outside.current.has(paneId), moving: moving.current.has(paneId) })
      ?? leaveRefusal(sendApis.get(paneId), pane.title, "pop it out");
    if (queueRefusal) { toast(queueRefusal); return; }
    const { workspace, hostId } = hostOfPane(pane);
    const run = runs[paneId];
    const snapshot: PopoutSnapshot = {
      kind: "pane", id: pane.id, title: pane.title, appearance: appearanceSettings ?? appearance,
      ...(pane.kind === "terminal" && run && run.state === "running" ? { ptyId: ptyIdFor(pane.id, run.generation) } : {}),
      workspaceId: pane.workspaceId, hostId,
      ...(pane.agent ? { agent: pane.agent } : {}),
      cwd: chatFolder(pane, workspace),
      ...(pane.kind === "chat" ? { chatConfig: chatConfigOf(workspace, hostId, pane.id) } : {}),
      ...(pane.kind === "preview" ? {
        url: pane.url,
        preview: {
          servers: serversFor(pane.workspaceId),
          source: previewSourceOf(pane),
          ...((pane as Pane & { servedBy?: string }).servedBy ? { servedBy: (pane as Pane & { servedBy?: string }).servedBy } : {}),
          openExternally: settings.preview.openExternally,
        },
      } : {}),
    };
    const sourceKey = layoutKey(null, paneSection(pane));
    const source = dashboardArrangement(paneSection(pane));
    // Keep external neighbours in the return snapshot too, so windows can
    // return in either order without trading their original places.
    const before = withPoppedOut({ [sourceKey]: source }, poppedOut)[sourceKey].order;
    const spot: PaneSpot = { workspaceId: pane.workspaceId, index: Math.max(0, before.indexOf(paneId)), before: [...before] };
    setOutside(paneId, true);
    return bridge.open(snapshot, bounds).then(({ token }) => {
      setArrangements((all) => {
        const current = all[sourceKey] ?? source;
        return { ...all, [sourceKey]: { ...current, order: current.order.filter(id => id !== paneId) } };
      });
      setPoppedOut((list) => (list.some((p) => p.id === paneId) ? list : [...list, { token, id: paneId, layoutKey: sourceKey, spot }]));
    }, (error: unknown) => {
      setOutside(paneId, false);
      toast(error instanceof Error ? error.message : String(error));
    });
  };

  /** Open a side-panel tab in its own window. The tab leaves the strip (remembered for return). */
  const popOutTab = (tabId: string, bounds?: { x: number; y: number; width: number; height: number }) => {
    const bridge = window.apexDeck?.popout;
    if (!bridge) {
      toast("Pop-outs need the Deck app.");
      return;
    }
    if (poppedTabs.some((p) => p.id === tabId)) return;
    const takeout = takeTabOut(panel, tabId);
    if (!takeout) return;
    const tab = takeout.tab;
    const selected = followedTabPane(tab.kind, listed, focusedPane, detailsTarget);
    const workspace = workspaces.find((w) => w.id === (tab.kind === "artifacts" ? selected?.workspaceId : activeWorkspace)) ?? shownWorkspaces(workspaces)[0] ?? null;
    const hostId = tab.kind === "artifacts" ? designOrigin(selected, workspace).host : workspace ? workspaceHost(workspace) : "local";
    const snapshot: PopoutSnapshot = {
      kind: "tab", id: tab.id, title: tabTitle(tab), tabKind: tab.kind, appearance: appearanceSettings ?? appearance,
      ...(tab.url !== undefined ? { url: tab.url } : {}),
      ...(tab.designPath !== undefined ? { designPath: tab.designPath } : {}),
      ...(tab.designCwd !== undefined ? { designCwd: tab.designCwd } : {}),
      ...(tab.designHost !== undefined ? { designHost: tab.designHost } : {}),
      workspaceId: workspace?.id, hostId,
      cwd: chatFolder(selected, workspace),
      workspaceName: workspace?.name ?? "",
      chatConfig: chatConfigOf(workspace, hostId, selected?.id),
      ...(selected?.kind === "chat" ? { activeChatId: selected.id } : { activeChatId: null }),
      ...(tab.kind === "dashboard" ? { dashboardRows } : {}),
      ...(tab.kind === "tasks" ? { workspaceTaskRows: globalTaskFeed.current.rows, workspaceTaskProblems: globalTaskFeed.current.problems, taskPersonalSources: globalTaskFeed.current.personalSources, taskDelegationTargets: globalTaskFeed.current.delegationTargets } : {}),
    };
    return bridge.open(snapshot, bounds).then(({ token }) => {
      setPanel(takeout.panel);
      setPoppedTabs((list) => (list.some((p) => p.id === tabId) ? list : [...list, { token, id: tabId, tab, spot: takeout.spot }]));
    }, (error: unknown) => {
      toast(error instanceof Error ? error.message : String(error));
    });
  };

  useRestorePopouts(Boolean(backend), externalPopouts, {
    panes: listed.filter(pane => !pane.closed && !pane.archived && !deleting.has(pane.id) && !popoutRefusal(pane)).map(pane => pane.id),
    tabs: panel.tabs.map(tab => tab.id),
  }, popOutPane, popOutTab, error => toast(`Could not restore external windows: ${String(error)}`));

  /** The newest pop-outs and pane edits, for window events that arrive between renders. */
  const popoutLive = useRef({ poppedOut, poppedTabs, closePane, renamePane, forkThread, onThreadSeen, upsertAgents, mounts, hostBackend: (id:string) => hostBackend(id), focusPane: (_pane: Pane) => {}, openTaskProject: (_project:ProjectRef) => {}, keepTaskThread: (_project:ProjectRef,_id:string) => {}, openTaskThread: (_project:ProjectRef,_id:string) => {}, createTaskWorker: (_project:ProjectRef,_profile:ParticipantConfig,_assistant:AssistantRef):Promise<string> => Promise.reject(new Error('Task owner is unavailable.')), openDashboard: (_id: string, _destination?: DashboardDestination) => {} });
  popoutLive.current = { ...popoutLive.current, poppedOut, poppedTabs, closePane, renamePane, forkThread, onThreadSeen, upsertAgents, mounts, hostBackend: (id:string) => hostBackend(id) };
  /** The last patch pushed to each pop-out, so unchanged renders send nothing. */
  const lastSent = useRef(new Map<string, string>());

  useEffect(() => {
    const bridge = window.apexDeck?.popout;
    if (!bridge) return;
    const detachedDesigns = new Map<string, () => void>();
    const offClosed = bridge.onClosed((token) => {
      detachedDesigns.get(token)?.(); detachedDesigns.delete(token);
      lastSent.current.delete(token);
      const paneRec = popoutLive.current.poppedOut.find((p) => p.token === token);
      if (paneRec) {
        setOutside(paneRec.id, false);
        // A pane closed from its pop-out stays closed, and one archived here stays
        // archived; anything else goes back where it was.
        const pane = latest.current.panes.find((p) => p.id === paneRec.id);
        setPoppedOut((list) => list.filter((p) => p.token !== token));
        if (pane && !pane.closed && !pane.archived) {
          setArrangements((all) => {
            const current = all[paneRec.layoutKey] ?? validArrangement(null, []);
            return { ...all, [paneRec.layoutKey]: { ...current, order: restoreOrder(current.order, paneRec.id, paneRec.spot) } };
          });
        }
        return;
      }
      const tabRec = popoutLive.current.poppedTabs.find((p) => p.token === token);
      if (!tabRec) return;
      setPoppedTabs((list) => list.filter((p) => p.token !== token));
      // A tab recreated while popped out stays; otherwise the popped one goes back to its slot.
      setPanel((current) => restoreTab(current, tabRec.tab, tabRec.spot));
    });
    const offAction = bridge.onAction((token, action: PopoutAction) => {
      // A detached list has no tab of its own to update: the design opens in the sidebar.
      if (action.type === "open-design") { openDesign(action.path, { cwd: action.cwd, host: action.host }); return; }
      const live = popoutLive.current;
      const paneRec = live.poppedOut.find((p) => p.token === token);
      const tabRec = paneRec ? undefined : live.poppedTabs.find((p) => p.token === token);
      const rec = paneRec ?? tabRec;
      if (!rec) return;
      if (action.type === "design-context") {
        if (tabRec?.tab.kind !== "design") return;
        detachedDesigns.get(token)?.();
        detachedDesigns.delete(token);
        const design = action.design;
        const tab = tabRec.tab;
        if (design && design.designPath === tab.designPath &&
            (!tab.designHost || !tab.designCwd || (design.host === tab.designHost && design.cwd === tab.designCwd))) {
          detachedDesigns.set(token, publishDesignContext(design));
        }
        return;
      }
      if (action.type === "mount-worktree" || action.type === "cancel-mount") {
        const pane = latest.current.panes.find(p => p.id === action.id && p.kind === "chat");
        const workspace = latest.current.workspaces.find(w => w.id === pane?.workspaceId);
        if (!pane || !workspace || (paneRec && paneRec.id !== pane.id)) return;
        if (action.type === "cancel-mount") live.mounts.cancel(pane.id);
        else { try { live.mounts.request(pane, action.path, live.hostBackend(workspaceHost(workspace))); } catch { /* connection view supplies the error */ } }
      } else if (action.type === "restart-terminal" || action.type === "start-pane") {
        setStartRequests((all) => ({ ...all, [(action.type === "restart-terminal" ? rec.id : action.id)]: (all[action.type === "restart-terminal" ? rec.id : action.id] ?? 0) + 1 }));
      } else if (action.type === "dashboard-open") {
        if (tabRec?.tab.kind === "dashboard") live.openDashboard(action.id, action.destination);
      } else if (action.type === "task-open-project" || action.type === "task-open-thread" || action.type === "task-keep-thread" || action.type === "task-create-worker") {
        if (tabRec?.tab.kind !== 'tasks') return;
        if (action.type === 'task-open-project') live.openTaskProject(action.project);
        else if (action.type === 'task-open-thread') live.openTaskThread(action.project, action.id);
        else if (action.type === 'task-keep-thread') live.keepTaskThread(action.project, action.id);
        else void live.createTaskWorker(action.project, action.profile, action.assistant).then(
          threadId => bridge.update(token, {taskWorkerResult:{requestId:action.requestId,title:threadId}}),
          error => bridge.update(token, {taskWorkerResult:{requestId:action.requestId,error:error instanceof Error?error.message:String(error)}}),
        ).catch(() => {});
      } else if (action.type === "show-pane") {
        const pane = latest.current.panes.find((p) => p.id === action.id);
        if (pane) live.focusPane(pane);
      } else if (action.type === "close-pane") {
        if (!paneRec) return;
        setOutside(paneRec.id, false);
        live.closePane(paneRec.id);
        setPoppedOut((list) => list.filter((p) => p.token !== token));
        void bridge.close(token).catch(() => {});
      } else if (action.type === "rename") {
        if (paneRec) live.renamePane(paneRec.id, action.title);
      } else if (action.type === "preview-address") {
        if (paneRec) setPreviewAddress(paneRec.id, action.address, action.servedBy);
      } else if (action.type === "open-externally") {
        setSettings((s) => ({ ...s, preview: { ...s.preview, openExternally: action.hosts } }));
      } else if (action.type === "profiles-upsert") {
        live.upsertAgents(action.profiles);
      } else if (action.type === "fork") {
        if (!paneRec) return;
        const reply = (forkResult: PopoutUpdate["forkResult"]) => void bridge.update(token, { forkResult }).catch(() => {});
        const pane = latest.current.panes.find((p) => p.id === paneRec.id);
        if (!pane) reply({ requestId: action.requestId, error: "That thread is no longer open in Deck." });
        else live.forkThread(pane, action.title, action.upto, action.at).then(
          (title) => reply({ requestId: action.requestId, title }),
          (error: unknown) => reply({ requestId: action.requestId, error: error instanceof Error ? error.message : String(error) }),
        );
      } else if (action.type === "confirm-steer") {
        setSettings((s) => ({ ...s, confirmSteer: action.confirm }));
      } else if (action.type === "voice-settings") {
        setSettings((s) => ({ ...s, voice: action.voice }));
      } else if (action.type === "seen") {
        if (paneRec) live.onThreadSeen(paneRec.id, action.seq);
      } else if (action.type === "tab-url") {
        setPanel((current) => ({ ...current, tabs: current.tabs.map((item) => (item.id === rec.id ? { ...item, url: action.url } : item)) }));
        // The tab left the strip while popped out: keep its saved copy current too, or the return loses the navigation.
        setPoppedTabs((list) => retargetPoppedTab(list, token, action.url));
      }
    });
    return () => {
      for (const clear of detachedDesigns.values()) clear();
      offClosed();
      offAction();
    };
  }, []);

  /** Live assistant monitors with their workspace, host and conversation: the tasks owner travels as one bundle. */
  const assistantMonitors = Object.values(monitorAttention).flatMap((entry) => {
    const workspace = workspaces.find((item) => item.id === entry.workspaceId && !item.hidden);
    const monitor = entry.monitor;
    return workspace && workspaceHost(workspace) === entry.hostId && monitor.workspaceId === workspace.id && monitor.hostId === entry.hostId && monitor.cwd === workspace.path ? [monitor] : [];
  });

  // Keep pop-outs current: titles, runs, rows, addresses and the followed selection.
  useEffect(() => {
    const bridge = window.apexDeck?.popout;
    if (!bridge || (poppedOut.length === 0 && poppedTabs.length === 0)) return;
    const push = (token: string, patch: PopoutUpdate) => {
      const json = JSON.stringify(patch);
      if (lastSent.current.get(token) === json) return;
      lastSent.current.set(token, json);
      void bridge.update(token, patch).catch(() => {});
    };
    for (const rec of poppedOut) {
      const pane = panes.find((p) => p.id === rec.id);
      if (!pane) continue;
      const run = runs[rec.id];
      const { workspace, hostId } = hostOfPane(pane);
      push(rec.token, {
        title: pane.title,
        cwd: chatFolder(pane, workspace),
        appearance: appearanceSettings ?? appearance,
        workspaceId: pane.workspaceId,
        ...(run && run.state === "running" ? { ptyId: ptyIdFor(pane.id, run.generation) } : {}),
        ...(pane.kind === "preview" ? { previewSource: previewSourceOf(pane) } : {}),
        // A popped thread's agents, saved Agents and settings follow this window's.
        ...(pane.kind === "chat" ? { chatConfig: chatConfigOf(workspace, hostId, pane.id) } : {}),
      });
    }
    for (const rec of poppedTabs) {
      const tab = panel.tabs.find((t) => t.id === rec.id) ?? rec.tab;
      const selected = followedTabPane(tab.kind, listed, focusedPane, detailsTarget);
      const followWorkspace = workspaces.find((w) => w.id === (selected?.workspaceId ?? activeWorkspace)) ?? null;
      const patch: PopoutUpdate = { title: tabTitle(tab), appearance: appearanceSettings ?? appearance };
      if (tab.kind === "browser" && tab.url !== undefined) patch.url = tab.url;
      if (tab.kind === "dashboard") patch.dashboardRows = dashboardRows;
      if (followWorkspace) {
        patch.workspaceId = followWorkspace.id;
        patch.cwd = chatFolder(selected, followWorkspace);
        patch.hostId = tab.kind === "artifacts" ? designOrigin(selected, followWorkspace).host : workspaceHost(followWorkspace);
        patch.workspaceName = followWorkspace.name;
        // The tasks owner travels as one bundle: workspace and conversation from the same push, never mixed.
        if (tab.kind === "tasks") patch.conversationId = assistantMonitors.find((m) => m.workspaceId === followWorkspace.id)?.conversationId ?? "";
        // Details shows a thread and Tasks lists saved Agents: both follow the live bundle.
        if (tab.kind === "details" || tab.kind === "tasks" || tab.kind === "artifacts") patch.chatConfig = chatConfigOf(followWorkspace, patch.hostId, selected?.id);
      }
      patch.activeChatId = selected?.kind === "chat" ? selected.id : null;
      patch.pendingMount = selected ? mounts.pending[selected.id]?.path ?? null : null;
      patch.busyTurn = Boolean(selected && threadStatus[selected.id]?.busy);
      push(rec.token, patch);
    }
  }, [poppedOut, poppedTabs, chats.catalog, panes, runs, panel, listed, focusedPane, detailsTarget, workspaces, activeWorkspace, dashboardRows, assistantMonitors, profiles, disabledProviders, settings, agents, appearance, mounts.pending, threadStatus]); // eslint-disable-line react-hooks/exhaustive-deps

  // A thread closed, archived or deleted here, or its project removed, takes its
  // pop-out with it. The record drops first, so the window's close restores nothing.
  useEffect(() => {
    const bridge = window.apexDeck?.popout;
    if (!bridge || poppedOut.length === 0) return;
    const orphans = orphanedPopouts(poppedOut, panes, listed);
    if (orphans.length === 0) return;
    const tokens = new Set(orphans.map((o) => o.token));
    for (const orphan of orphans) setOutside(orphan.id, false);
    setPoppedOut((list) => list.filter((p) => !tokens.has(p.token)));
    for (const orphan of orphans) {
      lastSent.current.delete(orphan.token);
      void bridge.close(orphan.token).catch(() => {});
    }
  }, [poppedOut, panes, listed]);

  const runPaneMenu = (pane: Pane, action: PaneMenuAction, from: "rail" | "head" = "head") => {
    const bump = (all: Record<string, number>) => ({ ...all, [pane.id]: (all[pane.id] ?? 0) + 1 });
    if ((pane as Pane & { assistantTaskId?: string }).assistantTaskId) {
      // Host-owned task panes: only this Mac's view of them changes; the task and its result stay.
      if (action === "rename") { if (from === "rail") setRailRename(bump); else setRenameRequests(bump); }
      else if (action === "close") closePane(pane.id);
      else if (action === "open") focusPane(pane);
      else if (action === "delete") deleteTaskThread(pane);
      return;
    }
    if (action === "rename") {
      if (from === "rail") {
        // The row to rename is under its project unless it is pinned: make sure it's showing.
        if (!pane.pinned) setWorkspaces((list) => setCollapsed(list, pane.workspaceId, false));
        setRailRename(bump);
      } else setRenameRequests(bump);
    } else if (action === "pin") setPanes((list) => list.map((p) => (p.id === pane.id ? { ...p, pinned: p.pinned ? undefined : true } : p)));
    else if (action === "mark_unread") setPanes((list) => setUnread(list, pane.id, !pane.unread));
    else if (action === "start") setStartRequests(bump);
    else if (action === "popout") popOutPane(pane.id);
    else if (action === "copy_path") {
      const path = chatFolder(pane, workspaces.find((w) => w.id === pane.workspaceId));
      if (path) copyOut(path, "path");
    } else if (action === "copy_address") {
      if (pane.url) void copyText(pane.url).then((ok) => toast(ok ? "Copied the address." : "Couldn't reach the clipboard, so nothing was copied."));
    } else if (action === "close") closePane(pane.id);
    else if (action === "new_sub_thread") void createSubThread(pane);
    else if (action === "fork" || action === "export" || action === "share_pdf") {
      if (pane.closed) focusPane(pane);
      const id = `${++menuSeq.current}`;
      setThreadRequests((all) => ({ ...all, [pane.id]: { id, action } }));
    } else if (action === "archive") archive([pane], `Archived ${pane.title}.`);
    else if (action === "delete") deleteThread(pane);
  };

  /** What a deck thread's messages need to start, or add to, a sub-thread. */
  const subThreadPaneProps = (pane: Pane, route: Backend) => {
    const { hostId } = hostOfPane(pane);
    const offered = !(pane as Pane & { assistantTaskId?: string }).assistantTaskId && !offlineHost(hostId) && route.supports?.(SUB_THREADS_CAPABILITY) === true;
    // The links stay while the machine is away: its threads are still listed here.
    const rows = (pane as Pane & { assistantTaskId?: string }).assistantTaskId ? [] : threadRows(hostId);
    return {
      onSubThread: offered ? (request: SubThreadRequest) => createSubThread(pane, request) : undefined,
      subThreadAnchors: route.supports?.(SUB_THREADS_ANCHOR_CAPABILITY) === true,
      subThreadBlocked: cleanParentId(pane.id, pane.parentId) ? ONE_LEVEL_MAX : undefined,
      subThreads: subThreadTargets(rows, hostId, pane.id),
      parentThread: parentThread(rows, hostId, pane.id, pane.parentId),
      incomingQuotes: waitingQuotes[subThreadKey(hostId, pane.id)]?.[0],
      onIncomingQuotesTaken,
    };
  };

  const threadTrashEntries = (pane: Pane, unavailable?: string): MenuEntry[] => {
    const {hostId} = hostOfPane(pane);
    if (pane.kind !== "chat" || chats.backendOf(hostId)?.supports?.("room_trash_v1") !== true) return [];
    const reason = unavailable ?? (offlineHost(hostId) ? "Reconnect to move this thread to Trash." : undefined);
    return [{
      key: "trash", label: "Move to Trash", separated: true, disabled: !!reason, reason,
      onSelect: () => {
        const row = findRoom(chats.catalog, hostId, pane.id);
        if (!row) { toast("This machine hasn't listed the thread yet. Reconnect and try again."); return; }
        void chats.setTrashed(row, true).then(() => toast(`Moved ${pane.title} to Trash. Restore it from Trash in the sidebar.`)).catch(error => toast(String(error)));
      },
    }];
  };

  /** A pane's ⋯ menu, on its head or its sidebar row. */
  const paneMenuEntries = (pane: Pane, from: "rail" | "head"): MenuEntry[] => {
    const taskId = (pane as Pane & { assistantTaskId?: string }).assistantTaskId;
    if (taskId) {
      const key = `${pane.workspaceId}\u0000${taskId}`;
      const blocked = (key in taskChatBlocks ? taskChatBlocks[key] : taskChatRemovalBlock(undefined)) ?? undefined;
      return [
        pane.closed
          ? { key: "open", label: "Reopen", onSelect: () => runPaneMenu(pane, "open", from) }
          : { key: "close", label: "Close", onSelect: () => runPaneMenu(pane, "close", from) },
        { key: "rename", label: "Rename", onSelect: () => runPaneMenu(pane, "rename", from) },
        { key: "delete", label: "Delete", danger: true, separated: true, disabled: !!blocked, reason: blocked,
          onSelect: () => runPaneMenu(pane, "delete", from) },
        ...threadTrashEntries(pane, blocked),
      ];
    }
    const { workspace, hostId } = hostOfPane(pane);
    const found = agentsOn(hostId);
    const isChild = Boolean(cleanParentId(pane.id, pane.parentId));
    const subThreadDisabledReason = offlineHost(hostId)
      ? "Connect to this machine first."
      : backendFor(pane).supports?.(SUB_THREADS_CAPABILITY) === false
        ? "This machine doesn't support sub-threads yet."
        : undefined;
    const items = paneMenuItems(pane.kind, { running: isRunning(runs[pane.id]), installed: toolInstalled(pane.agent, found), tool: toolName(pane.agent, found), folder: workspace?.path ?? "" }, { address: pane.url ?? "" }, { pinned: pane.pinned, unread: pane.unread, mac: isMac, isSubThread: isChild, subThreadDisabledReason });
    const ssh = hostId === "local" ? undefined : hostList.find((h) => h.id === hostId)?.ssh;
    const entries: MenuEntry[] = items.map((item) => ({
      key: item.action, label: item.label, disabled: item.disabled, reason: item.reason, danger: item.danger, separated: item.separated, keys: item.keys ?? item.hint,
      submenu: item.action === "project" ? projectEntries(pane)
        : item.submenu ? copyMenuItems({ hasReply: !!threadStatus[pane.id]?.hasReply, path: folderCopyText(chatFolder(pane, workspace), ssh), id: pane.id })
          .map((c) => ({ key: c.kind, label: c.label, side: c.side, disabled: c.disabled, reason: c.reason, onSelect: () => copyFromThread(pane, c.kind) })) : undefined,
      onSelect: item.submenu ? undefined : () => runPaneMenu(pane, item.action, from),
    }));
    entries.push(...threadTrashEntries(pane));
    return entries;
  };

  /** Whether a thread has started; one that hasn't reported yet counts by its saved activity. */
  const startedOf = (pane: Pane) => threadStatus[pane.id]?.started ?? Boolean(pane.activeAt);
  /** A host's backend by id: the Mac's own, or a saved server's. */
  function hostBackend(hostId: string): Backend {
    if (!backend) throw new Error("The backend is not ready yet.");
    if (hostId === "local") return backend;
    if (!backend.machines) throw new Error("This server is unavailable.");
    return backend.machines.get(hostId);
  };
  const monitorVersion = (key: string, signature: string, hostId: string) => {
    let route: Backend | undefined, connection: unknown, status: unknown, revision: number | undefined;
    try {
      const ownerBackend = hostBackend(hostId);
      route = ownerBackend;
      connection = ownerBackend.host?.connection;
      const current = ownerBackend.host?.connection.get();
      status = current?.status;
      revision = current?.revision;
    } catch { /* Unavailable routes still get an epoch that changes with their binding. */ }
    const previous = monitorVersions.current.get(key);
    if (!previous || previous.signature !== signature || previous.backend !== route || previous.connection !== connection || previous.status !== status || previous.revision !== revision) {
      const version = ++monitorVersionSequence.current;
      monitorVersions.current.set(key, { signature, backend: route, connection, status, revision, version });
      return version;
    }
    return previous.version;
  };
  const monitorOwnerVersion = (workspaceId: string) => {
    const workspace = latest.current.workspaces.find((item) => item.id === workspaceId);
    if (!workspace) return monitorVersion(`workspace:${workspaceId}`, "removed", "local");
    const hostId = workspaceHost(workspace);
    return monitorVersion(`workspace:${workspaceId}`, JSON.stringify([workspace.id, hostId, workspace.path]), hostId);
  };
  const monitorHostVersion = (hostId: string) => {
    const bindings = latest.current.workspaces
      .filter((workspace) => workspaceHost(workspace) === hostId)
      .map((workspace) => [workspace.id, workspace.path])
      .sort(([left], [right]) => String(left).localeCompare(String(right)));
    return monitorVersion(`host:${hostId}`, JSON.stringify(bindings), hostId);
  };
  /** An ApexAgent snapshot counts only while its project keeps the folder, host and connection it was rendered with. */
  const guardedMonitorChange = (owner: { workspaceId: string; hostId: string; cwd: string; version: number; conversationId?: string }) =>
    (workspaceId: string, hostId: string, monitor: ProjectMonitor | null) => {
      if (workspaceId !== owner.workspaceId || hostId !== owner.hostId) return;
      if (monitor && (monitor.workspaceId !== workspaceId || monitor.hostId !== hostId || monitor.cwd !== owner.cwd)) return;
      const workspace = latest.current.workspaces.find((item) => item.id === workspaceId);
      if (!workspace || workspaceHost(workspace) !== hostId || workspace.path !== owner.cwd) return;
      if (monitorOwnerVersion(workspaceId) !== owner.version) return;
      setMonitorAttention((state) => {
        const existing = Object.values(state).find((entry) => entry.workspaceId === workspaceId && entry.hostId === hostId && entry.monitor.cwd === owner.cwd)?.monitor;
        if (owner.conversationId && existing && existing.conversationId !== owner.conversationId) return state;
        return withMonitorSnapshot(state, workspaceId, hostId, monitor, owner.cwd);
      });
    };
  /** A host's full monitor list replaces only that host's entries, and only if its projects haven't moved since the poll began. */
  const acceptHostMonitors = (version: number) => (hostId: string, monitors: ProjectMonitor[]) => {
    if (monitorHostVersion(hostId) !== version) return;
    setMonitorAttention((state) => reconcileMonitorHost(state, hostId, monitors, latest.current.workspaces));
  };
  // Child execution panes belong to each project host's task registry, never
  // the Mac-owned AppSession. Keep them in a view-only projection.
  useEffect(() => {
    if (!backend) return;
    let live = true;
    const versions = new Map<string, number>();
    const projects = workspaces.filter((workspace) => !workspace.hidden);
    const refresh = async (workspace: Workspace) => {
      const workspaceId = workspace.id;
      const ownerVersion = monitorOwnerVersion(workspaceId);
      const hostId = workspaceHost(workspace);
      let route: Backend;
      try { route = hostBackend(hostId); } catch { return; }
      const sourceStatus = route.host?.connection.get().status;
      const authenticatedHostId = sourceStatus?.kind === 'connected' ? sourceStatus.hostId : undefined;
      const version = (versions.get(workspaceId) ?? 0) + 1;
      versions.set(workspaceId, version);
      const current = () => {
        const latestWorkspace = latest.current.workspaces.find((item) => item.id === workspaceId);
        return live && versions.get(workspaceId) === version && !!latestWorkspace && !latestWorkspace.hidden
          && latestWorkspace.path === workspace.path && workspaceHost(latestWorkspace) === hostId
          && monitorOwnerVersion(workspaceId) === ownerVersion && hostBackend(hostId) === route
          && (!route.host || workspaceTaskHostMatches({ verifiedHostId: authenticatedHostId ?? null }, route.host.connection.get().status));
      };
      try {
        const monitor = await route.call<ProjectMonitor | null>("monitor_get", { workspaceId });
        if (!current()) return;
        if (monitor && (monitor.workspaceId !== workspaceId || monitor.hostId !== hostId || monitor.cwd !== workspace.path))
          throw new Error("The assistant returned an assignment for a different project folder or machine.");
        if (!monitor) {
          setAssistantTaskCounts((all) => { const { [workspaceId]: _old, ...rest } = all; return rest; });
          setAssistantOwners((all) => { const { [workspaceId]: _old, ...rest } = all; return rest; });
          setAssistantTaskSignals((all) => { const { [workspaceId]: _old, ...rest } = all; return rest; });
          setAssistantTaskNeedsDetails((all) => { const { [workspaceId]: _old, ...rest } = all; return rest; });
          setAssistantTaskErrors((all) => { const { [workspaceId]: _old, ...rest } = all; return rest; });
          return;
        }
        const owner: AssistantTaskOwner = { workspaceId, cwd: monitor.cwd, hostId, conversationId: monitor.conversationId };
        setAssistantOwners((all) => JSON.stringify(all[workspaceId]) === JSON.stringify(owner) ? all : { ...all, [workspaceId]: owner });
        const snapshot = await route.call<AssistantTaskSnapshot>("assistant_tasks_list", { owner, includeDiffs: true });
        if (!current()) return;
        setAssistantRegistry((state) => reduceAssistantSnapshot(state, owner, snapshot, Date.now(), authenticatedHostId));
        setTaskChatBlocks((all) => {
          const next = Object.fromEntries(Object.entries(all).filter(([key]) => !key.startsWith(`${workspaceId}\u0000`)));
          for (const task of snapshot.tasks) next[`${workspaceId}\u0000${task.id}`] = taskChatRemovalBlock(task);
          return JSON.stringify(next) === JSON.stringify(all) ? all : next;
        });
        const signal = assistantTaskAttentionSignal(snapshot.tasks, owner);
        setAssistantTaskNeedsDetails((all) => {
          const details = snapshot.tasks
            .filter((task) => task.owner.conversationId === owner.conversationId && ["needs_you", "needs_clarification", "proposed"].includes(task.status))
            .map((task) => `${task.status === "proposed" ? "Proposed" : task.status === "needs_clarification" ? "Needs clarification" : "Waiting for you"}: ${(task.originalRequest || task.brief).slice(0, 120)}`);
          if (JSON.stringify(all[workspaceId] ?? []) === JSON.stringify(details)) return all;
          const next = { ...all };
          if (details.length) next[workspaceId] = details; else delete next[workspaceId];
          return next;
        });
        setAssistantTaskCounts((all) => ({ ...all, [workspaceId]: assistantTaskAttentionCount(snapshot.tasks) }));
        setAssistantTaskSignals((all) => {
          if (!signal && !(workspaceId in all)) return all;
          if (signal && JSON.stringify(all[workspaceId]) === JSON.stringify(signal)) return all;
          const next = { ...all };
          if (signal) next[workspaceId] = signal; else delete next[workspaceId];
          return next;
        });
        setAssistantTaskErrors((all) => { const { [workspaceId]: _old, ...rest } = all; return rest; });
      } catch (error) {
        if (current()) setAssistantTaskErrors((all) => ({ ...all, [workspaceId]: String(error) }));
      }
    };
    projects.forEach((workspace) => { void refresh(workspace); });
    const stops: (() => void)[] = [subscribeToImports(() => {
      projects.forEach((workspace) => { void refresh(workspace); });
    })];
    const hostIds = [...new Set(projects.map(workspaceHost))];
    for (const hostId of hostIds) {
      let route: Backend;
      try { route = hostBackend(hostId); } catch { continue; }
      if (!route.onAssistantTasksChanged) continue;
      const owned = projects.filter((workspace) => workspaceHost(workspace) === hostId);
      void route.onAssistantTasksChanged((payload) => {
        if (!live) return;
        const changed = payload as { workspaceId?: string } | null;
        owned.filter((workspace) => !changed?.workspaceId || changed.workspaceId === workspace.id)
          .forEach((workspace) => { void refresh(workspace); });
      }).then((stop) => { if (live) stops.push(stop); else stop(); }).catch(() => {});
    }
    const timer = window.setInterval(() => projects.forEach((workspace) => { void refresh(workspace); }), 30_000);
    return () => { live = false; clearInterval(timer); stops.forEach((stop) => stop()); };
  }, [backend, workspaces, hostList]);
  /** Source saves and bubble replies keep the assignment they began with, even while the widget switches projects. */
  const mutateAssistant = async (workspaceId: string, ...request: MonitorMutation) => {
    const workspace = latest.current.workspaces.find((item) => item.id === workspaceId && !item.hidden);
    if (!workspace) throw new Error("That project is no longer available.");
    const hostId = workspaceHost(workspace);
    const route = hostBackend(hostId);
    const version = monitorOwnerVersion(workspaceId);
    const saved = Object.values(monitorAttention).find((entry) => entry.workspaceId === workspaceId && entry.hostId === hostId && entry.monitor.cwd === workspace.path)?.monitor;
    if (!saved) { openApexAgentProject(workspaceId); throw new Error("Give the assistant a responsibility before adding sources or replying."); }
    const result = await route.call<ProjectMonitor>(...completeCommand<MonitorCommand, "workspaceId" | "cwd" | "hostId" | "conversationId">(request, {
      workspaceId, cwd: workspace.path, hostId, conversationId: saved.conversationId,
    }));
    const confirmed = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId });
    const current = latest.current.workspaces.find((item) => item.id === workspaceId);
    if (!current || current.hidden || current.path !== workspace.path || workspaceHost(current) !== hostId || monitorOwnerVersion(workspaceId) !== version || hostBackend(hostId) !== route) {
      throw new Error("The project or connection changed while saving. Reopen the assistant to check its sources.");
    }
    if (!result || !confirmed || result.workspaceId !== workspaceId || result.hostId !== hostId || result.cwd !== workspace.path || result.conversationId !== saved.conversationId || confirmed.workspaceId !== workspaceId || confirmed.hostId !== hostId || confirmed.cwd !== workspace.path || confirmed.conversationId !== saved.conversationId) {
      throw new Error("The assistant returned a different assignment. Reopen its conversation.");
    }
    guardedMonitorChange({ workspaceId, hostId, cwd: workspace.path, version, conversationId: saved.conversationId })(workspaceId, hostId, confirmed);
  };
  const replyToAssistant = async (workspaceId: string, text: string, expectedRequest?: PendingAssistantRequest) => {
    const workspace = latest.current.workspaces.find((item) => item.id === workspaceId && !item.hidden);
    if (!workspace) throw new Error("That project is no longer available.");
    const hostId = workspaceHost(workspace);
    const route = hostBackend(hostId);
    const version = monitorOwnerVersion(workspaceId);
    const currentBinding = () => {
      const current = latest.current.workspaces.find((item) => item.id === workspaceId);
      return !!current && !current.hidden && current.path === workspace.path && workspaceHost(current) === hostId
        && monitorOwnerVersion(workspaceId) === version && hostBackend(hostId) === route;
    };
    const monitor = await route.call<ProjectMonitor | null>("monitor_get", { workspaceId });
    if (!currentBinding() || !monitor || monitor.workspaceId !== workspaceId || monitor.hostId !== hostId || monitor.cwd !== workspace.path) throw new Error("Reopen the assistant to check its assignment.");
    const owner: AssistantTaskOwner = { workspaceId, hostId, cwd: workspace.path, conversationId: monitor.conversationId };
    const existing = loadPendingRequest(localStorage, owner);
    if (expectedRequest && (!existing || existing.requestId !== expectedRequest.requestId
      || overviewOwnerKey(owner) !== overviewOwnerKey(expectedRequest.owner))) throw new Error("The saved request or project assignment changed. Reopen the assistant before retrying.");
    if (existing && existing.text !== text) throw new Error("A previous request is awaiting confirmation. Reopen the assistant to retry or discard it first.");
    const threadLabels = latest.current.panes.filter((pane) => pane.workspaceId === workspaceId && pane.kind === 'chat').map((pane) => ({ id: pane.id, label: pane.title }));
    const pending: PendingAssistantRequest = existing ?? { requestId: crypto.randomUUID(), owner, text, destination: null, newWorkerProfiles: [], mode: 'in_place', checks: [], threadLabels };
    savePendingRequest(localStorage, pending, owner);
    assistantSending.current.add(pending.requestId); refreshAssistantRequests((version) => version + 1);
    try {
      const result = await route.call<{ monitor: ProjectMonitor }>("assistant_message", assistantMessageArgs(owner, pending, threadLabels));
      const sameAssignment = (value: ProjectMonitor | null | undefined) => !!value && value.workspaceId === workspaceId
        && value.cwd === owner.cwd && value.hostId === owner.hostId && value.conversationId === owner.conversationId;
      if (!currentBinding() || !sameAssignment(result?.monitor)) throw new Error("The project assignment changed while sending. Reopen the assistant to confirm the reply.");
      // A reply may complete after reassignment on another device. Confirm the
      // live owner before acknowledging this durable request or painting its reply.
      const confirmed = await route.call<ProjectMonitor | null>("monitor_get", { workspaceId });
      if (!currentBinding() || !sameAssignment(confirmed)) throw new Error("The project assignment changed while sending. Reopen the assistant to confirm the reply.");
      guardedMonitorChange({ workspaceId, hostId, cwd: workspace.path, version })(workspaceId, hostId, confirmed);
      if (loadPendingRequest(localStorage, owner)?.requestId === pending.requestId) clearPendingRequest(localStorage, owner);
    } finally { assistantSending.current.delete(pending.requestId); refreshAssistantRequests((version) => version + 1); }
  };
  const openAssistantEvidence = async (workspaceId: string, evidence: MonitorEvidence) => {
    const workspace = latest.current.workspaces.find((item) => item.id === workspaceId && !item.hidden);
    if (!workspace) throw new Error("That project is no longer available.");
    const thread = latest.current.panes.find((pane) => pane.workspaceId === workspaceId && pane.kind === 'chat' && pane.id === evidence.sourceId.replace(/^thread:/, ''));
    if (thread) { focusPane(thread); return; }
    if (evidence.sourceId.startsWith('thread:')) throw new Error("That source thread is no longer available in this project.");
    const source = evidence.sourceId.replace(/^file:/, '');
    if (!evidence.sourceId.startsWith('git:') && (!source || source.startsWith('/') || source.split(/[\\/]/).some((part) => part === '..') || /^[a-zA-Z]:/.test(source))) throw new Error("That evidence path is outside the project.");
    await hostBackend(workspaceHost(workspace)).openTarget(evidence.sourceId.startsWith('git:') ? workspace.path : source, workspace.path || null, false);
  };
  const updateHandoffBatches = (batches: HandoffBatch[]) => {
    saveHandoffBatches(localStorage, batches);
    handoffHistory.current = batches; setHandoffBatches(batches);
  };
  const prepareHandoffBatch = async (batchId: string) => {
    if (handoffBusy.current.has(batchId)) return;
    handoffBusy.current.add(batchId); setHandoffWorking([...handoffBusy.current]);
    try {
      const batch = handoffHistory.current.find((item) => item.id === batchId);
      if (!batch) throw new Error('The handoff plan is unavailable.');
      for (let index = 0; index < batch.children.length; index++) {
        const child = handoffHistory.current.find((item) => item.id === batchId)!.children[index];
        if (child.status === 'proposed' || child.status === 'failed') continue;
        const owner = child.payload.owner;
        let status: HandoffBatch['children'][number]['status'] = 'uncertain'; let error = ''; let taskId: string | undefined;
        try {
          const workspace = latest.current.workspaces.find((item) => item.id === owner.workspaceId && !item.hidden);
          if (!workspace || workspace.path !== owner.cwd || workspaceHost(workspace) !== owner.hostId) { status = 'failed'; throw new Error('The project owner changed. Reconfirm this work.'); }
          if (!reachable(owner.hostId)) { status = 'offline'; throw new Error('Project machine is offline. Reconnect, then retry this saved proposal.'); }
          const route = hostBackend(owner.hostId), version = monitorOwnerVersion(owner.workspaceId);
          const bound = () => {
            const current = latest.current.workspaces.find((item) => item.id === owner.workspaceId && !item.hidden);
            return current && current.path === owner.cwd && workspaceHost(current) === owner.hostId
              && monitorOwnerVersion(owner.workspaceId) === version && reachable(owner.hostId) && hostBackend(owner.hostId) === route;
          };
          const monitor = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: owner.workspaceId });
          if (!bound() || !monitor || overviewOwnerKey(overviewOwner(monitor)) !== overviewOwnerKey(owner)) { status = 'failed'; throw new Error('The assignment or connection changed. Reconfirm this work.'); }
          // The destination host reconciles the request receipt before checking a stale revision.
          const receipt = await route.call<{ task: AssistantTask }>('assistant_handoff_prepare', { ...handoffPreparationArgs(child, overviewOwner(monitor)) });
          if (!bound() || !receipt.task || overviewOwnerKey(receipt.task.owner) !== overviewOwnerKey(owner)) throw new Error('The preparation reply is uncertain. Retry the saved proposal.');
          status = 'proposed'; taskId = receipt.task.id;
        } catch (cause) { error = cause instanceof Error ? cause.message : String(cause); }
        updateHandoffBatches(handoffHistory.current.map((item) => item.id !== batchId ? item : { ...item, children: item.children.map((saved, childIndex) => childIndex !== index ? saved : { ...saved, status, error, taskId }) }));
      }
    } finally { handoffBusy.current.delete(batchId); setHandoffWorking([...handoffBusy.current]); }
  };
  // This computer, and every other machine it is connected to.
  const autoResetHosts = [{ id: "local", name: hostNameFor("local") }, ...hostList.filter(host => host.remote && host.id !== "local")]
    .flatMap(host => { try { return [{ id: host.id, name: host.name, backend: hostBackend(host.id) }]; } catch { return []; } });
  /** Connectivity is checked against the captured owner route, never selection. */
  const reachable = (hostId:string) => { if(hostId==='local'||!backend?.machines)return true;try{return backend.machines.connection(hostId).get().status.kind==='connected';}catch{return false;} };
  const offlineHost = (hostId:string) => { if(hostId==='local'||!backend?.machines)return false;try{return dotState(backend.machines.connection(hostId).get().status)==='off';}catch{return true;} };
  // Discover every durable personal assistant; discovery and bridges stay active while closed.
  const [assistantFloat, setAssistantFloat] = useState<AssistantFloatHandle | null>(null);
  const companionSelections=useRef(new Map<string,CompanionSelection>());
  const [,refreshCompanionSelection]=useState(0);
  function companionCatalogFor(owner:AssistantRef):CompanionCatalog {
    const summary=assistants.assistants.find(item=>assistantIdentityKey(item.ref)===assistantIdentityKey(owner));
    const host=assistants.hosts.find(item=>item.hostId===owner.hostId);
    const routeHostId=host?.routeHostId??'';
    return deriveCompanionCatalog({owner,assistant:{id:owner.assistantId,hostId:summary?.ref.hostId??'',projects:summary?.projects??[]},routeHostId,authenticatedHostId:authenticatedProjectHost(routeHostId),catalog:chats.catalog,panes:viewPanes,workspaces,focusedPane,excluded:deleting,authenticatedHostForRoute:authenticatedProjectHost,canonicalProjectForWorkspace,threadStatus:(route,id)=>{
      const pane=viewPanes.find(p=>p.id===id&&workspaceHost(workspaces.find(w=>w.id===p.workspaceId)??{id:'',name:'',path:''})===route);
      const state=pane&&threadStatus[pane.id];const bg=pane&&roomBackgroundCommands[hostRoomKey(hostOfPane(pane).hostId,pane.id)];return state?.waiting?.length?'Waiting for you':state?.busy?'Working':(state?.watching?.length||bg?.length)?'Watching':state?'Idle':undefined;
    }});
  }
  function companionChoiceFor(owner:AssistantRef,catalog:CompanionCatalog):CompanionSelection {
    return companionSelections.current.get(assistantIdentityKey(owner))??loadCompanionSelection(localStorage,owner,catalog);
  }
  function chooseCompanionContext(owner:AssistantRef,patch:Partial<CompanionSelection>):void {
    const catalog=companionCatalogFor(owner);
    const next=reconcileCompanionSelection(catalog,{...companionChoiceFor(owner,catalog),...patch});
    companionSelections.current.set(assistantIdentityKey(owner),next);
    saveCompanionSelection(localStorage,owner,catalog,next);
    refreshCompanionSelection(version=>version+1);
  }
  const assistants:ReturnType<typeof usePersonalAssistants> = usePersonalAssistants({ hosts: hostList, hostBackend, offlineHost, open: mainView.kind === 'assistant' || !!assistantFloat, bridge: true,
    viewContext: (routeHostId, hostId, owner) => owner?companionViewContext(companionCatalogFor(owner),companionChoiceFor(owner,companionCatalogFor(owner))):assistantViewContext({routeHostId,hostId,panes:viewPanes,workspaces,focusedPane,excluded:deleting}),
    currentThread: (_routeHostId,_hostId,owner) => {
      const catalog=companionCatalogFor(owner);
      const view=companionViewContext(catalog,companionChoiceFor(owner,catalog));
      const thread=catalog.threads.find(item=>item.id===view.focusedThreadId);
      const project=thread&&catalog.projectByThread[thread.id];
      return thread&&project?{id:thread.id,title:thread.title,project:{hostId:project.hostId,cwd:project.cwd}}:undefined;
    },
    onOpen: ref => { if(ref){setMainView({kind:'assistant',assistant:ref,section:'chat'});setCreatingAssistant(false);setApexAgentWorkspace(null);} } });
  const [openChat, setOpenChatState] = useState<ChatPlace | null>(() => readOpenChat(localStorage));
  const setOpenChat = (place: ChatPlace | null) => { setOpenChatState(place); saveOpenChat(localStorage, place); };
  const [newChatOpen, setNewChatOpen] = useState(false);
  // A restored chat its machine no longer lists (deleted, or moved by the phone) is dropped, not shown empty.
  useEffect(() => { if (openChat && restoredChat(chats.catalog, openChat) === "drop") setOpenChat(null); }, [openChat, chats.catalog]);
  const chatShown = !!openChat && mainView.kind === "workspace" && !creatingAssistant;
  /** The panes themselves are on screen, with no chat, assistant, new-pane picker, settings, side panel or full-window preview over them. */
  const deckShown = mainView.kind === "workspace" && !creatingAssistant && !chatShown && !picking && !settingsOpen && !(detailsOpen && (panel.full || overlayDetails)) && !fullPreview;

  /** Terminals Close all is asking about, each in the run it had when the button was pressed. */
  const [closingAll, setClosingAll] = useState<{ id: string; run: TerminalRun }[] | null>(null);
  const paneNow = (pane: Pane) => ({
    id: pane.id, kind: pane.kind, title: pane.title,
    workspace: workspaces.find((w) => w.id === pane.workspaceId)?.name ?? "",
    running: isRunning(runs[pane.id]), reachable: !cantEnd(pane),
  });
  /**
   * Close all, in the title bar: every pane on this deck, each as its own × would.
   * Threads stay in the rail and their agents keep working. Terminals whose program
   * is running are kept until one question about all of them is answered.
   */
  const closeAllPanes = () => {
    // A dialog can leave this button in reach of the keyboard. Its question comes first.
    if ([...document.querySelectorAll<HTMLElement>('[aria-modal="true"]')].some((el) => el.getClientRects().length > 0)) return;
    const plan = closeAllPlan(visiblePanes.map(paneNow));
    for (const id of plan.now) {
      if (visiblePanes.find((pane) => pane.id === id)?.kind === "chat") closePane(id);
      else endPane(id);
    }
    if (plan.stay.length) toast(stayedOpen(plan.stay.length));
    if (plan.ask.length) setClosingAll(plan.ask.map((id) => ({ id, run: runs[id] })));
  };
  /**
   * What the question is about now. It leaves out a terminal that was popped out,
   * ended or started again since: that one stays, with its output. Every start is a new
   * run object, while its number begins again when the pane is mounted again.
   */
  const closingNow = closingAll && closeAllPlan(visiblePanes.filter((pane) => closingAll.some(({ id, run }) => id === pane.id && runs[id] === run)).map(paneNow));
  const closingWords = JSON.stringify(closingNow?.question);
  const endAsked = useRef(() => {});
  endAsked.current = () => {
    if (!closingNow) return;
    for (const id of closingNow.ask) endPane(id);
    if (closingNow.stay.length) toast(stayedOpen(closingNow.stay.length));
  };
  // The same words keep the same question, so the dialog only goes back to Cancel when they change.
  const closingQuestion = useMemo<Question | null>(() => closingNow?.question ? { ...closingNow.question, onConfirm: () => endAsked.current() } : null, [closingWords]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!closingNow || closingQuestion) return;
    setClosingAll(null);
    if (closingNow.stay.length) toast(stayedOpen(closingNow.stay.length));
  }, [closingAll, closingQuestion]); // eslint-disable-line react-hooks/exhaustive-deps
  // End of Close all.

  const sideProject = useRef<SideProject | null>(null);
  sideProject.current = sideTerminalProject(sideProject.current, listed.find((pane) => pane.id === focusedPane)?.workspaceId ?? null, activeWorkspace, (id) => workspaces.some((w) => w.id === id));
  const openChatRow = openChat ? findRoom(chats.catalog, openChat.hostId, openChat.room) : null;
  // Unsent text per chat (machine + room), kept here so switching chats doesn't drop it.
  // Kept out of state: the message box shows its own text, and redrawing the app at every key is slow.
  const chatDrafts = useRef<Record<string, string>>({});
  /** `work` is the machine's own answer to a move, which the list may not hold yet. */
  const openWorkThread = (row: ChatEntry, workId: string, work?: ChatEntry) => {
    const place = workThreadPlace(savedWorkspaces, panes, row.hostId, work ?? findRoom(chats.catalog, row.hostId, workId), () => newId("ws"), folderName);
    if (place === "unlisted") { toast(`${chats.machineName(row.hostId)} hasn't listed that Work thread yet. Try again once it's connected.`); return; }
    if (place === "clash") { toast("A thread with the same id from another machine is open. Close it to open this one."); return; }
    if (place.added || place.restored) setWorkspaces(place.workspaces);
    if (place.added) setPanes((list) => list.some((p) => p.id === place.pane.id) ? list : [...list, place.pane]);
    // Opening a thread of a project still in its Undo window counts as Undo: the project and its threads come back.
    if (place.restored && undoableRemove?.id === place.restored) {
      clearTimeout(removeTimer.current);
      setPanes((list) => reopenThreads(list, undoableRemove.reopen));
      setUndoableRemove(null);
    }
    setOpenChat(null);
    focusPane(place.pane);
  };
  const restoreTrashedThread = async (row: ChatEntry) => {
    await chats.setTrashed(row, false);
    if (row.kind === "work") {
      const place = workThreadPlace(savedWorkspaces, panes, row.hostId, {...row,trashedAt:undefined}, () => newId("ws"), folderName);
      if (typeof place === "string") {
        toast(place === "clash" ? `Restored on ${chats.machineName(row.hostId)}. Close the thread with the same id on the other machine before opening this one.` : `Restored on ${chats.machineName(row.hostId)}. Open it from its project.`);
        return;
      }
      if (place.added || place.restored) setWorkspaces(place.workspaces);
      setPanes(before => place.added ? [...before,{...place.pane,closed:true}] : before.map(pane => pane.id === row.id && hostOfPane(pane).hostId === row.hostId ? {...pane,closed:true} : pane));
    }
    toast(`Restored ${row.title}. Open it from its usual list.`);
  };
  const personal = assistants.pendingLane() ?? (assistants.selected ? assistants.lane(assistants.selected) : assistants.emptyLane());
  const taskRouteStatus = (id: string) => { try { return hostBackend(id).host?.connection.get().status; } catch { return undefined; } };
  const workspaceTaskProblems = Object.entries(assistantTaskErrors).filter(([id]) => workspaces.some(workspace => workspace.id === id && !workspace.hidden)).map(([id, error]) => `${workspaces.find(workspace => workspace.id === id)?.name ?? id}: ${error}`);
  const workspacePersonalSources = assistants.assistants.flatMap(summary => {
    const lane = assistants.lane(summary.ref);
    const host = assistants.hosts.find(host => host.hostId === summary.ref.hostId);
    return lane?.assistant ? [{assistant:summary.ref,name:summary.name,hostName:summary.hostName,tasks:lane.assistant.tasks,todos:lane.assistant.taskManagerTodos,schedules:lane.assistant.schedules,revision:lane.assistant.revision,offline:summary.offline,observedAt:summary.lastSeen,routeHostId:host?.routeHostId}] : [];
  });
  const workspaceDelegationTargets = assistants.assistants.flatMap(summary => (assistants.lane(summary.ref)?.assistant?.projects ?? []).filter(binding => binding.tools !== 'off').map(binding => ({assistant:summary.ref,project:binding.project,name:workspaces.find(workspace => workspace.id === binding.project.workspaceId)?.name ?? binding.project.cwd})));
  let workspaceTaskRows: WorkspaceTaskRow[] = [];
  try {
    workspaceTaskRows = collectWorkspaceTasks(assistants.assistants.flatMap(summary => {
      const lane = assistants.lane(summary.ref);
      const host = assistants.hosts.find(host => host.hostId === summary.ref.hostId);
      return lane?.assistant ? [{ assistant: summary.ref, name: summary.name, hostName: summary.hostName, tasks: lane.assistant.tasks, todos: lane.assistant.taskManagerTodos, schedules: lane.assistant.schedules, revision: lane.assistant.revision, offline: summary.offline, observedAt: summary.lastSeen, routeHostId: host?.routeHostId }] : [];
    }), Object.values(currentAssistantRegistry.owners).flatMap(entry => entry.snapshot ? [{
      project: entry.snapshot.project ?? { hostId: entry.authenticatedHostId ?? entry.owner.hostId, workspaceId: entry.owner.workspaceId, cwd: entry.owner.cwd }, owner: entry.owner, authenticatedHostId: entry.authenticatedHostId,
      name: workspaces.find(workspace => workspace.id === entry.owner.workspaceId)?.name ?? entry.owner.workspaceId, hostName: entry.owner.hostId === 'local' ? LOCAL_HOST_NAME : hostNameFor(entry.owner.hostId),
      snapshot: entry.snapshot, offline: offlineHost(entry.owner.hostId) || !!assistantTaskErrors[entry.owner.workspaceId] || !workspaceTaskHostMatches({ verifiedHostId: entry.snapshot.project?.hostId ?? entry.authenticatedHostId ?? null }, taskRouteStatus(entry.owner.hostId)), observedAt: entry.observedAt ?? 0,
    }] : []));
  } catch (cause) { workspaceTaskProblems.push(`Could not verify task owners: ${cause instanceof Error ? cause.message : String(cause)}`); }
  globalTaskFeed.current = { rows: workspaceTaskRows, problems: workspaceTaskProblems, personalSources: workspacePersonalSources, delegationTargets: workspaceDelegationTargets };
  const globalTaskFeedVersion = JSON.stringify(globalTaskFeed.current);
  useEffect(() => {
    const bridge = window.apexDeck?.popout;
    if (!bridge) return;
    for (const rec of poppedTabs) if (rec.tab.kind === 'tasks') void bridge.update(rec.token, { workspaceTaskRows: globalTaskFeed.current.rows, workspaceTaskProblems: globalTaskFeed.current.problems, taskPersonalSources: globalTaskFeed.current.personalSources, taskDelegationTargets: globalTaskFeed.current.delegationTargets }).catch(() => {});
  }, [globalTaskFeedVersion, poppedTabs]);
  const [assistantBrowser,setAssistantBrowser]=useState<AssistantBrowserPresentation>('closed');
  const [assistantVoiceHost,setAssistantVoiceHost]=useState<HTMLElement|null>(null);
  const [workDetailOrigin,setWorkDetailOrigin]=useState<'chat'|'work'>('work');
  function hostsChanged(list: HostEntry[], removedId?: string) {
    if (removedId && !assistants.forgetRoute(removedId)) setStorageError("Some Alfred messages couldn’t be removed from this device. Check storage before pairing this machine again.");
    const added = list.find(host => host.remote && !hostList.some(previous => previous.id === host.id));
    setPairedRoute(added?.id ?? null);
    setHostList(list);
  }
  const selectedAssistant = mainView.kind === 'assistant' ? assistants.lane(mainView.assistant) : null;
  const openAssistant = (ref:AssistantRef) => { assistants.select(ref); setMainView({kind:'assistant',assistant:ref,section:'chat'}); setCreatingAssistant(false); setSettingsOpen(null); closeApexAgent(); };
  const assistantHost = mainView.kind === 'assistant' ? assistants.hosts.find(host=>host.hostId===mainView.assistant.hostId) : undefined;
  const assistantBackend = assistantHost ? hostBackend(assistantHost.routeHostId) : null;
  function authenticatedProjectHost(routeHostId:string):string|undefined {
    try { const status=hostBackend(routeHostId).host?.connection.get().status;return status?.kind==='connected'?status.hostId:undefined; } catch { return undefined; }
  }
  function snapshotProjectForWorkspace(workspace:Workspace):ProjectRef|undefined {
    const hostId=authenticatedProjectHost(workspaceHost(workspace));
    const entry=Object.values(currentAssistantRegistry.owners).find(entry=>entry.owner.workspaceId===workspace.id&&entry.owner.cwd===workspace.path&&entry.owner.hostId===workspaceHost(workspace));
    const project=(entry as {snapshot?:{project?:ProjectRef}}|undefined)?.snapshot?.project;
    return project&&project.hostId===hostId&&project.workspaceId===workspace.id?project:undefined;
  }
  function projectAliasKey(workspace:Workspace,hostId:string):string {return JSON.stringify([hostId,workspaceHost(workspace),workspace.id,workspace.path]);}
  function canonicalProjectForWorkspace(workspace:Workspace):ProjectRef|undefined {
    const snapshot=snapshotProjectForWorkspace(workspace);if(snapshot)return snapshot;
    const hostId=authenticatedProjectHost(workspaceHost(workspace));if(!hostId)return;
    const alias=assistantProjectAliases[projectAliasKey(workspace,hostId)];
    try {return alias?.route===hostBackend(workspaceHost(workspace))?alias.project:undefined;}catch{return undefined;}
  }
  const projectUnavailable = (project:ProjectRef):string|undefined => resolveAssistantProject(project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace) ? undefined : 'This exact project is unavailable. Reconnect its machine or restore its assigned folder.';
  const [workFocus,setWorkFocus]=useState<{project:ProjectRef;taskId:string;nonce:number}|null>(null);
  const workFocusOwner=mainView.kind==='assistant'?assistantIdentityKey(mainView.assistant):'';
  const [chatFocus,setChatFocus]=useState<{key:string;nonce:number;origin?:'chat'|'work'}|null>(null);
  useEffect(()=>{setWorkFocus(null);setChatFocus(null);setWorkDetailOrigin('work');setAssistantBrowser('closed');},[workFocusOwner]);
  const assistantProjectName=(project:ProjectRef)=>workspaces.find(workspace=>workspace.id===project.workspaceId)?.name??pathBase(project.cwd);
  /** Work opens delegated tasks in their project card and personal tasks in Chat's task details. */
  const openWorkItem=(item:WorkItem,origin:'chat'|'work'='work')=>{setWorkDetailOrigin(origin);if(item.source==='delegated'&&item.project){setWorkFocus({project:item.project,taskId:item.taskId,nonce:Date.now()});navigateAssistant('projects');return;}const owner=selectedAssistant?.assistant;if(owner)setChatFocus({key:personalTaskKey(owner.hostId,item.taskId,selectedAssistant?.ref?.assistantId),nonce:Date.now(),origin});navigateAssistant('chat');};
  const navigateAssistant = (section: AssistantSection, notebook?: ProjectRef) => {
    if (section === 'memory') setAssistantNotebookProject(notebook);
    setMainView(before => assistantNavigation({ mainView: before }, { kind: 'section', section }).mainView);
  };
  const openAlfredPlace = (place: Place) => {
    if (place === 'calls') { setSettingsOpen('calls'); return; }
    navigateAssistant(place === 'watches' ? 'scheduled' : place);
  };
  const openAlfredThread = (id: string) => {
    const owner = selectedAssistant?.assistant;
    if (!owner || !assistantHost || authenticatedProjectHost(assistantHost.routeHostId) !== owner.hostId) {
      toast("Reconnect the assistant’s machine to open this thread.");
      return;
    }
    try { openListedThread(assistantHost.routeHostId, id); }
    catch (error) { toast(error instanceof Error ? error.message : String(error)); }
  };
  const openAssistantBrowser=()=>{navigateAssistant('chat');setAssistantBrowser('popup');};
  /** The Browser card opens the assistant's browser as a tab beside Details, not a pop-up (§5.3). */
  const openAssistantBrowserTab=()=>{setPanel(current=>openTab(current,'assistantbrowser',Date.now()));};
  /** Closing that tab returns to Details; it leaves whoever controls the page in control. */
  /** Starts the assistant's voice call. The strip and Details share this one path. */
  const startAssistantCall = () => {
    if (!selectedAssistant) return;
    const hostId = selectedAssistant.ref?.hostId ?? selectedAssistant.assistant?.hostId ?? selectedAssistant.hostName;
    const assistantId = selectedAssistant.ref?.assistantId ?? selectedAssistant.assistant?.id ?? selectedAssistant.name;
    void voiceController.start(assistantCallCandidate(selectedAssistant, { hostId, assistantId }));
  };
  const floatLane = assistantFloat ? assistants.lane(assistantFloat.ref) : null;
  const floatHost = assistantFloat ? assistants.hosts.find(host => host.hostId === assistantFloat.ref.hostId) : undefined;
  const floatBackend = floatHost && !offlineHost(floatHost.routeHostId) ? hostBackend(floatHost.routeHostId) : undefined;
  const floatCatalog=assistantFloat?companionCatalogFor(assistantFloat.ref):null;
  const floatContext=floatCatalog?companionFloatContext(floatCatalog,companionChoiceFor(floatCatalog.owner,floatCatalog)):undefined;
  useEffect(()=>{
    for(const summary of assistants.assistants){
      const key=assistantIdentityKey(summary.ref);
      const choice=companionSelections.current.get(key);
      if(!choice)continue;
      const catalog=companionCatalogFor(summary.ref);
      if(!catalog.valid||!catalog.listed)continue;
      const next=reconcileCompanionSelection(catalog,choice);
      if(JSON.stringify(next)!==JSON.stringify(choice)){companionSelections.current.set(key,next);refreshCompanionSelection(version=>version+1);}
      saveCompanionSelection(localStorage,summary.ref,catalog,next);
    }
  },[chats.catalog,assistants.assistants,workspaces,viewPanes]);
  const floatControls = useAssistantFloat({ float: assistantFloat, setFloat: setAssistantFloat, lane: floatLane, backend:floatBackend, threadContext:floatContext,
    onFollowThreads: ids=>{if(assistantFloat)chooseCompanionContext(assistantFloat.ref,{followedThreadIds:ids});},
    onActiveThread: id=>{if(assistantFloat)chooseCompanionContext(assistantFloat.ref,{activeThreadId:id});},
    onNewThread:async()=>{
      if(!assistantFloat)throw new Error('Open an assistant before creating a thread.');
      const owner={...assistantFloat.ref};
      const catalog=companionCatalogFor(owner);
      const choice=companionChoiceFor(owner,catalog);
      const target=companionNewThreadTarget(catalog,choice);
      if(target.kind!=='project')throw new Error(target.message);
      const route=hostBackend(target.routeHostId);
      const bound=()=>hostBackend(target.routeHostId)===route&&authenticatedProjectHost(target.routeHostId)===target.hostId&&!offlineHost(target.routeHostId);
      if(!bound())throw new Error('Reconnect the thread’s owning machine before creating it.');
      const id=newId('pane');
      await route.roomCreate(id,[],settings.newThread,target.project.cwd);
      if(!bound())throw new Error('The machine changed after thread creation. Refresh its thread list before trying again.');
      await chats.refresh(target.routeHostId);
      if(!bound())throw new Error('The thread was created, but its machine is no longer connected.');
      const next={followedThreadIds:[...new Set([...choice.followedThreadIds,id])].slice(-64),activeThreadId:id};
      companionSelections.current.set(assistantIdentityKey(owner),next);
      refreshCompanionSelection(version=>version+1);
      const workspace=resolveAssistantProject(target.project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace);
      if(workspace){
        const pane:Pane={id,workspaceId:workspace.id,kind:'chat',title:'New thread'};
        setPanes(before=>before.some(item=>item.id===id)?before.map(item=>item.id===id?{...item,closed:false}:item):[...before,pane]);
        setOpenChat(null);focusPane(pane);
      }
      return {id};
    },
    appearance: appearanceSettings ?? appearance, onDetails: ref => {
    setMainView({ kind: 'assistant', assistant: ref, section: 'chat' });
    showDetails();
  } });
  const popOutAssistant = () => {
    if (!selectedAssistant?.ref) return;
    floatControls.open(selectedAssistant.ref, selectedAssistant.name).catch(error => toast(String(error instanceof Error ? error.message : error)));
  };
  // A live call outlives its floating view. Main assistant chat owns the same
  // registration while selected; otherwise keep the actual voice owner alive.
  const assistantVoiceState=useSyncExternalStore(voiceController.subscribe,voiceController.getState);
  const keeperOwner=assistantVoiceKeeperOwner({voice:assistantVoiceState,available:assistants.assistants,selected:selectedAssistant?.ref,floating:assistantFloat?.ref});
  const keeperLane=keeperOwner?assistants.lane(keeperOwner):null;
  const keeperHost=keeperOwner?assistants.hosts.find(host=>host.hostId===keeperOwner.hostId):undefined;
  const keeperBackend=keeperHost&&!offlineHost(keeperHost.routeHostId)?hostBackend(keeperHost.routeHostId):undefined;
  // The route to the assistant's machine, as the main view uses: `ref.hostId` is its identity.
  const assignedProjects = selectedAssistant?.assistant?.projects ?? [];
  const selectedDelegatedTasks = selectedAssistant?.ref ? delegatedTasksForAssistant(currentAssistantRegistry.owners, selectedAssistant.ref, assignedProjects, selectedAssistant.assistant?.deletedDelegatedTasks??[],selectedAssistant.assistant?.purgedDelegatedTaskIds??[]) : [];
  /** What this session's tasks and its own chat made: documents, exports and pages. */
  const assistantOutputsState = useAssistantOutputs(assistantBackend, selectedDelegatedTasks, selectedAssistant?.ref?.assistantId, selectedAssistant?.assistant?.messages ?? []);
  // Only ambiguous assignments need an owning-host folder read; no global scan or polling.
  const aliasCandidates=assignedProjects.flatMap(binding=>workspaces.filter(workspace=>!workspace.hidden&&workspace.id===binding.project.workspaceId&&workspace.path!==binding.project.cwd&&authenticatedProjectHost(workspaceHost(workspace))===binding.project.hostId&&!snapshotProjectForWorkspace(workspace)).map(workspace=>({workspace,project:binding.project})));
  const aliasCandidatesKey=JSON.stringify(aliasCandidates.map(({workspace,project})=>[projectAliasKey(workspace,project.hostId),project.cwd]));
  useEffect(()=>{
    let active=true;let cursor=0;
    const resolveNext=async()=>{
      while(active&&cursor<aliasCandidates.length){
        const {workspace,project}=aliasCandidates[cursor++];let route:Backend;try{route=hostBackend(workspaceHost(workspace));}catch{continue;}
        const current=()=>active&&hostBackend(workspaceHost(workspace))===route&&latest.current.workspaces.some(w=>w.id===workspace.id&&w.path===workspace.path&&workspaceHost(w)===workspaceHost(workspace)&&!w.hidden);
        const canonical=await resolveAssistantProjectFolder(project,workspace,route,current);
        if(canonical&&active)setAssistantProjectAliases(before=>({...before,[projectAliasKey(workspace,project.hostId)]:{route,project:canonical}}));
      }
    };
    void Promise.all(Array.from({length:Math.min(4,aliasCandidates.length)},resolveNext));
    return()=>{active=false;};
  },[backend,hostList,aliasCandidatesKey]);
  // Assignment discovery is a read-only folder check, independent of task
  // coordinators. Fresh projects must be assignable before their first task.
  const assignmentHostId=mainView.kind==='assistant'?mainView.assistant.hostId:undefined;
  const discoverAssignmentProjects=mainView.kind==='assistant'&&(mainView.section==='projects'||mainView.section==='settings');
  const assignmentWorkspaces=workspaces.filter(workspace=>!workspace.hidden&&workspaceHost(workspace)===assistantHost?.routeHostId);
  const assignmentDiscoveryKey=JSON.stringify([assignmentHostId,assistantHost?.routeHostId,assignmentWorkspaces.map(workspace=>[workspace.id,workspace.path,authenticatedProjectHost(workspaceHost(workspace))])]);
  useEffect(()=>{
    if(!discoverAssignmentProjects||!assistantHost||!assignmentHostId)return;
    let active=true;let cursor=0;
    const candidates=assignmentWorkspaces.filter(workspace=>!canonicalProjectForWorkspace(workspace));
    const resolveNext=async()=>{
      while(active&&cursor<candidates.length){
        const workspace=candidates[cursor++];const hostId=assignmentHostId;let route:Backend;
        try{route=hostBackend(workspaceHost(workspace));}catch{continue;}
        const key=projectAliasKey(workspace,hostId);
        const current=()=>active&&hostBackend(workspaceHost(workspace))===route&&latest.current.workspaces.some(item=>item.id===workspace.id&&item.path===workspace.path&&workspaceHost(item)===workspaceHost(workspace)&&!item.hidden);
        try{
          const project=await discoverAssistantProjectFolder(workspace,hostId,route,current);
          if(project&&current()){
            setAssistantProjectAliases(before=>({...before,[key]:{route,project}}));
            setAssistantProjectDiscoveryProblems(before=>{const next={...before};delete next[key];return next;});
          }
        }catch(error){if(current())setAssistantProjectDiscoveryProblems(before=>({...before,[key]:error instanceof Error?error.message:String(error)}));}
      }
    };
    void Promise.all(Array.from({length:Math.min(4,candidates.length)},resolveNext));
    return()=>{active=false;};
  },[backend,hostList,assignmentDiscoveryKey,discoverAssignmentProjects]);
  const scopedAssistantWorkspaces = workspaces.filter(workspace=>assignedProjects.some(binding=>resolveAssistantProject(binding.project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace)===workspace));
  const scopedAssistantMonitors = assistantMonitors.filter(monitor=>scopedAssistantWorkspaces.some(workspace=>workspace.id===monitor.workspaceId && workspace.path===monitor.cwd && workspaceHost(workspace)===monitor.hostId));
  // Migrate callers of the former widget destination into the main canvas.
  useEffect(()=>{ if(apexAgentAllOpen && assistants.selected) { setMainView({kind:'assistant',assistant:assistants.selected,section:'chat'});setApexAgentAllOpen(false); } },[apexAgentAllOpen,assistants.selected?.hostId,assistants.selected?.assistantId]);
  const reactToAssistant = async (workspaceId: string, messageId: string, emoji: string, enabled: boolean) => {
    if (workspaceId === 'personal') {
      if (!personal) throw new Error('The personal assistant is unavailable.');
      await personal.react(messageId, emoji, enabled);
      return;
    }
    try { await mutateAssistant(workspaceId, 'monitor_react', { messageId, emoji, enabled }); }
    catch (error) {
      if (unsupported(error, 'monitor_react')) throw new Error('This host does not support saved assistant reactions. Update its service to use reactions here.');
      throw error;
    }
  };
  const saveAssistantAttachment = async (laneId: string, name: string, bytes: Uint8Array) => {
    if (laneId === 'personal') {
      const assistant = personal?.assistant;
      if (!assistant || personal!.offline) throw new Error('The personal assistant host is unavailable.');
      return personal!.saveAttachment(name, bytes);
    }
    const workspace = latest.current.workspaces.find((item) => item.id === laneId && !item.hidden);
    const monitor = assistantMonitors.find((item) => item.workspaceId === laneId);
    if (!workspace || !monitor || workspace.path !== monitor.cwd || workspaceHost(workspace) !== monitor.hostId) throw new Error('That assistant project lane changed.');
    const route = hostBackend(monitor.hostId);
    const current = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: laneId });
    if (!current || current.cwd !== monitor.cwd || current.hostId !== monitor.hostId || current.conversationId !== monitor.conversationId) throw new Error('That assistant project assignment changed.');
    const path = await route.saveAttachment(monitor.conversationId, name, bytes);
    const afterSave = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: laneId });
    const latestWorkspace = latest.current.workspaces.find((item) => item.id === laneId && !item.hidden);
    if (!afterSave || afterSave.cwd !== monitor.cwd || afterSave.hostId !== monitor.hostId || afterSave.conversationId !== monitor.conversationId || !latestWorkspace || latestWorkspace.path !== monitor.cwd || workspaceHost(latestWorkspace) !== monitor.hostId) throw new Error('The project changed while saving. Reopen the assistant to check the attachment.');
    return path;
  };
  const pickAssistantAttachmentFolder = async (laneId: string) => {
    if (laneId === 'personal') {
      if (!personal?.assistant || personal.offline) throw new Error('The personal assistant host is unavailable.');
      return personal.pickFolder();
    }
    const monitor = assistantMonitors.find((item) => item.workspaceId === laneId);
    if (!monitor) throw new Error('That assistant project lane changed.');
    const route = hostBackend(monitor.hostId);
    const current = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: laneId });
    if (!current || current.cwd !== monitor.cwd || current.hostId !== monitor.hostId || current.conversationId !== monitor.conversationId) throw new Error('That assistant project assignment changed.');
    const selectedPath = await route.pickFolder();
    if (!selectedPath) return null;
    const latestWorkspace = latest.current.workspaces.find((item) => item.id === laneId && !item.hidden);
    const afterPicker = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: laneId });
    if (!afterPicker || afterPicker.cwd !== monitor.cwd || afterPicker.hostId !== monitor.hostId || afterPicker.conversationId !== monitor.conversationId || !latestWorkspace || latestWorkspace.path !== monitor.cwd || workspaceHost(latestWorkspace) !== monitor.hostId) throw new Error('That project changed while choosing a folder. Reopen the assistant.');
    const path = await route.copyAttachment(monitor.conversationId, selectedPath);
    const afterPick = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: laneId });
    if (!afterPick || afterPick.cwd !== monitor.cwd || afterPick.hostId !== monitor.hostId || afterPick.conversationId !== monitor.conversationId) throw new Error('The project changed while choosing a folder. Reopen the assistant.');
    return path;
  };
  /** A thread's history and bots, read from where it runs now. */
  const snapshotOf = async (pane: Pane, workspace: Workspace) =>
    (await loadRoomState(hostBackend(workspaceHost(workspace)), pane.id, [], settings.newThread, chatFolder(pane, workspace))).snapshot;
  /** Point a thread at another project: an unstarted one moves there, a started one asks first. */
  const choose = (pane: Pane, target: Workspace) => {
    const outcome = chooseOutcome(pane.workspaceId, target.id, startedOf(pane));
    if (outcome === "move") void moveDraft(pane, target);
    else if (outcome === "ask") { setMoveAsk({ paneId: pane.id, to: target }); focusPane(pane); }
  };
  /** Move a thread that hasn't started, with what was typed and its bots, to `target`. */
  const moveDraft = async (pane: Pane, target: Workspace) => {
    const source = latest.current.workspaces.find((w) => w.id === pane.workspaceId);
    if (!source || moving.current.has(pane.id)) return;
    const ownership = ownerRefusal("move", pane.title, { outside: outside.current.has(pane.id), moving: moving.current.has(pane.id) });
    if (ownership) { toast(ownership); return; }
    const [fromHost, toHost] = [workspaceHost(source), workspaceHost(target)];
    if (!reachable(toHost)) { toast(`Can't reach ${hostNameFor(toHost)}, so ${pane.title} stays where it is.`); return; }
    if (!reachable(fromHost)) { toast(`Can't reach ${hostNameFor(fromHost)} to bring ${pane.title} over. Try again once it's back.`); return; }
    const waiting = leaveRefusal(sendApis.get(pane.id), pane.title, "move it");
    if (waiting) { toast(waiting); return; }
    moving.current.add(pane.id);
    const release = sendApis.get(pane.id)?.suspend(`Not sent: ${pane.title} is moving to ${hostNameFor(toHost)}.`);
    try {
      await flushAnswerStores(hostBackend(fromHost), pane.id);
      const snapshot = await snapshotOf(pane, source);
      await placeThread({ from: hostBackend(fromHost), to: hostBackend(toHost), id: pane.id, snapshot, cwd: target.path, sameHost: fromHost === toHost, hostName: hostNameFor(toHost) });
      setPanes((list) => list.map((p) => (p.id === pane.id ? { ...p, workspaceId: target.id, mount: undefined } : p)));
      setMoveAsk((ask) => (ask?.paneId === pane.id ? null : ask));
      setActiveWorkspace(target.id);
    } catch (error) {
      if (error instanceof MoveRefused) { setMoveAsk({ paneId: pane.id, to: target, why: error.message }); focusPane(pane); }
      else toast(`Couldn't move ${pane.title}: ${String(error).replace(/^Error: /, "")}`);
    } finally {
      release?.();
      moving.current.delete(pane.id);
    }
  };
  /** Fork a thread into another project, on this machine or another: the history comes too, nothing runs until Send. */
  const forkTo = async (source: Pane, target: Workspace) => {
    const from = latest.current.workspaces.find((w) => w.id === source.workspaceId);
    if (!from) return;
    const [fromHost, toHost] = [workspaceHost(from), workspaceHost(target)];
    if (!reachable(toHost)) { toast(`Can't reach ${hostNameFor(toHost)}, so nothing was forked.`); return; }
    if (!reachable(fromHost)) { toast(`Can't reach ${hostNameFor(fromHost)} to read ${source.title}'s history.`); return; }
    try {
      await flushAnswerStores(hostBackend(fromHost), source.id);
      const snapshot = await snapshotOf(source, from);
      const id = newId("pane");
      await importThreadFork({ from: hostBackend(fromHost), to: hostBackend(toHost), source: source.id, id, snapshot, cwd: target.path });
      const crossed = fromHost !== toHost && historyHasAttachments(snapshot.transcript);
      const fork = { from: source.id, title: source.title, host: hostNameFor(fromHost), at: snapshot.transcript.length, ...(crossed ? { crossed: true as const } : {}) };
      const pane: Pane = { id, workspaceId: target.id, kind: "chat", title: `${source.title} (fork)`, fork };
      setPanes((list) => [...list, pane]);
      placeNewPaneFirst(pane);
      setActiveWorkspace(target.id);
      setFocusedPane(id);
      setSection("threads");
      setMaximized(null);
      setPicking(false);
      revealPane(id);
    } catch (error) {
      toast(unsupported(error, "room_import")
        ? `${hostNameFor(toHost)}'s apex-daemon is too old to take a fork from another place. Update it there (docs/daemon-ubuntu.md).`
        : `Couldn't fork ${source.title}: ${String(error).replace(/^Error: /, "")}`);
    }
  };
  /** Pick a folder on a machine and list it as a project there. Resolves with that project, or null if cancelled. */
  const projectOn = async (hostId: string, title: string, name?: string, family?: string): Promise<Workspace | null> => {
    const path = await hostBackend(hostId).pickPath("directory", title);
    if (!path) return null;
    const confirmed = await changeProject(hostBackend(hostId),{id:'',path,name:name ?? folderName(path)},'add',name);
    const nameOf = () => confirmed.name;
    const made = addFolders(latest.current.workspaces, [confirmed.path], () => newId("ws"), nameOf, hostId, family);
    const id = made.ids[0];
    // Merged into the newest list: a background import may have landed while the picker was open.
    setWorkspaces((list) => addFolders(list, [confirmed.path], () => id, nameOf, hostId, family).list);
    return made.list.find((w) => w.id === id) ?? null;
  };
  /** The Work bar of one thread: its project, every place it could run, and the actions there. */
  const tints = useMemo(() => hostTints(hostList.filter((h) => h.remote).map((h) => h.id)), [hostList]);
  // Redraw when any server connects or drops, so Work in, the picker and Project › never show a stale state.
  const serverIds = hostList.filter((h) => h.remote).map((h) => h.id).join(",");
  const subscribeServers = useCallback((changed: () => void) => {
    const offs = serverIds ? serverIds.split(",").map((id) => { try { return backend?.machines?.connection(id).subscribe(changed) ?? (() => {}); } catch { return () => {}; } }) : [];
    return () => offs.forEach((off) => off());
  }, [backend, serverIds]);
  useSyncExternalStore(subscribeServers, () => (serverIds ? serverIds.split(",").map((id) => { try { return backend?.machines?.connection(id).get().status.kind; } catch { return "gone"; } }).join(",") : ""));
  const workFor = (pane: Pane): WorkContext | undefined => {
    const here = workspaces.find((w) => w.id === pane.workspaceId);
    if (!here || !backend) return undefined;
    const hostId = workspaceHost(here);
    const tint = (id: string) => tints.get(id) ?? "";
    const seen = (id: string) => {
      try { const at = backend.machines?.connection(id).get().seenAt; return at ? new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : ""; } catch { return ""; }
    };
    const servers = hostList.filter((h) => h.remote);
    return {
      project: { id: here.id, name: here.name, path: chatFolder(pane, here), hostId, hostName: hostNameFor(hostId), tint: tint(hostId) },
      started: startedOf(pane),
      picker: pickerRows(workspaces, panes, here.id, offlineHost).map((row) => ({ row, hostName: hostNameFor(row.hostId), tint: tint(row.hostId), twin: twinPath(row.workspace, workspaces) })),
      workRows: workInRows(workspaces, ["local", ...servers.map((h) => h.id)], here, offlineHost).map((r) => ({ ...r, hostName: hostNameFor(r.hostId), tint: tint(r.hostId), seen: seen(r.hostId) })),
      servers: servers.map((h) => ({ id: h.id, name: h.name, tint: tint(h.id), offline: offlineHost(h.id) })),
      choose: (id) => { const target = latest.current.workspaces.find((w) => w.id === id); if (target) choose(pane, target); },
      newProject: (on = "local") => void projectOn(on, on === "local" ? `New project on ${LOCAL_HOST_NAME}` : `New project on ${hostNameFor(on)}`)
        .then((made) => { if (made) choose(pane, made); }, (error) => toast(String(error))),
      noProject: () => {
        const none = latest.current.workspaces.find((w) => !w.path && !w.hidden && workspaceHost(w) === "local" && w.name === "No project");
        if (none) { choose(pane, none); return; }
        const made: Workspace = { id: newId("ws"), name: "No project", path: "" };
        setWorkspaces((list) => [...list, made]);
        choose(pane, made);
      },
      copyOn: (on) => void projectOn(on, `Choose the folder for ${here.name} on ${hostNameFor(on)}. It's a separate copy from your Mac's; Deck doesn't copy files over`, here.name, workspaceFamily(here))
        .then((made) => { if (made) choose(pane, made); }, (error) => toast(String(error))),
      addServer: () => setConnectionDialog({ kind: "add" }),
      browseFile: () => backend.pickPath("file", "Attach a file"),
      pickerRequest: pickerRequests[pane.id],
      assistantName: assistantDisplayName(selectedAssistant?.name),
    };
  };
  /** The prompt's words and actions for the pane that asked. */
  const askFor = (pane: Pane) => {
    if (!moveAsk || moveAsk.paneId !== pane.id) return undefined;
    const to = moveAsk.to;
    const here = workspaces.find((w) => w.id === pane.workspaceId);
    if (!here) return undefined;
    return {
      stays: hostNameFor(workspaceHost(here)), project: to.name, host: hostNameFor(workspaceHost(to)), why: moveAsk.why,
      onNew: () => { setMoveAsk(null); addPane("chat", "Group chat", undefined, to.id); },
      onFork: moveAsk.why ? undefined : () => { setMoveAsk(null); void forkTo(pane, to); },
      onCancel: () => setMoveAsk(null),
    };
  };
  /** Project ›, in a thread's menu: every project, recent first; picking one moves an unstarted thread or asks. */
  const projectEntries = (pane: Pane): MenuEntry[] => {
    const ownership = ownerRefusal("move", pane.title, { outside: outside.current.has(pane.id), moving: moving.current.has(pane.id) });
    const here = workspaces.find((w) => w.id === pane.workspaceId);
    const rows = pickerRows(workspaces, panes, pane.workspaceId, offlineHost);
    const stays = startedOf(pane)
      ? `Picking one starts a new thread or a fork there. This thread stays on ${hostNameFor(here ? workspaceHost(here) : "local")}.`
      : "This thread hasn't started, so it moves to the one you pick.";
    return [
      ...rows.map((row) => ({
        key: row.workspace.id, label: row.workspace.name, side: row.hostId === "local" ? "" : hostNameFor(row.hostId),
        checked: row.current, disabled: !!ownership || (row.offline && !row.current), reason: ownership ?? (row.offline ? `${hostNameFor(row.hostId)} can't be reached.` : ""),
        onSelect: () => choose(pane, row.workspace),
      })),
      { key: "note", label: stays, note: true, separated: true },
    ];
  };

  /** What a server holds, for Edit connection: "2 threads and 1 project". */
  const hostUses = (hostId: string) => {
    const own = workspaces.filter((w) => workspaceHost(w) === hostId && !w.hidden);
    const threads = panes.filter((p) => p.kind === "chat" && own.some((w) => w.id === p.workspaceId) && !deleting.has(p.id)).length;
    const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
    return own.length || threads ? `${plural(threads, "thread")} and ${plural(own.length, "project")}` : "";
  };

  function reviewBackend(workspace: Workspace): Backend | null {
    const hostId = workspaceHost(workspace);
    try {
      if (hostId !== "local" && backend?.machines?.connection(hostId).get().status.kind !== "connected") return null;
      const route = hostBackend(hostId);
      if (route.host && route.host.connection.get().status.kind !== "connected") return null;
      return route;
    } catch { return null; }
  }
  const reviewedWorkspace = reviewProject && workspaces.find(workspace => !workspace.hidden && workspace.id === reviewProject.id && workspace.path === reviewProject.path && workspaceHost(workspace) === workspaceHost(reviewProject));
  const reviewRoute = reviewedWorkspace ? reviewBackend(reviewedWorkspace) : null;

  /** Run what was chosen in a project's ⋯ menu. */
  const runProjectMenu = (workspace: Workspace, action: ProjectMenuAction) => {
    if (action === "pin") setWorkspaces((list) => toggleProjectPin(list, workspace.id));
    else if (action === "edit") setRenameRequests((all) => ({ ...all, [workspace.id]: (all[workspace.id] ?? 0) + 1 }));
    else if (action === "code-review") setReviewProject(workspace);
    else if (action === "connection") setConnectionDialog({ kind: "edit", hostId: workspaceHost(workspace) });
    else if (action === "reveal") revealWorkspace(workspace);
    else if (action === "archive") {
      const own = panes.filter((p) => p.workspaceId === workspace.id && p.kind === "chat" && !p.archived && !deleting.has(p.id));
      archive(own, `Archived ${own.length} thread${own.length === 1 ? "" : "s"} in ${workspace.name}.`);
    } else if (action === "remove") removeWorkspace(workspace, true);
  };
  const projectMenuEntries = (workspace: Workspace): MenuEntry[] => {
    const route = reviewBackend(workspace);
    const attention = getReviewAttention(route, workspace.path);
    return projectMenuItems({
      reviewUnavailable: reviewUnavailable(route, workspace.path),
      pinned: workspace.pinned, remote: workspaceHost(workspace) !== "local", path: workspace.path,
      threads: panes.filter((p) => p.workspaceId === workspace.id && p.kind === "chat" && !p.archived && !deleting.has(p.id)).length,
    }).map((item) => ({
      ...item, key: item.action,
      icon: item.action === "code-review" ? <DeckIcon name="pull-request" size={14} /> : undefined,
      side: item.action === "code-review" && attention ? `${attention} need${attention === 1 ? "s" : ""} you` : undefined,
      onSelect: () => runProjectMenu(workspace, item.action),
    }));
  };

  const focusPane = (pane: Pane) => {
    setMainView({kind:"workspace"});
    setCreatingAssistant(false);
    // Opening a thread reads it, and brings it out of the archive.
    if(pane.archived)void syncWorkMeta(pane,{archived:false});
    if (!(pane as Pane & { assistantTaskId?: string }).assistantTaskId && (pane.closed || pane.unread || pane.archived)) setPanes((list) => list.map((p) => {
      if (p.id !== pane.id) return p;
      const { unread: _read, archived: _out, ...rest } = p;
      return { ...rest, closed: false };
    }));
    if ((pane as Pane & { assistantTaskId?: string }).assistantTaskId) setTaskPaneClosed(pane.id, false);
    setActiveWorkspace(pane.workspaceId);
    setSection(paneSection(pane));
    setPicking(false);
    setFocusedPane(pane.id);
    if (maximized && maximized !== pane.id) setMaximized(null);
    revealPane(pane.id);
  };
  // ---- Search Deck: open what a result points at ----
  const searchMachines = [{ id: "local", name: hostNameFor("local"), offline: false }, ...hostList.filter((h) => h.remote && h.id !== "local").map((h) => ({ id: h.id, name: h.name, offline: offlineHost(h.id) }))];
  const settingMatches = (query: string) => searchSettings(query, CATALOG_ENTRIES).slice(0, 20).map((entry) => ({ id: entry.id, label: entry.label, section: entry.section, sectionLabel: CATALOG_SECTIONS.find((sec) => sec.id === entry.section)?.label ?? entry.section }));
  const searchPort = (hostId: string): SearchPort | null => {
    if (!backend) return null;
    try {
      const route = hostBackend(hostId);
      return { supports: (capability) => route.supports?.(capability) === true, call: (cmd, args) => route.call(...([cmd, args] as unknown as Parameters<typeof route.call>)) };
    } catch { return null; }
  };
  const skillsBackend = (hostId: string) => { try { return backend ? hostBackend(hostId) : null; } catch { return null; } };
  const openSkills = (hostId: string) => {
    setSkillsHost(hostId);
    setSettingsOpen("extensions");
    setSettingsJump({ id: "extension-skills", nonce: Date.now() });
  };
  /** Undefined where the machine's Deck is too old to keep the person's own skills. */
  const skillCreator = (hostId: string) => {
    const on = skillsBackend(hostId);
    if (!on || !skillStudio(on).available()) return undefined;
    return () => { skillStudio(on).show("create"); openSkills(hostId); };
  };
  const openSearchPlace = (place: RecentPlace) => {
    const target = place.target, hostId = place.machineId;
    if (target.type === "setting") {
      const found = entryPlace(target.id);
      setSettingsOpen((found?.place ?? target.section) as SettingsSection);
      setSettingsJump({ id: found?.id ?? target.id, nonce: Date.now() });
      return;
    }
    setSettingsOpen(null);
    if (target.type === "project") {
      const workspace = workspaces.find((w) => workspaceHost(w) === hostId && w.path === target.path);
      if (!workspace) { toast(`${folderName(target.path)} isn't in the sidebar on this Mac. Add it to open it.`); return; }
      setOpenChat(null); setMainView({kind:"workspace"}); setCreatingAssistant(false);
      setActiveWorkspace(workspace.id);
      setWorkspaces((list) => setCollapsed(list, workspace.id, false));
      return;
    }
    if (target.type === "agent") {
      setOpenChat(null); setMainView({kind:"workspace"}); setCreatingAssistant(false); setSection("agents"); setPicking(false); setMaximized(null);
      return;
    }
    if (target.type !== "room" && target.type !== "message") { toast("Opening this kind of result comes in a later part of Search Deck."); return; }
    const message: MessageTarget | null = target.type === "message" ? target : null;
    // Search hides Assistant conversations until it can land on the exact reply; this covers a recent place saved before that.
    if (target.roomKind === "assistant") { toast("Assistant conversations can't be opened from search yet."); return; }
    const ask = () => { if (message) setReveal({ id: `${Date.now()}:${place.key}`, hostId, room: target.room, target: message }); };
    const hostOf = (pane: Pane) => { const w = workspaces.find((x) => x.id === pane.workspaceId); return w ? workspaceHost(w) : "local"; };
    const pane = viewPanes.find((p) => p.id === target.room && p.kind === "chat" && hostOf(p) === hostId);
    if (pane) { setOpenChat(null); focusPane(pane); ask(); return; }
    const row = findRoom(chats.catalog, hostId, target.room);
    if (!row) { toast(`${chats.machineName(hostId)} hasn't listed that thread yet. Try again once it's connected.`); return; }
    if (row.trashedAt) { toast("That thread is in Trash. Restore it from Trash to open it."); return; }
    if (row.kind === "work") { openWorkThread(row, row.id); ask(); return; }
    setMainView({kind:"workspace"}); setCreatingAssistant(false);
    setOpenChat({ hostId, room: row.id });
    ask();
  };
  const onRevealed = (id: string, changed: boolean) => {
    setReveal((current) => (current?.id === id ? null : current));
    if (changed) toast("Search Deck couldn’t verify the exact reply.");
  };
  const onCitationRevealed = (id: string, missing: boolean) => {
    setCitationReveal((current) => (current?.id === id ? null : current));
    if (missing) toast("Source unavailable.");
  };
  const openThreadCitation = (sourceHostId: string, sourceRoomId: string, target: ParsedThreadCitationLink) => {
    const hostId = sourceHostId || "local";
    const hostOf = (pane: Pane) => { const w = workspaces.find((x) => x.id === pane.workspaceId); return w ? workspaceHost(w) : "local"; };
    const knownRows: Array<{ id: string; hostId: string; parentId?: string; trashedAt?: number | null }> = [
      ...(chats.catalog.hosts[hostId]?.rooms ?? []).map((row) => ({ id: row.id, hostId: row.hostId, parentId: row.parentId, trashedAt: row.trashedAt })),
      ...viewPanes
        .filter((pane) => pane.kind === "chat" && !deleting.has(pane.id))
        .map((pane) => ({ id: pane.id, hostId: hostOf(pane), parentId: pane.parentId, trashedAt: null })),
    ];
    if (deleting.has(target.roomId) || !canNavigateThreadCitation(hostId, sourceRoomId, target.roomId, knownRows)) {
      toast("Source unavailable.");
      return;
    }
    const row = findRoom(chats.catalog, hostId, target.roomId);
    const pane = viewPanes.find((p) => p.id === target.roomId && p.kind === "chat" && hostOf(p) === hostId);
    if (!row && !pane) {
      toast("Source unavailable.");
      return;
    }
    if (row?.trashedAt) {
      toast("Source unavailable.");
      return;
    }
    if (pane && poppedIds.has(pane.id)) {
      toast("Close that thread's external window first.");
      return;
    }
    // Opening a Work thread takes it out of the archive, which following a link shouldn't do.
    if (pane ? pane.archived : row?.kind === "work" && row.archived) {
      toast("That thread is archived. Unarchive it to open it.");
      return;
    }
    // Expand parent fold if navigating to a hidden sub-thread.
    const parentId = cleanParentId(target.roomId, row?.parentId ?? pane?.parentId);
    if (parentId) {
      const folds = readSubThreadFolds();
      if (folds.delete(subThreadKey(hostId, parentId))) writeSubThreadFolds(folds);
    }
    const askReveal = () => {
      if (target.messageRef) {
        setCitationReveal({ id: `${Date.now()}:${target.roomId}:${target.messageRef}`, hostId, room: target.roomId, messageRef: target.messageRef });
      }
    };
    if (pane) {
      setOpenChat(null);
      focusPane(pane);
      askReveal();
      return;
    }
    if (row && row.kind === "work") {
      openWorkThread(row, row.id);
      askReveal();
      return;
    }
    if (row) {
      setMainView({ kind: "workspace" });
      setCreatingAssistant(false);
      setOpenChat({ hostId, room: row.id });
      askReveal();
    }
  };
  const createTaskWorkerThread = async (project:ProjectRef, profile:ParticipantConfig, assistant:AssistantRef) => {
    const workspace = resolveAssistantProject(project, workspaces, authenticatedProjectHost, canonicalProjectForWorkspace);
    if (!workspace || project.hostId !== assistant.hostId) throw new Error('Reconnect this project before choosing a worker.');
    const route = guardWorkspaceTaskBackend({verifiedHostId:assistant.hostId}, hostBackend(workspaceHost(workspace)));
    const threadId = newId('pane');
    await route.roomCreate(threadId, [profile], settings.newThread, project.cwd);
    setPanes(list => [...list, { id: threadId, workspaceId: workspace.id, kind: 'chat', assistantDraftFor: assistant, title: `${profile.display_name} · Task worker`, started: true, participants: [profile], options: settings.newThread }]);
    return threadId;
  };
  const openAssistantProjectCanvas = (project:ProjectRef) => {
    const workspace=resolveAssistantProject(project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace);
    if(!workspace){toast('Reconnect this project to open it.');return;}
    const destination=assistantProjectCanvasDestination(workspace,viewPanes,focusedPane,recentThreads,new Set([...deleting,...poppedIds]));
    if(destination.pane)focusPane(destination.pane);
    else {setMainView({kind:'workspace'});setCreatingAssistant(false);setActiveWorkspace(destination.workspaceId);setSection(destination.section);setFocusedPane(null);setPicking(true);}
    setMaximized(destination.maximized);
  };
  const openAdminTarget = (target:import("./generated/protocol").UiTarget) => {
    const assistant=selectedAssistant?.assistant;
    if(!assistant || !assistantHost)return;
    switch(target.kind){
      case 'assignProjects':
        if(target.assistantId===assistant.id){setAssignmentRequest({assistantId:assistant.id,hostId:assistant.hostId,nonce:Date.now()});navigateAssistant('projects');}
        break;
      case 'settings': setSettingsOpen('general');break;
      case 'agents': setMainView({kind:'workspace'});setSection('agents');break;
      case 'project': {
        const p=assistant.projects?.find(b=>b.project.cwd===target.path);
        if(p)openAssistantProjectCanvas(p.project);
        break;
      }
      case 'thread': {
        const row=findRoom(chats.catalog,assistantHost.routeHostId,target.threadId);
        if(row){openWorkThread(row,target.threadId,row);break;}
        const pane=viewPanes.find(p=>p.id===target.threadId && assistant.projects?.some(b=>b.project.workspaceId===p.workspaceId && b.project.hostId===assistant.hostId));
        if(pane)focusPane(pane);
        else {void chats.refresh(assistantHost.routeHostId);setPendingAdminThread({id:target.threadId,owner:assistant.id,host:assistantHost.routeHostId});}
        break;
      }
    }
  };
  const navigateAdminRef=useRef(openAdminTarget);
  navigateAdminRef.current=openAdminTarget;
  useEffect(()=>{
    let active=true;
    const unsubscribe=assistantBackend?.onAssistantNavigate?.(event=>{
      if(active && event.assistantId===selectedAssistant?.assistant?.id)navigateAdminRef.current(event.target);
    });
    return ()=>{active=false;void unsubscribe?.then(stop=>stop());};
  },[assistantBackend,selectedAssistant?.assistant?.id]);
  useEffect(()=>{
    if(!pendingAdminThread)return;
    if(pendingAdminThread.owner!==selectedAssistant?.assistant?.id || pendingAdminThread.host!==assistantHost?.routeHostId){setPendingAdminThread(null);return;}
    const row=findRoom(chats.catalog,pendingAdminThread.host,pendingAdminThread.id);
    if(row){setPendingAdminThread(null);navigateAdminRef.current({kind:'thread',threadId:row.id});}
  },[pendingAdminThread,chats.catalog,selectedAssistant?.assistant?.id,assistantHost?.routeHostId]);
  // Window events for pop-outs arrive between renders; they need the newest focus.
  popoutLive.current.openTaskProject = openAssistantProjectCanvas;
  popoutLive.current.createTaskWorker = createTaskWorkerThread;
  popoutLive.current.keepTaskThread = (project, id) => {
    const workspace = resolveAssistantProject(project, workspaces, authenticatedProjectHost, canonicalProjectForWorkspace);
    const pane = workspace && viewPanes.find(pane => pane.id === id && pane.workspaceId === workspace.id);
    if (pane) keepAssistantThread(pane); else toast('Reconnect this task conversation before keeping it.');
  };
  popoutLive.current.openTaskThread = (project, id) => {
    const workspace = resolveAssistantProject(project, workspaces, authenticatedProjectHost, canonicalProjectForWorkspace);
    const pane = workspace && viewPanes.find(pane => pane.id === id && pane.workspaceId === workspace.id);
    if (pane) focusPane(pane); else toast('Reconnect this project to open its worker conversation.');
  };
  popoutLive.current.focusPane = focusPane;
  const openDashboard = (id: string, destination?: DashboardDestination) => {
    const pane = listed.find((item) => item.id === id && (item.kind === "chat" || item.kind === "terminal"));
    if (!pane || deleting.has(id)) return;
    if (!destination) { focusPane(pane); return; }
    if (poppedIds.has(id)) { toast("Close its external pane to return it to Deck."); return; }
    if (destination.kind === "external") { popOutPane(id); return; }
    if (destination.kind !== "new" && destination.kind !== "pane") return;
    const targetSection = paneSection(pane);
    const next = dashboardArrangement(targetSection);
    const targetId = destination.kind === "pane" ? destination.paneId : undefined;
    if (destination.kind === "pane" && (!targetId || !next.order.includes(targetId))) { toast("That pane is no longer available."); return; }
    const placed = { ...next, order: placeInOrder(next.order, pane.id, targetId) };
    setArrangements((all) => ({ ...all, [layoutKey(null, targetSection)]: placed }));
    focusPane(pane);
    setMaximized(null);
    revealPane(pane.id);
  };
  popoutLive.current.openDashboard = openDashboard;

  // Where the deck starts, for things that expand to the full window (the
  // Preview pane, the artifacts panel). Kept current as the title bar wraps.
  const deckTopWatch = useRef<ResizeObserver | null>(null);
  useEffect(() => {
    const body = bodyRef.current;
    if (!body || deckTopWatch.current) return;
    const set = () => document.documentElement.style.setProperty("--deck-top", `${body.getBoundingClientRect().top}px`);
    set();
    deckTopWatch.current = new ResizeObserver(set);
    deckTopWatch.current.observe(body);
  });
  useEffect(() => () => deckTopWatch.current?.disconnect(), []);

  // Deck shortcuts, caught before a terminal or the composer sees them. See shortcuts.ts.
  const onShortcut = useRef<(event: KeyboardEvent) => void>(() => {});
  onShortcut.current = (event) => {
    const action = shortcutFor(event, /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent));
    if (!action || question || closingQuestion) return;
    event.preventDefault();
    event.stopPropagation();
    if (action.kind === "settings") { setSettingsOpen((open) => (open ? null : "general")); return; }
    if (action.kind === "search") { setRailOpen(true); setSearchFocus((n) => n + 1); return; }
    if (action.kind === "assistant") {
      if (assistants.selected) openAssistant(assistants.selected);
      else setCreatingAssistant(true);
      return;
    }
    // Any other deck shortcut is about the deck, so it closes settings first.
    setSettingsOpen(null);
    if (action.kind === "section") { setMainView({kind:"workspace"});setCreatingAssistant(false);setSection(action.section); setPicking(false); setMaximized(null); }
    else if (action.kind === "new_terminal") { if (current) { setSection("code"); setNewMenuRequest((n) => n + 1); } }
    else if (action.kind === "new_thread") { if (current) addPane("chat", "Group chat"); }
    else if (action.kind === "next_attention") {
      const next = [...attentionItems].sort((a, b) => urgency(a.signal.kind) - urgency(b.signal.kind) || b.signal.at - a.signal.at)[0];
      if (next?.paneId.startsWith("apex-monitor:")) openApexAgent(next.paneId.slice("apex-monitor:".length), true);
      else if (next?.paneId.startsWith("apex-task:")) openApexAgent(next.paneId.slice("apex-task:".length), true);
      else {
        const pane = next && viewPanes.find((p) => p.id === next.paneId);
        if (pane) focusPane(pane);
      }
    } else if (action.kind === "cycle_pane") {
      const next = cyclePane(arrangement.order.filter((id) => shown.some((p) => p.id === id)), focusedPane, action.step);
      if (next) { setFocusedPane(next); if (maximized) setMaximized(next); revealPane(next); }
    } else if (action.kind === "thread") {
      // ⌥⌘R, ⌥⌘P, ⇧⌘U and ⇧⌘A act on the thread in use, as its ⋯ menu would.
      const pane = panes.find((p) => p.id === focusedPane && p.kind === "chat");
      if (pane && action.action === "project") setPickerRequests((all) => ({ ...all, [pane.id]: (all[pane.id] ?? 0) + 1 }));
      else if (pane) runPaneMenu(pane, action.action, "head");
    } else if (action.kind === "maximize") {
      if (focusedPane && visiblePanes.some((p) => p.id === focusedPane)) setMaximized((m) => (m === focusedPane ? null : focusedPane));
    } else if (action.kind === "side_panel_full") {
      setSidePanelFull(!(panel.open && panel.full));
    } else if (action.kind === "toggle_terminal_tool") {
      setPanel((current) => {
        const term = current.tabs.find((t) => t.kind === "terminal");
        const showing = term && current.open && current.active === term.id;
        if (showing) return closePanel(current);
        return openTab(current, "terminal", Date.now());
      });
    }
  };
  useEffect(() => {
    const key = (event: KeyboardEvent) => onShortcut.current(event);
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, []);

  /** Card saves settle before quitting; session writes keep their one-second fallback. */
  const settleSaves = () => {
    const sessionSave = Promise.race([saveQueue.current.catch(() => {}), new Promise((done) => setTimeout(done, 1000))]);
    return Promise.allSettled([sessionSave, flushAnswerStores()]);
  };
  /** Refused while another window holds unsaved edits. */
  const quitNow = () => {
    if (!backend) return;
    void settleSaves().then(() => backend.quitApp()).catch((error) => toast(`Deck didn't quit: ${ipcWords(error)}`));
  };

  /** Asks each question in turn, then runs `go`; cancelling any one stops there. */
  const askInTurn = ([next, ...later]: Ask[], go: () => void) => {
    if (next) setQuestion({ ...next, onConfirm: () => askInTurn(later, go) });
    else go();
  };

  /** Agents, terminals and personal Assistant work on this Mac (an assistant elsewhere's commands included) that quitting, or installing an update, would end. */
  const busyHere = () => {
    const nameOf = (workspaceId: string) => workspaces.find((w) => w.id === workspaceId)?.name ?? "";
    return [
      ...stillRunning(
        listed.filter((p) => p.kind === "terminal" && workspaces.some(w => w.id === p.workspaceId && workspaceHost(w) === "local")).map((p) => ({ title: p.title, workspace: nameOf(p.workspaceId), agent: Boolean(p.agent), exited: !isRunning(runs[p.id]), status: statusOf(p) })),
        listed.filter((p) => p.kind === "chat" && !deleting.has(p.id) && workspaces.some(w => w.id === p.workspaceId && workspaceHost(w) === "local")).map((p) => ({ title: p.title, workspace: nameOf(p.workspaceId), status: threadStatus[p.id] })),
      ),
      ...assistantsRunning(assistants.assistants, assistants.localHostId),
    ];
  };

  // "Restart to update": Deck exits without the file editor's unload warning, so
  // unsaved edits are asked about first. The install stops this Mac's background
  // service, so busy agents are asked about even when an ordinary quit would leave
  // them be. Deck quits from main once the update is queued; a refusal keeps it open.
  const restartToUpdate = () => {
    askInTurn(restartQuestions(unsavedEditName(), busyHere()), () => {
      void settleSaves().then(() => updateActions.restart()).catch((error) => toast(`The update didn't start: ${ipcWords(error)}`));
    });
  };

  // Asked to quit: the window's close button, ⌘W, ⌘Q or Quit in the app menu.
  // The desktop shell holds the quit until this answers (see quit.rs). Deck exits
  // without the file editor's unload warning, so unsaved edits are asked about first.
  const onQuitRequest = useRef<(request: number) => void>(() => {});
  onQuitRequest.current = (request) => {
    if (!backend) return;
    void backend.quitHeard(request).catch(() => {});
    askInTurn(quitQuestions(unsavedEditName(), busyHere(), backend.quitStopsWork), quitNow);
  };
  // The Electron app's menu: Settings… (⌘,) is a menu item there, so the key never reaches the window.
  useEffect(() => {
    if (!backend?.onMenu) return;
    let stop: (() => void) | undefined;
    let live = true;
    backend.onMenu((action) => {
      if (action === "settings") setSettingsOpen((open) => (open ? null : "general"));
      if (action === "hosts") setSettingsOpen("hosts");
      if (action === "updates") setSettingsOpen("about");
    }).then((unlisten) => (live ? (stop = unlisten) : unlisten()));
    return () => { live = false; stop?.(); };
  }, [backend]);
  useEffect(() => {
    if (!backend) return;
    let stop: (() => void) | undefined;
    let live = true;
    backend.onQuitRequested((request) => onQuitRequest.current(request)).then((unlisten) => (live ? (stop = unlisten) : unlisten()));
    return () => { live = false; stop?.(); };
  }, [backend]);

  const toolContextKey = assistantMonitors.map((monitor) => `${monitor.workspaceId}:${monitor.hostId}:${monitor.cwd}:${monitor.conversationId}:${monitor.threads.join(',')}`).sort().join('|');
  const [serversByLane, setServersByLane] = useState<Record<string, (ToolServer & { agent: string })[]>>({});
  const [serverStatusByLane, setServerStatusByLane] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!backend) return;
    let live = true;
    const load = async () => {
      const next: Record<string, (ToolServer & { agent: string })[]> = {};
      const statuses: Record<string, string> = {};
      for (const monitor of assistantMonitors) {
        const all: (ToolServer & { agent: string })[] = [];
        try {
          const route = hostBackend(monitor.hostId);
          const current = await route.call<ProjectMonitor | null>('monitor_get', { workspaceId: monitor.workspaceId });
          if (!current || current.cwd !== monitor.cwd || current.hostId !== monitor.hostId || current.conversationId !== monitor.conversationId) throw new Error('Project assignment changed.');
          for (const roomId of current.threads) {
            const room = await route.roomState?.(roomId);
            for (const participant of room?.snapshot.participants ?? []) {
              const found = await route.listToolServers(roomId, participant.id);
              all.push(...found.map((server) => ({ ...server, agent: participant.id })));
            }
          }
          next[monitor.workspaceId] = all.filter((server, index) => all.findIndex((other) => other.agent === server.agent && other.token === server.token) === index);
          statuses[monitor.workspaceId] = current.threads.length ? (all.length ? '' : 'The selected project chats have no tools available.') : 'Select a saved project chat in Sources to use its tools.';
        } catch (error) {
          next[monitor.workspaceId] = [];
          statuses[monitor.workspaceId] = `Could not load tools for this project: ${String(error instanceof Error ? error.message : error)}`;
        }
      }
      statuses.personal = 'Personal assistant integrations are managed in Connections; direct tool commands are unavailable in this lane.';
      if (live) { setServersByLane(next); setServerStatusByLane(statuses); }
    };
    void load();
    return () => { live = false; };
  }, [backend, toolContextKey, hostList]);

  if (!backend) return (
    <div className="loading">
      <img className="loading-mark" src="/branding/mark.svg" alt="Apex Deck" width="72" height="72" />
      <span>{storageError || (window.apexDeck ? statusWords(link.status, link.host, Date.now()) : "Starting…")}</span>
      {!storageError && (link.status.kind === "reconnecting" || link.status.kind === "failed") && link.status.reason && <small className="loading-reason">{link.status.reason}</small>}
      {/* Nothing else is on screen yet, so the way back to this Mac is here. */}
      {!storageError && window.apexDeck && (link.status.kind === "reconnecting" || link.status.kind === "failed") && (
        <div className="loading-actions">
          <button onClick={() => connection.retryNow()}>Try now</button>
        </div>
      )}
    </div>
  );

  let creationBackend: Backend | null = backend;
  try { if (current) creationBackend = backendFor({ workspaceId: current.id } as Pane); } catch { creationBackend = null; }
  const apexWorkspace = typeof apexAgentWorkspace==='string' ? workspaces.find(w=>w.id===apexAgentWorkspace)??null : apexAgentWorkspace ? resolveAssistantProject(apexAgentWorkspace,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace) : null;
  let apexAgentBackend: Backend | null = null;
  try { if (apexWorkspace) apexAgentBackend = hostBackend(workspaceHost(apexWorkspace)); } catch { apexAgentBackend = null; }
  const apexMonitorChange = apexWorkspace ? guardedMonitorChange({
    workspaceId: apexWorkspace.id, hostId: workspaceHost(apexWorkspace), cwd: apexWorkspace.path, version: monitorOwnerVersion(apexWorkspace.id),
  }) : undefined;
  const monitorPollers = [...new Set(workspaces.map((workspace) => workspaceHost(workspace)))].flatMap((hostId) => {
    try { return [{ hostId, backend: hostBackend(hostId), version: monitorHostVersion(hostId) }]; } catch { return []; }
  });
  const picker = (pickerAgents: AgentInfo[]) => (
    <div className="picker">
      <div className="empty-emblem"><DeckIcon name={section === "threads" ? "chat" : "spark"} size={30} /></div>
      <span className="eyebrow">{current?.name} / {section === "threads" ? "Threads" : "Code"}</span>
      <h2>{section === "threads" ? "Great work starts with a conversation." : "Your next idea. Ready to run."}</h2>
      <p className="muted">{section === "threads" ? "Bring your agents into one conversation. Chats are saved automatically." : `Run your coding tools side by side in ${current?.name}.`}</p>
      <div className={`picker-grid ${section === "threads" ? "single" : ""}`}>
        {section === "code" && pickerAgents.filter((agent) => providerEnabled(agent.key, disabledProviders)).map((agent) => (
          <button key={agent.key} disabled={!agent.found} onClick={() => addPane("terminal", agent.label, agent.key)} title={agent.found ? `Runs ${agent.program}` : `${agent.program} was not found on this computer`}>
            <strong>{agent.label}</strong>
            <span>{agent.found ? agent.program : "not installed"}</span>
          </button>
        ))}
        {section === "code" && <button onClick={() => addPane("terminal", "Terminal")}>
          <strong>Terminal</strong>
          <span>your shell</span>
        </button>}
        {section === "threads" && <button className="accent" onClick={() => addPane("chat", "Group chat")}>
          <span className="picker-action-icon"><DeckIcon name="chat" size={22} /></span>
          <strong>Start a group chat</strong>
          <span>Different models. One shared conversation.</span>
          <DeckIcon name="arrow" />
        </button>}
      </div>
      <p className="picker-note">{section === "threads" ? "Choose your models inside the thread. Pick who answers with @mentions." : "Each terminal runs independently in your project folder."}</p>
      {visiblePanes.length > 0 && (
        <button className="ghost" onClick={() => setPicking(false)}>
          Back to panes
        </button>
      )}
    </div>
  );

  return (
    <div className={`app${mainView.kind==='assistant'||creatingAssistant?' assistant-active':''}`}>
      <header className="titlebar">
        {/* Three groups: the two sides take equal room, so the section tabs sit at the centre. */}
        <div className="titlebar-start">
        <span className="brand">
          <img className="brand-mark" src="/branding/mark.svg" alt="" width="28" height="28" />
          Apex Deck
        </span>
        <button className="icon" aria-expanded={railOpen} onClick={() => setRailOpen((open) => !open)} aria-label={railOpen ? "Hide workspaces" : "Show workspaces"} title={railOpen ? "Hide workspaces" : "Show workspaces"}>
          <DeckIcon name="sidebar" />
        </button>
        {backend.demo && <span className="badge" title="Browser preview only. Terminals and model replies are simulated.">Preview mode</span>}
        </div>
        <SectionNavigation section={mainView.kind==='workspace'&&!creatingAssistant?section:null} flags={sectionFlags} onOpen={openAttention} onMarkReadySeen={() => setAttention(clearReady)} onDecide={decideApproval} onChange={(next) => { setOpenChat(null); setMainView({kind:"workspace"}); setCreatingAssistant(false); setSettingsOpen(null); setSection(next); setPicking(false); setMaximized(null); }} />
        <div className="titlebar-end" style={reviewProject ? { visibility: "hidden" } : undefined}>
        <LayoutPicker value={arrangement.mode} disabled={section === "agents" || visiblePanes.length < 2} onSelect={arrange} />
        {(section === "code" || section === "threads") && <button className="icon" onClick={closeAllPanes} disabled={!deckShown || visiblePanes.length === 0} aria-label="Close all panes"
          title={section !== "threads" ? "Close all panes" : visiblePanes.some((pane) => pane.kind === "preview") ? "Close all panes (threads stay in the list, previews don't)" : "Close all panes (threads stay in the list)"}><DeckIcon name="close-all" /></button>}
        {section === "agents" && <button className="primary titlebar-new" onClick={() => setNewAgentRequest((n) => n + 1)}>+ New agent</button>}
        {section !== "agents" && creationBackend && <HostAgents backend={creationBackend} agents={agents}>{hostAgents => <NewMenu
          section={section}
          label="+ New ▾"
          disabled={!current}
          agents={hostAgents}
          disabledProviders={disabledProviders}
          hasPanes={visiblePanes.length > 0}
          onShowPicker={() => setPicking(true)}
          onPick={(item) => addPane(item.kind, item.kind === "chat" ? "Group chat" : item.label, item.agent)}
          onManageProviders={() => setSettingsOpen("providers")}
          openRequest={newMenuRequest}
          where={current ? `${current.name} on ${hostNameFor(workspaceHost(current))}` : ""}
        />}</HostAgents>}
        <button ref={detailsToggle} className="icon" onClick={() => detailsOpen ? closeDetails() : setDetailsOpen(true)} aria-label={detailsOpen ? "Hide side panel" : "Show side panel"} title={detailsOpen ? "Hide side panel" : "Show side panel"} aria-expanded={detailsOpen} aria-controls="thread-details"><DeckIcon name="sidebar" /></button>
        </div>
      </header>

      {monitorPollers.map(({ hostId, backend: hostRoute, version }) => <HostMonitors key={hostId} hostId={hostId} backend={hostRoute} getVersion={monitorHostVersion} onMonitors={acceptHostMonitors(version)} />)}
      {migrationNotice && <div className="connection-banner" role="status">{migrationNotice}<button onClick={() => setMigrationNotice("")}>Dismiss</button></div>}
      <UpdateNotices updates={updates} onRestart={restartToUpdate} />
      {newChatOpen && <NewChatDialog chats={chats} onClose={() => setNewChatOpen(false)} onStarted={(row) => { setNewChatOpen(false); setMainView({kind:"workspace"}); setCreatingAssistant(false); setOpenChat({ hostId: row.hostId, room: row.id }); }} />}
      {storageError && <div className="storage-error" role="alert">{storageError}</div>}
      {appearanceStudio.pending.length > 0 && settingsOpen !== "appearance" && <AppearanceDraftBar studio={appearanceStudio} settings={settings} systemDark={systemDark} onResume={resumeAppearance} />}
      <div className={`body${reviewProject ? " project-review-open" : ""}${sidePanelFull && !chatShown ? " right-panel-expanded" : ""}${planStacked && !chatShown ? " plan-stacked" : ""}`} ref={bodyRef}>
        {railVisible && (
          <ProjectSidebar
            onLauncherError={toast}
            search={backend ? <SearchDeck machines={searchMachines} portOf={searchPort} settings={settingMatches} onOpen={openSearchPlace} focusRequest={searchFocus}
              shortcut={/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent) ? "⌘P" : "Ctrl+Shift+P"} /> : undefined}
            backend={backend}
            assistants={assistants.roster}
            assistantStatusFor={ref=>{const summary=assistants.roster.find(item=>assistantIdentityKey(item.ref)===assistantIdentityKey(ref));return assistantStatus({offline:summary?.offline??false,paused:summary?.paused??false,personalTasks:summary?.personalTasks??[],delegatedTasks:summary?delegatedTasksForAssistant(currentAssistantRegistry.owners,ref,summary.projects):[]});}}
            assistantBackend={ref=>{const host=assistants.hosts.find(host=>host.hostId===ref.hostId);if(!host)return undefined;try{return hostBackend(host.routeHostId);}catch{return undefined;}}}
            selectedAssistant={mainView.kind==='assistant'?mainView.assistant:null}
            floatingAssistant={floatControls.visible?assistantFloat?.ref:null}
            rosterProblem={rosterMessage(assistants.assistants,assistants.hosts)}
            onOpenAssistant={ref=>{setOpenChat(null);openAssistant(ref);}}
            onPopOutAssistant={window.apexDeck?.popout?ref=>{const lane=assistants.lane(ref);if(lane)void floatControls.open(ref,lane.name).catch(error=>toast(String(error instanceof Error?error.message:error)));}:undefined}
            onCreateAssistant={()=>{setOpenChat(null);setCreatingAssistant(true);setMainView({kind:'workspace'});}}
            chats={<ChatRail chats={chats} openKey={openChat ? chatKey(openChat) : null} onNew={() => setNewChatOpen(true)} onOpen={(row) => { setMainView({kind:"workspace"}); setCreatingAssistant(false); setSettingsOpen(null); setOpenChat({ hostId: row.hostId, room: row.id }); }} />}
            trash={<ThreadTrash chats={chats} onRestore={restoreTrashedThread} />}
            scheduled={scheduled}
            onOpenScheduled={(roomId) => { const pane = viewPanes.find((p) => p.id === roomId && p.kind === "chat"); if (pane) { setOpenChat(null); setMainView({ kind: "workspace" }); focusPane(pane); } }}
            section={section}
            panes={assistantSidebarPanes(viewPanes,currentAssistantRegistry,keptAssistantThreads)}
            workspaces={workspaces}
            deleting={deleting}
            activeWorkspace={reviewProject?.id ?? activeWorkspace}
            focusedPane={focusedPane}
            hosts={hostList}
            attention={attention}
            monitorAttention={monitorSignalsByWorkspace}
            threadStatus={threadStatus}
            statusOf={statusOf}
            programOf={programOf}
            paneRename={railRename}
            workspaceRename={renameRequests}
            paneMenu={(pane) => paneMenuEntries(pane, "rail")}
            projectMenu={projectMenuEntries}
            onReview={setReviewProject}
            reviewBackend={reviewBackend}
            onOpenPane={pane=>{setOpenChat(null);setMainView({kind:"workspace"});focusPane(pane);}}
            onTogglePin={(pane) => { if (!(pane as Pane & { assistantTaskId?: string }).assistantTaskId) runPaneMenu(pane, "pin", "rail"); }}
            showPulls={settings.threadPulls}
            onOpenPull={(pull) => openInBrowser(pullUrl(pull))}
            onRenamePane={(id, title) => { if (viewPanes.find((pane) => pane.id === id && (pane as Pane & { assistantTaskId?: string }).assistantTaskId)) setTaskPaneTitle(id, title); else renamePane(id, title); }}
            onRenameWorkspace={(id, name) => void renameProject(id, name)}
            onProjectClick={(workspace) => {
              if (reviewProject && workspace.path) { setReviewProject(workspace); return; }
              setOpenChat(null);
              setMainView({kind:"workspace"});
              setActiveWorkspace(workspace.id);
              setWorkspaces((list) => setCollapsed(list, workspace.id, !workspace.collapsed));
            }}
            onProjectPin={(workspace) => setWorkspaces((list) => toggleProjectPin(list, workspace.id))}
            onReorderProject={(source, target, after) => setWorkspaces(list => reorderProject(list, source, target, after))}
            onNewIn={newIn}
            onAddWorkspace={(hostId) => addWorkspace(undefined, hostId)}
            onManageHosts={() => setSettingsOpen("hosts")}
            appearanceOpen={settingsOpen === "appearance"}
            settingsOpen={settingsOpen !== null && settingsOpen !== "appearance"}
            onOpenAppearance={() => setSettingsOpen((open) => open === "appearance" ? null : "appearance")}
            onOpenSettings={() => setSettingsOpen((open) => open ? null : "general")}
            appearanceDraftCount={settingsOpen ? 0 : appearanceStudio.pending.length}
            onRestore={restoreArchived}
            style={sidebarWidths.rail === null ? undefined : { width: sidebarWidths.rail }}
          />
        )}
        {railVisible && (
          <SidebarHandle
            which="rail"
            width={sidebarWidths.rail}
            measure={() => bodyRef.current?.querySelector<HTMLElement>(".rail")?.getBoundingClientRect().width ?? SIDEBAR_DEFAULT.rail}
            onChange={setSidebarWidth("rail")}
            onActive={setResizing}
          />
        )}

        <main ref={canvasRef} className={`canvas section-${section}`} inert={sidePanelFull && !chatShown ? true : undefined} aria-hidden={sidePanelFull && !chatShown ? true : undefined}>
          {chatShown && (openChatRow
            ? <TalkOnlyChat onManageSkills={() => openSkills(openChat!.hostId)} onCreateSkill={skillCreator(openChat!.hostId)} onOpenChat={id => setOpenChat({hostId:openChat!.hostId,room:id})} incomingQuotes={waitingQuotes[subThreadKey(openChat!.hostId, openChat!.room)]?.[0]} onIncomingQuotesTaken={onIncomingQuotesTaken} onQueueQuote={(id, quote) => queueQuote(openChat!.hostId, id, quote)} settings={settings} agents={agents} profiles={profiles} onProfilesChange={saveAgents} key={chatKey(openChat!)} row={openChatRow} chats={chats} onClose={() => setOpenChat(null)}
                draft={chatDrafts.current[chatKey(openChat!)] ?? ""} onDraft={(text) => { chatDrafts.current[chatKey(openChat!)] = text; }}
                onOpenWork={openWorkThread} reveal={reveal && reveal.room === openChat!.room && reveal.hostId === openChat!.hostId ? reveal : undefined} onRevealed={onRevealed}
                citationReveal={citationReveal && citationReveal.room === openChat!.room && citationReveal.hostId === openChat!.hostId ? citationReveal : undefined} onCitationRevealed={onCitationRevealed}
                onOpenThreadCitation={(target) => openThreadCitation(openChat!.hostId, openChat!.room, target)} />
            : <div className="picker"><p role="status">Opening the chat…</p><button onClick={() => setOpenChat(null)}>Close</button></div>)}
          <div className="workspace-canvas-content" style={{display:mainView.kind==='workspace'&&!creatingAssistant&&!chatShown?'flex':'none'}} inert={mainView.kind!=='workspace'||creatingAssistant||chatShown?true:undefined}>
          {section === "agents" && <AgentsSection agents={agents} backend={backend} profiles={profiles} disabledProviders={disabledProviders} onChange={saveAgents} addRequest={newAgentRequest} voiceSettings={settings.voice} />}
          {section === "library" && <LibraryView machines={[{ id: "local", name: hostNameFor("local"), offline: false }, ...hostList.filter((h) => h.remote).map((h) => ({ id: h.id, name: h.name, offline: offlineHost(h.id) }))]}
            backendOf={(id) => backend ? hostBackend(id) : null} threads={listed} workspaces={workspaces} onOpenThread={(room) => { const pane = viewPanes.find((p) => p.id === room); if (pane) focusPane(pane); }} />}
          {(section === "code" || section === "threads") && !current && (
            <div className="picker">
              <img className="welcome-logo" src="/branding/mark.svg" alt="" width="80" height="80" />
              <span className="eyebrow">Your workspace for what's next</span>
              <h2>One deck. Every perspective.</h2>
              <p className="muted">Bring your models, conversations, and terminals together. Start with a project folder and make it yours.</p>
              <button className="primary" onClick={addWorkspace}>
                <DeckIcon name="folder" /> Add a workspace <DeckIcon name="arrow" size={16} />
              </button>
              <button onClick={trySample}>Try a sample thread</button>
              <span className="muted welcome-note">Scripted agents. No keys needed.</span>
              <div className="welcome-capabilities"><span>01 / Agents</span><span>02 / Code</span><span>03 / Threads</span></div>
            </div>
          )}
          {(section === "code" || section === "threads") && current && (picking || visiblePanes.length === 0) && (creationBackend
            ? <HostAgents backend={creationBackend} agents={agents}>{picker}</HostAgents>
            : <div className="picker"><p>This workspace's machine is unavailable.</p></div>)}

          {/* Hydrated panes stay mounted across workspace switches and closes.
              Historical closed panes wait until they are opened. */}
          <div className={`grid ${resizing ? "resizing-sidebar" : ""}`} style={{ display: section !== "agents" && current && !picking && visiblePanes.length > 0 ? "block" : "none" }}>
            <PaneMap arrangement={arrangement} mounted={mountedPanes.map(pane => pane.id)} borrowed={composerBorrowed} onArrangement={setArrangement} active={targetOnly ? [targetOnly] : multiOn && multiDraft.selected.length ? multiDraft.selected : focusedPane ? [focusedPane] : []}
              maximized={maximized && visiblePanes.some(pane => pane.id === maximized) ? maximized : null} onRestore={() => setMaximized(null)} onVisiblePanes={onVisiblePanes} onTargetOnly={setMapTargetOnly} handle={paneMap}
              onPopOut={(id, x, y) => { void popOutPane(id, { x: Math.round(x - 380), y: Math.round(y - 60), width: 760, height: 560 }); }}
              renderPane={(id, rect, onScreen) => {
              const pane = listed.find(pane => pane.id === id);
              if (!pane) return null;
              const visible = !reviewProject && onScreen && shown.some((p) => p.id === pane.id);
              const status = statusOf(pane);
              const workspace = workspaces.find((w) => w.id === pane.workspaceId);
              let paneBackend: Backend | null = null; let destinationError = "";
              try { paneBackend = backendFor(pane); } catch (error) { destinationError = String(error); }
              // The thread's own goal or loop pill already says this in the same header.
              const runnerNews = runnerAsk(openRunners[pane.id] ?? null)?.short;
              return (
                <section
                  key={pane.id}
                  data-pane-id={pane.id} data-host-id={(pane as Pane & { hostId?: string }).hostId ?? (workspace ? workspaceHost(workspace) : "missing")}
                  className={`pane ${pane.id === focusedPane ? "focused" : ""} ${multiOn && multiDraft.selected.includes(pane.id) ? "multi-selected" : ""} ${multiFlashes.includes(pane.id) ? "multi-flash" : ""}`}
                  style={rect && !poppedIds.has(pane.id) ? { position: "relative", width: "100%", height: "100%" } : { display: "none" }}
                  onMouseDown={(event) => {
                    const target = event.target instanceof Element ? event.target : null;
                    const modified = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent) ? event.metaKey : event.ctrlKey;
                    const control = target?.closest('button, a, input, textarea, select, [contenteditable]:not([contenteditable="false"]), [role="button"]:not(.pane-title), [role="link"]');
                    const eligible = target?.closest(".pane-head") || target?.matches(".transcript");
                    if (modified && event.button === 0 && !control && eligible && pane.kind === "chat" && !poppedIds.has(pane.id) && !window.getSelection()?.toString()) {
                      event.preventDefault();
                      if (!multiAllowed) return;
                      if (batches.failed.length) { toast("Retry or discard the failed batch first. Your own draft is kept."); return; }
                      if (!multiDraft.current().doc.some(line => line.some(token => token.kind !== "text" || token.text.trim()))) {
                        if (composerTarget && composerTarget.id !== pane.id) multiDraft.toggle(composerTarget.id, (composerTarget as Pane & {hostId?:string}).hostId ?? paneDestination(composerTarget, workspaces).hostId);
                      }
                      multiDraft.toggle(pane.id, (pane as Pane & {hostId?:string}).hostId ?? (workspace ? workspaceHost(workspace) : "missing"));
                    } else if (!modified && multiAllowed && multiDraft.current().on && !multiDraft.current().doc.some(line => line.some(token => token.kind === "thread" && token.paneId === pane.id))) multiDraft.exit();
                    setFocusedPane(pane.id); setActiveWorkspace(pane.workspaceId);
                    if (pane.unread && !(pane as Pane & { assistantTaskId?: string }).assistantTaskId) setPanes(list => setUnread(list, pane.id, false));
                  }}
                >
                  <PaneHead pane={pane} workspace={workspace} status={status} attention={attention[pane.id]?.note === runnerNews || (status === "working" && !attention[pane.id]?.blocking) ? undefined : attention[pane.id]}
                    route={routeFor(pane.id)}
                    statusText={pane.kind === "chat" ? threadStatus[pane.id]?.text ?? "" : pane.kind === "preview" ? previewStatus[pane.id] ?? "" : status === "working" ? workingFor(runStart.current.get(pane.id) ?? Date.now(), Date.now()) : stateWord(runs[pane.id], false)}
                    server={servers[pane.id]} host={paneBackend?.host ?? null} maximized={maximized === pane.id}
                    projectTitle={workspace ? `${workspace.name}${((pane as Pane & { hostId?: string }).hostId ?? workspaceHost(workspace)) === "local" ? "" : ` on ${hostNameFor((pane as Pane & { hostId?: string }).hostId ?? workspaceHost(workspace))}`}${chatFolder(pane, workspace) ? ` · ${chatFolder(pane, workspace)}` : ""}` : undefined}
                    projectTint={tints.get((pane as Pane & { hostId?: string }).hostId ?? (workspace ? workspaceHost(workspace) : "local"))}
                    hostTint={paneBackend?.host ? tints.get(paneBackend.host.id) : undefined} program={programOf(pane)}
                    menuOpen={headMenu?.id === pane.id} menuDisabled={!paneBackend}
                    modStatuses={pane.kind === "chat" ? <ModStatuses paneId={pane.id} /> : undefined}
                    onMaximize={() => setMaximized(m => m === pane.id ? null : pane.id)}
                    onMenu={(rect, opener) => setHeadMenu(open => open?.id === pane.id ? null : { id: pane.id, anchor: { rect }, opener })}
                    onClose={() => closePane(pane.id)}
                    onRename={title => { if ((pane as Pane & { assistantTaskId?: string }).assistantTaskId) setTaskPaneTitle(pane.id, title); else renamePane(pane.id, title); }}
                    renameRequest={renameRequests[pane.id]} onDragStart={() => {}} onOpenServer={() => openPreview(servers[pane.id], pane.id)} />
                  <div className="pane-body">
                    {!paneBackend ? <div role="alert">{destinationError}</div> : <HostPane backend={paneBackend} agents={agents}>{hostAgents => pane.kind === "terminal" ? (
                      <TerminalPane pane={pane} cwd={workspace?.path ?? ""} backend={paneBackend} startRequest={startRequests[pane.id]} startOnMount={!restored.current.has(pane.id)} typeIn={typeIns[pane.id]} installed={toolInstalled(pane.agent, hostAgents)} toolLabel={toolName(pane.agent, hostAgents)} focused={pane.id === focusedPane && visible && !picking && !settingsOpen} onActivity={onActivity} onRun={onRun} onTitle={onTitle} onRenamePane={renamePane} onSignal={onSignal} onClose={closePane} onRunStart={onRunStart} onServer={onServer} fontSize={settings.terminal.fontSize} scrollback={settings.terminal.scrollback} />
                    ) : pane.kind === "preview" ? (
                      <PreviewPane
                        pane={pane}
                        backend={paneBackend}
                        visible={visible}
                        behind={Boolean(settingsOpen)}
                        servers={serversFor(pane.workspaceId)}
                        source={sourceOf(pane)}
                        openExternally={settings.preview.openExternally}
                        onOpenExternallyChange={(hosts) => setSettings({ ...settings, preview: { openExternally: hosts } })}
                        onAddress={setPreviewAddress}
                        onStatus={onPreviewStatus}
                        onStartSource={() => { const source = sourceOf(pane); if (source) setStartRequests((all) => ({ ...all, [source.pane.id]: (all[source.pane.id] ?? 0) + 1 })); }}
                        onShowSource={() => { const source = sourceOf(pane); if (source) focusPane(source.pane); }}
                        onOpenInBrowser={openInBrowser}
                        onFullWindow={onFullWindow}
                      />
                    ) : (
                      <StillWhileTyping typing={multiTyping} now={[
                        pane, workspace, workspaces, paneBackend, hostAgents, profiles, settings, appearance, chats.catalog, copyRenames, waitingQuotes,
                        visible, focusedPane, picking, settingsOpen, panel, detailsTarget, artifactsSlot, overlayDetails, goalSlot, loopSlot,
                        multiOn, multiWaiting, multiAllowed, batches.failed.length, composerTarget?.id, composerSlot, apiRevision,
                        threadRequests[pane.id], reveal, citationReveal,
                      ]} draw={() => <ChatPane {...subThreadPaneProps(pane, paneBackend)} {...jobThreadProps(currentAssistantRegistry, pane)} goalSlot={goalSlot} loopSlot={loopSlot} onOpenRunnerControls={(kind) => openRunnerControls(pane.id, kind)} onRunner={onRunner} onRunnerStarted={(objective) => { const name = runThreadName(pane.title, objective); if (name) renamePane(pane.id, name); }} onManageSkills={() => openSkills(hostOfPane(pane).hostId)} onCreateSkill={skillCreator(hostOfPane(pane).hostId)} tagThreads={(multiAllowed ? [...multiThreads.values()] : []).map(t => ({paneId:t.paneId,hostId:t.hostId,title:t.title,project:t.project??"",outside:!t.open}))} onTagThread={onTagThread} multiWaiting={multiWaiting} onOpenMulti={openMulti} multiBlocked={batches.failed.length > 0} onSendApi={sendApis.register} dock={{ target: !multiOn && composerTarget?.id === pane.id, slot: composerSlot, since: dockSince.current, multi: multiOn }} onWantComposer={onWantComposer} onPlanRuns={onPlanRuns} onOpenPlan={openPlan} voiceSettings={settings.voice} onVoiceSettings={voice => setSettings(s => ({...s,voice}))} onVoiceFocus={id => { const target=viewPanes.find(p=>p.id===id); if(target)focusPane(target); }} visible={visible && section !== "agents"} onStatus={onThreadStatus} onCopy={onThreadCopy} menuRequest={(pane as Pane & { assistantTaskId?: string }).assistantTaskId ? undefined : threadRequests[pane.id]} onMenuDone={(id) => setThreadRequests((all) => all[pane.id]?.id === id ? { ...all, [pane.id]: undefined } : all)} reveal={reveal && reveal.room === pane.id && reveal.hostId === (workspace ? workspaceHost(workspace) : "local") ? reveal : undefined} onRevealed={onRevealed} citationReveal={citationReveal && citationReveal.room === pane.id && citationReveal.hostId === (workspace ? workspaceHost(workspace) : "local") ? citationReveal : undefined} onCitationRevealed={onCitationRevealed} onOpenThreadCitation={(target) => openThreadCitation(workspace ? workspaceHost(workspace) : "local", pane.id, target)} onSeen={onThreadSeen} details={detailsHost} artifactsHost={artifactsHost} onOpenDesign={(path, originCwd) => {
                        const origin = designOrigin(pane, workspace);
                        openDesign(path, { ...origin, cwd: originCwd ?? origin.cwd });
                      }} onFork={(title, upto, at) => (pane as Pane & { assistantTaskId?: string }).assistantTaskId ? Promise.resolve("") : forkThread(pane, title, upto, at)} moveAsk={askFor(pane)} work={workFor(pane)} pane={pane} cwd={chatFolder(pane, workspace)} onFolder={cwd => setChatFolder(pane.id, cwd)} onWorktrees={() => setPanel(p => openTab({...p, open:true}, "worktrees", Date.now()))} workspaceName={workspace?.name ?? ""} agents={hostAgents} backend={paneBackend} profiles={profiles} copyRenames={copyRenames} onCopyRenamed={onCopyRenamed} disabledProviders={disabledProviders} newThread={settings.newThread} newBotAccess={settings.newBotAccess} confirmSteer={settings.confirmSteer} chipParts={settings.botChips} thinkingIndicator={settings.thinkingIndicator} workingPhrases={findRoom(chats.catalog, hostOfPane(pane).hostId, pane.id)?.workingPhrases} codeRunButtons={settings.codeRunButtons} replyNames={settings.replyNames} onOpenTerminal={(command) => openTerminalWith(pane.workspaceId, command)} landingTexture={effectiveLandingTexture(settings.landingTexture ?? DEFAULT_LANDING_TEXTURE, appearance)} onConfirmSteer={(confirmSteer) => setSettings((s) => ({ ...s, confirmSteer }))} onProfilesChange={saveAgents} focused={pane.id === focusedPane && visible && !picking && !settingsOpen} onActivity={onActivity} onSignal={onSignal} onApprovals={onApprovals} onServer={onServer} onPreview={(address, auto) => openPreview(address, pane.id, auto)} />} />
                    )}</HostPane>}
                  </div>
                </section>
              );
            }} />
          </div>
          {section !== "agents" && current && !picking && <ComposerDock target={composerTarget ? { paneId: composerTarget.id, title: composerTarget.title, status: statusOf(composerTarget), agents: threadStatus[composerTarget.id]?.who?.length ?? 0, project: workspaces.find(w => w.id === composerTarget.workspaceId)?.name ?? "" } : multiOn ? { paneId: "", title: "Multi-thread message", project: "" } : null} slotRef={setComposerSlot} onBorrowed={setComposerBorrowed} onReveal={id => paneMap.current?.reveal(id)}>
            <MultiBatchBar batches={batches} onReveal={id => paneMap.current?.reveal(id)} />
            {multiOn && <MultiComposer apiRevision={apiRevision} routeRequest={routeRequest} draft={multiDraft} batches={batches} threads={multiThreads} files={multiFiles} onAttachFiles={attachMultiFiles} onFlash={flashPanes} />}
            {multiAllowed && !multiOn && multiDraft.doc.some(line => line.length) && <p className="multi-kept">Your multi-thread message is kept. <button type="button" onClick={openMulti}>Open it</button></p>}
            {multiAllowed && !multiOn && multiDraft.lastRemoved && <p className="multi-kept">Removed · <button type="button" onClick={multiDraft.undoRemove}>Undo</button></p>}
          </ComposerDock>}
          </div>
          {keeperOwner && keeperLane && <AssistantVoiceKeeper key={assistantIdentityKey(keeperOwner)} lane={keeperLane} backend={keeperBackend} settings={settings.voice} onSettings={voice=>setSettings(s=>({...s,voice}))}/>}
          {mainView.kind==='assistant' && selectedAssistant && <AssistantWorkspace onPopOut={window.apexDeck?.popout&&selectedAssistant.ref?popOutAssistant:undefined} detailsOpen={detailsOpen&&detailsTabActive} onToggleDetails={toggleAssistantDetails} onOpenBrowser={openAssistantBrowser} onStartCall={startAssistantCall} callControls={<span ref={setAssistantVoiceHost}/>} browser={<AssistantBrowser lane={selectedAssistant} presentation={assistantBrowser} onExpand={()=>setAssistantBrowser('expanded')} onReturnToChat={()=>{navigateAssistant('chat');setAssistantBrowser('popup');}} onClose={()=>setAssistantBrowser('closed')}/>} key={assistantIdentityKey(mainView.assistant)} delegatedTasks={selectedDelegatedTasks} backend={assistantBackend??undefined} lane={selectedAssistant} section={mainView.section} onNavigate={navigateAssistant} previousSection={mainView.previousSections?.at(-1)} onSubviewBack={()=>setMainView(before=>assistantNavigation({mainView:before},{kind:'back'}).mainView)}
            memoryProject={assistantNotebookProject} onOpenPlace={openAlfredPlace} onOpenThread={openAlfredThread}
            projects={assistantBackend&&selectedAssistant.assistant ? <AssistantProjects compact managementOpen assignmentRequest={assignmentRequest?.assistantId===selectedAssistant.assistant.id && assignmentRequest?.hostId===selectedAssistant.assistant.hostId ? assignmentRequest.nonce : null} onAssignmentHandled={()=>setAssignmentRequest(null)} onDetailChange={()=>{}} detailBackLabel={workDetailOrigin==='chat'?'Chat':'Projects & access'} onDetailBack={()=>{if(workDetailOrigin==='chat')navigateAssistant('chat');}} focusTask={workFocus} onFocusHandled={()=>setWorkFocus(null)} lane={selectedAssistant} backend={assistantBackend} profiles={profiles.filter(profile=>!profile.media)}
              onEnsureCoordinator={async(project)=>{
                const workspace=resolveAssistantProject(project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace);
                if(!workspace)throw new Error('Reconnect the assigned project before delegating.');
                const routeHostId=workspaceHost(workspace);const route=hostBackend(routeHostId);
                let monitor=await route.call<ProjectMonitor|null>('monitor_get',{workspaceId:workspace.id});
                // Delegating only connects the project. Paid checks start from the Watch form.
                if(!monitor)monitor=await route.call<ProjectMonitor>('monitor_connect',{workspaceId:workspace.id,cwd:project.cwd,hostId:routeHostId});
                if(!monitor||monitor.workspaceId!==project.workspaceId||monitor.hostId!==routeHostId)throw new Error('The project coordinator returned a different owner.');
                const owner={workspaceId:monitor.workspaceId,cwd:monitor.cwd,hostId:monitor.hostId,conversationId:monitor.conversationId};
                const snapshot=await route.call<AssistantTaskSnapshot>('assistant_tasks_list',{owner,includeDiffs:true});
                if(!snapshot.project||snapshot.project.hostId!==project.hostId||snapshot.project.workspaceId!==project.workspaceId||snapshot.project.cwd!==project.cwd)throw new Error('The project coordinator returned a different folder.');
                setAssistantOwners(state=>({...state,[owner.workspaceId]:owner}));
                setAssistantRegistry(state=>reduceAssistantSnapshot(state,owner,snapshot,Date.now(),project.hostId));
                return {project,owner,snapshot};
              }}
              onCreateWorkerThread={async(project,profile)=>{
                const workspace=resolveAssistantProject(project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace);
                if(!workspace)throw new Error('Reconnect this project before choosing a worker.');
                const route=hostBackend(workspaceHost(workspace));const threadId=newId('pane');
                await route.roomCreate(threadId,[profile],settings.newThread,project.cwd);
                setPanes(list=>[...list,{id:threadId,workspaceId:workspace.id,kind:'chat',assistantDraftFor:selectedAssistant.ref,title:`${profile.display_name} · ${selectedAssistant.name}`,started:true,participants:[profile],options:settings.newThread}]);
                return threadId;
              }}
              projects={assignedProjects.map(binding=>({project:binding.project,name:workspaces.find(workspace=>workspace.id===binding.project.workspaceId)?.name??(pathBase(binding.project.cwd)||'Project'),unavailable:projectUnavailable(binding.project)}))}
              availableProjects={assignmentWorkspaces.flatMap(workspace=>{const project=canonicalProjectForWorkspace(workspace);return project?[{project,name:workspace.name}]:[];})}
              unavailableProjects={assignmentWorkspaces.filter(workspace=>!canonicalProjectForWorkspace(workspace)).map(workspace=>({id:workspace.id,name:workspace.name,path:workspace.path,problem:authenticatedProjectHost(workspaceHost(workspace))!==assignmentHostId?'Reconnect this project’s owning machine.':assistantProjectDiscoveryProblems[projectAliasKey(workspace,assignmentHostId!)]??'Verifying this folder with its owning machine…'}))}
              taskScopes={Object.values(currentAssistantRegistry.owners).flatMap(entry=>entry.snapshot?.project&&assignedProjects.some(binding=>binding.project.hostId===entry.snapshot?.project?.hostId&&binding.project.workspaceId===entry.snapshot?.project?.workspaceId&&binding.project.cwd===entry.snapshot?.project?.cwd)?[{project:entry.snapshot.project,owner:entry.owner,snapshot:entry.snapshot}]:[])}
              projectChats={project=>viewPanes.filter(pane=>pane.kind==='chat'&&pane.workspaceId===project.workspaceId&&!pane.archived).map(pane=>({id:pane.id,title:pane.title}))}
              onWatchChanged={monitor=>guardedMonitorChange({workspaceId:monitor.workspaceId,hostId:monitor.hostId,cwd:monitor.cwd,version:monitorOwnerVersion(monitor.workspaceId),conversationId:monitor.conversationId})(monitor.workspaceId,monitor.hostId,monitor)}
              onOpenProject={openAssistantProjectCanvas}
              onOpenNotebook={project=>navigateAssistant('memory',project)}
              onKeepThread={(project,id)=>{const pane=viewPanes.find(p=>p.id===id&&p.workspaceId===project.workspaceId);if(pane)keepAssistantThread(pane);else toast('Reconnect this task conversation before keeping it.');}}
              onOpenThread={(project,id)=>{const workspace=resolveAssistantProject(project,workspaces,authenticatedProjectHost,canonicalProjectForWorkspace);const destination=workspace?assistantWorkerThreadDestination(workspace,id,viewPanes,new Set([...deleting,...poppedIds])):null;if(!destination?.pane){toast('Reconnect this project or return its worker thread to Deck to open it.');return;}focusPane(destination.pane);setMaximized(destination.maximized);}}
            />:undefined}
            editor={assistantBackend ? <AssistantEditor onPopOut={window.apexDeck?.popout&&selectedAssistant.ref?popOutAssistant:undefined} onArchived={()=>setMainView({kind:'workspace'})} onOpenBrowser={openAssistantBrowser} machineName={selectedAssistant.hostName} voiceSettings={settings.voice} onVoiceSettings={voice=>setSettings(s=>({...s,voice}))} key={assistantIdentityKey(mainView.assistant)} onOpenMemory={()=>openAlfredPlace("memory")} onOpenPlace={openAlfredPlace} onOpenThread={openAlfredThread} backend={assistantBackend} profiles={profiles} disabledProviders={disabledProviders} lane={selectedAssistant} hostId={mainView.assistant.hostId} projects={workspaces.filter(workspace=>!workspace.hidden && workspaceHost(workspace)===assistantHost?.routeHostId).map(workspace=>{const canonical=canonicalProjectForWorkspace(workspace);return canonical?{...workspace,path:canonical.cwd}:workspace;}).filter(workspace=>Boolean(workspace.path?.trim()))} onCommitted={()=>{void assistants.refresh();}} onSaved={()=>{const owner=mainView.assistant;setMainView(before=>assistantSettingsSaved(before,owner));}}/> : <p role="status">Reconnect the assistant's machine to edit Settings.</p>}
            chat={<ApexAgentAll onAlfredThread={openAlfredThread} onAlfredSettings={()=>openAlfredPlace("settings")} thinkingIndicator={settings.thinkingIndicator} onAdminTarget={openAdminTarget} delegatedTasks={selectedDelegatedTasks} decisionBackendForTask={task=>{ const row=delegatedDecisionRow(workspaceTaskRows,task,selectedAssistant.ref); if(!row) return null; try { const route=hostBackend(row.routeHostId); return workspaceTaskHostMatches(row,route.host?.connection.get().status) ? route : null; } catch { return null; } }} voiceBackend={assistantBackend??undefined} voiceSettings={settings.voice} onVoiceSettings={voice=>setSettings(s=>({...s,voice}))} voiceHeader={assistantVoiceHost} onVoiceFocus={()=>navigateAssistant('chat')} onOpenBrowser={openAssistantBrowser} onOpenProjectTask={key=>{const task=selectedDelegatedTasks.find(t=>projectTaskKey(t.owner.hostId,t.owner.workspaceId,t.id)===key);if(!task)return false;const lists=assistantWorkItems([], [task],assistantProjectName);const item=Object.values(lists).flat().find(i=>i.taskId===task.id);if(!item)return false;openWorkItem(item,'chat');return true;}} key={selectedAssistant.draftKey} focusTask={chatFocus} onFocusHandled={()=>setChatFocus(null)} landingTexture={effectiveLandingTexture(settings.landingTexture ?? DEFAULT_LANDING_TEXTURE, appearance)} draftKey={selectedAssistant.draftKey} assistantAvatar={<AssistantWorkspaceAvatar lane={selectedAssistant} backend={assistantBackend??undefined}/>} embedded personalLaneId={selectedAssistant.draftKey} onNavigatePanel={panel=>navigateAssistant(panel==='activity'?'chat':panel)} workspaces={scopedAssistantWorkspaces} monitors={scopedAssistantMonitors} serversByLane={serversByLane} serverStatusByLane={serverStatusByLane} onReply={replyToAssistant} onMutate={mutateAssistant} onReact={(id,message,emoji,enabled)=>id===selectedAssistant.draftKey?selectedAssistant.react(message,emoji,enabled):reactToAssistant(id,message,emoji,enabled)} saveAttachment={(id,name,bytes)=>id===selectedAssistant.draftKey?selectedAssistant.saveAttachment(name,bytes):saveAssistantAttachment(id,name,bytes)} pickAttachmentFolder={id=>id===selectedAssistant.draftKey?selectedAssistant.pickFolder():pickAssistantAttachmentFolder(id)} onSetUp={openApexAgentProject}  onClose={()=>setMainView({kind:'workspace'})}
            offlineWorkspaceIds={workspaces.filter((workspace) => offlineHost(workspaceHost(workspace))).map((workspace) => workspace.id)} onOpenEvidence={openAssistantEvidence}  overviewEntries={[]} personal={selectedAssistant}
            taskContext={assistantTaskContext && scopedAssistantMonitors.some((monitor) => overviewOwnerKey(overviewOwner(monitor)) === overviewOwnerKey(assistantTaskContext.owner)) ? assistantTaskContext : null} onClearTaskContext={() => setAssistantTaskContext(null)}
            tasks={[...handoffBatches.map((batch) => ({ ...batch, visibleChildren: visibleHandoffChildren(batch, scopedAssistantMonitors) })).filter((batch) => batch.visibleChildren.length > 0).map((batch) => <article className="assistant-chat-message assistant" key={batch.id}>
              <small>Task plan · {batch.children.length} assignment{batch.children.length === 1 ? '' : 's'}</small><p>{batch.visibleChildren.length === batch.children.length ? batch.originalRequest : 'Saved proposals for available projects. Changed project assignments need a new plan.'}</p>
              {batch.visibleChildren.map((child) => <div key={child.payload.requestId}><strong>{child.project} · {child.payload.destination.workers.map(id => profiles.find(profile => profile.id === id)?.display_name ?? id).join(', ')}</strong><p>{child.payload.brief}</p><small>{child.status === 'proposed' ? 'Prepared · task progress and review below' : child.status} · {child.payload.mode === 'isolated' ? 'Separate worktree' : 'Read only'}</small>{child.error && <p role="status">{child.error}</p>}</div>)}
              {batch.visibleChildren.some((child) => child.status !== 'proposed' && child.status !== 'failed') && <button type="button" disabled={handoffWorking.includes(batch.id)} onClick={() => void prepareHandoffBatch(batch.id)}>Retry saved proposals</button>}
            </article>), ...scopedAssistantMonitors.map((monitor) => {
              if (offlineHost(monitor.hostId)) return <article className="assistant-chat-message assistant" key={monitor.workspaceId}><small>{workspaces.find((workspace) => workspace.id === monitor.workspaceId)?.name} · Offline</small><p>Reconnect this machine to load and respond to delegated work.</p></article>;
              let route: Backend; try { route = hostBackend(monitor.hostId); } catch { return null; }
              const requestOwner = overviewOwner(monitor);
              const saved = loadPendingRequest(localStorage, requestOwner);
              const pending = saved && !assistantSending.current.has(saved.requestId) ? saved : null;
              const requestVersion = monitorOwnerVersion(monitor.workspaceId);
              const requestRecovery = {
                pending,
                retry: async () => {
                  if (!pending) return;
                  if (monitorOwnerVersion(monitor.workspaceId) !== requestVersion || hostBackend(monitor.hostId) !== route) throw new Error('The project connection changed. Reopen the assistant before retrying.');
                  await replyToAssistant(monitor.workspaceId, pending.text, pending);
                },
                discard: () => {
                  const workspace = latest.current.workspaces.find((item) => item.id === monitor.workspaceId && !item.hidden);
                  if (!workspace || workspace.path !== monitor.cwd || workspaceHost(workspace) !== monitor.hostId || monitorOwnerVersion(monitor.workspaceId) !== requestVersion || hostBackend(monitor.hostId) !== route) return;
                  if (pending && loadPendingRequest(localStorage, requestOwner)?.requestId === pending.requestId) {
                    clearPendingRequest(localStorage, requestOwner);
                    refreshAssistantRequests((version) => version + 1);
                  }
                },
              };
              return <ApexAgentTasks key={JSON.stringify([monitor.workspaceId, monitor.hostId, monitor.cwd, monitor.conversationId, monitorOwnerVersion(monitor.workspaceId)])} backend={route} assistantIdentity={{ref:mainView.assistant,name:selectedAssistant.name,avatar:<AssistantWorkspaceAvatar lane={selectedAssistant} backend={assistantBackend??undefined}/>}} requestRecovery={requestRecovery} projectName={workspaces.find((workspace) => workspace.id === monitor.workspaceId)?.name} owner={overviewOwner(monitor)} panes={viewPanes} profiles={profiles} view="conversation" clearedAt={apexAgentClearedAt} onSelectTask={(task, send) => setAssistantTaskContext({ id: task.id, project: workspaces.find((workspace) => workspace.id === monitor.workspaceId)?.name ?? 'Project', label: task.originalRequest, owner: task.owner, send })} onTaskClosed={(id) => setAssistantTaskContext((current) => current?.id === id ? null : current)} onOpenThread={(id) => { const pane = viewPanes.find((item) => item.id === id && item.workspaceId === monitor.workspaceId); if (pane) focusPane(pane); }} onMonitorUpdate={guardedMonitorChange({ workspaceId: monitor.workspaceId, hostId: monitor.hostId, cwd: monitor.cwd, version: monitorOwnerVersion(monitor.workspaceId) }).bind(null, monitor.workspaceId, monitor.hostId)} />;
            })]}
            />} />}
          {mainView.kind==='assistant' && !selectedAssistant && (sameAssistant(mainView.assistant, assistants.shared?.ref)
            ? <UnavailableAlfred collection={assistants} onOpen={openAssistant} onClose={() => setMainView({kind:'workspace'})} />
            : <div className="picker"><p role="status">This assistant is unavailable. Refresh or reconnect its machine.</p><button onClick={()=>setMainView({kind:'workspace'})}>Back to Workspaces</button></div>)}
          {creatingAssistant && <AssistantCreationDialog onClose={()=>setCreatingAssistant(false)}>{(()=>{
            const machinePicker=<label className="assistant-setting-row"><span>Machine</span><select aria-label="Assistant machine" value={creationHost} onChange={e=>setCreationHost(e.target.value)}>{assistants.hosts.map(host=><option key={host.routeHostId} value={host.routeHostId} disabled={!host.hostId||host.state==='offline'}>{host.name}</option>)}</select></label>;
            const host=assistants.hosts.find(host=>host.routeHostId===creationHost);
            return host?.hostId ? <AssistantEditor key={host.hostId} backend={hostBackend(host.routeHostId)} profiles={profiles} disabledProviders={disabledProviders} hostId={host.hostId} projects={[]} machineName={host.name} machinePicker={machinePicker} onCreate={async input=>{const {request,brief}=splitFirstBrief(input);const ref=await assistants.create(host.routeHostId,request);if(brief)prefillAssistantComposer(assistantIdentityKey(ref),brief);return ref;}} onSaved={ref=>{if(ref)openAssistant(ref);}}/> : <>{machinePicker}<p role="status">Connect a machine with assistant workspace support to create a teammate.</p></>;
          })()}<details className="assistant-archived-list"><summary>Archived assistants ({assistants.archivedAssistants.length})</summary><p className="muted">Restore keeps the same history and projects. Restored assistants stay paused.</p>{assistants.archivedAssistants.map(item=><div className="assistant-archived-row" key={assistantIdentityKey(item.ref)}><span><strong>{item.name}</strong><small>{item.hostName}{item.offline?' · Offline':''}</small></span><button type="button" disabled={item.offline||restoringAssistant!==null} onClick={()=>{setRestoringAssistant(assistantIdentityKey(item.ref));void assistants.restoreAssistant(item.ref,item.revision).then(()=>toast('Assistant restored and paused. Open it from Your team.')).catch(error=>toast(String(error))).finally(()=>setRestoringAssistant(null));}}>Restore</button></div>)}{!assistants.archivedAssistants.length&&<p className="muted">No archived assistants.</p>}</details></AssistantCreationDialog>}
        {apexAgentWorkspace && typeof apexAgentWorkspace!=='string' && !apexWorkspace && <aside className="assistant-source-view"><p role="alert">This exact project is unavailable. Reconnect its machine or restore its assigned folder.</p><button onClick={closeApexAgentAndReturnFocus}>Back</button></aside>}
        {apexWorkspace && <aside className="assistant-source-view" aria-label={`${assistantDisplayName(selectedAssistant?.name)} for ${apexWorkspace.name}`}>
          {apexAgentBackend
            ? <ApexAgentSources key={JSON.stringify([apexWorkspace.id, workspaceHost(apexWorkspace), apexWorkspace.path])} workspace={apexWorkspace} backend={apexAgentBackend} profiles={profiles} panes={viewPanes} assistantName={selectedAssistant?.name} onMonitorChange={apexMonitorChange} onClose={closeApexAgentAndReturnFocus} onBack={() => setApexAgentWorkspace(null)} />
            : <div className="apex-agent-dock-unavailable"><header><strong>{assistantDisplayName(selectedAssistant?.name)}</strong><button className="icon" onClick={closeApexAgentAndReturnFocus} aria-label={`Close ${assistantDisplayName(selectedAssistant?.name)}`}>×</button></header><p role="alert">The project machine is unavailable.</p><p>Reconnect the machine to use {assistantDisplayName(selectedAssistant?.name)} for {apexWorkspace.name}.</p></div>}
        </aside>}
        </main>
        {reviewProject && <main className="project-review-canvas" aria-label={`Code Review for ${reviewProject.name}`}>
          {reviewedWorkspace && reviewRoute
            ? <CodeReview key={JSON.stringify([reviewProject.id, workspaceHost(reviewProject), reviewProject.path])} backend={reviewRoute} cwd={reviewProject.path} onClose={() => setReviewProject(null)} onOpenRoom={async room => {
                const pane = viewPanes.find(item => item.id === room && item.kind === "chat" && item.workspaceId === reviewedWorkspace.id);
                if (pane) { setOpenChat(null); focusPane(pane); return; }
                const hostId = workspaceHost(reviewedWorkspace);
                try {
                  const row = await chats.resolveRoom(hostId, room);
                  if (row?.kind === "chat") {
                    setMainView({kind:"workspace"}); setCreatingAssistant(false); setOpenChat({ hostId, room });
                    return;
                  }
                  if (row?.kind === "work") { openWorkThread(row, room, row); return; }
                } catch (error) { toast(String(error)); return; }
                toast("This conversation is unavailable on the project's machine.");
              }} />
            : <div className="picker"><p role="status">Reconnect this project's machine or restore its folder to open Code Review.</p><button onClick={() => setReviewProject(null)}>Close Code Review</button></div>}
        </main>}


        {detailsOpen && !chatShown && <>
          {overlayDetails && <button className="details-backdrop" style={{ left: railOpen ? bodyRef.current?.querySelector<HTMLElement>(".rail")?.getBoundingClientRect().width ?? 0 : 0 }} aria-label="Close side panel overlay" onClick={closeDetails} />}
          {!sidePanelFull && !planStacked && <SidebarHandle
            which="details"
            width={sidebarWidths.details}
            measure={() => asideRef.current?.getBoundingClientRect().width ?? detailsWidth}
            onChange={setSidebarWidth("details")}
            onActive={setResizing}
            className={overlayDetails ? "overlay" : ""}
            style={overlayDetails ? { right: `calc(min(${detailsWidth}px, 100% - 2 * var(--deck-gap, 0px)) + var(--deck-gap, 0px))` } : undefined}
          />}
          <aside id="thread-details" tabIndex={-1} ref={asideRef} role={overlayDetails ? "dialog" : undefined} className={`thread-details ${overlayDetails ? "overlay" : "docked"}${sidePanelFull ? " full" : ""}${planStacked ? " plan-stacked" : ""}`} style={sidePanelFull ? undefined : planStacked ? { width: `calc(${availableWidth}px - 2 * var(--deck-gap, 0px))` } : { width: overlayDetails ? `min(${detailsWidth}px, 100% - 2 * var(--deck-gap, 0px))` : detailsWidth }} aria-label="Side panel">
            <RightPanel state={reviewProject ? { ...panel, open: false } : panel} onChange={changePanel} onClose={closeDetails} onFull={setSidePanelFull} onOpenTool={(kind) => {
              if (kind !== "design") { setPanel((p) => openTab(p, kind, Date.now())); return; }
              // Add tool on a detached design reopens that design, so it keeps the detached
              // tab's own worktree and host instead of pinning to whichever room has focus.
              const docked = poppedTabs.find((p) => p.tab.kind === "design")?.tab;
              const designPath = docked?.designPath ?? panel.tabs.find((t) => t.kind === "design")?.designPath ?? "";
              openDesign(designPath, docked?.designCwd && docked?.designHost ? { cwd: docked.designCwd, host: docked.designHost } : undefined);
            }} onPopout={(tabId) => popOutTab(tabId)} onPopoutDragOut={(tabId, x, y) => popOutTab(tabId, { x: Math.round(x - 380), y: Math.round(y - 60), width: 760, height: 560 })} taskAttention={{ count: workspaceTaskRows.filter(row => row.group === 'waiting').length, details: workspaceTaskRows.filter(row => row.group === 'waiting').map(row => `${row.assistantName} · ${row.projectName}: ${row.title}`).join("\n") }} runnerAttention={runnerAttention(runnerSnapshot)} bodies={{
              dashboard: (_tab, visible) => <RightDashboard rows={dashboardRows} onOpen={openDashboard} visible={visible && detailsOpen} />,
              design: (tab, visible) => {
                const pane = listed.find((item) => item.id === focusedPane);
                const workspace = workspaces.find((item) => item.id === (pane?.workspaceId ?? activeWorkspace)) ?? null;
                // A pinned design keeps its own worktree and host, so switching rooms cannot
                // repoint the canvas at another room's folder with the same relative path.
                const place = designPlaceOf(tab, designOrigin(pane, workspace));
                let route: Backend | null = null;
                try { if (place.host) route = hostBackend(place.host); } catch { /* the panel shows the offline state */ }
                return <DesignPanel key={JSON.stringify([place.host, place.cwd, tab.designPath])} host={place.host} active={visible && detailsOpen} designPath={tab.designPath} cwd={place.cwd} backend={route} pinned={place.pinned} />;
              },
              tasks: () => <WorkspaceTasks profiles={profiles} delegationTargets={workspaceDelegationTargets} onCreateWorkerThread={createTaskWorkerThread} rows={workspaceTaskRows} problems={workspaceTaskProblems} personalSources={workspacePersonalSources} backendForRow={row => { try { return hostBackend(row.routeHostId); } catch { return null; } }} renderDetail={row => {
                let route: Backend | null = null; try { route = hostBackend(row.routeHostId); } catch { /* Keep the last known owner visible. */ }
                return <WorkspaceTaskDetails key={row.key} row={row} backend={route} profiles={profiles} panes={viewPanes}
                  onOpenProject={openAssistantProjectCanvas}
                  onOpenNotebook={project => { if (!row.assistant) return; setAssistantNotebookProject(project); setMainView({ kind: 'assistant', assistant: row.assistant, section: 'memory' }); }}
                  onCreateWorkerThread={(project, profile) => { if (!row.assistant) return Promise.reject(new Error('This task has no assistant owner.')); return createTaskWorkerThread(project, profile, row.assistant); }} onKeepThread={(project, id) => { const pane = viewPanes.find(p => p.id === id && p.workspaceId === project.workspaceId); if (pane) keepAssistantThread(pane); else toast('Reconnect this task conversation before keeping it.'); }} onOpenThread={id => { const workspace = row.project ? resolveAssistantProject(row.project, workspaces, authenticatedProjectHost, canonicalProjectForWorkspace) : null; const pane = workspace ? viewPanes.find(item => item.id === id && item.workspaceId === workspace.id) : undefined; if (pane) focusPane(pane); }} />;
              }} />,
              browser: (tab, visible) => <RightBrowser id={tab.id} url={tab.url ?? ""} browser={backend.browser} visible={visible} onShare={(url) => { setBrowserAddress({ url, hostId: "local" }); setBrowserPin({ hostId: "local", focus: browserFocus }); setPanel((current) => openTab({ ...current, open: true }, "assistantbrowser", Date.now())); }} onUrl={(url) => setPanel((current) => ({ ...current, tabs: current.tabs.map((item) => item.id === tab.id ? { ...item, url } : item) }))} />,
              assistantbrowser: (_tab, visible) => {
                const pane = listed.find((item) => item.id === focusedPane);
                const workspace = workspaces.find((item) => item.id === (pane?.workspaceId ?? activeWorkspace)) ?? null;
                const focusedHost = workspace ? workspaceHost(workspace) : "local";
                const assistantView = mainView.kind === "assistant" && !!selectedAssistant;
                const browserHost = browserHostFor(focusedHost, browserAddress, browserPin, browserFocus);
                // A link shows its own machine, and the thread in front can only share tabs on that thread's machine.
                const inAssistant = assistantView && !browserAddress?.hostId && browserPin?.focus !== browserFocus;
                let route: Backend | null = null;
                try { route = inAssistant ? assistantBackend : hostBackend(browserHost); } catch { /* show the offline state */ }
                if (!route) return <p className="muted right-panel-empty">Connect to a machine to use its browser.</p>;
                const browserRoute = route;
                const browserName = inAssistant ? selectedAssistant!.hostName : hostNameFor(browserHost);
                const browserKey = inAssistant ? `assistant:${assistantHost?.routeHostId ?? browserName}` : browserHost;
                return <SharedBrowser key={browserKey} call={browserRoute.call.bind(browserRoute)} hostId={browserKey} hostName={browserName} visible={visible} assistantFirst={inAssistant} assistantName={selectedAssistant?.assistant?.name ?? "Assistant"}
                  thread={!inAssistant && browserHost === focusedHost && pane?.kind === "chat" ? { id: pane.id, title: pane.title } : null} roomName={(id) => panes.find((item) => item.id === id)?.title} open={browserAddress} onOpened={() => setBrowserAddress(null)} />;
              },
              plan: () => { const feed = focusedPane ? planFeeds[focusedPane] : undefined; return feed?.runs.length
                ? <PlanTab key={focusedPane} runs={feed.runs} want={planWant?.pane === focusedPane ? planWant : null} onDecide={feed.decide} onStop={feed.stop} onClose={closeDetails} expanded={sidePanelFull} onExpand={() => setSidePanelFull(!sidePanelFull)} />
                : <p className="muted right-panel-empty">No plan in this thread yet.</p>; },
              ...(isWindows ? {} : { phone: (_tab, visible) => <RightPhone phone={backend.phone} visible={visible} /> }),
              terminal: (_tab, visible) => {
                const pane = listed.find((item) => item.id === focusedPane);
                const workspace = workspaces.find((item) => item.id === sideProject.current?.project) ?? null;
                let route: Backend | null = null;
                try { if (workspace) route = hostBackend(workspaceHost(workspace)); } catch { /* show the offline state */ }
                return <RightTerminalTab root={workspace?.path || chatFolder(pane, workspace) || null} backend={route} visible={visible} fontSize={settings.terminal.fontSize} scrollback={settings.terminal.scrollback} typeIn={rightTypeIn} typeInRequest={rightTypeInSeq} />;
              },
              files: (_tab, visible) => {
                const pane = listed.find((item) => item.id === focusedPane);
                const workspace = workspaces.find((item) => item.id === (pane?.workspaceId ?? activeWorkspace)) ?? null;
                let route: Backend | null = null;
                try { if (workspace) route = hostBackend(workspaceHost(workspace)); } catch { /* show the offline state */ }
                return <RightFilesTab root={chatFolder(pane, workspace) || null} backend={route} threadId={pane?.kind === "chat" ? pane.id : null} paneId={pane?.kind === "chat" ? pane.id : null} local={workspace ? workspaceHost(workspace) === "local" : false} visible={visible} onOpen={(path) => { if (route && workspace) void route.openTarget(path, chatFolder(pane, workspace) || null, false).catch(() => {}); }} />;
              },
              worktrees: (_tab, visible) => {
                const pane = listed.find((item) => item.id === focusedPane);
                const workspace = workspaces.find((item) => item.id === (pane?.workspaceId ?? activeWorkspace)) ?? null;
                let route: Backend | null = null;
                try { if (workspace) route = hostBackend(workspaceHost(workspace)); } catch { /* show the offline state */ }
                return <RightWorktreesTab root={workspace?.path || null} backend={route} visible={visible} mounted={chatFolder(pane, workspace)} pendingMount={pane ? mounts.pending[pane.id]?.path : undefined} busyTurn={Boolean(pane && (threadStatus[pane.id]?.busy || threadStatus[pane.id]?.replying.length || threadStatus[pane.id]?.waiting.length))} onMount={pane?.kind === "chat" && route && !(pane as Pane & {assistantTaskId?:string}).assistantTaskId ? path => mounts.request(pane, path, route!) : undefined} onCancelMount={() => { if(pane) mounts.cancel(pane.id); }} onOpen={(path) => { if (route && workspace) void route.openTarget(path, chatFolder(pane, workspace) || null, false).catch(() => {}); }} />;
              },
              artifacts: (_tab, visible) => detailsTarget
                ? <div ref={setArtifactsSlot} tabIndex={-1} className="right-artifacts-slot" hidden={!visible} />
                : <p className="muted right-panel-empty">Open a thread to see its artifacts.</p>,
              goal: (_tab, visible) => runnerTab("goal", setGoalSlot, visible),
              loop: (_tab, visible) => runnerTab("loop", setLoopSlot, visible),
              details: (_tab, visible) => mainView.kind === "assistant" && selectedAssistant
                ? <AssistantDetails lane={selectedAssistant} backend={assistantBackend??undefined} profiles={profiles} tasks={selectedDelegatedTasks} outputs={assistantOutputsState.outputs} outputsLoading={assistantOutputsState.loading} outputsProblem={assistantOutputsState.problem} onOpenFile={(path, cwd) => { void assistantBackend?.openTarget(path, cwd, false); }} onClose={closeDetails} onNavigate={navigateAssistant} onOpenBrowser={openAssistantBrowser} onOpenBrowserTab={openAssistantBrowserTab} onRefresh={() => void assistants.refresh()} onStartCall={startAssistantCall} onGoToChat={() => { if (overlayDetails) closeDetails(); }} />
                : detailsTarget
                ? <div ref={setDetailsSlot} tabIndex={-1} className="right-details-slot" hidden={!visible} />
                : <p className="muted right-panel-empty">Open a thread to see its details.</p>,
            }} />
          </aside>
        </>}
        {/* Over the deck, not instead of it: terminals and threads keep running underneath. */}
        {settingsOpen && <SettingsPage onHostsChanged={hostsChanged} section={settingsOpen} onSection={setSettingsOpen} settings={settings} onChange={setSettings} appearanceStudio={appearanceStudio} agents={agents} profiles={profiles} backend={backend} updates={updates} onRestartToUpdate={restartToUpdate} onClose={closeSettings} jump={settingsJump}
          skills={{ machines: chatMachines, host: skillsHost, onHost: setSkillsHost, backend: skillsBackend(skillsHost) }} />}
      </div>
      {question ? <ConfirmDialog question={question} onCancel={() => setQuestion(null)} />
        : closingQuestion && <ConfirmDialog question={closingQuestion} onCancel={() => setClosingAll(null)} />}
      {pairedRoute && <PairedAlfred collection={assistants} routeId={pairedRoute} onOpen={openAssistant} onClose={() => setPairedRoute(null)} />}
      {connectionDialog && backend.hosts && <ConnectionDialog mode={connectionDialog} hosts={hostList} api={backend.hosts}
        uses={connectionDialog.kind === "edit" ? hostUses(connectionDialog.hostId) : ""}
        onClose={() => setConnectionDialog(null)}
        onSaved={(list, words) => { hostsChanged(list); setConnectionDialog(null); toast(words); }} />}
      <PathPrompt backend={backend} />
      <ModOverlays />
      {headMenu && (() => {
        const pane = viewPanes.find((p) => p.id === headMenu.id);
        return pane ? <MenuList id={`head:${pane.id}`} entries={paneMenuEntries(pane, "head")} anchor={headMenu.anchor} opener={headMenu.opener} onClose={() => setHeadMenu(null)} /> : null;
      })()}
      <div className="toasts">
        <AutoResetNotices card="toast" hosts={autoResetHosts} />
        {undoable && (
          <div className="toast" role="status">
            <span>{undoable.title} deleted.</span>
            <button onClick={undoDelete}>Undo</button>
          </div>
        )}
        {undoableRemove && (
          <div className="toast" role="status">
            <span>{undoableRemove.name} removed.</span>
            <button onClick={undoRemove}>Undo</button>
          </div>
        )}
        {toasts.map((t) => (
          <div key={t.id} className="toast" role="status">
            <span>{t.text}</span>
            {t.undo && <button onClick={() => { t.undo!(); setToasts((all) => all.filter((x) => x.id !== t.id)); }}>Undo</button>}
          </div>
        ))}
      </div>
    </div>
  );
}
