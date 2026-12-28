// The personal assistant lives on a durable host (the VPS). Clients only
// read its record and send it events; the host owns every task, approval
// and receipt (crates/apex-host/src/personal.rs).

import { usePersonalAssistants, type PersonalAssistantsOptions } from "./usePersonalAssistants.ts";
import { isWindows } from "./paths.ts";
import type { Backend } from "./backend";
import type { ParticipantConfig } from "./types";
import type { AssistantLook, AssistantProjectBinding } from "./assistantIdentity.ts";
import type { ProjectMemoryApi } from "./projectMemory.ts";

export type PersonalLegacyMarker = { sourceSha256: string; importedAtMs: number; originalId?: string; originalStatus?: string; verified: false };
export type PersonalMessage = { id: string; role: "human" | "assistant" | "system"; kind: "chat" | "approval" | "result" | "update" | "helper" | "notice" | "delegation_failed"; text: string; at: number; taskId?: string; eventId?: string; reactions?: string[]; legacy?: PersonalLegacyMarker; stepCount?: number; nextSteps?: string[]; /** Drawn as a card. Only the host sets it. */ card?: AlfredCard };
/** Alfred's saved policy, home and cards, as the host sends them (crates/apex-host/src/alfred). */
export type { AlfredAsk, AlfredAttention, AlfredPolicyPatch, AllowedRemoteProject, RemoteProjectInfo, RemoteProjectTools } from "./generated/protocol";
export type MachineAllow = {
  hostId: string;
  assistantId: string;
  assistantHostId: string;
  folder: string;
  linkId?: string;
  alfredEndpointId?: string | null;
  alfredAddrs?: string[];
  projects?: import("./generated/protocol").AllowedRemoteProject[];
};
export type MachineAllows = { allows: MachineAllow[] };
export type DisallowReceipt = { removed: boolean; cancelledTasks: string[]; detachedTasks: string[] };
type AlfredAskId = import("./generated/protocol").AlfredAsk;
type AlfredAttentionId = import("./generated/protocol").AlfredAttention;
export type AlfredPolicy = { alwaysAsk: AlfredAskId[]; preferences: { id: string; text: string; createdAt: number }[]; attention: AlfredAttentionId; urgentThroughQuiet: boolean; brief: { on: boolean; at: string }; lastBriefDay: number };
export type AlfredChange = { kind: "rule"; ask: AlfredAskId } | { kind: "preference"; text: string } | { kind: "attention"; attention: AlfredAttentionId };
export type AlfredCard = { kind: "brief" } | { kind: "watch"; watchId: string } | { kind: "proposal"; proposal: { change: AlfredChange; words: string; accepted?: boolean } };
export type AlfredThreadNeed =
  | { kind: "approval"; request: string; participant: string; who: string; title: string; detail: string; risky: boolean }
  | { kind: "question"; request: string; participant: string; who: string; title: string; payload: unknown };
export type AlfredHomeNeed = { id: string; threadId: string | null; threadTitle: string; projectName: string; why: string; since: number } & (
  | { from: "waiting" }
  | { from: "thread"; need: AlfredThreadNeed }
  | { from: "alfred"; decisionId: string; decisionKind?: PersonalDecision["kind"]; paramsHash: string; title: string; detail: string; risky?: boolean });
export type AlfredHomeWork = { threadId: string; title: string; who: string[]; projectName: string; at: number; progress: [number, number] | null; now: string | null; failed: boolean };
export type AlfredHomeWatch = { id: string; title: string; note: string; on: boolean; repeats: boolean; threadId: string | null };
export type AlfredHomeAction = { id: string; text: string; place: string; at: number; undo: string | null; undone: boolean; fixed: string | null };
export type AlfredHomeJob = { id: string; workspace: string; thread: string | null; title: string; status: string; needsYou: boolean; listedInNeeds?: boolean; at: number };
export type AlfredHome = { at: number; jobs?: AlfredHomeJob[]; needs: AlfredHomeNeed[]; finished: AlfredHomeWork[]; running: AlfredHomeWork[]; watches: AlfredHomeWatch[]; actions: AlfredHomeAction[] };
export type ToolClass = "read" | "write" | "send" | "spend";
/** Dot's four rule choices: do it without asking, only when I say so, ask first, hand it to me. */
export type ActionMode = "auto" | "onRequest" | "ask" | "handOff";
export type PersonalDecision = { id: string; kind: "approve" | "uncertain" | "handOff" | "spend" | "schedule"; paramsHash: string; prompt: string; status: "open" | "approved" | "denied" | "superseded"; openedAt: number; decidedAt?: number };
export type PersonalReceipt = { opId: string; phase: "attempted" | "verified" | "failed" | "uncertain"; exitCode?: number; outputExcerpt: string; rerunAfterRestart: boolean; note?: string; startedAt: number; finishedAt?: number };
export type StopCondition = { exitCode?: number; outputContains?: string; outputLacks?: string };
/** When and how often an approved operation runs. Part of what an approval covers. */
export type RunPlan = { startAt?: number; everyMs?: number; maxRuns?: number; until?: StopCondition; timeoutMs?: number; deadlineAt?: number; after?: string };
export type TaskWait = { kind: "timer"; at: number } | { kind: "dependency"; taskId: string } | { kind: "machine"; hostId: string };
export type PersonalTodo = { id: string; text: string; status: 'open' | 'done'; createdAt: number; updatedAt: number; dueAt?: number; remindAt?: number };
export type PersonalTask = {
  deletedAt?: number;
  id: string; goal: string; completionCriteria: string[]; targetHost: string;
  status: "needsYou" | "queued" | "running" | "waiting" | "blocked" | "done" | "failed" | "cancelled";
  /** What kind of action it is, which decides whether it asks first. */
  class?: ToolClass;
  /** `helper`: a research job that only reads and reports back. */
  kind?: "command" | "helper";
  operation?: { tool: string; host: string; cwd: string; argv: string[]; plan?: RunPlan };
  decision?: PersonalDecision; receipts: PersonalReceipt[]; lastUpdate?: string; updatedAt: number; createdAt?: number;
  wait?: TaskWait; runsDone?: number; parent?: string; scheduleId?: string;
  /** The host's original human event, for task timing when available. */
  fromEvent?: string;
};
export type Fact = {
  id: string; text: string; kind: "preference" | "fact" | "decision" | "commitment";
  /** The user said it outright, rather than the assistant inferring it. */
  explicit: boolean; confidence: number;
  source: { messageId?: string; taskId?: string }; createdAt: number;
  expiresAt?: number; supersededBy?: string; deletedAt?: number;
  legacy?: PersonalLegacyMarker;
};
export type Schedule = { id: string; goal: string; argv: string[]; everyMs?: number; dailyAt?: string; nextAt?: number; status: "proposed" | "active" | "cancelled"; createdAt: number; lastTaskId?: string; runs: number; paramsHash: string; decision?: PersonalDecision };
export type Notice = { id: string; text: string; taskId?: string; question?: import("./phone/alfredQuestion").AlfredQuestionTarget; urgent: boolean; at: number; deliverAt: number; deliveredAt?: number; seenAt?: number; fingerprint: string };
export type CostEntry = { at: number; purpose: "reply" | "helper" | "summary" | "check" | "avatar"; kind: "text" | "image" | "audio" | "video" | "tool"; source: "reported" | "estimated" | "unknown"; micros?: number; inputTokens?: number; outputTokens?: number; bytesOut: number; endpoint: string };
export type StandingRule = { id: string; text: string; class: ToolClass; mode: ActionMode; createdAt: number };
export type AssistantCapability = 'conversationRead' | 'fileRead' | 'statusRead' | 'threadCreate' | 'threadOrganize' | 'threadArchive' | 'threadTrash' | 'threadDelete' | 'participantAdd' | 'participantRemove' | 'agentAssign' | 'agentMessage' | 'workPause' | 'workResume' | 'fileEdit' | 'commandRun' | 'browserUse' | 'computerUse' | 'spend' | 'publish' | 'approvalDelegate';
export type PermissionScope = {kind:'allProjects'} | {kind:'project';host:string;cwd:string} | {kind:'thread';host:string;cwd:string;thread:string};
export type PersonalApprovalOptions = {decisionId:string;paramsHash:string;permissionRevision:number;capability:AssistantCapability;label:string;scopes:{scope:PermissionScope;label:string}[];reason?:string|null};
export type CapabilityGrant = { id:string; capability:AssistantCapability; scope:PermissionScope; mode:'ask'|'onRequest'|'always'; delegate:boolean; revoked:boolean; confirmedGlobal?:boolean };
export type PersonalSettings = {
  name: string; style: string; look?: AssistantLook;
  timezone: string; quietHours?: { start: string; end: string };
  modes: Record<ToolClass, ActionMode>;
  budget: { dailyLimitMicros?: number; unknownCostOk?: boolean };
  privacy: { localOnly: boolean; allowedEndpoints: string[]; pushPreviews?: boolean };
  contextBudgetChars: number;
  utcOffsetMinutes?: number;
};
export type HandoffProjectRef = { hostId: string; workspaceId: string; cwd: string };
export type PendingHandoff = {
  id: string; revision: number; sourceEventId: string; originalRequest: string; brief: string;
  project?: HandoffProjectRef; destination?: import('./assistantTaskModel').AssistantTaskDestination;
  missing: 'project' | 'thread' | 'workers' | 'confirm'; plan?: string; assistantId: string; hostId: string;
};
export type HandoffSelection = "back" | "confirm" | "cancel" | { project: { project: HandoffProjectRef } } | { thread: { thread_id: string } } | { newThread: { title: string } } | { workers: { worker_ids: string[] } };
export type HandoffSelectReceipt = { draft?: PendingHandoff | null; taskId?: string | null; taskRevision?: number | null; duplicate: boolean };
export type HandoffOptions = { projects: { project: HandoffProjectRef; label: string }[]; threads: { id: string; title: string }[]; workers: { id: string; name: string }[] };
export type ControlConfirmation = {assistantId:string;taskId:string;runId:string;questionId:string;questionRevision:number;controlRevision:number};
export type PendingControlConfirmation = {eventId:string;action:"stop"|"continue";expectedTaskRevision:number;binding:ControlConfirmation;label:string};
export type HandoffControlInput = { taskId: string; expectedTaskRevision: number; action: 'stop' | 'continue' | 'retry'; confirmation?: ControlConfirmation; questionId?: string; expectedQuestionRevision?: number };
export type HandoffControlReceipt = { taskId: string; controlRevision: number; runId?: string | null; outcome: 'stopping' | 'stopped' | 'continued' | 'needs_you' | 'failed' | 'retried' | 'already_settled'; observedProgress?: string };
export type HandoffQuestion = { questionId: string; questionRevision: number; runId: string; workerName: string; text: string; canContinue: boolean };

export type PersonalAssistantRecord = PersonalSettings & {
  responsibilities?: {
    id: string; threadId: string; state: 'watching' | 'paused' | 'cancelled' | 'finished';
    decision?: {messageId: string; workerName: string; status: 'pending' | 'wait' | 'requested'} | null;
  }[];
  /** Missing on older hosts. */
  policy?: AlfredPolicy;
  adminTrust?: import('./generated/protocol').AdminTrustTier;
  adminReceipts?: import('./generated/protocol').AdminReceipt[];
  legacy?: PersonalLegacyMarker;
  archivedAt?: number;
  id: string; hostId: string; allowedFolders: string[]; paused?: boolean; revision: number;
  /** Where the current conversation began. Older messages stay saved. */
  conversationFrom?: number;
  /** Assistant-owned snapshot; changing it never edits a reusable Agents profile. */
  profile: ParticipantConfig | null;
  /** Missing on older hosts; assignments do not create machine/folder grants. */
  projects?: AssistantProjectBinding[];
  counters?: { event: number; message: number };
  messages: PersonalMessage[]; tasks: PersonalTask[];
  pendingHandoffs?: PendingHandoff[];
  handoffControlConfirmations?: PendingControlConfirmation[];
  taskManagerTodos?: PersonalTodo[];
  pushDevices?: { token: string; addedAt: number; topic?: string; receiptExpiresAt?: number }[];
  purgedDelegatedTaskIds?: string[];
  taskLifecycleSnapshotRevision?: number;
  deletedDelegatedTasks?: import("./assistantTaskModel.ts").AssistantTask[];
  events?: { id: string; requestId: string; state: 'received' | 'processing' | 'held' | 'done' | 'failed'; error?: string; source?: { kind: string; text?: string; viewContext?: import("./generated/protocol.ts").PersonalViewContext }; receivedAt?: number }[];
  permissions?: {revision:number;grants:CapabilityGrant[];audit?:{actor:string;thread:string;request:string;operationHash:string;capability:AssistantCapability;grantIds:string[];revision:number;at:number;result:string}[]};
  rules?: StandingRule[]; facts?: Fact[]; schedules?: Schedule[]; notices?: Notice[]; costs?: CostEntry[];
  machines?: { hostId: string; name: string; folder: string; lastSeen?: number; linkId?: string; os?: string; projects?: import("./generated/protocol").RemoteProjectInfo[]; threadsCapable?: boolean }[];
};

/** Versioned transaction: callers retain the revision from their editor draft. */
export type PersonalWorkspaceConfigure = {
  folderGrant?: AssistantProjectBinding["project"];
  expectedRevision: number;
  avatar?: import("./assistantAvatar.ts").AvatarSelection;
  settings?: Omit<Partial<PersonalSettings>, 'quietHours'> & { policy?: import("./generated/protocol").AlfredPolicyPatch; quietHours?: PersonalSettings['quietHours'] | null };
  profile?: ParticipantConfig;
  projects?: AssistantProjectBinding[];
};

/** What the ApexAgent conversation needs to show and talk to the personal assistant. */
export type PersonalLane = {
  /** Host-qualified keys for composer drafts and attachment ownership. */
  ref?: import("./assistantIdentity.ts").AssistantRef;
  /** Phone/desktop transport route for the authenticated host in ref. */
  routeHostId?: string;
  draftKey?: string;
  attachmentKey?: string;
  shared?: { enabled: boolean; blockedReason?: string; set(enabled: boolean): void };
  currentThread?: { id: string; title: string; project?: {hostId:string;cwd:string} };
  name: string;
  hostName: string;
  assistant: PersonalAssistantRecord | null;
  offline: boolean;
  /** Why the lane can't be used, such as an older service. */
  problem?: string;
  setUp?: () => Promise<void>;
  designRoute?: string;
  delivery?: import("./alfred/delivery").DeliveryControls;
  queueMessage?(text: string, design?: import("./designContext").CapturedDesign, batchIds?: string[], requestId?: string): Promise<void>;
  send(text: string, design?: import("./designContext").CapturedDesign): Promise<void>;
  readSteps?(eventId: string): Promise<import("./types").ReplySteps | null>;
  answerResponsibility?(messageId: string, text: string): Promise<void>;
  handoffSelect?(draft: PendingHandoff, selection: HandoffSelection): Promise<HandoffSelectReceipt>;
  handoffOptions?(draftId: string): Promise<HandoffOptions>;
  handoffQuestion?(taskId: string): Promise<HandoffQuestion | null>;
  handoffControl?(input: HandoffControlInput): Promise<HandoffControlReceipt>;
  undoAdmin?(receiptId: string): Promise<unknown>;
  /** Missing on hosts without `alfred_home_v1`; those keep a plain chat. */
  home?(): Promise<AlfredHome>;
  workerHealth?(): Promise<import("./generated/protocol").PersonalWorkerHealth>;
  setWatch?(watchId: string, on: boolean): Promise<void>;
  decideProposal?(messageId: string, accept: boolean): Promise<void>;
  /** Answer an agent's own approval or question in its thread, as the person. */
  answerNeed?(need: AlfredHomeNeed, answer: { approve: boolean } | { text: string }): Promise<void>;
  setAdminTrust?(trust: import('./generated/protocol').AdminTrustTier): Promise<PersonalAssistantRecord>;
  /** Pull request cards under this conversation's recent replies. */
  shipOffers?(): Promise<{ offers: import("./replyDecision").ShipOffer[] }>;
  /** The card's Merge tap, for the commit it showed. */
  ship?(pr: number, head: string, repo: string): Promise<{ message: string }>;
  cancelShip?(room: string, expected: import("./generated/protocol").WorkflowKey): Promise<{ message: string }>;
  sendRequest?(text: string, requestId: string): Promise<{eventId: string}>;
  cancelReply?(eventId: string): Promise<void>;
  archiveAssistant?(expectedRevision: number): Promise<void>;
  react(messageId: string, emoji: string, enabled: boolean): Promise<void>;
  saveAttachment(name: string, bytes: Uint8Array): Promise<string>;
  pickFolder(): Promise<string | null>;
  decide(decisionId: string, paramsHash: string, approve: boolean): Promise<void>;
  approvalOptions?(decisionId:string,paramsHash:string):Promise<PersonalApprovalOptions>;
  decideAlways?(options:PersonalApprovalOptions,scope:PermissionScope):Promise<void>;
  cancel(taskId: string): Promise<void>;
  /** Host-backed deletion; restoring cancelled tasks never restarts them. Empty requires the exact displayed key set. */
  taskLifecycle?(action: 'delete' | 'restore' | 'empty', task?: { source: 'personal' | 'delegated'; taskId: string; revision?: number }, expectedDeleted?: string[]): Promise<void>;
  /** Pause stops new work starting; the assistant keeps answering. */
  pause?(paused: boolean): Promise<void>;
  /** Start fresh: earlier messages leave the view and the model's context, nothing is deleted. */
  newConversation?(): Promise<void>;
  /** Change name, style, modes, quiet hours, budget or privacy. Only what's given changes. */
  configure?(settings: Partial<PersonalSettings>): Promise<void>;
  /** Only available when the authenticated route advertises assistant_workspace_v4. */
  configureWorkspace?(configuration: PersonalWorkspaceConfigure): Promise<PersonalAssistantRecord | void>;
  setPermission?(capability:AssistantCapability,scope:PermissionScope,mode:'ask'|'onRequest'|'always',delegate:boolean):Promise<void>;
  addRule?(text: string, cls: ToolClass, mode: ActionMode): Promise<void>;
  removeRule?(ruleId: string): Promise<void>;
  remember?(text: string): Promise<void>;
  correctFact?(factId: string, text: string): Promise<void>;
  forgetFact?(factId: string): Promise<void>;
  /** Negotiated, assignment-scoped project notebook; private facts stay on this assistant. */
  projectMemory?: ProjectMemoryApi;
  projectMemoryProblem?: string;
  cancelSchedule?(scheduleId: string): Promise<void>;
  seeNotices?(): Promise<void>;
  /** Let the assistant run commands on this Mac, in one folder, while Deck is open here. */
  linkThisMac?(folder: string): Promise<void>;
  /** Link this machine for Alfred threads in the brief's order (key -> remote link -> local allow, with rollback). */
  /** Resolves to the id of the link it made, so what follows only touches that one. */
  linkThisMachineForThreads?(folder: string): Promise<string>;
  /** Set when either this machine or the assistant's host lacks `personal_machine_threads_v1`. */
  machineThreadsProblem?: string;
  /** When each linked machine was last heard from, by host id. Newer than `assistant.machines`, which doesn't redraw for it. */
  machinesSeen?: () => Record<string, number>;
  unlinkMachine?(hostId: string): Promise<void>;
  /** This Mac's host id, when known, to tell whether it's linked. */
  localHostId?: string;
  /** This computer's own backend on desktop, so local machine permissions work while Alfred's host is offline. */
  localBackend?: Backend;
  connectors?(): Promise<ConnectorState[]>;
  /** Sendblue (iMessage): a second way to reach this assistant, one owner per line. */
  sendblue?(): Promise<SendblueStatus>;
  configureSendblue?(input: SendblueInput): Promise<SendblueStatus>;
  testSendblueText?(): Promise<SendblueTestReceipt>;
  disconnectSendblue?(): Promise<SendblueStatus>;
  /** Save a connector key on the assistant's machine. The value never comes back. */
  saveKey?(name: string, value: string): Promise<void>;
  removeKey?(name: string): Promise<void>;
  browserView?(): Promise<BrowserView>;
  browserTakeOver?(on: boolean): Promise<BrowserView>;
  browserInput?(input: BrowserInput): Promise<BrowserView>;
  /** The shared browser on this assistant's machine. */
  browserCall?: import("./backend").Backend["call"];
};
export type ConnectorState = { kind: "github" | "gmail" | "drive" | "browser"; connected: boolean; keys: string[] };
/** What the Sendblue panel shows. Never the keys themselves. */
export type SendblueStatus = {
  configured: boolean;
  enabled: boolean;
  connected: boolean;
  sendblueNumber: string;
  ownerNumber: string;
  notices: "off" | "urgent";
  /** The machine that polls this line. Only that one does. */
  hostId: string;
  pollingHere: boolean;
  lastPollAt?: number | null;
  lastError?: string | null;
  /** A sender that was dropped, so the panel can say why nothing happened. */
  lastIgnored?: string | null;
  /** Replies Sendblue never confirmed. They are never resent. */
  undelivered: number;
  /** Sendblue's live stream is open, so texts arrive in about a second. */
  streamConnected?: boolean;
  /** What Sendblue last said about the line: ONLINE, BLOCKED, DEGRADED, UNASSIGNED… */
  lineStatus?: string | null;
  /** Set when the line is anything but online. */
  lineHealthNote?: string | null;
  /** The newest delivery update for a reply: DELIVERED, READ, ERROR… */
  lastDeliveryStatus?: string | null;
  /** Why the newest failed reply didn't arrive. Stays until a later reply is delivered. */
  deliveryFailure?: string | null;
};
export type SendblueInput = { sendblueNumber: string; ownerNumber: string; enabled: boolean; notices: "off" | "urgent" };
export type SendblueTestReceipt = { number: string; messageHandle?: string | null };
export type BrowserView = { url: string; title: string; image: string; width: number; height: number; takenOver: boolean; dialogOpen?: boolean };
export type BrowserInput = { kind: "click"; x: number; y: number } | { kind: "type"; text: string } | { kind: "key"; key: "Enter" | "Backspace" | "Tab" | "Escape" | "ArrowDown" | "ArrowUp" } | { kind: "scroll"; deltaY: number } | { kind: "navigate"; url: string } | { kind: "back" };
/** One operation the assistant's host hands this Mac to run. */
export type RemoteOp = { taskId: string; opId: string; operation: { tool: string; host: string; cwd: string; argv: string[] } };

export const TASK_STATUS: Record<PersonalTask["status"], string> = {
  needsYou: "Waiting for you", queued: "Approved", running: "Running", waiting: "Waiting", blocked: "Blocked", done: "Done", failed: "Failed", cancelled: "Cancelled",
};
export const CLASS_LABEL: Record<ToolClass, string> = { read: "Reading", write: "Changing things", send: "Sending to others", spend: "Spending money" };
export const MODE_LABEL: Record<ActionMode, string> = { auto: "Do it without asking", onRequest: "Only when I say so", ask: "Ask first", handOff: "Hand it to me" };

/** A request id the host deduplicates on: a retried send never makes a second message. */
export const requestId = (device: string) => `${device}:${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;

/** The Claude Code profile the slice runs on (D1). Tools stay off on the host. */
export const ASSISTANT_PROFILE = { id: "personal-assistant", display_name: "Assistant", backend: { kind: "agent", tool: "claude_code" } } as const;
export const ASSISTANT_FOLDER = "~/apex-assistant-slice";

export const PERSONAL_MACHINE_THREADS_CAPABILITY = "personal_machine_threads_v1";

type Allow = { hostId: string; assistantId: string; assistantHostId: string; folder: string };
type LinkKeyInfo = { linkId: string; publicId: string; folder?: string };
type CommandResult = { exitCode: number; output: string };

/** Update prompt when either side explicitly lacks `personal_machine_threads_v1`. */
export function machineThreadsUpdateLine(
  local: Pick<Backend, "supports"> | undefined,
  localName: string,
  remote: Pick<Backend, "supports"> | undefined,
  remoteName: string,
): string | undefined {
  if (remote && remote.supports?.(PERSONAL_MACHINE_THREADS_CAPABILITY) === false) return `Update Deck on ${remoteName}`;
  if (local && local.supports?.(PERSONAL_MACHINE_THREADS_CAPABILITY) === false) return `Update Deck on ${localName}`;
  return undefined;
}

/** Lets this Mac run the assistant's commands in one folder. The Mac allows it, then the assistant's host records the link. */
export async function linkThisMacOn({ local, vps, assistantId, assistantHostId, folder, assertOwner = () => {} }: {
  local: Backend; vps: Backend; assistantId: string; assistantHostId: string; folder: string; assertOwner?: () => void;
}): Promise<{ hostId: string; assistant: PersonalAssistantRecord }> {
  assertOwner();
  const allow = await local.call<Allow>("personal_machine_allow", { assistantId, assistantHostId, folder });
  assertOwner();
  const linked = await vps.call<{ assistant: PersonalAssistantRecord }>("personal_machine_link", { assistantId, hostId: allow.hostId, name: isWindows ? "PC" : "Mac", folder: allow.folder });
  return { hostId: allow.hostId, assistant: linked.assistant };
}

/** Link this machine for daemon-carried Alfred threads: key -> remote link -> local allow (undo remote link if local allow fails). */
export function thisMachineOs(platform = typeof navigator === "undefined" ? "" : `${navigator.platform} ${navigator.userAgent}`): "macos" | "windows" | "linux" {
  return isWindows ? "windows" : /linux|x11/i.test(platform) ? "linux" : "macos";
}

export async function linkThisMachineForThreadsOn({
  local,
  vps,
  assistantId,
  assistantHostId,
  localHostId,
  folder,
  alfredEndpointId,
  alfredAddrs = [],
  localName = { windows: "PC", linux: "Linux PC", macos: "Mac" }[thisMachineOs()],
  remoteName = "the assistant host",
  os = thisMachineOs(),
  assertOwner = () => {},
  assertVpsOwner = () => {},
}: {
  local: Backend;
  vps: Backend;
  assistantId: string;
  assistantHostId: string;
  localHostId: string;
  folder: string;
  alfredEndpointId: string;
  alfredAddrs?: string[];
  localName?: string;
  remoteName?: string;
  os?: "macos" | "windows" | "linux";
  assertOwner?: () => void;
  assertVpsOwner?: () => void;
}): Promise<{ hostId: string; linkId: string; carrierId: string; assistant: PersonalAssistantRecord }> {
  assertOwner();
  if (vps.supports?.(PERSONAL_MACHINE_THREADS_CAPABILITY) !== true) {
    throw new Error(`Update Deck on ${remoteName}`);
  }
  if (local.supports?.(PERSONAL_MACHINE_THREADS_CAPABILITY) !== true) {
    throw new Error(`Update Deck on ${localName}`);
  }
  if (!alfredEndpointId.trim()) {
    throw new Error(`Pair with ${remoteName} before linking this machine for threads.`);
  }
  const key = await local.call<LinkKeyInfo>("personal_link_key", { assistantId, assistantHostId, folder });
  // The host must save the folder the way this machine writes it, or every command is refused.
  const at = key.folder ?? folder;
  assertOwner();
  const linked = await vps.call<{ assistant: PersonalAssistantRecord }>("personal_machine_link", {
    assistantId,
    hostId: localHostId,
    name: localName,
    folder: at,
    linkId: key.linkId,
    carrierId: key.publicId,
    os,
  });
  try {
    assertOwner();
    await local.call<Allow>("personal_machine_allow", {
      assistantId,
      assistantHostId,
      folder: at,
      linkId: key.linkId,
      alfredEndpointId,
      alfredAddrs,
    });
  } catch (error) {
    try {
      assertVpsOwner();
      await vps.call("personal_machine_unlink", { assistantId, hostId: localHostId, linkId: key.linkId });
    } catch {
      // Preserve the original local refusal or owner-change error.
    }
    throw error;
  }
  return { hostId: localHostId, linkId: key.linkId, carrierId: key.publicId, assistant: linked.assistant };
}

/** One pass: take the operations the host hands this Mac, run each here, and post each result once. */
export async function runMachineBridge({ local, vps, assistantId, assistantHostId, localHostId, assertOwner = () => {}, warn = (message: string) => console.warn(message) }: {
  local: Backend; vps: Backend; assistantId: string; assistantHostId: string; localHostId: string; assertOwner?: () => void; warn?: (message: string) => void;
}): Promise<number> {
  assertOwner();
  const ops = await vps.call<RemoteOp[]>("personal_machine_claim", { assistantId, hostId: localHostId });
  for (const op of ops) {
    assertOwner();
    let outcome: { exitCode: number; output: string } | { error: string };
    try {
      const result = await local.call<CommandResult>("personal_execute_local", { assistantId, assistantHostId, operation: op.operation });
      outcome = { exitCode: result.exitCode, output: result.output };
    } catch (error) {
      outcome = { error: error instanceof Error ? error.message : String(error) };
    }
    assertOwner();
    try {
      await vps.call("personal_machine_result", { assistantId, hostId: localHostId, taskId: op.taskId, opId: op.opId, ...outcome });
    } catch (error) {
      warn(`Could not report a command result to the assistant: ${String(error)}`);
    }
  }
  return ops.length;
}

/** Compatibility view over the single collection; discovery, push and bridges are shared. */
export function usePersonalAssistant(options: PersonalAssistantsOptions): PersonalLane | null {
  const collection = usePersonalAssistants(options);
  return collection.pendingLane() ?? (collection.selected ? collection.lane(collection.selected) : collection.emptyLane());
}
