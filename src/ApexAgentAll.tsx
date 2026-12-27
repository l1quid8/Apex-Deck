import { useHostConnection } from './useHostConnection';
import { PendingMessages } from './alfred/PendingMessages';
import { assistantIdentityKey } from './assistantIdentity.ts';
import { cancellationPending, operationArguments } from './alfred/taskControls.ts';
import { AlfredProvider } from './alfred/useAlfred';
import { Rich, isRich } from './alfred/home/Home';
import { HomePagePhone, type HomePage } from './alfred/home/Pages';
import { Pill } from './alfred/home/Pill';
import AlfredToast from './alfred/parts/Toast';
import { AlfredAvatarMenu, AlfredBrowserDialog, type AlfredAvatarActions } from './phone/AlfredAvatarMenu';
import { AssistantWorkspaceAvatar, workspaceAvatarLook } from './AssistantWorkspaceAvatar';
import { WorkingReplyActions } from './WorkingReplyActions';
import { elapsed } from './composerStatus';
import { ParticleActivity } from './ParticleActivity';
import { DEFAULT_THINKING_INDICATOR, type ThinkingIndicator } from './thinkingMotion';
import { AssistantWorkingTurn } from './phone/AssistantWorkingTurn';
import { MAX_STEPS } from './phoneWorking';
import { ArrowLeft, ArrowUp, Bell, Clock, CompactMenu, PhoneHandset, Plan } from './phone/icons';
import './phone/voice-call.css';
import './phone/alfred-dot.css';
import { ShipOfferCard, useShipOffers } from './ShipOfferCard';
import { observeDesignContext, captureDesignContext, type CapturedDesign } from './designContext';
import { useComposerHistory } from "./useComposerHistory";
import { LOCAL_HOST_REFERENCE } from "./hostFacts.ts";
import { assistantHistoryTexts } from "./composerHistory";
import { RemoteProjects, type RenderProjectReview } from './alfred/RemoteProjects';
import { PersonalAlwaysPermission } from './PersonalApprovalActions';
import { MachineWaiting } from './alfred/MachineWaiting';
import { DocumentReader } from './alfred/DocumentReader';
import { PersonalTaskTiming } from './PersonalTaskTiming';
import { ReplyNextSteps } from './ReplyNextSteps';
import { stepDraft } from './phone/stepDraft';
import { useSuggestionsMode } from './useSuggestionsMode';
import { SavedSteps } from './WorkSteps.tsx';
import { retainedConversationMessages, type AssistantConversationMessage } from './assistantConversation';
import { RETAINED_MESSAGES, useRetainedHistory, type HistoryCursor } from './alfred/useRetainedHistory';
import './alfred/retainedHistory.css';
import { HandoffPillView, HandoffDraftView, HandoffTaskQuestion, HandoffControlConfirmationView } from './AssistantHandoff';
import './assistant-handoff.css';
import type { AssistantTask } from './assistantTaskModel';
import { createPortal } from 'react-dom';
import type { Backend } from './backend';
import type { VoiceSettings } from './voice/types';
import { useAssistantVoice } from './voice/useAssistantVoice';
import { VoiceCallBar, VoiceCallControls, VoiceSessionStrip } from './voice/VoiceCallControls';
import { composerButton } from './voice/callView';
import { phoneQueueCopy } from './composerStatus';
import { fitPhoneComposer } from './fit';
import { ThreadComposerBox, ComposerModeControls, PhoneComposerRow, ComposerPlanControl } from './ThreadComposer';
import { withTldr } from './tldr';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { CSSProperties, ReactNode } from 'react';
import { Markdown } from './Markdown';
import { attachedImages } from './attachments';
import { PhonePictures } from './phone/PhonePictures';
import { LegacyBadge } from './LegacyImportScreen';
import './apex-agent-panel.css';
import './assistant-tasks.css';
import './apex-agent-dock.css';
import type { ReplySteps, ToolServer, Workspace } from './types';
import { laneMentions, mentionedLane, mentionsAll, mergeProjectConversations, replyTarget, withoutLaneMentions, type MonitorEvidence, type ProjectMonitor } from './apexAgentModel.ts';
import { TaskViewContext, personalTaskGroup, personalTaskKey, projectTaskKey, type TaskGroup, type TaskSummary } from './apexAgentTaskView.ts';
import type { PersonalLane, PersonalMessage, PersonalTask } from './personalAssistant.ts';
import { PersonalPanels, type PanelName } from './PersonalPanels.tsx';
import { getSpeech, mergeDictatedDraft } from './personalSpeech';
import { AlfredMemory, AlfredPanelScreen } from './phone/AlfredMemory';
import './personal-panels.css';
import { PersonalCall } from './PersonalCall.tsx';
import './personal-call.css';
import { ApexAgentMessageActions, ApexAgentReplyQuote } from './ApexAgentMessageActions.tsx';
import type { MessageQuote, MessageReaction } from './apexAgentModel.ts';
import { messageStateKey, retryMessageText } from './apexAgentMessageControls.ts';
import { formatApexAgentQuote } from './apexAgentQuote.ts';
import { assistantDisplayName } from './assistantName.ts';
import { ApexAgentComposerTools, type ApexAgentComposerToolsHandle } from './ApexAgentComposerTools.tsx';
import { LandingTexture } from './landing/LandingTexture';
import type { LandingTextureSettings } from './settings';
import { findTrigger } from './composerMenu.ts';
import type { ComposerMenuHandle } from './ComposerTools.tsx';
import type { Command } from './commands.ts';
import { parseComposer } from './commands.ts';
import { assistantComposerDraftFor, useAssistantComposerDraftState } from './assistantComposerDrafts.ts';
import { alfredTextDraftFor } from './phone/alfredTextDraft.ts';
import type { PhoneCallHeader } from './phone/VoiceCall';

export type MonitorCommand = "monitor_react" | "monitor_resolve" | "monitor_pause" | "monitor_check_now";
export type MonitorMutation = import("./daemon/requests").BoundCommandArgs<MonitorCommand, "workspaceId" | "cwd" | "hostId" | "conversationId">;

export type ApexAgentTaskContext = { id: string; project: string; label: string; send: (text: string) => Promise<void> };

const DAY = 24 * 60 * 60 * 1000;
const MAX_PHONE_WORK_EVENTS = 8;
/** The personal assistant's lane in the conversation. No workspace uses this id. */
const PERSONAL_STATUS: Record<string, string> = { needsYou: 'Waiting for you', queued: 'Approved', running: 'Running', waiting: 'Waiting', blocked: 'Blocked', done: 'Done', failed: 'Failed', cancelled: 'Cancelled' };
const everyText = (ms: number) => `every ${Math.round(ms / 60000)} min`;
const whenText = (ts: number) => new Date(ts).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

// Reuse the app's Markdown renderer for replies; only web links open externally.
const FIRST_BRIEFS = ['Review this project and tell me what to fix first.', 'Run the tests every morning and tell me what broke.', 'Check each new branch before I merge it.'];
const openMessageLink = (target: string) => {
  if (/^https?:\/\//i.test(target)) window.open(target, '_blank', 'noopener,noreferrer');
};

/** Text with ``` fences shown as preformatted blocks. */
function fenced(text: string) {
  return text.split('```').map((part, index) => index % 2 ? (part.trim() ? <pre key={index}>{part.replace(/^\n/, '').replace(/\n$/, '')}</pre> : null) : part.trim() ? <p key={index}>{part.trim()}</p> : null);
}

function evidenceList(items: MonitorEvidence[], open?: (item: MonitorEvidence) => void) {
  if (!items.length) return null;
  return <ul className="apex-agent-all-evidence">{items.map((item, index) => <li key={index}><button type="button" onClick={() => open?.(item)} disabled={!open}><strong>{item.label}</strong></button>{item.excerpt && <span> · “{item.excerpt}”</span>}</li>)}</ul>;
}

/** Older hosts send only a count. Inspect a single step when it comes into view. */
function AlfredSingleStep({ load, offline }: { load: () => Promise<ReplySteps | null>; offline: boolean }) {
  const marker = useRef<HTMLSpanElement>(null);
  const reader = useRef(load);
  reader.current = load;
  const [record, setRecord] = useState<ReplySteps | null | undefined>(undefined);
  useEffect(() => {
    if (offline || !marker.current) return;
    let live = true;
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      reader.current().then(value => { if (live) setRecord(value); }, () => { if (live) setRecord(null); });
    });
    observer.observe(marker.current);
    return () => { live = false; observer.disconnect(); };
  }, [offline]);
  if (record === undefined && !offline) return <span ref={marker} aria-hidden="true" style={{display: "block", height: 1}} />;
  if (record?.steps.length === 1 && record.steps[0].key === "assistant-model-request"
    && record.steps[0].label === "Generate reply" && !record.todo.length && !record.dropped) return null;
  return <SavedSteps count={1} cached={record} load={load} unavailableText="Steps are no longer available." />;
}

/** One conversation across every watched project. Replies go to the project they name, or the last one discussed. */
function ReplyElapsed({ receivedAt }: { receivedAt: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return elapsed(Math.max(0, now - receivedAt));
}

export function ApexAgentAll({ workspaces, monitors, onReply, onMutate, onSetUp, onClose, onHide, onCustomize, clearedAt = 0, onClear, fullScreen = false, onFullScreen, offlineWorkspaceIds = [], onOpenEvidence, onOverview, overviewEntries = [], tasks, taskNodes, filterWorkspaceId = null, onClearFilter, taskContext = null, onClearTaskContext, personal = null, renderProjectReview, onSubmitPersonalDraft, personalLaneId = 'personal', onNavigatePanel, embedded = false, phone = false, phoneTab = false, phoneCovered = false, phoneVoiceBusy = false, assistantAvatar, alfredAvatarActions, subscribeToAssistantSteps, phoneAssistantBackend, draftKey, onReact, saveAttachment, pickAttachmentFolder, pickFolderUnavailableReason, serversByLane = {}, serverStatusByLane = {}, onCommand, landingTexture, thinkingIndicator = DEFAULT_THINKING_INDICATOR, focusTask = null, onFocusHandled, voiceBackend, voiceSettings, onVoiceSettings, voiceHeader, phoneCall, onOpenBrowser, onVoiceFocus, onOpenProjectTask, onOpenQuestion, onAdminTarget, delegatedTasks=[], phoneTasks, onAlfredThread, onAlfredSettings }: {
  onAlfredThread?: (id: string) => void;
  onAlfredSettings?: () => void;
  /** The phone's one Tasks list across every assistant: ☰ → Tasks opens it and shows its count. */
  phoneTasks?: { count: number; onOpen: () => void };
  /** The personal assistant on its durable host, shown as one more lane in this conversation. */
  delegatedTasks?: AssistantTask[];
  onVoiceFocus?: () => void;
  onOpenProjectTask?: (key: string) => boolean;
  onOpenQuestion?: (target: import("./phone/alfredQuestion").AlfredQuestionTarget) => void;
  voiceBackend?: Backend;
  voiceSettings?: VoiceSettings;
  onVoiceSettings?: (settings: VoiceSettings) => void;
  voiceHeader?: HTMLElement | null;
  phoneCall?: {
    live: boolean;
    look?: 'bar' | 'pill' | 'capsule';
    hint: string;
    onVisibility: (shown: boolean) => void;
    onReturn?: () => void;
    render: (
      button: boolean,
      disabled: boolean,
      header?: { target: HTMLElement; render: PhoneCallHeader },
      banner?: HTMLElement | null,
    ) => ReactNode;
  };
  onOpenBrowser?: () => void;
  personal?: PersonalLane | null;
  renderProjectReview?: RenderProjectReview;
  onSubmitPersonalDraft?: PersonalLane["send"];
  personalLaneId?: string;
  onAdminTarget?: (target: import("./generated/protocol").UiTarget) => void;
  onNavigatePanel?: (section: 'memory' | 'settings' | 'activity' | 'scheduled' | 'actions' | 'notices') => void;
  embedded?: boolean;
  /** Compact touch layout used by the iOS assistant overlay. */
  phone?: boolean;
  phoneTab?: boolean;
  phoneCovered?: boolean;
  phoneVoiceBusy?: boolean;
  assistantAvatar?: ReactNode;
  alfredAvatarActions?: AlfredAvatarActions;
  subscribeToAssistantSteps?: Backend["onAssistantStream"];
  phoneAssistantBackend?: Backend;
  /** Session draft owner: durable host+assistant identity. The caller keys this component by the same value. */
  draftKey?: string;
  onReact?: (workspaceId: string, messageId: string, emoji: MessageReaction, enabled: boolean) => Promise<void>;
  saveAttachment?: (laneId: string, name: string, bytes: Uint8Array) => Promise<string>;
  pickAttachmentFolder?: (laneId: string) => Promise<string | null>;
  pickFolderUnavailableReason?: string;
  serversByLane?: Record<string, (ToolServer & { agent: string })[]>;
  serverStatusByLane?: Record<string, string>;
  onCommand?: (command: Command, laneId: string) => void | Promise<void>;
  /** The glyph rain a new teammate's empty chat shows, as new threads do. */
  landingTexture?: LandingTextureSettings;
  thinkingIndicator?: ThinkingIndicator;
  /** A task Work asked to open; handled once per nonce. */
  focusTask?: { key: string; nonce: number; origin?:'chat'|'work' } | null;
  onFocusHandled?: () => void;
  offlineWorkspaceIds?: string[];
  onOpenEvidence?: (workspaceId: string, evidence: MonitorEvidence) => Promise<void>;
  onOverview?: (text: string) => Promise<void>;
  overviewEntries?: (ReturnType<typeof mergeProjectConversations>[number] & { citations?: { workspaceId: string; evidence: MonitorEvidence }[] })[];
  /** Task cards for every watched project, used when `taskNodes` is not given. */
  tasks?: ReactNode;
  /** Task cards tagged with their project, so a filtered view can show only that project's cards. */
  taskNodes?: { workspaceId: string; node: ReactNode }[];
  /** When set, the conversation shows only this project. The personal assistant lane is hidden while filtering. */
  filterWorkspaceId?: string | null;
  onClearFilter?: () => void;
  taskContext?: ApexAgentTaskContext | null;
  onClearTaskContext?: () => void;
  workspaces: Workspace[];
  monitors: ProjectMonitor[];
  onReply: (workspaceId: string, text: string) => Promise<void>;
  onMutate: (workspaceId: string, ...request: MonitorMutation) => Promise<void>;
  onSetUp: (workspaceId: string) => void;
  onClose: () => void;
  onHide?: () => void;
  onCustomize?: () => void;
  /** Messages at or before this time are hidden; each project's assistant still remembers them. */
  clearedAt?: number;
  onClear?: () => void;
  fullScreen?: boolean;
  onFullScreen?: () => void;
}) {
  const PERSONAL = personalLaneId;
  const names = useMemo(() => Object.fromEntries(workspaces.map((workspace) => [workspace.id, workspace.name])), [workspaces]);
  const watched = (embedded ? [] : workspaces).filter((workspace) => monitors.some((monitor) => monitor.workspaceId === workspace.id));
  const assistant = personal?.assistant ?? null;
  const { mode: suggestionsMode } = useSuggestionsMode(phone && !personal?.offline ? phoneAssistantBackend : undefined);
  const alfredBackend = phone ? phoneAssistantBackend : voiceBackend;
  const streamConnection = useHostConnection(alfredBackend);
  const streamScope = assistant && !personal?.offline && streamConnection.status.kind === "connected"
    ? JSON.stringify([personal?.routeHostId, assistant.hostId, assistant.id, streamConnection.revision])
    : null;
  const [desktopWork, setDesktopWork] = useState<{ backend: Backend; owner: string; eventId: string; label: string } | null>(null);
  useEffect(() => {
    const owner = assistant?.id;
    setDesktopWork(null);
    if (phone || !owner || !streamScope || !voiceBackend?.onAssistantStream) return;
    let live = true;
    const subscription = voiceBackend.onAssistantStream(event => {
      if (!live || event.assistantId !== owner) return;
      if (event.kind === 'work' && event.text) {
        setDesktopWork({ backend: voiceBackend, owner: streamScope, eventId: event.eventId, label: event.text });
      }
      if (event.kind === 'receipt') setDesktopWork(current => current?.eventId === event.eventId ? null : current);
    });
    return () => { live = false; void subscription.then(stop => stop(), () => {}); };
  }, [phone, voiceBackend, assistant?.id, streamScope]);
  const activeDesktopWork = desktopWork && !phone && !personal?.offline &&
    desktopWork.backend === voiceBackend && desktopWork.owner === streamScope &&
    assistant?.events?.some(event => event.id === desktopWork.eventId && event.state === 'processing')
    ? desktopWork : null;

  const phoneWorkScope = phone ? streamScope : null;
  const [phoneWork, setPhoneWork] = useState<{
    scope: string;
    subscribe: NonNullable<Backend["onAssistantStream"]>;
    steps: Map<string, string[]>;
  } | null>(null);
  useEffect(() => {
    setPhoneWork(null);
    if (!phoneWorkScope || !subscribeToAssistantSteps) return;
    let live = true;
    const owner = assistant?.id;
    // The Host can stream the first work label before the pending snapshot arrives.
    const subscription = subscribeToAssistantSteps(event => {
      const { eventId, text } = event;
      if (!live || event.assistantId !== owner || event.kind !== 'work' || !text) return;
      setPhoneWork(current => {
        const previous = current?.scope === phoneWorkScope && current.subscribe === subscribeToAssistantSteps
          ? current.steps : undefined;
        const labels = previous?.get(eventId) ?? [];
        if (labels.at(-1) === text) return current;
        const steps = new Map(previous);
        steps.delete(eventId);
        steps.set(eventId, [...labels, text].slice(-MAX_STEPS));
        // Keep recent events bounded even if their snapshots never reach this phone.
        if (steps.size > MAX_PHONE_WORK_EVENTS) steps.delete(steps.keys().next().value!);
        return { scope: phoneWorkScope, subscribe: subscribeToAssistantSteps, steps };
      });
    });
    return () => { live = false; void subscription.then(stop => stop(), () => {}); };
  }, [phoneWorkScope, subscribeToAssistantSteps, assistant?.id]);

  const pendingReplies=(assistant?.events??[]).filter(e=>e.source?.kind==='human'&&['received','processing'].includes(e.state));
  const pendingReply=pendingReplies.find(e=>e.state==='processing')??pendingReplies[0];
  const replyWorking = pendingReply?.state === 'processing' && !personal?.offline;
  const queuedCount = Math.max(0, pendingReplies.length - 1);
  const replyTime = !personal?.offline && pendingReply?.receivedAt != null ? <ReplyElapsed receivedAt={pendingReply.receivedAt} /> : null;
  const homeEnabled = !!(assistant && personal?.home && alfredBackend);
  const [homePage, setHomePage] = useState<HomePage | null>(null);
  const newestBrief = assistant?.messages.filter(m => m.card?.kind === 'brief').at(-1)?.id;
  const [stream, setStream] = useState<{ backend: Backend; owner: string; event: string; text: string } | null>(null);
  useEffect(() => {
    setStream(null);
    const owner = assistant?.id;
    if (!owner || !streamScope || !alfredBackend?.onAssistantStream || !homeEnabled) return;
    let live = true;
    const subscription = alfredBackend.onAssistantStream(event => {
      if (live && event.assistantId === owner && event.kind === 'text') {
        setStream(previous => event.text ? { backend: alfredBackend, owner: streamScope, event: event.eventId, text: event.text }
          : previous?.event === event.eventId ? null : previous);
      }
    });
    return () => { live = false; void subscription.then(stop => stop(), () => {}); };
  }, [alfredBackend, assistant?.id, streamScope, homeEnabled]);
  const streaming = stream && !personal?.offline && stream.backend === alfredBackend && stream.owner === streamScope &&
    pendingReply?.id === stream.event && pendingReply.state === 'processing' ? stream.text : '';
  const pendingSteps = pendingReply && phoneWork?.scope === phoneWorkScope && phoneWork.subscribe === subscribeToAssistantSteps
    ? phoneWork.steps.get(pendingReply.id) : undefined;
  const personalTag = personal ? `${personal.name} · ${personal.hostName}` : '';
  // Projects plus the personal assistant: a reply goes to whichever is named, or the last one discussed.
  const lanes = [...watched.map((workspace) => ({ id: workspace.id, name: workspace.name })), ...(assistant ? [{ id: PERSONAL, name: personal!.name }] : [])];
  const laneNames: Record<string, string> = assistant ? { ...names, [PERSONAL]: personalTag } : names;
  const conversationFrom = Math.max(clearedAt, assistant?.conversationFrom ?? 0);
  const openApprovals = useMemo(() => new Set((assistant?.tasks ?? []).filter(task =>
    task.deletedAt == null && task.status === 'needsYou' && task.decision?.status === 'open'
  ).map(task => task.id)), [assistant?.tasks]);
  const personalEntries = useMemo(() => retainedConversationMessages(assistant, clearedAt, delegatedTasks, personal?.taskControls).map((item) => ({
    workspaceId: PERSONAL, project: personalTag, personal: item,
    approvalId: item.kind === 'approval' && item.taskId && openApprovals.has(item.taskId) ? item.taskId : undefined,
    message: { id: item.id, role: item.role === 'human' ? 'human' : 'assistant', text: item.text, at: item.at, evidence: [] as MonitorEvidence[], reactions: item.reactions },
  })), [assistant, personalTag, delegatedTasks, clearedAt, PERSONAL, openApprovals, personal?.taskControls]);
  const conversationName = assistantDisplayName(personal?.name);
  const allEntries = useMemo(() => [...(embedded ? [] : mergeProjectConversations(monitors, names)), ...overviewEntries, ...personalEntries].sort((a, b) => a.message.at - b.message.at), [embedded, monitors, names, overviewEntries, personalEntries]);
  const entries = useMemo(() => allEntries.filter(entry => entry.message.at > conversationFrom && (!filterWorkspaceId || entry.workspaceId === filterWorkspaceId)), [allEntries, conversationFrom, filterWorkspaceId]);
  const waitingForHistory = !assistant && !!personal?.ref && (embedded || phoneTab);
  const historyScope = assistant && (embedded || phoneTab) && !filterWorkspaceId && entries.every(entry => 'personal' in entry)
    ? JSON.stringify([assistant.hostId, assistant.id, conversationFrom]) : null;
  // Direct replies retain their original kind and timestamp in the transcript.
  const newestAssistantReply = suggestionsMode === 'next_steps'
    ? entries.filter(entry => 'personal' in entry && entry.personal.role === 'assistant' &&
      (entry.personal.kind === 'chat' || entry.personal.kind === 'delegation_failed')).at(-1)
    : undefined;
  const newestOutgoing = phoneTab && !personal?.offline
    ? entries.flatMap(entry => 'personal' in entry && entry.personal.role === 'human' ? [entry.personal] : []).at(-1)
    : undefined;
  const sourceEventId = newestOutgoing?.eventId;
  // The Host uses the same event ID for the outgoing message, worker event, and saved reply.
  const seenMessageId = sourceEventId && (
    pendingReplies.some(event => event.id === sourceEventId && event.state === 'processing') ||
    assistant?.messages.some(message => message.eventId === sourceEventId && message.role === 'assistant' &&
      (message.kind === 'chat' || message.kind === 'delegation_failed'))
  ) ? newestOutgoing?.id : undefined;
  // A teammate nobody has talked to yet: show the welcome, not an empty transcript.
  const pendingDelivery = personal?.delivery;
  const pendingCount = pendingDelivery?.pending.length ?? 0;
  const firstRun = embedded && !!assistant && allEntries.length === 0 && !assistant.tasks?.length && !pendingCount;
  // Only the filtered project's findings and failed checks show while filtering.
  const inView = (workspaceId: string) => !filterWorkspaceId || workspaceId === filterWorkspaceId;
  const now = Date.now();
  const findings = monitors.flatMap((monitor) => monitor.findings
    .filter((finding) => finding.status === 'open' && !(finding.snoozedUntil && finding.snoozedUntil > now))
    .map((finding) => ({ workspaceId: monitor.workspaceId, finding })))
    .filter((item) => inView(item.workspaceId));
  const shownTasks = taskNodes ? (filterWorkspaceId ? taskNodes.filter((item) => item.workspaceId === filterWorkspaceId) : taskNodes).map((item) => item.node) : tasks;
  const filterName = filterWorkspaceId ? names[filterWorkspaceId] ?? 'Project' : '';
  const phoneDraft = phone && draftKey ? alfredTextDraftFor(draftKey) : null;
  const [dismissedOwner, dismissPriorDraft] = useAssistantComposerDraftState(draftKey, 'dismissedOwner', '');
  const priorDraft = personal?.previousDraft;
  const [text, writeDraftText] = useAssistantComposerDraftState(draftKey, 'text', phoneDraft?.text ?? '');
  const writeText: typeof writeDraftText = (next) => {
    if (!phoneDraft) { writeDraftText(next); return; }
    const current = assistantComposerDraftFor(draftKey)!.fields.get('text') as string;
    const value = typeof next === 'function' ? next(current) : next;
    if (value !== current) phoneDraft.change(value);
    writeDraftText(value);
  };
  useEffect(() => {
    if (!phoneDraft) return;
    // The phone roster can prefill a new assistant before its composer mounts.
    const prefilled = assistantComposerDraftFor(draftKey)?.fields.get('text');
    if (typeof prefilled === 'string' && prefilled && prefilled !== phoneDraft.text) phoneDraft.change(prefilled);
    const saveOnBackground = () => { if (document.hidden) phoneDraft.flush(); };
    document.addEventListener('visibilitychange', saveOnBackground);
    window.addEventListener('pagehide', phoneDraft.flush);
    return () => {
      document.removeEventListener('visibilitychange', saveOnBackground);
      window.removeEventListener('pagehide', phoneDraft.flush);
      phoneDraft.flush();
    };
  }, [draftKey, phoneDraft]);
  const [attachedDesign, setAttachedDesign] = useAssistantComposerDraftState<CapturedDesign | null>(draftKey, 'attachedDesign', null);
  const [availableDesign, setAvailableDesign] = useState<{cwd: string; path: string} | null>(null);
  useEffect(() => observeDesignContext(design => {
    setAvailableDesign(current => {
      if (!design?.cwd || design.host !== personal?.designRoute) return null;
      return current?.cwd === design.cwd && current.path === design.designPath ? current : {cwd: design.cwd, path: design.designPath};
    });
  }), [personal?.designRoute]);
  const [replyQuotes, setReplyQuotes] = useAssistantComposerDraftState<(MessageQuote & { laneId: string })[]>(draftKey, 'replyQuotes', []);
  /** A second Reply stacks instead of replacing; exact duplicates are ignored. The first quote fixes the lane. */
  const addReplyQuote = (quote: MessageQuote & { laneId: string }) => {
    setReplyQuotes((list) => list.some((item) => item.messageId === quote.messageId && item.laneId === quote.laneId && item.text === quote.text) ? list : [...list, quote]);
    setDraftTaskContext(null); onClearTaskContext?.(); setFocus(quote.laneId); setDraftFallback(quote.laneId); requestAnimationFrame(() => composerInput.current?.focus());
  };
  const [attachmentState, setAttachmentState] = useAssistantComposerDraftState<{ paths: string[]; pending: boolean; hasErrors: boolean; held?: boolean }>(draftKey, 'attachmentState', { paths: [], pending: false, hasErrors: false });
  // Tells whoever filled this box from outside that it empties because its message is going out.
  const [, setGoingOut] = useAssistantComposerDraftState(draftKey, 'sending', false);
  const [fileAttachmentLane, setAttachmentLane] = useAssistantComposerDraftState<string | null>(draftKey, 'attachmentLane', null);
  const attachmentLane = attachedDesign ? PERSONAL : fileAttachmentLane;
  const [draftTaskContext, setDraftTaskContext] = useAssistantComposerDraftState<ApexAgentTaskContext | null | undefined>(draftKey, 'draftTaskContext', undefined);
  const selectedTaskContext = draftTaskContext === undefined ? taskContext : draftTaskContext;
  const [busy, setBusy] = useAssistantComposerDraftState(draftKey, 'busy', false);
  // Task cards whose details and history are expanded.
  const [openTasks, setOpenTasks] = useState<string[]>([]);
  const [error, setError] = useAssistantComposerDraftState(draftKey, 'error', '');
  const [focus, setFocus] = useAssistantComposerDraftState<string | null>(draftKey, 'focus', null);
  // The assistant's detail panels open as a sheet over the transcript.
  const [panelOpen, setPanelOpen] = useState<PanelName | null>(null);
  const [calling, setCalling] = useState(false);
  const [alfredBrowserOpen, setAlfredBrowserOpen] = useState(false);
  const openAlfredBrowser = () => { setPanelOpen(null); setAlfredBrowserOpen(true); };
  const [phoneCallHeader, setPhoneCallHeader] = useState<HTMLSpanElement | null>(null);
  const [phoneCallBanner, setPhoneCallBanner] = useState<HTMLDivElement | null>(null);
  const [tldr,setTldr]=useAssistantComposerDraftState(draftKey,'tldr',false);
  const [planOn,setPlanOn]=useAssistantComposerDraftState(draftKey,'planOn',false);
  const shipOffers = useShipOffers(personal);
  const voice=useAssistantVoice({lane:personal,backend:voiceBackend,settings:voiceSettings,onSettings:onVoiceSettings,onFocus:onVoiceFocus});
  // One conversation, plus a Tasks view. Each project's task components report their rows here by store.
  const [savedView, setSavedView] = useAssistantComposerDraftState<'chat' | 'tasks' | 'notifications'>(draftKey, 'view', 'chat');
  // Embedded in the assistant workspace there are no view tabs, so a saved
  // tasks view would hide the composer with no way back. It always opens on chat.
  const [embeddedView, setEmbeddedView] = useState<'chat' | 'tasks' | 'notifications'>('chat');
  const view = embedded ? embeddedView : savedView;
  const setView = embedded ? setEmbeddedView : setSavedView;
  const [selectedKey, setSelectedKey] = useAssistantComposerDraftState<string | null>(draftKey, 'selectedKey', null);
  const onCallVisibility = phoneCall?.onVisibility;
  useEffect(() => {
    if (!onCallVisibility) return;
    onCallVisibility(view === 'chat');
    return () => onCallVisibility(false);
  }, [onCallVisibility, view]);
  useEffect(() => {
    if (!phoneCall?.onReturn) return;
    setSelectedKey(null);
    setView('chat');
    phoneCall.onReturn();
  }, [phoneCall?.onReturn, setSelectedKey, setView]);
  const [placeFilter, setPlaceFilter] = useAssistantComposerDraftState<string | null>(draftKey, 'placeFilter', null);
  const [reported, setReported] = useState<Record<string, TaskSummary[]>>({});
  const [noticesSeenThrough, setNoticesSeenThrough] = useState(0);
  const scroller = useRef<HTMLDivElement | null>(null);
  const hasComposer = watched.length > 0 || !!selectedTaskContext || !!assistant;
  const composerShell = useRef<HTMLFormElement | null>(null);
  useLayoutEffect(() => {
    const form = composerShell.current;
    if (!embedded || !hasComposer || !form) return;
    const workspace = form.closest<HTMLElement>('.assistant-workspace');
    if (!workspace) return;
    const place = () => {
      const height = form.getBoundingClientRect().height;
      if (height) workspace.style.setProperty('--assistant-browser-bottom', `${height + 12}px`);
    };
    place();
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(place);
    observer?.observe(form);
    return () => {
      observer?.disconnect();
      workspace.style.removeProperty('--assistant-browser-bottom');
    };
  }, [embedded, hasComposer]);
  const composerInput = useRef<HTMLTextAreaElement | null>(null);
  const composerMenu = useRef<ComposerMenuHandle | null>(null);
  const composerTools = useRef<ApexAgentComposerToolsHandle | null>(null);
  const [caret, setCaret] = useState(0);
  const savedScroll = useMemo(() => {
    type ScrollPosition = { chat: number | null; tasks: number; notifications: number; history?: HistoryCursor };
    const draft = assistantComposerDraftFor(draftKey);
    const saved = draft?.fields.get('scroll') as ScrollPosition | undefined;
    if (saved) return saved;
    const initial: ScrollPosition = { chat: null, tasks: 0, notifications: 0 };
    draft?.fields.set('scroll', initial);
    return initial;
  }, [draftKey]);
  const stateRef = useRef<{ view: 'chat' | 'tasks' | 'notifications'; selectedKey: string | null }>({ view: 'chat', selectedKey: null });
  stateRef.current = { view, selectedKey };
  const openPanel = (name: PanelName, event?: { currentTarget: EventTarget | null }) => {
    (event?.currentTarget as HTMLElement | null | undefined)?.closest?.('details')?.removeAttribute('open');
    if (onNavigatePanel && (name === 'memory' || name === 'settings' || name === 'activity')) onNavigatePanel(name);
    else setPanelOpen(name);
  };
  // The project a draft continues is fixed when typing starts, so a background message can't redirect it.
  const [draftFallback, setDraftFallback] = useAssistantComposerDraftState<string | null>(draftKey, 'draftFallback', null);
  // Clear only hides messages, so the project last discussed is still taken from the full history.
  // While filtering, the filtered project is the default target.
  const lastSpoken = filterWorkspaceId ?? allEntries[allEntries.length - 1]?.workspaceId ?? null;
  const fallbackLane = filterWorkspaceId ?? focus ?? draftFallback ?? lastSpoken ?? (assistant ? PERSONAL : null);
  // The project the @ menu's handle names (see laneMentions), read like a room reads a mention.
  const laneHandles = laneMentions(lanes);
  const mentioned = mentionedLane(text, lanes);
  const target = replyQuotes[0]?.laneId ?? (filterWorkspaceId ? filterWorkspaceId : mentioned ?? replyTarget(text, lanes, fallbackLane));
  // The every-project checks read plain words, never inside a project's @handle: "@all-hands" names All Hands only.
  const prose = withoutLaneMentions(text, lanes);
  // Consume longer names first so "Mobile launch" does not also select "Mobile".
  let unmatched = prose;
  const namedProjects = [...lanes].sort((a, b) => b.name.length - a.name.length).filter((workspace) => {
    const name = workspace.name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const pattern = new RegExp(`(^|[^\\p{L}\\p{N}_])${name}(?=$|[^\\p{L}\\p{N}_])`, 'giu');
    if (!pattern.test(unmatched)) return false;
    unmatched = unmatched.replace(pattern, ' '); return true;
  });
  const globalReply = !filterWorkspaceId && !replyQuotes.length && !attachmentLane && !!onOverview && (mentionsAll(text) || /\b(everywhere|all (?:my |the )?(?:projects|threads)|across (?:my |the )?projects|overall)\b/i.test(prose) || namedProjects.length > 1 || (!mentioned && !namedProjects.length && (fallbackLane === '*' || !fallbackLane)));
  // Aggregate transcripts contain unrelated projects; recall only the composer's lane.
  const historyLane = globalReply ? '*' : attachmentLane ?? replyQuotes[0]?.laneId ?? target;
  const composerHistory = useComposerHistory(JSON.stringify([draftKey, assistant?.hostId, assistant?.id, filterWorkspaceId, focus, attachmentLane, replyQuotes[0]?.laneId]), text, writeText, () => assistantHistoryTexts(entries, historyLane), assistantComposerDraftFor(draftKey));
  const setText = composerHistory.setText;
  const speech = useMemo(() => (phoneTab && !embedded ? getSpeech() : null), [phoneTab, embedded]);
  const [dictating, setDictating] = useState(false);
  const [dictationError, setDictationError] = useState('');
  const dictation = useRef<{ abort: AbortController; discarded: boolean; stopped: boolean } | null>(null);
  const textRef = useRef(text);
  textRef.current = text;
  const stopDictation = useCallback((discard = false) => {
    const current = dictation.current;
    if (!current) return;
    if (discard) current.discarded = true;
    current.stopped = true;
    current.abort.abort();
    setDictating(false);
  }, []);
  useEffect(() => {
    if (view !== 'chat' || !!panelOpen || alfredBrowserOpen || calling || !!phoneCall?.live || phoneVoiceBusy || phoneCovered) stopDictation(true);
  }, [view, panelOpen, alfredBrowserOpen, calling, phoneCall?.live, phoneVoiceBusy, phoneCovered, stopDictation]);
  useEffect(() => () => stopDictation(true), [stopDictation]);
  const applyDictated = (base: string, spoken: string) => {
    const next = mergeDictatedDraft(base, spoken);
    if (next === textRef.current) return;
    if (!base.trim() && next.trim()) {
      setDraftFallback(filterWorkspaceId ?? focus ?? lastSpoken ?? (assistant ? PERSONAL : onOverview ? '*' : null));
      setDraftTaskContext(selectedTaskContext);
    }
    textRef.current = next;
    setText(next);
    setCaret(next.length);
  };
  const dictate = async () => {
    if (dictation.current && !dictation.current.stopped) {
      stopDictation(false);
      return;
    }
    if (!speech?.canListen || busy || phoneVoiceBusy || phoneCall?.live || calling) return;
    if (dictation.current) dictation.current.discarded = true;
    const base = textRef.current;
    const session = { abort: new AbortController(), discarded: false, stopped: false };
    dictation.current = session;
    setDictationError('');
    setDictating(true);
    try {
      const result = await speech.listen((partial) => {
        if (!session.discarded && !session.abort.signal.aborted) applyDictated(base, partial);
      }, session.abort.signal);
      if (!session.discarded && result) applyDictated(base, result);
    } catch (cause) {
      if (!session.discarded && !session.abort.signal.aborted) setDictationError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (dictation.current === session) {
        dictation.current = null;
        setDictating(false);
      }
    }
  };
  const panelOwnsScroll = embedded || phoneTab;
  const bottom = useRef<HTMLDivElement | null>(null);
  const isPinnedToBottom = useRef(savedScroll.chat === null);
  const focusId = embedded && assistant && focusTask ? personalEntries.find(entry =>
    entry.message.id === focusTask.key || (entry.approvalId && (
      entry.approvalId === focusTask.key ||
      personalTaskKey(assistant.hostId, entry.approvalId, personal?.ref?.assistantId) === focusTask.key
    ))
  )?.message.id : undefined;
  const history = useRetainedHistory(entries, waitingForHistory ? undefined : historyScope, focusId && focusTask ? { id: focusId, nonce: focusTask.nonce } : null, scroller, isPinnedToBottom, savedScroll);
  const phoneScrollGesture = useRef(false);
  const markPhoneScrollGesture = () => {
    if (stateRef.current.view === 'chat') phoneScrollGesture.current = true;
  };
  // `busy` only updates on the next render; this blocks a second Enter pressed before then.
  const sending = useRef(false);
  useEffect(() => {
    if (stateRef.current.view !== 'chat') return;
    if (isPinnedToBottom.current) {
      if (scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
      if (!panelOwnsScroll) bottom.current?.scrollIntoView?.({ block: 'end' });
    }
  }, [historyScope, entries.length, entries.at(-1)?.message.id, findings.length, assistant?.messages?.length, assistant?.tasks?.length, pendingReply?.id, pendingReplies.length, pendingCount, seenMessageId, panelOwnsScroll, streaming]);
  useEffect(() => {
    const el = scroller.current;
    if (!panelOwnsScroll || waitingForHistory || !el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => {
      if (stateRef.current.view === 'chat' && isPinnedToBottom.current && el.clientHeight) el.scrollTop = el.scrollHeight;
    });
    observer.observe(el);
    if (el.firstElementChild) observer.observe(el.firstElementChild);
    return () => observer.disconnect();
  }, [panelOwnsScroll, waitingForHistory]);
  // Returning to a view puts its list back where it was; a detail always starts at the top.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (view === 'chat') {
      if (waitingForHistory) return;
      el.scrollTop = savedScroll.chat ?? el.scrollHeight;
      if (phoneTab) isPinnedToBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 40;
    } else if (view === 'tasks') el.scrollTop = selectedKey ? 0 : savedScroll.tasks;
    else el.scrollTop = savedScroll.notifications;
  }, [view, selectedKey, savedScroll, phoneTab, waitingForHistory]);
  const rememberScroll = useCallback((top = scroller.current?.scrollTop ?? 0) => {
    const current = stateRef.current;
    if (current.view === 'chat' && !waitingForHistory) savedScroll.chat = isPinnedToBottom.current ? null : top;
    else if (current.view === 'tasks' && !current.selectedKey) savedScroll.tasks = top;
    else if (current.view === 'notifications') savedScroll.notifications = top;
  }, [savedScroll, waitingForHistory]);
  const switchView = (next: 'chat' | 'tasks' | 'notifications') => {
    const current = stateRef.current;
    rememberScroll();
    if (next === 'notifications' && current.view !== 'notifications' && !filterWorkspaceId && personal?.seeNotices && (assistant?.notices ?? []).some((notice) => notice.deliveredAt && !notice.seenAt)) {
      const cutoff = Date.now();
      void run(async () => { await personal.seeNotices!(); setNoticesSeenThrough(cutoff); });
    }
    setView(next); setSelectedKey(null);
  };
  const shareOwner = embedded && !phone && !phoneTab && !personal?.offline && assistant?.id && assistant.hostId &&
    !assistant.privacy?.localOnly && !panelOpen && !calling && !filterWorkspaceId && !selectedKey && (view === 'chat' || view === 'tasks')
    ? JSON.stringify([assistant.hostId, assistant.id, assistant.conversationFrom ?? 0]) : undefined;
  useEffect(() => {
    const panel = scroller.current;
    if (!panel || !shareOwner) return;
    const chat = () => switchView('chat');
    const tasks = () => switchView('tasks');
    panel.addEventListener('deck-viewer-chat', chat);
    panel.addEventListener('deck-viewer-tasks', tasks);
    return () => {
      panel.removeEventListener('deck-viewer-chat', chat);
      panel.removeEventListener('deck-viewer-tasks', tasks);
    };
  }, [shareOwner, view]);
  const [detailOrigin,setDetailOrigin]=useState<'chat'|'work'>('chat');
  const openTask = useCallback((key: string) => {
    if(onOpenProjectTask?.(key))return;setDetailOrigin('chat');
    rememberScroll();
    setView('tasks'); setSelectedKey(key);
  }, [onOpenProjectTask, rememberScroll]);
  useEffect(() => {
    if (!focusTask) return;
    if (focusId) {
      const el = scroller.current?.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(focusId)}"] > article`);
      if (el) {
        el.scrollIntoView({ block: 'center' });
        el.classList.add('is-highlighted');
        setTimeout(() => el.classList.remove('is-highlighted'), 1500);
        onFocusHandled?.();
        return;
      }
    }
    openTask(focusTask.key);
    setDetailOrigin(focusTask.origin ?? 'chat');
    onFocusHandled?.();
  }, [focusTask?.nonce]);
  // Rows are replaced per store. Identical rows keep the same state, so a store reporting on every render cannot loop.
  const report = useCallback((storeKey: string, rows: TaskSummary[]) => {
    setReported((current) => JSON.stringify(current[storeKey]) === JSON.stringify(rows) ? current : { ...current, [storeKey]: rows });
  }, []);
  const taskContextValue = useMemo(() => ({ display: view === 'chat' ? 'links' as const : 'tasks' as const, selectedKey, openTask, report }), [view, selectedKey, openTask, report]);

  const run = async (work: () => Promise<void>) => {
    setBusy(true); setError('');
    try { await work(); } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); } finally { setBusy(false); }
  };
  const sendPersonal = personal?.queueMessage ?? personal?.send;
  const sendSuggestion = (text: string) => {
    if (!sendPersonal || personal?.offline || assistant?.paused || busy || sending.current) return;
    sending.current = true;
    void run(async () => {
      try { await sendPersonal(text); }
      finally { sending.current = false; }
    });
  };
  // On the phone a Next step goes into the box after anything already typed,
  // so it can be edited before sending (the thread composer does the same).
  const fillSuggestion = (prompt: string) => {
    stopDictation(true);
    setDictationError('');
    const next = stepDraft(text, prompt);
    setText(next); setCaret(next.length);
    requestAnimationFrame(() => { const input = composerInput.current; if (!input) return; input.focus(); input.setSelectionRange(next.length, next.length); });
  };
  const exportConversation = (format: 'markdown' | 'json') => {
    const payload = format === 'json'
      ? JSON.stringify(entries.map(({ workspaceId, project, message }) => ({ workspaceId, project, ...message })), null, 2)
      : entries.map(({ project, message }) => `## ${project} · ${new Date(message.at).toLocaleString()}\n\n${message.role === 'human' ? '**You**' : `**${conversationName}**`}\n\n${message.text}`).join('\n\n---\n\n');
    const blob = new Blob([payload], { type: format === 'json' ? 'application/json' : 'text/markdown' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url; anchor.download = `apex-agent-conversation.${format === 'json' ? 'json' : 'md'}`;
    anchor.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 0);
  };
  const handoffTasks = personal?.handoffControl ? delegatedTasks.filter(task => !task.resultData?.archivedAtMs && task.lineage?.assistant.assistantId === assistant?.id && task.lineage?.assistant.hostId === assistant?.hostId) : [];
  const handoffMessageIds = new Map(handoffTasks.flatMap(task => {
    const announcement = assistant?.messages.filter(message => message.role === 'assistant' && message.kind === 'chat' && message.eventId === task.lineage?.sourceEventId).at(-1);
    return announcement ? [[task.id, announcement.id] as const] : [];
  }));
  const handoffPill = (task: AssistantTask, sentence?: string) => <HandoffPillView offline={!!personal?.offline || offlineWorkspaceIds.includes(task.workspaceId)} task={task} sentence={sentence} progress={task.conversationProgress} events={task.conversationEvents} threadLabel={workspaces.find(w => w.id === task.workspaceId)?.name ?? task.workspaceId} onOpen={taskId => onOpenProjectTask?.(projectTaskKey(task.owner.hostId, task.owner.workspaceId, taskId))} onStop={(taskId, expectedTaskRevision) => void run(async () => { await personal!.handoffControl!({taskId, expectedTaskRevision, action:'stop'}); })} onRetry={(taskId, expectedTaskRevision) => void run(async () => { await personal!.handoffControl!({taskId, expectedTaskRevision, action:'retry'}); })} />;

  const localPlan = embedded || phone;
  const runCommand = (command: Command, lane: string) => {
    if (localPlan && command.name === 'plan') { setPlanOn(current => !current); return; }
    if (command.name === 'clear') {
      if (onClear && window.confirm(`Hide this conversation on ${LOCAL_HOST_REFERENCE}? Tasks and notifications stay available.`)) onClear();
      return;
    }
    if (command.name === 'export') { exportConversation(command.format); return; }
    if (onCommand) { void run(() => Promise.resolve(onCommand(command, lane))); return; }
    setError(`/${command.name} is unavailable in this ${conversationName} conversation.`);
  };
  const send = (event: React.FormEvent) => {
    event.preventDefault();
    stopDictation(true);
    setDictationError('');
    isPinnedToBottom.current = true;
    if (busy || sending.current || attachmentState.pending || attachmentState.hasErrors) return;
    const raw = text.trim();
    const parsed = parseComposer(raw);
    if ('command' in parsed) {
      if (parsed.command.name === 'unknown') { setError(`Unknown command: ${parsed.command.typed}`); return; }
      const commandTarget = attachmentLane ?? replyQuotes[0]?.laneId ?? target ?? PERSONAL;
      setText(''); runCommand(parsed.command, commandTarget); return;
    }
    const message = parsed.text.startsWith('//') ? parsed.text.slice(1) : parsed.text;
    const capturedTools = composerTools.current;
    const held = capturedTools?.held() ?? false;
    let capturedPaths = capturedTools?.paths() ?? [];
    if ((!message && !capturedPaths.length && !held) || (!selectedTaskContext && !target && !globalReply)) return;
    sending.current = true;
    if (phoneTab && scroller.current) {
      phoneScrollGesture.current = false;
      isPinnedToBottom.current = true;
      scroller.current.scrollTop = scroller.current.scrollHeight;
    }
    // Empty the box now so anything typed while waiting survives; a failed send restores the message only into an empty box.
    const capturedTask = replyQuotes.length ? null : selectedTaskContext;
    const capturedQuotes = replyQuotes;
    const sendLane = attachmentLane ?? capturedQuotes[0]?.laneId ?? target;
    const withQuote = capturedQuotes.length ? `${formatApexAgentQuote(capturedQuotes)}${message}` : message;
    const compose=()=>{
      const decorated=capturedTools?.decorate(withQuote) ?? withQuote;
      return withTldr(planOn?`Plan only. Inspect and propose a plan; do not execute or edit files.\n\n${decorated}`:decorated,tldr);
    };
    let outgoing=compose();
    setGoingOut(true);
    const sentDraft = phoneDraft?.beginSend(text);
    if (sentDraft) writeDraftText('');
    else setText('');
    setDraftFallback(null); setDraftTaskContext(undefined); setFocus(globalReply ? '*' : sendLane);
    void run(async () => {
      try {
        // Files that waited for Send leave the device now, before the message that names them.
        if (held) { await capturedTools!.uploadHeld(); capturedPaths = capturedTools!.paths(); outgoing = compose(); }
        if (capturedTask) await capturedTask.send(outgoing);
        else if (globalReply || sendLane === '*') await onOverview!(outgoing);
        else if (sendLane === PERSONAL) {
          if (!sendPersonal) throw new Error('This assistant is no longer available.');
          await (onSubmitPersonalDraft ?? sendPersonal)(outgoing, attachedDesign ?? undefined);
          setAttachedDesign(null);
        }
        else await onReply(sendLane!, outgoing);
        sentDraft?.acknowledge();
        capturedTools?.clear(capturedPaths);
        if (capturedQuotes.length) setReplyQuotes((current) => current === capturedQuotes ? [] : current);
      } catch (cause) {
        if (sentDraft) {
          if (sentDraft.restore()) {
            setDraftTaskContext(capturedTask);
            writeDraftText(text);
          }
        } else setText((current) => { if (current.trim()) return current; setDraftTaskContext(capturedTask); return message; });
        throw cause;
      } finally {
        sending.current = false;
        setGoingOut(false);
      }
    });
  };
  const online = monitors.filter((monitor) => !offlineWorkspaceIds.includes(monitor.workspaceId));
  const active = online.filter((monitor) => !monitor.completed);
  const anyPaused = active.some((monitor) => monitor.paused);
  const failed = active.filter((monitor) => monitor.error && !monitor.paused);
  const pausedCount = active.filter((monitor) => monitor.paused).length;
  const watchingCount = active.filter((monitor) => !monitor.paused && !monitor.error && !monitor.activeCheck).length;
  const checkingCount = active.filter((monitor) => !monitor.paused && monitor.activeCheck).length;
  const status = !monitors.length ? 'Not watching any project yet' : [
    watchingCount ? `Watching ${watchingCount} project${watchingCount === 1 ? '' : 's'}` : '',
    checkingCount ? `${checkingCount} checking` : '',
    pausedCount ? `${pausedCount} paused` : '',
    online.filter((monitor) => monitor.completed).length ? `${online.filter((monitor) => monitor.completed).length} complete` : '',
    monitors.length - online.length ? `${monitors.length - online.length} offline` : '',
    failed.length ? `${failed.length} check${failed.length === 1 ? '' : 's'} failed` : '',
    findings.length ? `${findings.length} need${findings.length === 1 ? 's' : ''} you` : '',
  ].filter(Boolean).join(' · ');
  const personalWaiting = openApprovals.size;
  const proposedSchedules = (assistant?.schedules ?? []).filter((schedule) => schedule.status === 'proposed' && schedule.decision?.status === 'open');
  const personalStatus = !personal || filterWorkspaceId ? '' : personal.offline ? `${personal.name} on ${personal.hostName} · Offline` : assistant ? `${personal.name} on ${personal.hostName}${assistant.paused ? ' · Paused' : ''}${personalWaiting ? ` · ${personalWaiting} waiting for you` : ''}` : '';
  const headline = [monitors.length || !personalStatus ? status : '', personalStatus].filter(Boolean).join(' · ');
  const unseenNotices = filterWorkspaceId ? 0 : (assistant?.notices ?? []).filter((notice) => notice.deliveredAt && !notice.seenAt && notice.deliveredAt > noticesSeenThrough).length;
  // Which machine a task runs on: the assistant's own, or another machine it knows by name.
  const machineOf = (task: PersonalTask) => {
    const host = task.operation?.host;
    if (!assistant || !host || host === assistant.hostId) return personal?.hostName ?? '';
    return assistant.machines?.find((machine) => machine.hostId === host)?.name ?? host;
  };
  const planRows = (plan: NonNullable<PersonalTask['operation']>['plan']) => {
    if (!plan) return null;
    const until = plan.until ? [plan.until.exitCode !== undefined ? `exit code ${plan.until.exitCode}` : '', plan.until.outputContains ? `output contains “${plan.until.outputContains}”` : '', plan.until.outputLacks ? `output lacks “${plan.until.outputLacks}”` : ''].filter(Boolean).join(', ') : '';
    return <>
      {plan.startAt !== undefined && <><dt>Starts</dt><dd>{whenText(plan.startAt)}</dd></>}
      {plan.everyMs !== undefined && <><dt>Repeats</dt><dd>{everyText(plan.everyMs)}{plan.maxRuns !== undefined ? `, up to ${plan.maxRuns} runs` : ''}</dd></>}
      {until && <><dt>Stops when</dt><dd>{until}</dd></>}
      {plan.deadlineAt !== undefined && <><dt>Deadline</dt><dd>{whenText(plan.deadlineAt)}</dd></>}
      {plan.timeoutMs !== undefined && <><dt>Timeout</dt><dd>{plan.timeoutMs / 1000} seconds</dd></>}
      {plan.after && <><dt>After</dt><dd>task {plan.after}</dd></>}
    </>;
  };
  const operationDetailsFor = (task: PersonalTask) => {
    const op = task.operation;
    if (!op) return null;
    const command = operationArguments(op.argv);
    return <dl className="apex-agent-operation">
      <dt>Action</dt><dd><code>{op.tool}</code></dd>
      {op.argv.length > 0 && <><dt>{op.tool === 'machine.selection' ? 'App' : op.tool === 'machine.search' ? 'Search' : op.tool === 'machine.read' ? 'File' : op.tool === 'host.command' ? 'Command' : 'Arguments'}</dt><dd><code>{command}</code></dd></>}
      {op.tool !== 'machine.selection' && op.cwd && <><dt>Folder</dt><dd><code>{op.tool.startsWith('machine.') ? 'Approved text files' : op.cwd}</code></dd></>}
      <dt>Machine</dt><dd>{machineOf(task)}{op.host !== machineOf(task) && <> · <code>{op.host}</code></>}</dd>
      {planRows(op.plan)}
    </dl>;
  };
  const cadenceOf = (schedule: { everyMs?: number; dailyAt?: string }) => schedule.everyMs ? everyText(schedule.everyMs) : schedule.dailyAt ? `Daily at ${schedule.dailyAt}` : 'Scheduled';
  const taskOf = (id?: string): PersonalTask | undefined => assistant?.tasks.find((task) => task.id === id&&task.deletedAt==null);
  const clock = (ts: number) => new Date(ts).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  const plain = (text: string) => text.split('```').filter((_, index) => index % 2 === 0).join(' ').replace(/`/g, '').replace(/\s+/g, ' ').trim();
  // Every personal task as a Tasks row, with its owning host in the key.
  const personalRows: TaskSummary[] = !assistant ? [] : assistant.tasks.filter(task=>task.deletedAt==null).map((task) => {
    const stopping = cancellationPending(task, assistant.tasks);
    const results = (assistant.messages ?? []).filter((line) => line.taskId === task.id && line.kind === 'result');
    return {
      key: personalTaskKey(assistant.hostId, task.id, personal?.ref?.assistantId), source: 'personal', hostId: assistant.hostId, workspaceId: '', id: task.id,
      title: task.goal, place: machineOf(task), worker: task.kind === 'helper' ? 'Helper' : personal!.name,
      status: task.status, statusLabel: stopping ? 'Cancelling…' : PERSONAL_STATUS[task.status] ?? task.status, group: stopping ? 'active' : personalTaskGroup(task),
      result: results.length ? plain(results[results.length - 1].text) : '', updatedAt: task.updatedAt,
    };
  });
  const taskLinkText = (task: PersonalTask) => {
    const asking = task.status === 'needsYou' && task.decision?.status === 'open';
    return asking ? `Task · Waiting for you · ${task.goal} ›` : task.status === 'done' ? `Result ready · ${task.goal} ›` : `Task · ${PERSONAL_STATUS[task.status] ?? task.status} · ${task.goal} ›`;
  };
  // Detail page lines: every line of the task, whatever the conversation has cleared.
  const linesOf = (task: PersonalTask) => (assistant?.messages ?? []).filter((line) => line.taskId === task.id).sort((a, b) => a.at - b.at);
  const focusedDetail = useRef<string | null>(null);
  if (!selectedKey) focusedDetail.current = null;
  const taskCard = (task: PersonalTask, lines: PersonalMessage[], detail = false) => {
    const asking = task.status === 'needsYou' && task.decision?.status === 'open';
    const expanded = detail || openTasks.includes(task.id);
    const stoppable = task.status === 'queued' || task.status === 'running' || task.status === 'waiting' || task.status === 'blocked';
    const latest = [...lines].reverse().find((line) => line.kind === 'result') ?? lines[lines.length - 1];
    const newest = lines[lines.length - 1];
    const receipt = task.receipts.at(-1);
    const stopping = cancellationPending(task, assistant?.tasks ?? []);
    const current = task.parent || task.kind === 'goal' || task.status === 'cancelled' ? task.lastUpdate : undefined;
    const runs = task.runsDone ?? task.receipts.length;
    const plan = task.operation?.plan;
    const until = plan?.until ? [plan.until.exitCode !== undefined ? `exit code ${plan.until.exitCode}` : '', plan.until.outputContains ? `output contains “${plan.until.outputContains}”` : '', plan.until.outputLacks ? `output lacks “${plan.until.outputLacks}”` : ''].filter(Boolean).join(', ') : '';
    const meta = [
      runs ? `Ran ${runs === 1 ? 'once' : runs === 2 ? 'twice' : `${runs} times`}` : '',
      stoppable && task.wait?.kind === 'timer' ? `Next run at ${clock(task.wait.at)}` : '',
      stoppable && task.wait?.kind === 'machine' ? 'Waiting for ' + machineOf(task) + ' to connect' : '',
      stoppable && until ? `Stops when ${until}` : '',
      newest && !asking ? `Updated ${clock(newest.at)}` : '',
    ].filter(Boolean).join(' · ');
    const decision = task.decision;
    const off = busy || personal!.offline;
    const answer = (approve: boolean) => () => void run(() => personal!.decide(decision!.id, decision!.paramsHash, approve));
    const mail = task.operation?.tool?.startsWith('sandbox.');
    const showPrompt = mail || task.operation?.tool === 'document.read' || task.operation?.tool?.startsWith('machine.') || decision?.kind === 'spend' || decision?.kind === 'uncertain';
    const operationRows = operationDetailsFor(task);
    return <article className={`apex-agent-task-card${asking ? ' apex-agent-needs-you' : ''}`} data-status={task.status} key={`task:${task.id}`}>
      <div className="apex-agent-task-card-top"><button type="button" className="apex-agent-project-tag" onClick={() => { setFocus(PERSONAL); setDraftFallback(PERSONAL); }} title={`Reply to ${personal!.name}`}>{machineOf(task)}</button>{task.kind === 'helper' && <span className="apex-agent-helper-label">Helper</span>}<span className="apex-agent-task-chip" data-status={task.status}>{stopping ? 'Cancelling…' : PERSONAL_STATUS[task.status] ?? task.status}</span></div>
      <h3 tabIndex={detail ? -1 : undefined} ref={detail ? (el) => { if (el && focusedDetail.current !== task.id) { focusedDetail.current = task.id; el.focus(); } } : undefined}>{task.goal}</h3>
      {asking ? <p style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{decision!.kind === 'handOff' ? 'Your turn: run this yourself, then tell me.' : showPrompt ? decision!.prompt : 'Approval needed to run this:'}</p> : stopping ? <p>Waiting for confirmation.</p> : current ? <p>{current}</p> : latest && <p>{plain(latest.text)}</p>}
      {task.operation?.tool === 'document.read' && <DocumentReader task={task}/>}
      {meta && <p className="apex-agent-task-meta">{meta}</p>}
      {detail && <PersonalTaskTiming task={task} assistant={assistant} />}
      {asking && !mail && operationRows}
      {asking && <div className="apex-agent-buttons apex-agent-task-decide">
        {decision!.kind === 'handOff' ? <>
          <button className="primary" disabled={off} onClick={answer(true)}>I did it</button>
          <button disabled={off} onClick={answer(false)}>Skip</button>
        </> : decision!.kind === 'spend' ? <>
          <button className="primary" disabled={off} onClick={answer(true)}>Allow once</button>
          <button disabled={off} onClick={answer(false)}>Not now</button>
        </> : <>
          <button className="primary" disabled={off} onClick={answer(true)}>{decision!.kind === 'uncertain' ? 'Run again' : 'Allow once'}</button>
          <button disabled={off} onClick={answer(false)}>Decline</button>
        </>}
      </div>}
      {asking&&<PersonalAlwaysPermission lane={personal!} task={task} disabled={off}/>}
      <div className="apex-agent-task-card-foot">
        {!detail && <button type="button" className="apex-agent-task-toggle" aria-expanded={expanded} onClick={() => setOpenTasks((ids) => expanded ? ids.filter((id) => id !== task.id) : [...ids, task.id])}>Details &amp; history {expanded ? '▴' : '▾'}</button>}
        {stoppable && <button disabled={off} onClick={() => void run(() => personal!.cancel(task.id))}>{personal?.taskControls ? 'Cancel task' : 'Stop task'}</button>}
      </div>
      {expanded && <div className="apex-agent-task-history">
        {!asking && operationRows}
        {task.parent && receipt?.outputExcerpt && !lines.some(line => line.kind === 'result' || line.kind === 'helper') && <pre>{receipt.outputExcerpt}</pre>}
        <ol>{lines.map((line) => <li key={line.id} className={`apex-agent-history-${line.role}`}><small>{line.role === 'human' ? 'You' : line.role === 'system' ? 'App' : personal!.name} · {clock(line.at)}</small>{fenced(line.text)}</li>)}</ol>
      </div>}
    </article>;
  };
  const batch = async (items: ProjectMonitor[], ...request: MonitorMutation) => {
    const results = await Promise.allSettled(items.map((monitor) => onMutate(monitor.workspaceId, ...request)));
    const errors = results.flatMap((result, index) => result.status === 'rejected' ? [`${names[items[index].workspaceId]}: ${String(result.reason)}`] : []);
    if (errors.length) throw new Error(errors.join(' · '));
  };
  const unwatched = workspaces.filter((workspace) => !monitors.some((monitor) => monitor.workspaceId === workspace.id));

  const allRows = [...Object.values(reported).flat(), ...personalRows];
  const needsCount = allRows.filter((row) => row.group === 'needsYou').length;
  // The phone reads the same count as its Tasks list and the More tile.
  const phoneTaskCount = phoneTasks?.count ?? needsCount;
  const scheduledCount = (assistant?.schedules ?? []).filter((item) => item.status !== 'cancelled').length;
  const projectNeeds = Object.values(reported).flat().filter((row) => row.group === 'needsYou' && (!filterWorkspaceId || row.workspaceId === filterWorkspaceId));
  const visiblePersonalWaiting = filterWorkspaceId ? 0 : personalWaiting;
  const visibleSchedules = filterWorkspaceId ? [] : proposedSchedules;
  const notificationCount = findings.length + failed.filter((monitor) => inView(monitor.workspaceId)).length + projectNeeds.length + visiblePersonalWaiting + visibleSchedules.length + unseenNotices;
  const selectedRow = selectedKey ? allRows.find((row) => row.key === selectedKey) ?? null : null;
  const selectedTask = selectedRow?.source === 'personal' ? assistant?.tasks.find((task) => task.id === selectedRow.id) ?? null : null;
  const closeDetail = () => {setSelectedKey(null);if(embedded){setView('chat');if(detailOrigin==='work')onNavigatePanel?.('activity');}};
  // Escape closes one layer: a detail goes back to the list, and the list goes back to the conversation.
  const dotMenu = useRef<HTMLDetailsElement>(null);
  const onEscape = (event: React.KeyboardEvent) => {
    if (event.key !== 'Escape') return;
    if (phoneTab && panelOpen) { event.stopPropagation(); setPanelOpen(null); }
    else if (phoneTab && calling) { event.stopPropagation(); setCalling(false); }
    else if (phoneTab && dotMenu.current?.open) { event.stopPropagation(); dotMenu.current.open = false; dotMenu.current.querySelector('summary')?.focus(); }
    else if (selectedKey) { event.stopPropagation(); closeDetail(); }
    else if (view !== 'chat') { event.stopPropagation(); switchView('chat'); }
    else if (phoneTab && !event.defaultPrevented) { event.stopPropagation(); onClose(); }
  };
  const tasksHome = () => {
    const places = [...new Set(allRows.map((row) => row.place).filter(Boolean))].sort();
    const current = placeFilter && places.includes(placeFilter) ? placeFilter : null;
    // The place filter only changes what is listed; where a message goes is decided by the composer.
    const shown = current ? allRows.filter((row) => row.place === current) : allRows;
    const groups: [TaskGroup, string][] = [['needsYou', 'Waiting for you'], ['active', 'Active'], ['finished', 'Finished']];
    return <div className="apex-agent-tasks-home">
      <div className="apex-agent-place-filter" role="group" aria-label="Show tasks for">
        <span className="apex-agent-muted">View</span>
        <button type="button" className="apex-agent-chip-filter" aria-pressed={!current} onClick={() => setPlaceFilter(null)}>All</button>
        {places.map((place) => <button type="button" key={place} className="apex-agent-chip-filter" aria-pressed={current === place} onClick={() => setPlaceFilter(place)}>{place}</button>)}
      </div>
      {!shown.length && <p className="apex-agent-tasks-empty">{current ? `No tasks for ${current}` : `No tasks yet. Ask ${conversationName} to do something and it will show up here.`}</p>}
      {groups.map(([group, heading]) => {
        const rows = shown.filter((row) => row.group === group).sort((a, b) => b.updatedAt - a.updatedAt);
        if (!rows.length) return null;
        return <section key={group} className="apex-agent-task-group" aria-label={heading}>
          <h2>{heading}</h2>
          <ul>{rows.map((row) => <li key={row.key}>
            <button type="button" className="apex-agent-task-row" data-group={row.group} onClick={() => openTask(row.key)}>
              <span className="apex-agent-task-row-top"><span className="apex-agent-task-chip" data-status={row.status}>{row.statusLabel}</span><span className="apex-agent-task-row-when">{whenText(row.updatedAt)}</span></span>
              <strong>{row.title}</strong>
              <small className="apex-agent-task-row-place">{row.place}{row.place && row.worker ? ' · ' : ''}{row.worker}</small>
              {group === 'finished' && row.result && <span className="apex-agent-task-row-result">{row.result}</span>}
              {group === 'finished' && <span className="apex-agent-task-row-tag">{row.status === 'done' ? 'Result ready' : row.statusLabel}</span>}
            </button>
          </li>)}</ul>
        </section>;
      })}
    </div>;
  };
  // The Tasks view below the header: one back bar and one detail, or the list. Project details render inside their own components.
  const tasksSlot = <>
    {selectedKey && <div className="apex-agent-task-bar"><button type="button" className="apex-agent-back" onClick={closeDetail}>{embedded?(detailOrigin==='work'?'‹ Work':'‹ Chat'):'‹ Tasks'}</button>{selectedRow && <span>{selectedRow.title}</span>}</div>}
    {!selectedKey ? tasksHome() : selectedTask ? taskCard(selectedTask, linesOf(selectedTask), true) : !selectedRow && <p className="apex-agent-muted apex-agent-task-missing">This task is no longer available.</p>}
  </>;

  const notificationsSlot = <div className="apex-agent-notifications-home">
    {!!unseenNotices && personal?.seeNotices && <div className="apex-agent-notifications-controls"><span>{unseenNotices} unread personal notice{unseenNotices === 1 ? '' : 's'}</span><button type="button" disabled={busy || personal.offline} onClick={() => { const cutoff = Date.now(); void run(async () => { await personal.seeNotices!(); setNoticesSeenThrough(cutoff); }); }}>Mark all read</button></div>}
    {!notificationCount && <p className="apex-agent-tasks-empty">You’re all caught up.</p>}
    {findings.map(({ workspaceId, finding }) => <article className="assistant-chat-message assistant apex-agent-needs-you" key={`notification-finding:${workspaceId}:${finding.id}`}>
      <small>Needs you{offlineWorkspaceIds.includes(workspaceId) ? ' · Offline, saved evidence' : ''} · {names[workspaceId] ?? 'Project'}</small>
      <p>{finding.summary}</p>
      {finding.reason && <p className="apex-agent-muted">{finding.confidence === 'observed' ? 'Observed' : finding.confidence === 'inferred' ? 'Inferred' : 'Unverified'} · {finding.reason}</p>}
      {evidenceList(finding.evidence ?? [], onOpenEvidence && ((item) => void run(() => onOpenEvidence(workspaceId, item))))}
      <div className="apex-agent-buttons">
        <button disabled={busy || offlineWorkspaceIds.includes(workspaceId)} onClick={() => void run(() => onMutate(workspaceId, 'monitor_resolve', { findingId: finding.id, status: 'resolved' }))}>Resolve</button>
        <button disabled={busy || offlineWorkspaceIds.includes(workspaceId)} onClick={() => void run(() => onMutate(workspaceId, 'monitor_resolve', { findingId: finding.id, status: 'snoozed', snoozedUntil: Date.now() + DAY }))}>Remind me tomorrow</button>
        <button disabled={busy || offlineWorkspaceIds.includes(workspaceId)} onClick={() => void run(() => onMutate(workspaceId, 'monitor_resolve', { findingId: finding.id, status: 'dismissed' }))}>Dismiss</button>
      </div>
    </article>)}
    {failed.filter((monitor) => inView(monitor.workspaceId)).map((monitor) => <article className="assistant-chat-message assistant apex-agent-check-failed" key={`notification-failed:${monitor.workspaceId}`}>
      <small>Last check failed · {names[monitor.workspaceId] ?? 'Project'}</small><p title={monitor.error ?? ''}>{monitor.error}</p>
      <div className="apex-agent-buttons"><button disabled={busy || offlineWorkspaceIds.includes(monitor.workspaceId)} onClick={() => void run(() => onMutate(monitor.workspaceId, 'monitor_check_now', {}))}>Retry</button></div>
    </article>)}
    {projectNeeds.map((row) => <article className="assistant-chat-message assistant apex-agent-needs-you apex-agent-project-task-notice" key={`project-task:${row.key}`}>
      <small>Waiting for you · {(names[row.workspaceId] ?? row.place) || 'Project'}{row.worker ? ` · ${row.worker}` : ''}</small><p>{row.title}</p>
      <button type="button" className="apex-agent-task-link" data-status="needsYou" onClick={() => openTask(row.key)}>Review in Tasks ›</button>
    </article>)}
    {!filterWorkspaceId && assistant && personal && (assistant.tasks ?? []).filter((task) => task.status === 'needsYou' && task.decision?.status === 'open').map((task) => taskCard(task, linesOf(task)))}
    {!filterWorkspaceId && personal && visibleSchedules.map((schedule) => {
      const decision = schedule.decision!;
      const off = busy || personal.offline;
      return <article className="assistant-chat-message assistant apex-agent-needs-you apex-agent-schedule-card" key={`notification-schedule:${schedule.id}`}>
        <small>{personal.name} · {personal.hostName} · Proposed schedule</small>
        <p>{schedule.goal}</p>
        <dl className="apex-agent-operation"><dt>Command</dt><dd><code>{schedule.argv.join(' ')}</code></dd><dt>Repeats</dt><dd>{cadenceOf(schedule)}</dd></dl>
        <div className="apex-agent-buttons">
          <button className="primary" disabled={off} onClick={() => void run(() => personal.decide(decision.id, decision.paramsHash, true))}>Confirm schedule</button>
          <button disabled={off} onClick={() => void run(() => personal.decide(decision.id, decision.paramsHash, false))}>Decline</button>
        </div>
      </article>;
    })}
    {!filterWorkspaceId && (assistant?.notices ?? []).filter((notice) => !!notice.deliveredAt).sort((a, b) => b.at - a.at).map((notice) => {
      const seen = !!notice.seenAt || notice.deliveredAt! <= noticesSeenThrough;
      const task = taskOf(notice.taskId);
      return <article className={`assistant-chat-message assistant apex-agent-personal-notice${seen ? ' is-seen' : ' is-unseen'}`} key={`notice:${notice.id}`}>
        <small>{personal?.name ?? 'Assistant'} · {whenText(notice.at)}{notice.urgent ? ' · Urgent' : ''}</small>
        <p>{notice.text}</p>
        {notice.question && onOpenQuestion && <button type="button" className="apex-agent-task-link"
          onClick={() => onOpenQuestion(notice.question!)}>Open question in thread</button>}
        {task && <button type="button" className="apex-agent-task-link" data-status={task.status} onClick={() => openTask(personalTaskKey(assistant!.hostId, task.id, personal?.ref?.assistantId))}>{taskLinkText(task)}</button>}
      </article>;
    })}
  </div>;
  const restoreMessage = (lane: string, value: string) => {
    if (attachmentLane && attachmentLane !== lane) {
      setError('Remove the current attachments before reverting a message from another destination.');
      return;
    }
    if (text.trim() && text !== value && !window.confirm('Replace the current draft with this message?')) return;
    stopDictation(true);
    setError('');
    setDictationError('');
    setText(value); setReplyQuotes([]); setDraftTaskContext(null); onClearTaskContext?.(); setFocus(lane); setDraftFallback(lane);
    requestAnimationFrame(() => composerInput.current?.focus());
  };
  const hasFiles = !!attachmentState.paths.length || !!attachmentState.held;
  const round=composerButton({hasContent:!!text.trim()||hasFiles,canCall:!!window.apexDeck?.voice&&voice.candidates.length>0,live:voice.slot.live,look:voice.slot.look});
  const composerDestination = attachmentLane ?? replyQuotes[0]?.laneId ?? target;
  const composerLane = composerDestination ?? PERSONAL;
  // The Host handles one personal reply at a time and accepts the next message immediately.
  const personalReplyInProgress = phoneTab && !personal?.offline && assistant?.events?.some(event =>
    event.state === 'processing' && (event.source?.kind === 'human' || event.source?.kind === 'internal'));
  const personalDraft = !selectedTaskContext && !globalReply && composerLane === PERSONAL;
  const appendHeldText = assistant && personalDraft && !replyQuotes.length && !hasFiles && !attachedDesign && !busy && !dictating
    ? (value: string) => {
        setText(current => current ? `${current}\n\n${value}` : value);
        if (!text.trim()) setDraftFallback(PERSONAL);
        composerInput.current?.focus();
      }
    : undefined;
  const phoneMessage = phoneTab && personalDraft && !('command' in parseComposer(text.trim()));
  const queueCopy = personalReplyInProgress && phoneMessage && composerDestination === PERSONAL
    ? phoneQueueCopy(conversationName) : null;
  const canQueueOffline = phoneMessage && personal?.queueMessage && !attachmentState.held && !attachmentState.pending && !attachmentState.hasErrors;
  const composerPlaceholder = firstRun ? `Give ${personal!.name} its first brief`
    : selectedTaskContext ? 'Reply to this task…'
    : queueCopy?.placeholder ?? (composerDestination === PERSONAL ? `Message ${personal!.name}…` : 'Ask about any project…');

  const sendDisabled = busy || (!text.trim() && !hasFiles) || attachmentState.pending || attachmentState.hasErrors || (!selectedTaskContext && !target && !globalReply);
  const hasDraftContent = !!text.trim() || hasFiles || attachmentState.pending || attachmentState.hasErrors;
  const phoneMic = phone && !phoneTab && !embedded && !!personal && !!assistant && personalDraft && !hasDraftContent;
  const showDictateMic = phoneTab && !embedded && !!speech?.canListen && !calling && (!phoneCall?.live || !hasDraftContent);
  const showPhoneSend = phoneTab ? (!dictating && (hasDraftContent || (!showDictateMic && !phoneCall?.live))) : !phoneMic;
  useLayoutEffect(() => {
    const input = composerInput.current;
    if (!input) return;
    if (phone) fitPhoneComposer(input);
    else {
      input.style.height = 'auto';
      input.style.height = `${Math.min(input.scrollHeight, embedded ? 200 : 144)}px`;
    }
    if (dictating) input.scrollTop = input.scrollHeight;
  }, [text, view, dictating, showPhoneSend, tldr, phone, embedded]);
  const callDisabled = busy || !!personal?.offline;
  const dictateDisabled = busy || phoneVoiceBusy || !!phoneCall?.live || calling;
  const phoneCallControl = phoneCall?.render(phoneTab ? false : (phoneMic || phoneCall.live), callDisabled, phoneCallHeader && view === 'chat' ? {
    target: phoneCallHeader,
    render: (onClick, live, connecting) => <button className={`alfred-dot-control alfred-dot-call${live ? ' is-live' : ''}${connecting ? ' is-connecting' : ''}`} type="button" aria-pressed={live || undefined} aria-label={live ? `Call settings for ${conversationName}` : connecting ? `Starting call with ${conversationName}` : `Call ${conversationName}`} disabled={callDisabled && !live} onClick={() => { stopDictation(true); onClick(); }}><PhoneHandset size={20}/></button>,
  } : undefined, phoneTab && view === 'chat' ? phoneCallBanner : undefined);
  const stopReply = pendingReply && personal?.cancelReply
    ? () => void run(() => personal.cancelReply!(pendingReply.id)) : undefined;
  const composerField = <textarea onPaste={event=>{const files=Array.from(event.clipboardData.files);if(files.length){event.preventDefault();composerTools.current?.attachFiles(files);}}} ref={composerInput} className="apex-agent-all-input" value={text} onPointerDown={() => { if (dictating) stopDictation(false); }} onFocus={() => { if (dictating) stopDictation(false); }} onChange={(event) => { stopDictation(true); setDictationError(''); const value = event.target.value; if (!value.trim()) { setDraftFallback(null); setDraftTaskContext(undefined); } else if (!text.trim()) { setDraftFallback(filterWorkspaceId ?? focus ?? lastSpoken ?? (assistant ? PERSONAL : onOverview ? '*' : null)); setDraftTaskContext(selectedTaskContext); } setText(value); setCaret(event.currentTarget?.selectionStart ?? value.length); }} onClick={(event) => setCaret(event.currentTarget?.selectionStart ?? text.length)} onKeyUp={(event) => setCaret(event.currentTarget?.selectionStart ?? text.length)} rows={1} aria-label={`Message ${conversationName}`} placeholder={(dictating ? 'Listening…' : (!phoneTab && phoneCall?.live ? phoneCall.hint : voice.hint)) ?? composerPlaceholder}
          onKeyDown={(event) => { if (composerMenu.current?.key(event)) return; if (composerHistory.onKeyDown(event)) { if (!text && !draftFallback) setDraftFallback(historyLane); return; } if((event.metaKey||event.ctrlKey)&&event.shiftKey&&event.key.toLowerCase()==='t'){event.preventDefault();setTldr(!tldr);return;} if (event.key === 'Escape' && stopReply && !personal?.offline && !busy) {event.preventDefault();event.stopPropagation();stopReply();return;} if (event.key === 'Enter' && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit(); } }} />;
  const composerControls = <><ComposerModeControls planOn={planOn && !phone} onPlan={()=>setPlanOn(false)} tldr={tldr} onTldr={()=>{setTldr(!tldr);composerInput.current?.focus();}}/>
        {embedded&&round.mic&&!(voice.slot.live && voice.slot.look === 'capsule')&&<VoiceCallControls settings={voice.settings} candidates={voice.candidates} who={voice.who} disabled={!!personal?.offline}/>}
        {phone && !embedded && <>{phoneCallControl
          ?? (phoneMic && <button type="button" className="ph-call-mic" aria-label="Voice call" disabled={callDisabled} onClick={() => setCalling(true)}><svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true"><rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 10v2a7 7 0 0014 0v-2M12 19v3m-4 0h8"/></svg></button>)}
          {showDictateMic && dictating && <span className="ph-dictate-live" aria-hidden="true"><i /><i /><i /></span>}
          {showDictateMic && <button type="button" className={`ph-dictate-mic${dictating ? ' active' : ''}`} aria-pressed={dictating} aria-label={phoneCall?.live ? 'Dictation unavailable during a call' : dictating ? 'Stop dictation' : 'Dictate message'} disabled={dictateDisabled} onClick={() => void dictate()}>{dictating ? <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true"><rect x="6.5" y="6.5" width="11" height="11" rx="2.5" fill="currentColor"/></svg> : <svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true"><rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 10v2a7 7 0 0014 0v-2M12 19v3m-4 0h8"/></svg>}</button>}
          {showPhoneSend && <button type="submit" className="ph-send assistant-phone-send" aria-label={busy ? "Sending…" : queueCopy?.sendLabel ?? "Send"} disabled={sendDisabled}><ArrowUp size={21}/></button>}</>}
        {embedded&&round.send&&<button type="submit" className="round-send" aria-label="Send" disabled={busy||attachmentState.pending||attachmentState.hasErrors||(!text.trim()&&!hasFiles)}>↑</button>}</>;
  const composerToolsView = <ApexAgentComposerTools phone={phone && !embedded} render={phone && !embedded
    ? (tools, tray) => <>{tray}{dictationError && <p className="ph-caption warn ph-dictate-error" role="alert"><span>{dictationError}</span><button type="button" className="ph-dictate-error-dismiss" aria-label="Dismiss dictation error" onClick={() => setDictationError('')}>×</button></p>}<PhoneComposerRow tools={tools} inputClassName={!phoneTab && phoneCall?.live ? 'ph-in-call' : dictating ? 'ph-dictating' : undefined}>{composerField}{composerControls}</PhoneComposerRow></>
    : (tools, tray) => <>{tray}<ThreadComposerBox>{tools}<div className="composer-field">{composerField}</div>{composerControls}</ThreadComposerBox></>} draftKey={draftKey} ref={composerTools} value={text} disabled={busy} onChange={(value) => { stopDictation(true); setDictationError(''); setText(value); setCaret(composerInput.current?.selectionStart ?? value.length); }} inputRef={composerInput} menuRef={composerMenu} planOn={planOn} participants={lanes.map((lane) => ({ id: lane.id, display_name: lane.name, mention: laneHandles.get(lane.id) }))} servers={serversByLane[composerLane] ?? []} serverStatus={serverStatusByLane[composerLane]} includeAll={!!onOverview && !filterWorkspaceId} allMentionDetail="Ask across projects" onTools={composerLane === PERSONAL && assistant ? homeEnabled ? onAlfredSettings : () => setPanelOpen('connections') : undefined} folderUnavailableReason={pickFolderUnavailableReason} filesUnavailableReason={!saveAttachment ? 'File attachments are unavailable on this destination.' : undefined} trigger={dictating ? null : findTrigger(text, caret)}
          saveAttachment={saveAttachment && !selectedTaskContext ? (name, bytes) => {
            if (busy || sending.current) throw new Error('Wait until the current message finishes before adding attachments.');
            const lane = attachmentLane ?? replyQuotes[0]?.laneId ?? target ?? PERSONAL;
            setAttachmentLane((current) => current ?? lane);
            return saveAttachment(lane, name, bytes);
          } : undefined}
          pickFolder={pickAttachmentFolder && !selectedTaskContext && !busy ? () => pickAttachmentFolder(composerLane) : undefined}
          onChooseAttachment={() => { if (!selectedTaskContext) setAttachmentLane((current) => current ?? composerLane); }}
          onChooseFolder={() => { if (!selectedTaskContext) setAttachmentLane((current) => current ?? composerLane); }}
          onAttachmentState={(next) => { setAttachmentState(next); if (next.paths.length || next.held || next.pending || next.hasErrors) setAttachmentLane((current) => current ?? composerLane); else setAttachmentLane(null); }}
          disabledCommands={{
            ...(!onClear ? { clear: 'Clear is unavailable here.' } : {}),
            ...(!onCommand ? {
              compact: 'The assistant host does not expose conversation compaction.',
              fork: 'The assistant does not expose thread forking.',
              diff: 'Choose a project change action from its project controls.',
              ...(!localPlan ? { plan: 'The assistant does not expose a host planning switch.' } : {}),
              image: 'Image generation is not connected to this conversation.',
            } : {}),
          }}
          onCommand={(command) => runCommand(command, attachmentLane ?? replyQuotes[0]?.laneId ?? target ?? PERSONAL)} />;
  const assistantMenuItems = <>
    {!!monitors.length && <button type="button" role="menuitem" disabled={busy} onClick={() => void run(async () => { await batch(active.filter((monitor) => monitor.paused === anyPaused), 'monitor_pause', { paused: !anyPaused }); })}>{anyPaused ? 'Resume project watching' : 'Pause project watching'}{anyPaused && <small>Start checking your project folders again.</small>}</button>}
    {!!monitors.length && <button type="button" role="menuitem" disabled={busy || !active.some((monitor) => !monitor.paused)} onClick={() => void run(async () => { await batch(active.filter((monitor) => !monitor.paused), 'monitor_check_now', {}); })}>Check now</button>}
    {onClear && !!entries.length && <button type="button" role="menuitem" onClick={() => { if (window.confirm(`Hide this conversation on ${LOCAL_HOST_REFERENCE}? Tasks and notifications stay available.`)) onClear(); }}>Clear conversation</button>}
    {assistant && !homeEnabled && (['activity', 'scheduled', 'memory', 'rules', 'settings', 'connections'] as const).map((name) => <button type="button" role="menuitem" key={name} onClick={(event) => openPanel(name, event)}>{{ activity: 'Activity', scheduled: 'Scheduled', memory: 'Memory', rules: 'Rules', settings: 'Assistant settings', costs: 'Costs', connections: 'Connections' }[name]}</button>)}
    {assistant && personal?.pause && <button type="button" role="menuitem" disabled={busy || personal.offline} onClick={() => void run(() => personal.pause!(!assistant.paused))}>{assistant.paused ? 'Resume assistant' : 'Pause assistant'}</button>}
    {personal?.setUp && <button type="button" role="menuitem" disabled={busy || personal.offline} onClick={() => void run(personal.setUp!)}>Set up assistant on {personal.hostName}</button>}
    {onCustomize && <button type="button" role="menuitem" onClick={onCustomize}>Quiet hours</button>}
    {onHide && <button type="button" role="menuitem" onClick={onHide}>Hide</button>}
    {workspaces.map((workspace) => <button type="button" role="menuitem" key={workspace.id} onClick={() => onSetUp(workspace.id)}>{monitors.some((monitor) => monitor.workspaceId === workspace.id) ? `Sources · ${workspace.name}` : `Watch ${workspace.name}…`}</button>)}
  </>;
  const dayDivider = (index: number, at: number) => {
    const date = new Date(at);
    if (!Number.isFinite(date.getTime()) || (index > 0 && new Date(history.shown[index - 1].message.at).toDateString() === date.toDateString())) return null;
    const day = date.toDateString() === new Date().toDateString() ? 'Today' : date.toLocaleDateString(undefined, { month: 'long', day: 'numeric' });
    return phoneTab
      ? <time className="alfred-dot-day" dateTime={date.toISOString()}>{day} {clock(at)}</time>
      : <div className="assistant-conversation-day">{date.toLocaleDateString(undefined, { month: 'long', day: 'numeric' })}</div>;
  };
  const conversation = <TaskViewContext.Provider value={taskContextValue}><section className={`apex-agent ${embedded ? 'assistant-conversation thread-chat' : 'widget'} apex-agent-all${phoneTab ? ' apex-agent-dot' : ''}${phoneTab && phoneCall?.live ? ' is-in-call' : ''}`} role="region" aria-label={conversationName} data-alfred-view={phoneTab ? view : undefined} onKeyDown={onEscape}>
    {phoneTab ? <header className="alfred-dot-header">
      {view === 'chat' ? <details ref={dotMenu} className="apex-agent-more alfred-dot-menu" onClick={(event) => {
        if ((event.target as HTMLElement).closest('button:not(:disabled)')) event.currentTarget.open = false;
      }}>
        <summary aria-label={phoneTaskCount > 0 ? `${conversationName} menu, ${phoneTaskCount} ${phoneTaskCount === 1 ? 'task' : 'tasks'} waiting for you` : `${conversationName} menu`}><CompactMenu size={20}/>{phoneTaskCount > 0 && <i className="alfred-dot-menu-dot" aria-hidden="true"/>}</summary>
        <div role="menu">
          <button type="button" role="menuitem" onClick={() => phoneTasks ? phoneTasks.onOpen() : switchView('tasks')}><Plan size={20}/><span>Tasks</span>{phoneTaskCount > 0 && <small className="alfred-dot-menu-count is-attention">{phoneTaskCount} waiting for you</small>}</button>
          <button type="button" role="menuitem" onClick={() => switchView('notifications')}><Bell size={20}/><span>Notifications</span>{notificationCount > 0 && <small className="alfred-dot-menu-count">{notificationCount}</small>}</button>
          {assistant && <>
            <hr/>
            {homeEnabled ? <>
              <button type="button" role="menuitem" onClick={() => setHomePage('watches')}><Clock size={20}/><span>Watches and schedules</span></button>
              <button type="button" role="menuitem" onClick={() => setHomePage('actions')}><Plan size={20}/><span>Recent actions</span></button>
            </> : <button type="button" role="menuitem" onClick={(event) => openPanel('scheduled', event)}><Clock size={20}/><span>Scheduled</span>{scheduledCount > 0 && <small className="alfred-dot-menu-count">{scheduledCount}</small>}</button>}
          </>}
          {personal?.setUp && <><hr/><button type="button" role="menuitem" disabled={busy || personal.offline} onClick={() => void run(personal.setUp!)}><span>Set up assistant on {personal.hostName}</span></button></>}
        </div>
      </details> : <button className="alfred-dot-control" type="button" aria-label={selectedKey ? 'Back to tasks' : 'Back to chat'} onClick={() => selectedKey ? closeDetail() : switchView('chat')}><ArrowLeft size={20}/></button>}
      {view === 'chat' && assistant && personal && alfredAvatarActions
        ? <AlfredAvatarMenu {...alfredAvatarActions} name={conversationName} avatar={assistantAvatar} paused={!!assistant.paused}
            onOpen={() => { if (dotMenu.current) dotMenu.current.open = false; }}
            onOpenBrowser={openAlfredBrowser} onOpenMemory={() => setPanelOpen('memory')}
            onTogglePause={!busy && !personal.offline && personal.pause ? () => void run(() => personal.pause!(!assistant.paused)) : undefined} />
        : <div className="alfred-dot-identity">
            {assistantAvatar && <span className="alfred-dot-avatar">{assistantAvatar}</span>}
            <h1>{view === 'chat' ? conversationName : view === 'tasks' ? 'Tasks' : 'Notifications'}</h1>
          </div>}
      {assistant && personal && view === 'chat' && (phoneCall
        ? <span className="alfred-dot-call-slot" ref={setPhoneCallHeader}/>
        : <button className="alfred-dot-control alfred-dot-call" type="button" aria-label={`Call ${conversationName}`} disabled={callDisabled} onClick={() => { stopDictation(true); setCalling(true); }}><PhoneHandset size={20}/></button>)}
    </header> : !embedded && <header className="apex-agent-head">
      <div className="apex-agent-head-row">
        <div className="apex-agent-brand"><h1>{conversationName}</h1></div>
        <div className="apex-agent-head-actions">{assistant && personal && <button className="icon" aria-label="Voice call" title="Voice call" onClick={() => setCalling(true)}>📞</button>}<details className="apex-agent-more"><summary aria-label={`More ${conversationName} options`}>⋯</summary><div role="menu">
          {assistantMenuItems}
        </div></details>{onFullScreen && <button className="icon" onClick={onFullScreen} aria-pressed={fullScreen} aria-label={fullScreen ? 'Exit full screen' : 'Full screen'} title={fullScreen ? 'Exit full screen' : 'Full screen'}>{fullScreen ? '⤡' : '⤢'}</button>}<button className="icon" onClick={onClose} aria-label={`Close ${conversationName}`}>×</button></div>
      </div>
      <div className="apex-agent-head-row apex-agent-head-context"><p>{headline}{!filterWorkspaceId && assistant?.legacy && <LegacyBadge />}</p></div>
      <div className="apex-agent-head-row apex-agent-views" role="tablist" aria-label="Assistant views">
        <button type="button" role="tab" className="apex-agent-view-tab" aria-selected={view === 'chat'} onClick={() => switchView('chat')}>Chat</button>
        <button type="button" role="tab" className="apex-agent-view-tab" aria-selected={view === 'tasks'} onClick={() => switchView('tasks')}>Tasks{needsCount > 0 && <b className="apex-agent-tabs-count">{` · ${needsCount}`}</b>}</button>
        <button type="button" role="tab" className="apex-agent-view-tab" aria-selected={view === 'notifications'} onClick={() => switchView('notifications')}>Notifications{notificationCount > 0 && <b className="apex-agent-tabs-count">{` · ${notificationCount}`}</b>}</button>
      </div>
    </header>}
    {phoneTab && assistant && personal && view === 'chat' && phoneCall && <div className="alfred-dot-call-banner-slot" ref={setPhoneCallBanner} />}
    {filterWorkspaceId && <div className="apex-agent-filter-bar" role="status"><span>Showing {filterName} only</span><button type="button" onClick={() => onClearFilter?.()}>Show all</button></div>}
    {error && <div className="apex-agent-error" role="alert">{error}</div>}
    {view === 'chat' && personal?.transferReviews?.map(review => <details className="al-transfer-review" key={assistantIdentityKey(review.owner)}>
      <summary>Review unsent messages from {review.hostName}</summary>
      <p>These won’t send automatically. Add text to a draft, then reattach any files. Remove each saved copy when you’re done.</p>
      <PendingMessages delivery={review} offline onAppend={appendHeldText} />
    </details>)}
    {view === 'chat' && priorDraft && dismissedOwner !== priorDraft.id && <details className="al-transfer-review assistant-prior-draft" key={priorDraft.id}>
      <summary>Review unsent draft from the previous machine</summary>
      <p>Only text is available. Attach files again here.</p>
      <section className="al-delivery"><article>
        <p>{priorDraft.text}</p>
        <div>
          {appendHeldText && <button type="button" onClick={() => appendHeldText(priorDraft.text)}>Append to draft</button>}
          <button type="button" onClick={() => dismissPriorDraft(priorDraft.id)}>Dismiss for this session</button>
        </div>
      </article></section>
    </details>}
    <div className="apex-agent-tabpanel" ref={scroller} data-deck-viewer={shareOwner} data-deck-view={shareOwner ? view : undefined}
      onTouchMove={phoneTab ? markPhoneScrollGesture : undefined} onWheel={phoneTab ? markPhoneScrollGesture : undefined} onScroll={(event) => {
      const el = event.currentTarget;
      const current = stateRef.current;
      if (current.view === 'tasks' && current.selectedKey) return;
      if (current.view === 'chat') {
        if (waitingForHistory || el.clientHeight === 0) return;
        const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight <= 40;
        // WKWebView also scrolls when the composer resizes or the transcript grows.
        // Keep following the reply until a scroll gesture actually leaves the bottom.
        if (!phoneTab || phoneScrollGesture.current || nearBottom) isPinnedToBottom.current = nearBottom;
        if (nearBottom) phoneScrollGesture.current = false;
      }
      rememberScroll(el.scrollTop);
      if (current.view === 'chat') history.onScroll();
    }}><div className="assistant-chat-transcript" data-view={phoneTab ? view : undefined} aria-live="polite">
      {embedded && view !== 'chat' && !selectedKey && <button type="button" className="assistant-chat-back" onClick={() => switchView('chat')}>‹ Chat</button>}
      {view === 'chat' ? <>
      {firstRun && <div className="assistant-first-run">
        {landingTexture && <LandingTexture settings={landingTexture} />}
        <div className="empty-copy">
          <div className="empty-emblem">{assistantAvatar}</div>
          <span className="eyebrow">New teammate</span>
          <h3 className="empty-title">{personal!.name} is ready.</h3>
          <p>Tell it what to own. It plans the work, runs your agents in its projects, and brings results back here.</p>
          <div className="assistant-first-run-suggestions">{FIRST_BRIEFS.map((brief) => <button type="button" key={brief} className="assistant-first-run-suggestion" onClick={() => { setText(brief); setDraftFallback(PERSONAL); composerInput.current?.focus(); }}>{brief}</button>)}</div>
        </div>
      </div>}
      {historyScope && (history.hasPages || (assistant?.messages?.length ?? 0) >= RETAINED_MESSAGES) && <div className="al-retained-history">
        <span>Alfred keeps up to {RETAINED_MESSAGES} recent messages on {personal?.hostName}.</span>
        {history.earlier > 0 && <button type="button" onClick={history.loadEarlier}>
          Show {history.earlier} earlier {history.earlier === 1 ? 'message' : 'messages'}
        </button>}
      </div>}
      {history.shown.map(({ workspaceId, project, message, ...entry }, entryIndex) => {
        const item = 'personal' in entry ? entry.personal as AssistantConversationMessage : null;
        if (item) {
          const task = taskOf(item.taskId);
          if (task && item.taskProgress) {
            return <div className="assistant-entry-group" key={workspaceId + ':' + message.id} data-task-id={task.id} data-message-id={message.id}>
              {dayDivider(entryIndex, item.at)}
              <div className="apex-agent-work-update" data-state={item.taskProgress}>
                {(!item.mixedRead || item.mixedRead.waitingStep) &&
                  <span role="status">{!item.mixedRead && <><strong>{task.goal}</strong> · </>}{item.text}</span>}
                {item.taskProblem && <button type="button" onClick={() => openTask(personalTaskKey(assistant!.hostId, task.id, personal?.ref?.assistantId))}>Review task</button>}
                {item.taskProgress === 'active' && personal?.taskControls && <button type="button" disabled={busy || personal.offline}
                  onClick={() => void run(() => personal.cancel(task.id))}>Cancel task</button>}
                {!!item.mixedRead?.approvals.length && <details className="dot-details" style={{ flexBasis: '100%', minWidth: 0, overflowWrap: 'anywhere' }}>
                  <summary>Step approvals ({item.mixedRead.approvals.length})</summary>
                  {item.mixedRead.approvals.map(approval => {
                    const step = taskOf(approval.id);
                    return step && <div key={step.id}><strong>{step.goal}</strong> · {approval.text}{operationDetailsFor(step)}</div>;
                  })}
                </details>}
              </div>
            </div>;
          }
          if (task?.decision && 'approvalId' in entry && entry.approvalId) {
            if (!embedded && !phoneTab && !personal?.taskControls) {
              return <p className="apex-agent-task-line" key={`${workspaceId}:${message.id}`}><button type="button" className="apex-agent-task-link" data-status={task.status} onClick={() => openTask(personalTaskKey(assistant!.hostId, task.id, personal?.ref?.assistantId))}>{taskLinkText(task)}</button></p>;
            }
            const decision = task.decision;
            const off = busy || personal!.offline;
            const answer = (approve: boolean) => () => void run(() => personal!.decide(decision!.id, decision!.paramsHash, approve));

            const [primaryLabel, secondaryLabel] = decision?.kind === 'handOff'
              ? ['I did it', 'Skip']
              : decision?.kind === 'spend'
              ? ['Allow once', 'Not now']
              : decision?.kind === 'uncertain'
              ? ['Run again', 'Decline']
              : ['Allow once', 'Decline'];

            const promptText = decision.kind === 'handOff' ? 'Your turn: run this yourself, then tell me.' : decision.prompt || (task.goal ? `Approval needed: ${task.goal}` : 'Approval needed to run this:');

            const operationDetails = task.operation && (
              <details className="dot-details">
                <summary>Review details</summary>
                {operationDetailsFor(task)}
              </details>
            );

            return (
              <div className="assistant-entry-group" key={`${workspaceId}:${message.id}`} data-task-id={task.id} data-message-id={message.id}>
                {dayDivider(entryIndex, item.at)}
                <article className="apex-agent-message-row assistant">
                  <div className="assistant-chat-message assistant apex-agent-personal">
                    <small className="apex-agent-message-meta">{assistantAvatar}{personal!.name}<time>{clock(task.updatedAt)}</time></small>
                    <p style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{promptText}</p>
                    <div className="dot-actions">
                      <button type="button" className="primary" disabled={off} onClick={answer(true)}>{primaryLabel}</button>
                      <button type="button" disabled={off} onClick={answer(false)}>{secondaryLabel}</button>
                      <PersonalAlwaysPermission lane={personal!} task={task} disabled={off}/>
                    </div>
                    {operationDetails}
                  </div>
                </article>
              </div>
            );
          }
          const rich = homeEnabled && item.role === 'assistant' && isRich(item);
          const kindClass = rich ? ' al-wide' : item.kind === 'helper' ? ' apex-agent-helper' : item.kind === 'notice' ? ' apex-agent-notice' : '';
          const personalBubble = `${phone ? "ph-msg " : ""}assistant-chat-message ${message.role} apex-agent-personal${item.role === 'system' ? ' apex-agent-app-note' : ''}${kindClass}`;
          const attachedHandoffs = item.role === 'assistant' ? handoffTasks.filter(task => handoffMessageIds.get(task.id) === item.id) : [];
          const plannedJob = item.role === 'assistant' && item.kind === 'update' && item.taskId ? delegatedTasks.find((job) => job.id === item.taskId) : undefined;
          const eventId = item.eventId;
          const nextSteps = newestAssistantReply?.message.id === item.id ? item.nextSteps : undefined;
          const watchDecision = item.role === 'assistant' && assistant?.responsibilities?.find(watch =>
            watch.state === 'watching' && watch.decision?.status === 'pending' && watch.decision.messageId === item.id
          )?.decision;
          // Alfred's own actions ("Listed schedules") belong under his reply, not inside your message.
          // Until that reply exists, they wait under your message so Undo and Open stay reachable.
          const receiptEvent = item.eventId;
          const replyForEvent = receiptEvent ? assistant?.messages.find(m => m.role === 'assistant' && m.eventId === receiptEvent) : undefined;
          const ownsReceipts = !!receiptEvent && (item.role === 'assistant' ? replyForEvent?.id === item.id : item.role === 'human' && !replyForEvent);
          const receipts = ownsReceipts ? (assistant?.adminReceipts ?? []).filter(r => r.eventId === receiptEvent) : [];
          const adminNotes = receipts.length ? { label: receipts.map(r => r.summary).join(' · '), buttons: receipts.map(r => <span className="admin-note-buttons" key={r.id}>
            {r.uiTarget && onAdminTarget && <button type="button" onClick={() => onAdminTarget(r.uiTarget!)}>{r.uiTarget.kind === 'assignProjects' ? 'Assign project' : 'Open'}</button>}
            {r.ok && r.undo && personal?.undoAdmin && <button type="button" disabled={busy || personal.offline || r.undoneAt != null} onClick={() => void run(async () => { await personal.undoAdmin!(r.id); })}>{r.undoneAt != null ? 'Undone' : 'Undo'}</button>}
          </span>) } : null;
          const personalBody = <>
            <small className={`apex-agent-message-meta${phoneTab && lanes.length <= 1 && !item.legacy && item.kind !== 'helper' && item.role !== 'system' ? ' alfred-dot-redundant-author' : ''}`}>{embedded&&item.role==='assistant'&&assistantAvatar}{item.role === 'human' ? 'You' : item.role === 'system' ? 'App' : personal!.name}{lanes.length > 1 && <> · <button type="button" className="apex-agent-project-tag" onClick={() => { setFocus(PERSONAL); setDraftFallback(PERSONAL); }} title={`Reply to ${personal!.name}`}>{personal!.hostName}</button></>}{item.legacy && <LegacyBadge />}{item.kind === 'helper' && <span className="apex-agent-helper-label">Helper</span>}{embedded&&item.role==='assistant'&&<time>{clock(item.at)}</time>}</small>
            {item.role === 'human' ? <><p>{message.text}</p>{phone && phoneAssistantBackend && <PhonePictures paths={attachedImages(message.text)} read={phoneAssistantBackend.readAttachment} blocked={personal!.offline ? `${personal!.hostName} is offline.` : null} />}</> : rich ? <Rich message={item} newest={item.id === newestBrief} /> : <>
              {(!attachedHandoffs.length || Boolean(message.text?.trim())) && <div className={`apex-agent-message-body${phone ? " ph-md" : ""}`}><Markdown text={message.text} onOpen={openMessageLink} /></div>}
              {attachedHandoffs.map((job, index) => <div className="assistant-handoff-attached" key={job.id}>{handoffPill(job, message.text?.trim() ? '' : index === 0 ? undefined : '')}<HandoffTaskQuestion task={job} lane={personal!} onOpenQuestion={onOpenQuestion} /></div>)}
            </>}
            {item.kind === 'update' && item.role === 'assistant' && task?.operation?.tool === 'document.read' && <DocumentReader task={task}/>}
            {item.taskProblem && task && <button type="button" className="apex-agent-task-link plain dot-link" onClick={() => openTask(personalTaskKey(assistant!.hostId, task.id, personal?.ref?.assistantId))}>Review task</button>}
            {plannedJob && <button type="button" className="assistant-chat-action" onClick={() => onOpenProjectTask?.(projectTaskKey(plannedJob.owner.hostId, plannedJob.owner.workspaceId, plannedJob.id))}>{plannedJob.status === 'proposed' ? 'Review plan' : 'Open task'}</button>}
            {watchDecision && personal?.answerResponsibility && <div className="dot-actions">
              {[`Ask ${watchDecision.workerName}`, 'Wait'].map(answer =>
                <button type="button" key={answer} disabled={busy || personal.offline || assistant?.paused}
                  onClick={() => void run(() => personal.answerResponsibility!(watchDecision.messageId, answer))}>{answer}</button>
              )}
            </div>}
            {item.role === 'human' && activeDesktopWork && activeDesktopWork.eventId === item.eventId &&
              !assistant?.messages.some(m => m.role === 'assistant' && m.eventId === item.eventId) &&
              <small role="status">{activeDesktopWork.label}</small>}
            {adminNotes && item.role !== 'human' && !(phone && item.role === 'assistant' && eventId && (item.stepCount ?? 0) > 0 && personal?.readSteps) && <div className="dot-actions admin-notes">
              <span>{adminNotes.label}</span>{adminNotes.buttons}
            </div>}
            {item.role !== 'human' && shipOffers.offers.filter(offer => offer.messageId === item.id).map(offer => <ShipOfferCard key={offer.pr} offer={offer} lane={personal!} refresh={shipOffers.refresh} />)}
            {phone && item.role === 'assistant' && eventId && item.stepCount !== undefined && item.stepCount > 0 && personal?.readSteps &&
              (adminNotes
                ? <div className="dot-actions admin-notes"><SavedSteps count={item.stepCount} label={adminNotes.label} unavailableText="Steps are no longer available." load={() => personal.readSteps!(eventId)} />{adminNotes.buttons}</div>
                : item.stepCount === 1
                ? <AlfredSingleStep key={JSON.stringify([personal.draftKey, eventId])} offline={!!personal.offline} load={() => personal.readSteps!(eventId)} />
                : <SavedSteps count={item.stepCount} unavailableText="Steps are no longer available." load={() => personal.readSteps!(eventId)} />)}
            {!!nextSteps?.length && <ReplyNextSteps disabled={busy || assistant?.paused}
              offer={{ by: personal!.name, pending: false, steps: nextSteps.map(text => ({ label: text, prompt: text })) }}
              onStep={step => phone ? fillSuggestion(step.prompt) : sendSuggestion(step.prompt)} />}
          </>;
          const personalActions = (item.role === 'human' || item.role === 'assistant') ? <ApexAgentMessageActions compact={phone} mine={item.role === 'human'} text={item.text} at={item.at} stateKey={messageStateKey(assistant!.hostId, PERSONAL, item.id)} onRetry={item.role === 'assistant' && sendPersonal ? () => sendPersonal(retryMessageText(item.text)) : undefined} onRevert={item.role === 'human' ? () => restoreMessage(PERSONAL, item.text) : undefined} reactions={item.reactions} disabled={busy || !!personal?.offline} onReply={!attachmentLane || attachmentLane === PERSONAL ? () => {
            addReplyQuote({ messageId: item.id, author: item.role === 'human' ? 'You' : personal!.name, text: item.text, laneId: PERSONAL });
          } : undefined} onToggleReaction={onReact ? (emoji, enabled) => run(() => onReact(PERSONAL, item.id, emoji, enabled)) : undefined} /> : null;
          // Before Alfred replies, his notes wait under your message, outside your bubble.
          const pendingNotes = item.role === 'human' && adminNotes ? <div className="dot-actions admin-notes"><span>{adminNotes.label}</span>{adminNotes.buttons}</div> : null;
          const row=personalActions
            ? <article className={`apex-agent-message-row ${message.role}`} key={`${workspaceId}:${message.id}`}><div className={personalBubble}>{personalBody}</div>{personalActions}{pendingNotes}</article>
            : <article className={personalBubble} key={`${workspaceId}:${message.id}`}>{personalBody}</article>;
          return embedded || phoneTab ? <div className="assistant-entry-group" key={`${workspaceId}:${message.id}`} data-message-id={message.id}>
            {dayDivider(entryIndex, item.at)}
            {row}
            {item.id === seenMessageId && <small className="alfred-dot-seen">Seen</small>}
          </div> : row;
        }
        const projectBubble = `${phone ? "ph-msg " : ""}assistant-chat-message ${message.role}`;
        const projectBody = <>
          <small className="apex-agent-message-meta">{message.role === 'human' ? 'You' : assistantDisplayName(personal?.name)} · <button type="button" className="apex-agent-project-tag" onClick={() => { setFocus(workspaceId); setDraftFallback(workspaceId); }} title={`Reply about ${project}`}>{project}</button>{'kind' in message && message.kind === 'update' && <span className="apex-agent-helper-label">Project update</span>}</small>
          {message.role === 'human' ? <p>{message.text}</p> : <div className={`apex-agent-message-body${phone ? " ph-md" : ""}`}><Markdown text={message.text} onOpen={openMessageLink} /></div>}
          {'citations' in entry && (entry.citations as { workspaceId: string; evidence: MonitorEvidence }[] | undefined)?.map((cite, index) => <div key={index}>{evidenceList([cite.evidence], onOpenEvidence && ((item) => void run(() => onOpenEvidence(cite.workspaceId, item))))}</div>)}
          {evidenceList(message.evidence ?? [], onOpenEvidence && ((item) => void run(() => onOpenEvidence(workspaceId, item))))}
        </>;
        const projectActions = (message.role === 'human' || message.role === 'assistant') ? <ApexAgentMessageActions compact={phone} mine={message.role === 'human'} text={message.text} at={message.at} stateKey={messageStateKey(workspaces.find((w) => w.id === workspaceId)?.hostId ?? '', workspaceId, message.id)} onRetry={message.role === 'assistant' ? () => workspaceId === '*' ? onOverview!(retryMessageText(message.text)) : onReply(workspaceId, retryMessageText(message.text)) : undefined} onRevert={message.role === 'human' ? () => restoreMessage(workspaceId, message.text) : undefined} reactions={message.reactions} disabled={busy || offlineWorkspaceIds.includes(workspaceId)} onReply={!attachmentLane || attachmentLane === workspaceId ? () => {
          addReplyQuote({ messageId: message.id, author: message.role === 'human' ? 'You' : project, text: message.text, laneId: workspaceId });
        } : undefined} onToggleReaction={onReact && monitors.some((monitor) => monitor.workspaceId === workspaceId) ? (emoji, enabled) => run(() => onReact(workspaceId, message.id, emoji, enabled)) : undefined} /> : null;
        const row = projectActions
          ? <article className={`apex-agent-message-row ${message.role}`} key={`${workspaceId}:${message.id}`}><div className={projectBubble}>{projectBody}</div>{projectActions}</article>
          : <article className={projectBubble} key={`${workspaceId}:${message.id}`}>{projectBody}</article>;
        return phoneTab ? <div className="assistant-entry-group" key={`${workspaceId}:${message.id}`} data-message-id={message.id}>
          {dayDivider(entryIndex, message.at)}
          {row}
        </div> : row;
      })}
      {/* A missing announcement is shown as a task brief, never an invented execution claim. */}
      {handoffTasks.filter(task => !handoffMessageIds.has(task.id)).map(dt => <article className="assistant-chat-message assistant apex-agent-personal apex-agent-handoff" key={`handoff:${dt.id}`}>{handoffPill(dt, dt.brief)}<HandoffTaskQuestion task={dt} lane={personal!} /></article>)}
      {personal?.handoffControl && personal.assistant?.handoffControlConfirmations?.map(pending => <HandoffControlConfirmationView key={`${pending.eventId}:${pending.binding.runId}`} pending={pending} lane={personal} />)}
      {personal?.handoffSelect && personal.assistant?.pendingHandoffs?.map(draft => <HandoffDraftView key={draft.id} draft={draft} lane={personal} />)}
      {personal && !filterWorkspaceId && <MachineWaiting lane={personal} visibleFrom={conversationFrom}
        hasSummary={id => history.shown.some(entry => 'personal' in entry && entry.personal.mixedRead?.waitingStep === id)}
        hasCancel={id => history.shown.some(entry => 'personal' in entry && entry.personal.taskId === id && entry.personal.taskProgress === 'active')} />}
      {embedded && visibleSchedules.map((schedule) => {
        const decision = schedule.decision!;
        const off = busy || personal!.offline;
        return (
          <article className="apex-agent-message-row assistant" key={`schedule:${schedule.id}`} data-schedule-id={schedule.id}>
            <div className="assistant-chat-message assistant apex-agent-personal">
              <small className="apex-agent-message-meta">{assistantAvatar}{personal!.name}</small>
              <p>Here’s what I’d set up. Nothing is scheduled yet.</p>
              <div className="dot-draft">
                <strong>{schedule.goal}</strong>
                <span>Repeats: {cadenceOf(schedule)}</span>
                <span>Command: <code>{schedule.argv.join(' ')}</code></span>
                <span>Scope: read and summarize only</span>
              </div>
              <div className="dot-actions">
                <button type="button" className="primary" disabled={off} onClick={() => void run(() => personal!.decide(decision.id, decision.paramsHash, true))}>Schedule it</button>
                <button type="button" disabled={off} onClick={() => void run(() => personal!.decide(decision.id, decision.paramsHash, false))}>Not now</button>
              </div>
            </div>
          </article>
        );
      })}
      {!filterWorkspaceId && personal?.requestProject && assistant && <RemoteProjects key={JSON.stringify([personal.routeHostId, assistant.hostId, assistant.id])} lane={personal} assistant={assistant} phone={!!phone} renderReview={renderProjectReview} />}
      {phone && streaming && <article className="apex-agent-message-row assistant" aria-busy="true">
        <div className="assistant-chat-message assistant apex-agent-personal al-text">{streaming}</div>
      </article>}
      {!phone && pendingReply && personal && (
        <article className="bot-row" key={pendingReply.id}>
          <AssistantWorkspaceAvatar lane={personal} backend={voiceBackend} size="md" working={replyWorking} />
          <div className="bubble bot writing" aria-busy="true" data-activity={replyWorking ? 'working' : 'waiting'}
            style={{ '--agent-color': workspaceAvatarLook(personal).look.color } as CSSProperties}>
            <span className="speaker">{personal.name}</span>
            {streaming && <div className="draft-text al-text">{streaming}</div>}
            <div className={replyWorking ? 'working-line working-line-companion' : 'working-line quiet'} role={replyWorking ? undefined : 'status'}>
              {replyWorking ? (
                <ParticleActivity runKey={`assistant:${personalLaneId}:${pendingReply.id}`} prefs={thinkingIndicator} status="Thinking"
                  activity={activeDesktopWork?.eventId === pendingReply.id ? activeDesktopWork.label : null} />
              ) : <>
                <span className="working-dots" aria-hidden="true"><i /><i /><i /></span>
                <span className="working-status">{personal.offline ? 'Waiting for connection' : personal.queueMessage ? 'Accepted · Queued' : 'Queued'}</span>
              </>}
              <WorkingReplyActions name={personal.name} disabled={busy || personal.offline}
                time={queuedCount ? <>{queuedCount} queued{replyTime && <> · {replyTime}</>}</> : replyTime}
                onStop={stopReply} />
            </div>
          </div>
        </article>
      )}
      {phone && pendingReply && personal && <AssistantWorkingTurn thinkingIndicator={thinkingIndicator} key={pendingReply.id} lane={personal} event={pendingReply} steps={pendingSteps ?? []} queued={pendingReplies.length - 1} busy={busy} onStop={personal.cancelReply ? () => void run(() => personal.cancelReply!(pendingReply.id)) : undefined} />}
      {pendingDelivery && pendingCount > 0 && <PendingMessages delivery={pendingDelivery} offline={!!personal?.offline} />}
      {!filterWorkspaceId && personal?.problem && <article className="assistant-chat-message assistant"><small>{personal.name} · {personal.hostName}</small><p>{personal.problem}</p></article>}
      {!filterWorkspaceId && personal?.setUp && !monitors.length && <div className="apex-agent-intro"><strong>Your assistant can live on {personal.hostName}.</strong><p>It keeps one conversation that stays there when {LOCAL_HOST_REFERENCE} is closed. Choose “Set up assistant on {personal.hostName}” from ⋯.</p></div>}
      {!monitors.length && !assistant && !personal?.setUp && <div className="apex-agent-intro"><strong>Hi, I’m {conversationName}.</strong><p>I keep up with all your projects in one conversation. Pick a project to watch from ⋯ and tell me what to keep on track.</p></div>}
      {!!monitors.length && !!unwatched.length && entries.length === 0 && <p className="apex-agent-muted">Not watching yet: {unwatched.map((workspace) => workspace.name).join(', ')}.</p>}
      </> : view === 'tasks' ? tasksSlot : notificationsSlot}
      {shownTasks}
      {!panelOwnsScroll && <div ref={bottom} />}
    </div></div>
    {/* Over the whole popup, not inside the scrolling transcript. */}
    {panelOpen && personal && (phoneTab
      // The phone never shows the desktop panel: its tab strip and Close sit under the status bar.
      ? panelOpen === 'memory'
        ? <AlfredMemory lane={personal} onClose={() => setPanelOpen(null)} />
        : <AlfredPanelScreen key={panelOpen} lane={personal} section={panelOpen} onClose={() => setPanelOpen(null)} onOpenBrowser={onOpenBrowser ? () => { setPanelOpen(null); onOpenBrowser(); } : undefined} />
      : <div className="apex-agent-panels-sheet">
      <PersonalPanels onOpenBrowser={onOpenBrowser ? () => { setPanelOpen(null); onOpenBrowser(); } : undefined} key={panelOpen} lane={personal} initial={panelOpen} onClose={() => setPanelOpen(null)} />
    </div>)}
    {hasComposer && <form ref={composerShell} className={embedded?`composer assistant-thread-composer${tldr?' tldr':''}${planOn?' plan':''}`:`apex-agent-all-composer${phone ? ` ph-composer${tldr?' tldr':''}${planOn?' plan':''}` : ''}`} onSubmit={send} hidden={!embedded && view !== 'chat'}>
      {embedded&&<VoiceCallBar settings={voice.settings} candidates={voice.candidates} who={voice.who}/>}
      {selectedTaskContext && <div className="assistant-composer-heading"><strong>{selectedTaskContext.project} · {selectedTaskContext.label}</strong><button type="button" onClick={() => { setDraftTaskContext(null); setFocus(null); setDraftFallback(null); onClearTaskContext?.(); }}>New message</button></div>}
      <ApexAgentReplyQuote quotes={replyQuotes} onClear={() => setReplyQuotes([])} onRemove={(index) => setReplyQuotes((list) => list.filter((_, i) => i !== index))} />
      {personalDraft && (availableDesign || attachedDesign) && <div className="assistant-composer-heading">
        {attachedDesign ? <><span title={attachedDesign.cwd}>Attached · {attachedDesign.designPath}</span><button type="button" disabled={busy} onClick={() => setAttachedDesign(null)}>Remove</button></> :
          <button type="button" disabled={busy} title={`Share ${availableDesign?.cwd}/${availableDesign?.path} with Alfred and workers on this request`} onClick={() => {
            if (!personal?.designRoute || !personal.ref || !availableDesign) return;
            const design = captureDesignContext(personal.designRoute, personal.ref.hostId);
            if (design?.cwd === availableDesign.cwd && design.designPath === availableDesign.path) setAttachedDesign(design);
          }}>Attach design · {availableDesign?.path}</button>}
      </div>}
      {phone && planOn && <ComposerPlanControl onPlan={()=>setPlanOn(false)}/>}
      {phoneTab && personalDraft && personal?.offline
        ? <div className="alfred-offline" role="status">{canQueueOffline ? 'Offline · Messages queue here' : 'Offline'}</div>
        : homeEnabled && phone && <Pill phone />}
      {composerToolsView}
      {homeEnabled && !phone && <Pill />}
      <div className="apex-agent-all-compose-row" hidden={embedded || (phone && !!assistant && composerLane === PERSONAL && !globalReply && lanes.length <= 1 && !selectedTaskContext && !attachmentLane && !replyQuotes.length)}><small className="apex-agent-muted apex-agent-all-destination">{selectedTaskContext ? `Reply to ${selectedTaskContext.project} · ${selectedTaskContext.label}` : globalReply ? 'About all projects' : (attachmentLane ?? replyQuotes[0]?.laneId ?? target) === PERSONAL ? `To ${personalTag}` : attachmentLane || replyQuotes.length ? `About ${laneNames[attachmentLane ?? replyQuotes[0]!.laneId] ?? 'Project'} · fixed for this reply` : target ? `About ${laneNames[target]}` : ''}{!selectedTaskContext && lanes.length > 1 && !replyQuotes.length && !attachmentLane ? ' · name a project to switch' : ''}{attachmentState.paths.length ? ` · ${attachmentState.paths.length} attachment${attachmentState.paths.length === 1 ? '' : 's'}` : ''}</small>{!phone && <button className="primary apex-agent-all-send" disabled={sendDisabled}>{embedded?<><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 20V4m-6 6 6-6 6 6"/></svg><span className="sr-only">{busy?'Sending…':'Send'}</span></>:busy ? 'Sending…' : 'Send'}</button>}</div>
    </form>}
    {!embedded && calling && personal && <PersonalCall lane={personal} onEnd={() => setCalling(false)} />}
    {alfredBrowserOpen && personal && <AlfredBrowserDialog lane={personal} onClose={() => setAlfredBrowserOpen(false)} />}
    {embedded&&voiceHeader&&createPortal(<VoiceSessionStrip settings={voice.settings} candidates={voice.candidates} who={voice.who}/>,voiceHeader)}
    {busy && <div className="apex-agent-busy" role="status">Saving…</div>}
    {homeEnabled && (homePage ? <HomePagePhone page={homePage} onClose={() => setHomePage(null)} />
      : <div className="al-home-toast"><AlfredToast /></div>)}
  </section></TaskViewContext.Provider>;
  if (!homeEnabled || !personal || !alfredBackend) return <AlfredProvider disabled>{conversation}</AlfredProvider>;
  return <AlfredProvider lane={personal} backend={alfredBackend} phone={phone} machineName={personal.hostName}
    openThread={id => onAlfredThread?.(id)}
    openJob={(workspace, id) => openTask(projectTaskKey(assistant!.hostId, workspace, id))}
    open={place => {
      if (place === 'watches' || place === 'actions') {
        if (!phone && onNavigatePanel) onNavigatePanel(place === 'watches' ? 'scheduled' : place);
        else setHomePage(place);
      }
      else if (place === 'memory') openPanel('memory');
      else onAlfredSettings?.();
    }}>{conversation}</AlfredProvider>;
}
