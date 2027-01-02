import type { ArtifactUpdateStore } from "./artifactUpdates.ts";
import type { HostCommandArgs } from "./daemon/requests.ts";
import type { ClientMessageState, ParticipantHold } from "./generated/protocol";
import type { AnswerSaveResult, AnswersFile, InputValues } from "./interactiveAnswers/contract.ts";
import type { ToolInventorySnapshot, ToolServer } from "./types";
// Everything the UI needs from the desktop shell goes through this
// interface. In the Electron app it talks to apex-daemon (electronShell.ts).
// In a plain browser (npm run dev alone) it falls back to a small stand-in so the UI
// can be worked on without building the app.

import { mergeParticipant } from "./participantSettings";
import { mentionTarget } from "./recipients";
import { mentionFor } from "./slug";
import { ruleFor, sameRule } from "./allowedRules";
import { pinSource } from "./messagePins.ts";
import { electronBackend } from "./electronShell.ts";
import type { AttachmentReadOptions } from "./attachmentRead.ts";
import type { AgentInfo, AgentTool, AllowedRule, ApiModel, AppSession, Curation, CurationUndo, CurateReply, FileChange, FilePreview, FileSearchResult, FolderListing, ModelChoice, ParticipantConfig, PersonaDraftResult, PhoneInput, PhoneStatus, PhoneView, PreviewProbe, ProposedAction, ResetCredits, RoomEvent, RoomOptions, RevertPlan, RoomSnapshot, ThreadDiff, TokenTotals, WorktreeAdd, WorktreeList } from "./types";

export type Unlisten = () => void;
export interface WorkPostReceipt {
  messageId: string;
  state: ClientMessageState | "held" | "removed";
  pauseId?: string;
  /** Who the host gave the message to: a new copy ("Thadious 2") when the text named one. Older hosts omit it. */
  recipients?: string[];
}
export interface WorkResumeReceipt {
  pauseId: string;
  hold: ParticipantHold | null;
  deliveries: Array<{messageId: string; state: ClientMessageState; replySeqs: number[]}>;
}
export type DropSnapshot = { kind: "file"; name: string; bytes: Uint8Array } | { kind: "folder"; name: string } | { kind: "too-big"; name: string };

export type PtySummary = { id: string; name: string; project: string | null; cwd: string | null; tail: string; matched?: string; state: "running" | "exited"; exitCode: number | null; lastActivity: number; cursor: number };
export type PtySnapshot = { id: string; output: string; cursor: number; state: "running" | "exited"; exitCode: number | null };

/** Where an API key comes from: saved by Deck, set in the environment, or missing. */
export type KeyState = "saved" | "environment" | "missing";
/** One API provider set up on a machine. Says whether it has a key, never what it is. `key` is null when none is needed (no `keyName`) or it isn't told. */
export type ProviderConnection = Omit<import("./generated/protocol").ProviderConnection, "key" | "keyName"> & { key: KeyState | null; keyName: string | null };
export type { ProviderLogin, ProviderLoginProgress } from "./generated/protocol";
type ProviderLogin = import("./generated/protocol").ProviderLogin;
type ProviderLoginProgress = import("./generated/protocol").ProviderLoginProgress;
const demoKeys = new Set<string>();

/** Providers for the preview, kept only while the page is open. */
function demoProviders(): Pick<Backend, "providerList" | "providerSave" | "providerRemove" | "providerKeySet" | "providerKeyRemove" | "providerModels" | "onProvidersChanged" | "providerLoginList" | "providerLoginStart" | "providerLoginStatus" | "providerLoginSubmit" | "providerLoginCancel"> {
  let list: ProviderConnection[] = [];
  let next = 1;
  const heard = new Set<() => void>();
  // A pretend sign-in: Codex shows a code, Claude Code takes one.
  const signedIn = new Set<string>();
  let login: ProviderLoginProgress | null = null;
  const during = (id: string) => { if (!login || login.id !== id) throw new Error("That sign-in is over. Start it again."); return login; };
  const change = (id: string, patch: Partial<ProviderConnection>) => {
    list = list.map((item) => (item.id === id ? { ...item, ...patch } : item));
    heard.forEach((cb) => cb());
    return list.find((item) => item.id === id)!;
  };
  return {
    providerList: async () => list,
    providerSave: async ({ id, name, baseUrl, needsKey }) => {
      const made = id ?? `demo-${next++}`;
      if (!id) list = [...list, { id: made, name, baseUrl, agents: [], key: null, keyName: null }];
      const before = list.find((item) => item.id === made)!;
      return change(made, { name, baseUrl, keyName: needsKey ? `${made.toUpperCase().replace("-", "_")}_API_KEY` : null, key: needsKey ? before.key ?? "missing" : null });
    },
    providerRemove: async (id) => { list = list.filter((item) => item.id !== id); heard.forEach((cb) => cb()); },
    providerKeySet: async (id) => change(id, { key: "saved" }),
    providerKeyRemove: async (id) => change(id, { key: "missing" }),
    providerModels: async () => [{ id: "demo-model" }, { id: "demo-model-mini" }],
    providerLoginList: async () => (["claude_code", "codex"] as const).map((tool) => ({ tool, store: "person" as const, kind: tool === "codex" ? "device_code" as const : "paste_code" as const, state: signedIn.has(tool) ? "signed_in" as const : "signed_out" as const })),
    providerLoginStart: async (tool, store) => login = { id: `demo-login-${next++}`, tool, store, kind: tool === "codex" ? "device_code" : "paste_code", stage: "waiting", url: "https://example.com/sign-in", code: tool === "codex" ? "DEMO-CODE" : null },
    providerLoginStatus: async (id) => during(id),
    providerLoginSubmit: async (id) => { login = { ...during(id), stage: "done", url: null }; signedIn.add(login.tool); return login; },
    providerLoginCancel: async () => { login = null; },
    onProvidersChanged: async (cb) => { heard.add(cb); return () => { heard.delete(cb); }; },
  };
}

/** A picture kept in the Library: `room` is the thread it was made in, `by` the bot. */
/** `bytes` is the file's size, when the host could read it. */
export type LibraryItem = { file: string; name?: string; kind: "image" | string; source: string; room: string; by?: string; created: number; path: string; bytes?: number };

export interface Backend extends ArtifactUpdateStore {
  /** Features in this host's latest handshake. Missing means support is unknown. */
  supports?(capability: string): boolean;
  /** Only the local desktop bridge may expose gateway administration. */
  gatewayAdmin?: boolean;
  host?: { id: string; name: string; connection: import("./hostConnections").HostConnectionStore };
  machines?: import("./hostBackends").HostBackends;
  /** True when running in a browser with no desktop shell behind it. */
  demo: boolean;
  listToolServers(room: string, agent: string): Promise<ToolServer[]>;
  toolInventory?(room: string, agent: string): Promise<ToolInventorySnapshot>;
  refreshToolServers?(room: string, agent: string): Promise<ToolInventorySnapshot>;
  detectAgents(): Promise<AgentInfo[]>;
  pickFolder(): Promise<string | null>;
  /** Ask for one folder or file, for a setting. */
  pickPath(kind: "directory" | "file", title: string): Promise<string | null>;
  /** Folders passed on the command line when the app was started. */
  startupFolders(): Promise<string[]>;
  sessionLoad(): Promise<AppSession | null>;
  sessionSave(session: AppSession): Promise<void>;
  /** The saved session changed, by this app or another client such as the phone. */
  onAssistantTasksChanged?(cb: (payload: unknown) => void): Promise<Unlisten>;
  onSessionChanged?(cb: (session: AppSession) => void): Promise<Unlisten>;
  onThreadCatalogChanged?(cb: () => void): Promise<Unlisten>;
  onAssistantNavigate?(cb: (event: import('./generated/protocol').HostEvents['ui-navigate']) => void): Promise<Unlisten>;
  onAssistantChanged?(cb: (event: import('./generated/protocol').HostEvents['personal-changed']) => void): Promise<Unlisten>;
  onAssistantStream?(cb: (event: import('./generated/protocol').HostEvents['personal-stream']) => void): Promise<Unlisten>;
  /** settings.json, beside the session file; settings.ts reads it. */
  settingsLoad(): Promise<unknown>;
  settingsSave(settings: unknown): Promise<void>;
  onSettingsChanged?(cb: (settings: unknown) => void): Promise<Unlisten>;
  /** A thread's artifacts file, beside the thread; artifacts.ts reads it. Null when there is none. */
  artifactsLoad(room: string): Promise<unknown>;
  artifactsSave(room: string, artifacts: unknown): Promise<void>;
  /** Settings chosen on the cards in a thread's replies (rooms/<hex id>.answers.json); answerStore.ts reads them. Null when there are none. */
  answersLoad(room: string): Promise<unknown>;
  /** Saved work steps. With no `seq`: the thread's steps index (null when none). With a reply's `seq`: that reply's steps (null when none). Read the result with workSteps.ts; an older daemon rejects. */
  roomSteps(room: string, seq: number | null): Promise<unknown>;
  /** Save one card's settings. `revision` is the saved revision they were changed from, 0 for none; see AnswerSaveResult. */
  answerSave(room: string, key: string, fingerprint: string, inputs: InputValues, revision: number): Promise<AnswerSaveResult>;
  /** Ask where to save an artifact and write it there. Null when you cancel. */
  artifactSave(name: string, contents: string): Promise<string | null>;
  /** Write an artifact to the exports folder and open it in its default app. It runs outside the sandbox there. */
  artifactOpenExternal(name: string, contents: string): Promise<void>;
  /** The folder saved data lives in. */
  dataFolder(): Promise<string>;
  /** Whether each environment variable is set, as the app sees it. Never its value. */
  envPresent(names: string[]): Promise<boolean[]>;
  /** Where each API key would come from on this machine: saved by Deck, the environment, or nowhere. Never the key. */
  apiKeyStatus(names: string[]): Promise<KeyState[]>;
  /** Save an API key on this machine, in the Keychain on a Mac. */
  apiKeySave(name: string, key: string): Promise<void>;
  /** Forget a key Deck saved. One in the environment stays. */
  apiKeyRemove(name: string): Promise<void>;
  /** The API providers on this machine, those its older agents already use included. */
  providerList?(): Promise<ProviderConnection[]>;
  /** Add a provider, or change the one called `id`. Its agents follow; a new host asks for the key again. */
  providerSave?(provider: { id?: string; name: string; baseUrl: string; needsKey: boolean }): Promise<ProviderConnection>;
  /** Refused while a saved agent uses it, and while a thread does unless `anyway`. */
  providerRemove?(id: string, anyway?: boolean): Promise<void>;
  /** File a provider's key on this machine. It goes only to that provider's address, `baseUrl` as the person was shown it. */
  providerKeySet?(id: string, baseUrl: string, key: string): Promise<ProviderConnection>;
  providerKeyRemove?(id: string): Promise<ProviderConnection>;
  /** The models a provider offers, which also shows that its key works. */
  providerModels?(id: string): Promise<ApiModel[]>;
  /** The coding tools on the machine, with whether each is signed in to a subscription. */
  providerLoginList?(): Promise<ProviderLogin[]>;
  /** Start signing a tool in. Answers with the page to open. */
  providerLoginStart?(tool: AgentTool, store: ProviderLogin["store"]): Promise<ProviderLoginProgress>;
  providerLoginStatus?(id: string): Promise<ProviderLoginProgress>;
  /** Hand over the code the page showed. */
  providerLoginSubmit?(id: string, code: string): Promise<ProviderLoginProgress>;
  providerLoginCancel?(id: string): Promise<void>;
  onProvidersChanged?(cb: () => void): Promise<Unlisten>;
  /** Look at a web address before the Preview pane loads it: does anything answer, and may it be framed. */
  previewProbe(address: string): Promise<PreviewProbe>;

  ptySpawn(o: { id: string; agent?: string; cwd?: string; name?: string; cols: number; rows: number }): Promise<void>;
  ptyList(query?: string): Promise<PtySummary[]>;
  ptyRename(id: string, name: string): Promise<void>;
  ptyAttach(id: string): Promise<PtySnapshot>;
  ptyWrite(id: string, data: string): Promise<void>;
  ptyResize(id: string, cols: number, rows: number): Promise<void>;
  ptyKill(id: string): Promise<void>;
  onPtyData(cb: (id: string, data: string, cursor: number) => void): Promise<Unlisten>;
  onPtyExit(cb: (id: string, code: number | null) => void): Promise<Unlisten>;
  onPtyRenamed(cb: (id: string, name: string) => void): Promise<Unlisten>;

  /** Code-block runs without a terminal. Only where `supports("code_run_v1")`. */
  codeRunStart?(o: { id: string; command: string; cwd?: string }): Promise<void>;
  /** False when the run had already ended. */
  codeRunStop?(id: string): Promise<boolean>;
  onCodeRunOutput?(cb: (id: string, data: string) => void): Promise<Unlisten>;
  onCodeRunExit?(cb: (id: string, code: number | null) => void): Promise<Unlisten>;

  /** `cwd` is the workspace folder; command-line participants run there. */
  roomCreate(id: string, participants: ParticipantConfig[], options: RoomOptions, cwd: string): Promise<RoomSnapshot>;
  roomState?(id: string): Promise<import("./types").RoomState>;
  /** Models offered by an OpenAI-compatible server. */
  apiModels(baseUrl: string, apiKeyEnv: string | null): Promise<ApiModel[]>;
  /** Remaining US dollars on the provider account. Null when the provider has no balance check. */
  apiBalance(baseUrl: string, apiKeyEnv: string | null): Promise<number | null>;
  /** What one video from `model` costs with these choices, in US dollars, from the provider's own quote. Null when it gives none. */
  apiQuote(baseUrl: string, apiKeyEnv: string | null, model: string, media: import("./types").MediaSettings | null): Promise<number | null>;
  /** Public benchmark scores for `model` at each of `efforts`. Null when none are published; `local` = served from this Mac or its network. */
  modelMetrics(model: string, efforts: string[], current: string | null, local: boolean): Promise<import("./types").ModelMetrics | null>;
  /** Models offered to API bot `participant` in thread `room`, asked for with the bot's own saved address and key. */
  roomBotModels?(room: string, participant: string): Promise<ApiModel[]>;
  /** Models the server of saved API agent `participant` offers, read with its own saved address and key. */
  agentBotModels?(participant: string): Promise<ApiModel[]>;
  /** What is left on API bot `participant`'s account, in US dollars. Null when the provider has no balance check. */
  roomBotBalance?(room: string, participant: string): Promise<number | null>;
  /** Use one of `tool`'s usage resets (`credit`, or the next one) for the account a bot in `room` is signed in to.
   *  Every open chat then gets the plan as it stands after. Codex and Claude offer them. `key` names this attempt:
   *  send the same one to try again, so a reset that went through unseen isn't spent twice. */
  roomPlanReset?(room: string, tool: AgentTool, credit: string | null, key: string, account?: string | null): Promise<import("./resetCredits").ResetOutcome>;
  /** Host-scoped plan limits, reset credits, and prepaid API balances across saved profiles. */
  usageSnapshot?(): Promise<import("./types").UsageSnapshot>;
  /** Spend one of `tool`'s usage resets outside any thread, broadcasting updated plans to open rooms. */
  usagePlanReset?(tool: AgentTool, credit: string | null, key: string, account?: string | null): Promise<import("./types").UsageResetReply>;
  /** Whether this machine uses resets before they expire, and what came of it. */
  autoResetsGet?(): Promise<import("./types").AutoResetsState>;
  autoResetsSet?(enabled: boolean): Promise<import("./types").AutoResetsState>;
  /** Put away the first-use notice, results by id, or both. */
  autoResetsSeen?(notice: boolean, results: string[]): Promise<import("./types").AutoResetsState>;
  onAutoResetsChanged?(cb: () => void): Promise<Unlisten>;
  /** BYOK Plaid Trial Finance snapshot (no secrets). */
  financeSnapshot?(): Promise<import("./types").FinanceSnapshot>;
  financeKeysSave?(clientId: string, secret: string): Promise<import("./types").FinanceSnapshot>;
  financeKeysRemove?(): Promise<import("./types").FinanceSnapshot>;
  /** `inAppReturn`: Plaid finishes on Deck's fixed in-app address so an in-app sheet or window can close itself. */
  financeLinkBegin?(hostBrowser?: boolean, options?: { inAppReturn?: boolean }): Promise<import("./types").FinanceLinkSession>;
  financeLinkComplete?(linkToken: string): Promise<import("./types").FinanceLinkCompleteReply>;
  financeLinkExchange?(publicToken: string, institutionId: string | null, institutionName: string | null): Promise<import("./types").FinanceSnapshot>;
  financeSync?(itemId?: string | null): Promise<import("./types").FinanceSnapshot>;
  financeItemUnlink?(itemId: string): Promise<import("./types").FinanceSnapshot>;
  onFinanceChanged?(cb: () => void): Promise<Unlisten>;
  /** The person's skills or the skills preference changed on this machine. */
  onSkillsChanged?(cb: () => void): Promise<Unlisten>;
  /** Models a coding agent lists for the account it is signed in to. Empty if it keeps no list. */
  agentModels(tool: AgentTool): Promise<ModelChoice[]>;
  /** Have `writer` write a name and persona for a new agent from `idea`. `taken` are names already in use. Nothing is saved. */
  personaDraft(writer: ParticipantConfig, idea: string, taken: string[]): Promise<PersonaDraftResult>;
  /** Open a file, folder or web address in its default app. Relative paths are
   *  taken from `cwd`. With `reveal`, show the file in its folder instead. */
  openTarget(target: string, cwd: string | null, reveal: boolean): Promise<void>;
  /** A text file in the workspace, for the artifacts pane. Null when missing, too large or not text. */
  workspaceRead(target: string, cwd: string | null): Promise<string | null>;
  /** Whether each path names a file or folder that exists. */
  pathsExist(targets: string[], cwd: string | null): Promise<boolean[]>;
  /** What is in a folder on the host, for picking one there. Null is the home folder. */
  listFolder(path: string | null): Promise<FolderListing>;
  /** Create a new folder inside `parent` (null is the home folder) and return its listing. */
  createFolder(parent: string | null, name: string): Promise<FolderListing>;
  designRead(path: string, cwd: string): Promise<string | null>;
  designSave(path: string, cwd: string, expected: string | null, source: string): Promise<string>;
  fileRead(root: string, path: string): Promise<FilePreview>;
  fileFind(root: string, query: string): Promise<string[]>;
  fileSearch(root: string, query: string, caseSensitive: boolean, folder: string | null): Promise<FileSearchResult>;
  fileCreate(root: string, parent: string, name: string, folder: boolean): Promise<string>;
  fileWrite(root: string, path: string, text: string, expected: string | null): Promise<string>;
  fileRename(root: string, path: string, name: string): Promise<string>;
  fileDuplicate(root: string, path: string): Promise<string>;
  fileTrash(root: string, path: string): Promise<void>;
  botCopiesSetCheck(root: string, cmd: string | null): Promise<void>;
  worktreeManaged(): Promise<{ project: string; path: string; branch: string; managed: boolean }[]>;
  worktreeList(path: string): Promise<WorktreeList>;
  worktreeAdd(path: string, request: WorktreeAdd): Promise<import("./types").Worktree>;
  worktreeRemove(path: string, worktree: string, force: boolean): Promise<void>;
  worktreeForget(path: string, worktree: string, force: boolean): Promise<void>;
  worktreePrune(path: string): Promise<void>;
  roomPost(id: string, text: string, interactiveAnswers?: boolean, skills?: string[]): Promise<void>;
  roomTargets(id: string, text: string): Promise<string[]>;
  /** Read this thread's bots' plans again; the answer arrives as `plan_usage` events. */
  roomRefreshPlans(id: string): Promise<void>;
  /** Stop a working bot and run it again under the access just saved. */
  roomApplyAccess(id: string, participant: string): Promise<void>;
  roomPostTo(id: string, text: string, targets: string[], interactiveAnswers?: boolean, voice?: { client_turn_id: string; max_bot_hops: 0 }, keepDefault?: boolean, respectParticipantHolds?: boolean, skills?: string[], reopenAfterAttempts?: number): Promise<void>;
  /** Run participants on the transcript as it is, one after another, without
   *  posting anything. `hops` caps the rounds of bots answering bots that may
   *  follow: null keeps the room's limit (which itself may be unlimited),
   *  0 buys exactly one reply each. */
  roomTurn(id: string, participants: string[], hops: number | null, interactiveAnswers?: boolean): Promise<void>;
  /** `steerAttempt` is for Steer in a job's own thread: how many attempts the job has. Every worker
   * stops for the next message and the job isn't cancelled. */
  roomStop(id: string, participant?: string, steerAttempt?: number): Promise<void>;
  voiceCapabilities?(): Promise<{voice_turn_correlation_v1:boolean}>;
  postCapabilities?(): Promise<{keep_default_v1:boolean; participant_holds_v1?: boolean}>;
  roomHoldPause?(id: string, participant: string): Promise<{pauseId: string}>;
  roomHoldPost?(id: string, participant: string, messageId: string, text: string, interactiveAnswers?: boolean, keepDefault?: boolean, skills?: string[]): Promise<WorkPostReceipt>;
  roomHoldResume?(id: string, participant: string, pauseId: string): Promise<WorkResumeReceipt>;
  roomHoldEdit?(id: string, participant: string, pauseId: string, messageId: string, text: string): Promise<{messageId: string}>;
  roomHoldRemove?(id: string, participant: string, pauseId: string, messageId: string): Promise<{messageId: string}>;
  roomStopRequest?(id:string,participant:string,requestId:string):Promise<string>;
  /** Answer an action a bot proposed, named by the `request` from its event.
   *  `always` saves a rule with the thread, so the same thing isn't asked again
   *  until it is removed in thread details. */
  roomDecide(id: string, request: string, approve: boolean, always?: boolean, skip?: string[]): Promise<void>;
  /** Answer a bot's question, named by the `request` from its event: one list of picks (or one typed answer) per question. `null` skips. */
  roomAnswer(id: string, request: string, answers: string[][] | null): Promise<void>;
  /** Turn the thread's Plan switch on or off. Every client hears `plan_changed`. */
  roomSetPlan(id: string, on: boolean): Promise<void>;
  roomSetOptions(id: string, options: RoomOptions): Promise<void>;
  /** Stop always allowing something, so its card shows again. */
  roomForgetAllowed(id: string, rule: AllowedRule): Promise<void>;
  roomAddParticipant(id: string, participant: ParticipantConfig): Promise<void>;
  /** Save settings; with base, merge only edited fields. New helpers return the saved config and broadcast it. */
  roomUpdateParticipant(id: string, participant: ParticipantConfig, base?: ParticipantConfig, folder?: string): Promise<ParticipantConfig | null | void>;
  roomRemoveParticipant(id: string, participant: string): Promise<void>;
  /** Empty the transcript, which is all the models see, and keep the participants. */
  roomClear(id: string): Promise<void>;
  /** Delete every message from `upto` on; only while no bot is working. */
  roomRewind(id: string, upto: number): Promise<void>;
  onRoomRunnerChanged?(cb: (room: string, snapshot: import("./runner/types.ts").RunnerSnapshot | null) => void): Promise<Unlisten>;
  roomRunnerState?(id: string): Promise<import("./runner/types.ts").RunnerSnapshot | null>;
  /** Every room's runner, by room id, for the sidebar's Scheduled list. Hosts that
   *  predate the command answer with an empty map instead of failing. */
  roomRunnersList?(): Promise<Record<string, import("./runner/types.ts").RunnerSnapshot>>;
  onRoomBackgroundCommandsChanged?(cb: (room: string, commands: import("./types").BackgroundCommand[], hostNow: number) => void): Promise<Unlisten>;
  /** Every room's active `task run` background commands, keyed by room id. Older
   *  hosts answer with an empty map instead of failing. */
  roomBackgroundCommandsList?(): Promise<{ commands: Record<string, import("./types").BackgroundCommand[]>; hostNow: number }>;
  /** Pending approvals by room id, IDs only. Rejects when it can't be read;
   *  ask only a host that advertises `room_approvals_v1`. */
  roomApprovalsList?(): Promise<{ rooms: Record<string, { recovery_seq: number; approvals: { id: string; request: string }[] }> }>;
  roomRunnerStart?(id: string, runnerId: string, revision: number, requestId: string, payload: import("./runner/types.ts").RunnerStart): Promise<any>;
  roomRunnerAction?(roomId: string, runnerId: string, revision: number, requestId: string, action: any): Promise<any>;
  /** What going back to message `at` would put back. `bot` is set for a Retry on that bot's reply. */
  roomRevertPlan(id: string, at: number, bot: string | null): Promise<RevertPlan>;
  /** Put `files` back as they were at message `at`; with `chat`, delete from `at` on. Resolves with files it couldn't put back. */
  roomRevert(id: string, at: number, bot: string | null, chat: boolean, files: string[]): Promise<string[]>;
  /** Pin a fact for every model in the chat. Resolves with all pins. */
  roomDiff(id: string): Promise<ThreadDiff>;
  exportThread(fileName: string, contents: string): Promise<string | null>;
  /** A PDF of the chat. Throws when this backend cannot make one. Null means the person cancelled. */
  exportPdf(fileName: string, html: string): Promise<string | null>;
  /** Save a pasted or picked file for this thread. Resolves with its path. */
  saveAttachment(room: string, name: string, bytes: Uint8Array): Promise<string>;
  /** Copy a file dropped on the window into this thread's attachments. */
  copyAttachment(room: string, path: string): Promise<string>;
  /** Make a picture with "chatgpt", "grok" or "venice" (optionally ":model")
   *  and save it with the thread's attachments. Returns its path. */
  generateImage(room: string, provider: string, prompt: string): Promise<string>;
  /** Keep a picture a model made in the Library; the same source always gives the same copy. `by` is the bot's name. */
  importReplyImage(room: string, path: string, by?: string): Promise<string>;
  /** Every picture in the Library, newest first. */
  libraryList(): Promise<LibraryItem[]>;
  /** Delete a picture from the Library; the tool's own copy is left alone. */
  libraryRemove(file: string): Promise<void>;
  /** Change an item's display name without changing its file, path, or source. */
  libraryRename(file: string, name: string): Promise<void>;
  /** A saved attachment's bytes, for showing pictures, videos and songs in the chat. */
  readAttachment(path: string, options?: AttachmentReadOptions): Promise<ArrayBuffer>;
  /** Files dropped on the window, with where they landed in CSS pixels. */
  onFileDrop(cb: (paths: string[], x: number, y: number) => void): Promise<Unlisten>;
  /** Snapshot a real recent Finder drop on this Mac, regardless of the thread's host. */
  snapshotDrop?(path: string): Promise<DropSnapshot>;
  roomPin(id: string, fact: string): Promise<string[]>;
  roomUnpin(id: string, index: number): Promise<string[]>;
  roomFork(source: string, target: string, upto: number | null): Promise<void>;
  /** Make room `id` from a thread's snapshot on this machine: a fork from another machine,
   *  or a thread moved before it started. Usage, Always allow and edits stay behind. */
  roomImport(id: string, snapshot: RoomSnapshot, cwd: string, replace?: boolean): Promise<void>;
  /** Have a participant summarize the chat and show the models that summary
   *  in place of the messages so far. The transcript is kept. */
  roomCompact(id: string): Promise<void>;
  /** Hide older messages from model context while preserving the transcript. */
  roomCurate(id: string): Promise<CurateReply>;
  /** Restore all eligible hidden messages; report those sealed by /compact. */
  roomCurateUndo(id: string): Promise<CurationUndo>;
  roomClose(id: string): Promise<void>;
  roomDelete(id: string, confirmationToken?: string): Promise<void>;
  onRoomEvent(cb: (room: string, event: RoomEvent) => void): Promise<Unlisten>;
  /** Show on the app's icon how many panes need you or failed (Ready is left out). With `nudge`,
   *  also draw the eye to the icon once, for when the app is in the background. */
  flagAttention(count: number, nudge: boolean): Promise<void>;
  /** Ask for Critical attention (on macOS the dock bounces until the window is focused), for an approval left waiting. */
  requestCriticalAttention(): Promise<void>;
  /** The window's close button, ⌘W, ⌘Q or Quit in the app menu was used.
   *  Answer with `quitHeard` at once, then `quitApp` to go ahead. */
  onQuitRequested(cb: (request: number) => void): Promise<Unlisten>;
  /** Tell the desktop shell the window got quit request `request`, so it waits for the person. */
  quitHeard(request: number): Promise<void>;
  /** Quit now, ending every terminal. Nothing asks again. Refused while
   *  another window has unsaved file edits; this window asks about its own. */
  quitApp(): Promise<void>;
  /** False when agents and terminals go on after quitting: on another
   *  machine, or a daemon this app didn't start. */
  quitStopsWork: boolean;
  /** Send any host command as it is, for mods. */
  call<T>(...request: HostCommandArgs): Promise<T>;
  /** The Electron app's menu items that the window carries out, such as "settings". */
  onMenu?(cb: (action: string) => void): Promise<Unlisten>;
  /** The machines this window can run on; the Electron app only. */
  hosts?: HostsApi;
  /** Settings → Machines → Phones' on/off for this Mac's daemon; the Electron app only. */
  remoteAccess?: RemoteAccessApi;
  browser?: BrowserApi;
  /** The shared simulated iPhone on this Mac. */
  phone?: PhoneApi;
}

/** This Mac, or a saved host reached over SSH. */
export interface HostEntry {
  id: string;
  name: string;
  remote: boolean;
  /** The SSH destination, for a saved host. */
  ssh?: string;
  sshOs?: SshHostOs;
  port?: number;
  /** The daemon's command there. */
  command?: string;
  daemonHostId?: string;
  transport?: "paired";
  hostEndpointId?: string;
  addrs?: string[];
  tier?: "read_only" | "chat" | "full";
  /** A window is open on it. */
  open?: boolean;
}

/** What a docked page is doing (desktop/browser.mjs). */
export interface BrowserState {
  url: string;
  title: string;
  loading: boolean;
  canGoBack: boolean;
  canGoForward: boolean;
  /** Set when the page failed to load. */
  error?: { code: number; description: string; url: string };
}

/** Window pixels. */
export interface ViewBounds { x: number; y: number; width: number; height: number }

/** The real browser docked in Preview panes; the Electron app only. */
export interface BrowserApi {
  /** Show the pane's page at `bounds`, loading `url` the first time or when it changed. */
  show(pane: string, bounds: ViewBounds, url: string): Promise<void>;
  bounds(pane: string, bounds: ViewBounds): void;
  /** Take the page out of the window, keeping it. With `snapshot`, resolves with a picture of it. */
  hide(pane: string, snapshot: boolean): Promise<string | null>;
  navigate(pane: string, url: string): Promise<void>;
  reload(pane: string): Promise<void>;
  back(pane: string): Promise<void>;
  forward(pane: string): Promise<void>;
  close(pane: string): Promise<void>;
  onState(cb: (pane: string, state: BrowserState) => void): () => void;
  /** The window's zoom, to turn CSS pixels into window pixels. */
  zoom(): number;
}

/** The one simulated iPhone that the person and the bots share. */
export interface PhoneApi {
  status(): Promise<PhoneStatus>;
  start(): Promise<PhoneStatus>;
  stop(): Promise<PhoneStatus>;
  /** The latest status, and the latest picture when its `seq` differs from `since`. */
  view(since: number): Promise<PhoneView>;
  input(input: PhoneInput, geometry?: import("./types").PhoneGeometry): Promise<PhoneStatus>;
  devices(): Promise<import("./types").PhoneDevice[]>;
  control(control: import("./types").PhoneControl): Promise<import("./types").PhoneControlReply>;
  giveBack(): Promise<PhoneStatus>;
  /** A chat message was queued while the person may hold the phone. */
  chatQueued(room: string): Promise<void>;
}

/** Whether phones can connect, as the daemon reports it. `owned` is always true now; nothing restarts. */
export interface RemoteAccessState { on: boolean; owned: boolean }
export interface RemoteAccessApi {
  get(): Promise<RemoteAccessState>;
  /** Turn phone connections on or off in the running daemon, which saves the choice. Nothing restarts. */
  set(on: boolean): Promise<RemoteAccessState>;
}

export type SshHostOs = "Linux" | "Darwin" | "Windows";
export interface HostConnectionFields { name: string; ssh: string; command?: string; port?: number }
export type HostConnectionProbe = Omit<HostConnectionFields, "name"> & { sshOs?: SshHostOs };
export type ConnectionSetupTrust = { kind: "trust"; ticket: string; fingerprint: string; algorithm: string };
export type ConnectionSetupReady = { kind: "ready" | "install"; ticket: string; name: string; os: SshHostOs };
export type ConnectionSetupReview =
  | ConnectionSetupTrust
  | ConnectionSetupReady;
export interface ConnectionSetupApi {
  check(fields: HostConnectionFields): Promise<ConnectionSetupReview>;
  trust(ticket: string): Promise<ConnectionSetupReady>;
  finish(ticket: string): Promise<HostEntry[]>;
  cancel(): Promise<void>;
  pairStart(link: string, options?: { allowCustomRelay?: boolean }): Promise<void>;
  pairStatus(): Promise<HostPairingState>;
  pairCancel(): Promise<void>;
}
export type HostPairingState =
  | { kind: "idle" | "dialing" | "verifying" }
  | { kind: "code"; code: string; hostName: string }
  | { kind: "failed"; message: string }
  | { kind: "done"; hosts: HostEntry[] };
export interface HostsApi {
  current(): Promise<HostEntry & { owned: boolean }>;
  list(): Promise<HostEntry[]>;
  /** Save a host; rejects with words when it can't be used. */
  add(host: HostConnectionFields): Promise<HostEntry[]>;
  setup?: ConnectionSetupApi;
  remove(id: string): Promise<HostEntry[]>;
  references?(hostIds: string[]): Promise<void>;
  /** Which daemon answers at these SSH settings. Only says hello; saves nothing. */
  check?(fields: HostConnectionProbe): Promise<{ daemonHostId: string; version: string | null }>;
  /** Save a server's name, address or command. A new address must reach the same machine. */
  update?(id: string, fields: HostConnectionFields): Promise<HostUpdateResult>;
}

/** What Edit connection's Save did. `different` offers Add as a new server. */
export type HostUpdateResult =
  | { ok: true; hosts: HostEntry[] }
  | { ok: false; reason: "unreachable" | "different" | "known" | "changed" | "invalid"; words: string };

/** A stand-in for the desktop shell. Terminals echo what you type and chat
 *  participants answer with a canned line. Nothing here talks to a model. */
function demoBackend(): Backend {
  const dataListeners = new Set<(id: string, data: string, cursor: number) => void>();
  const exitListeners = new Set<(id: string, code: number | null) => void>();
  /** Preview terminals whose pretend program has ended or been killed. */
  const endedPtys = new Set<string>();
  const emitExit = (id: string, code: number | null) => {
    endedPtys.add(id);
    exitListeners.forEach((cb) => cb(id, code));
  };
  const roomListeners = new Set<(room: string, event: RoomEvent) => void>();
  const rooms = new Map<string, { participants: ParticipantConfig[]; options: RoomOptions; transcript: RoomSnapshot["transcript"]; compaction?: RoomSnapshot["compaction"]; curations?: Curation[]; pins?: string[]; allowed?: AllowedRule[]; usage?: Record<string, TokenTotals>; plan?: boolean; seq: number; stopped: boolean; last: string[] }>();
  const cancellations = new Map<string, () => void>();
  const demoCursors = new Map<string, number>();
  const emitData = (id: string, data: string) => {
    const cursor = (demoCursors.get(id) ?? 0) + 1;
    demoCursors.set(id, cursor);
    dataListeners.forEach((cb) => cb(id, data, cursor));
  };
  const saveRoom = (id: string) => {
    const room = rooms.get(id);
    if (room) localStorage.setItem(`apex-deck.demo.room.${id}`, JSON.stringify(room));
  };
  const emitRoom = (id: string, event: RoomEvent) => {
    if (event.type === "message_added") {
      rooms.get(id)?.transcript.push(event.message);
      saveRoom(id);
    }
    // Like the desktop app, each bot's token totals are saved with the thread.
    if (event.type === "usage") {
      const room = rooms.get(id);
      if (room) {
        const before = room.usage?.[event.id] ?? { input: 0, output: 0, turns: 0 };
        room.usage = { ...room.usage, [event.id]: { input: before.input + (event.input_tokens ?? 0), output: before.output + (event.output_tokens ?? 0), turns: before.turns + 1 } };
        saveRoom(id);
      }
    }
    roomListeners.forEach((cb) => cb(id, event));
  };
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const typedSoFar = new Map<string, string>();
  /** Proposals waiting for a yes or no, by request id. */
  const asks = new Map<string, (approve: boolean, always?: boolean) => void>();
  let askCount = 0;
  /** Codex's hook denies a call nobody answered after this long (HELPER_DEADLINE in codex_hook.rs). */
  const HOOK_DEADLINE_MS = 570_000;

  // Preview only: made-up meter readings so the identicon battery can be
  // seen. Claude Code agents start nearly out of context (18% left), Codex
  // agents with plenty; each reply fills a little more.
  const WINDOWS: Partial<Record<AgentTool, number>> = { claude_code: 200_000, codex: 272_000 };
  const contextUsed = new Map<string, number>();
  const PLAN_TOOLS = ["claude_code", "codex", "grok", "gemini", "muse"] as const;
  type PlanTool = (typeof PLAN_TOOLS)[number];
  const planUsed: Record<PlanTool, number> = { claude_code: 36, codex: 58, grok: 22, gemini: 41, muse: 12 };
  const isPlanTool = (tool: AgentTool): tool is PlanTool => (PLAN_TOOLS as readonly string[]).includes(tool);
  const hours = (n: number) => Math.floor(Date.now() / 1000 + n * 3600);
  // Two granted resets with fixed deadlines, so their countdowns run steadily.
  const demoCredits: Partial<Record<AgentTool, ResetCredits>> = {
    codex: {
      available: 2,
      credits: [
        { id: "demo-reset-1", title: "Full reset", description: "Granted by the browser demo.", granted_at: hours(-300), expires_at: hours(26.5) },
        { id: "demo-reset-2", title: "Full reset", description: "Granted by the browser demo.", granted_at: hours(-120), expires_at: hours(158.25) },
      ],
    },
    claude_code: { available: 1, credits: [{ id: "demo_grant", title: "Full reset", granted_at: 0, expires_at: hours(71) }] },
  };
  let demoAutoResets: import("./types").AutoResetsState = { enabled: true, leadSeconds: 300, notice: false, done: [], results: [] };
  const creditsOf = (tool: AgentTool) => { const c = demoCredits[tool]; return c ? { ...c, credits: [...c.credits] } : undefined; };
  const reportContext = (room: string, p: ParticipantConfig, grow: number) => {
    if (p.backend.kind !== "agent") return;
    const window = WINDOWS[p.backend.tool];
    if (!window) return;
    const key = `${room}:${p.id}`;
    const used = Math.min(window, (contextUsed.get(key) ?? (p.backend.tool === "claude_code" ? 164_000 : 98_000)) + grow);
    contextUsed.set(key, used);
    emitRoom(room, { type: "context_usage", id: p.id, used_tokens: used, window_tokens: window });
  };
  const reportPlan = (room: string, tool: AgentTool) => {
    if (tool === "claude_code") {
      emitRoom(room, { type: "plan_usage", provider: tool, partial: false, reset_credits: creditsOf(tool), windows: [
        { name: "five_hour", used_percent: planUsed.claude_code, window_minutes: 300, resets_at: hours(2) },
        { name: "seven_day", used_percent: 19, window_minutes: 10_080, resets_at: hours(80) },
      ] });
    } else if (tool === "codex") {
      emitRoom(room, { type: "plan_usage", provider: tool, partial: false, reset_credits: creditsOf(tool), windows: [
        { name: "primary", used_percent: planUsed.codex, window_minutes: 10_080, resets_at: hours(100) },
      ] });
    } else if (tool === "grok") {
      emitRoom(room, { type: "plan_usage", provider: tool, partial: false, windows: [
        { name: "weekly", used_percent: planUsed.grok, window_minutes: 10_080, resets_at: hours(70) },
      ] });
    } else if (tool === "gemini") {
      emitRoom(room, { type: "plan_usage", provider: tool, partial: false, windows: [
        { name: "daily", used_percent: planUsed.gemini, window_minutes: 1440, resets_at: hours(14) },
      ] });
    } else if (tool === "muse") {
      emitRoom(room, { type: "plan_usage", provider: tool, partial: false, windows: [
        { name: "five_hour", used_percent: planUsed.muse, window_minutes: 300, resets_at: hours(3) },
        { name: "weekly", used_percent: 4, window_minutes: 10_080, resets_at: hours(90) },
      ] });
    }
  };
  /** What a room shows when it opens: every agent's context, and the plan of
   *  each coding agent. Grok and Gemini context windows are still not reported. */
  const reportMeters = (room: string, participants: ParticipantConfig[]) => {
    for (const p of participants) reportContext(room, p, 0);
    for (const tool of PLAN_TOOLS) {
      if (participants.some((p) => p.backend.kind === "agent" && p.backend.tool === tool)) reportPlan(room, tool);
    }
  };

  const editors = new Map<string, string>();
  const askOwners = new Map<string, string>();
  /** Preview only: bots that already failed on purpose for a message, so Try again succeeds. */
  const failedOnce = new Set<string>();
  /** End a room's running preview turns and turn down their open cards, as the
   *  native room_stop (one participant) and room_close (everyone) do. */
  const stopPreview = (id: string, participant?: string) => {
    for (const [key, cancel] of cancellations) if (key === `${id}:${participant}` || (!participant && key.startsWith(`${id}:`))) cancel();
    for (const [request, owner] of askOwners) if (owner === `${id}:${participant}` || (!participant && owner.startsWith(`${id}:`))) asks.get(request)?.(false);
  };
  const targetsFor = (id: string, text: string): string[] => {
    const room = rooms.get(id);
    if (!room) throw new Error(`no group chat with id ${id}`);
    // By the daemon's rule: a bot's current name, and nothing else.
    const target = mentionTarget(text, room.participants);
    const named = target === "everyone" ? [] : target;
    const all = room.participants.map(p => p.id);
    return target === "everyone" || (!named.length && room.options.policy !== "mention") ? all : named.length ? named : room.last.length ? room.last : all.slice(0,1);
  };
  /** One participant's turn. Resolves with the bots its reply addressed, so
   *  runChain can follow them the way the native room does. */
  const runPreview = async (id: string, participant: string): Promise<string[]> => {
      const key = `${id}:${participant}`;
      let active = true;
      let stopped = false;
      let addressed: string[] = [];
      const partials = new Map<string, string>();
      const emit = (event: RoomEvent) => {
        if (!active) return;
        if (event.type === "delta") partials.set(event.id, (partials.get(event.id) ?? "") + event.text);
        if (event.type === "message_added" && event.message.speaker.kind === "bot") partials.delete(event.message.speaker.id);
        emitRoom(id, event);
      };
      const cancelled = new Promise<void>(resolve => cancellations.set(key, () => {
        const room = rooms.get(id);
        for (const [bot, text] of partials) if (text.trim() && room) emit({type: "message_added", message: {seq: room.seq++, speaker: {kind:"bot", id:bot}, text: text.trim() + "\n\n[Interrupted]", at: Date.now()}});
        stopped = true; active = false; resolve();
      }));
      try { await Promise.race([(async () => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      for (const target of [participant]) {
        const configured = room.participants.find((x) => x.id === target);
        if (!configured) continue;
        const ownsEditor = configured.access !== "read" && !editors.has(id);
        if (ownsEditor) { editors.set(id, target); emit({type: "editor_changed", id: target}); }
        const p = {...configured, access: ownsEditor ? configured.access : "read" as const};
        const lastHuman = [...room.transcript].reverse().find((m) => m.speaker.kind === "human");
        emit( { type: "turn_started", id: p.id });
        // Preview only: "fail" in your message makes each addressed bot fail
        // once, so Try again can be seen.
        const failKey = `${id}:${p.id}:${lastHuman?.seq}`;
        if (lastHuman && /\bfail\b/i.test(lastHuman.text) && !failedOnce.has(failKey)) {
          failedOnce.add(failKey);
          await sleep(400); if (!active) return [];
          emit({ type: "failed", id: p.id, error: "Preview: this agent failed on purpose. Try again runs it once more." });
          continue;
        }
        if (p.backend.kind === "agent") {
          await sleep(600); if (!active) return;
          for (const word of "I'll look at the project first.".split(" ")) {
            await sleep(25); if (!active) return;
            emit( { type: "delta", id: p.id, text: word + " " });
          }
          for (const step of ["Reading README.md", "Running: ls src", "Reading src/App.tsx"]) {
            emit( { type: "activity", id: p.id, text: step });
            await sleep(600); if (!active) return;
          }
          // Preview only: a message with "stall" in it leaves the bot silent
          // for six minutes, so the quiet warning can be seen.
          const said = [...room.transcript].reverse().find((m) => m.speaker.kind === "human")?.text ?? "";
          if (/\bstall\b/i.test(said)) {
            emit( { type: "activity", id: p.id, text: "Running: sleep 360" });
            await sleep(6 * 60_000); if (!active) return;
          }
          emit( { type: "delta", id: p.id, text: "\n\n" });
          // Preview only: a bot set to ask first proposes an edit, then a
          // command and an MCP tool call together (as a model calling two
          // tools at once does), then a tool's own permission question, so
          // the approval cards, the attention list and the changes list can
          // be seen. Like Codex's hook, the tool call is denied by itself if
          // nobody answers within 570 seconds.
          if (p.access === "ask") {
            const ask = async ({ action: proposed, change }: { action: ProposedAction; change?: FileChange }) => {
              const action = proposed.kind === "tool" ? { ...proposed, expires_at: Date.now() + HOOK_DEADLINE_MS } : proposed;
              const room = rooms.get(id);
              const rule = ruleFor(p.id, action);
              if (room?.allowed?.some(r => sameRule(r, rule))) {
                emit( { type: "activity", id: p.id, text: `Always allowed: ${action.title}` });
                if (change) emit( { type: "changed", id: p.id, change });
                return;
              }
              const request = `ask-${++askCount}`;
              emit( { type: "activity", id: p.id, text: `Waiting for approval: ${action.title}` });
              emit( { type: "approval_requested", id: p.id, request, action });
              askOwners.set(request, key);
              const expiry = action.expires_at ? setTimeout(() => asks.get(request)?.(false), action.expires_at - Date.now()) : undefined;
              const [approved, always] = await new Promise<[boolean, boolean]>((answer) => asks.set(request, (yes, forever = false) => answer([yes, forever])));
              clearTimeout(expiry);
              asks.delete(request); askOwners.delete(request);
              emit( { type: "approval_resolved", id: p.id, request, approved });
              if (approved && always && room) {
                room.allowed = [...(room.allowed ?? []), rule];
                saveRoom(id);
                emit( { type: "allowed_changed", allowed: room.allowed });
              }
              if (approved && change) emit( { type: "changed", id: p.id, change });
            };
            const steps: { action: ProposedAction; change?: FileChange }[][] = [
              [{
                action: { kind: "edit", title: "Edit README.md", detail: "-A desktop workspace for running coding agents.\n+A desktop workspace for running coding agents side by side.\n+It is open source.\n" },
                change: { path: "README.md", diff: "-A desktop workspace for running coding agents.\n+A desktop workspace for running coding agents side by side.\n+It is open source.\n", added: 2, removed: 1 },
              }],
              [
                { action: { kind: "command", title: "Run a command", detail: "npm test -- --run auth" } },
                { action: { kind: "tool", title: "x-mcp: post_tweet", detail: "{\n  \"text\": \"Apex Deck preview\"\n}", risky: true } },
              ],
              [{ action: { kind: "other", title: "node_repl asks permission", detail: "Allow Computer Use to use \"Apex Deck\"?\n\nApp: dev.apexdeck.app\nRequested by: node_repl" } }],
            ];
            for (const step of steps) {
              await Promise.all(step.map(ask));
              await sleep(300); if (!active) return;
            }
          }
        }
        let reply = [
          `## Preview reply from ${p.display_name}`,
          "This is **preview mode**: the desktop app sends your message to the *real* model. See [README.md](README.md) or `npm run desktop:dev`.",
          "1. Steps appear while an agent works\n2. Text is written live\n   - nested point with `code`\n3. The final reply replaces the draft",
          "| Tool | Live text |\n|---|---|\n| Claude Code | yes |\n| Codex | yes |",
          "```sh\ncd ~/Downloads/apex-deck\nnpm run desktop:dev\n```",
        ].join("\n\n");
        // Preview only: "relay" in your message makes each bot hand over to the
        // next one in the room ("relay all": to everyone else), so the round
        // limit and Let them answer can be seen.
        if (lastHuman && /\brelay\b/i.test(lastHuman.text) && room.participants.length > 1) {
          const others = room.participants.filter((x) => x.id !== p.id);
          const next = room.participants[(room.participants.findIndex((x) => x.id === p.id) + 1) % room.participants.length];
          const everyone = /\brelay all\b/i.test(lastHuman.text);
          reply += everyone ? "\n\n@all your turn." : `\n\n@${mentionFor(next)} your turn.`;
          addressed = everyone ? others.map((x) => x.id) : [next.id];
        }
        for (const piece of reply.match(/\S+\s*/g) ?? []) {
          await sleep(25); if (!active) return;
          emit( { type: "delta", id: p.id, text: piece });
        }
        if (p.backend.kind === "agent") {
          emit( { type: "usage", id: p.id, input_tokens: 1840, output_tokens: 26 });
          // Preview only: a message with "drain" in it leaves this bot at 5%
          // context, so the critical battery can be seen.
          const asked = room.transcript.filter((m) => m.speaker.kind === "human").at(-1)?.text ?? "";
          const size = WINDOWS[p.backend.tool];
          if (size && /\bdrain\b/i.test(asked)) contextUsed.set(`${id}:${p.id}`, Math.round(size * 0.95) - 2_400);
          reportContext(id, p, 2_400);
          if (isPlanTool(p.backend.tool)) {
            planUsed[p.backend.tool] = Math.min(100, planUsed[p.backend.tool] + 1);
            reportPlan(id, p.backend.tool);
          }
        }
        emit( { type: "message_added", message: { seq: room.seq++, speaker: { kind: "bot", id: p.id }, text: reply, at: Date.now() } });
      }
      })(), cancelled]); }
      finally {
        active = false; cancellations.delete(key);
        if (editors.get(id) === participant) { editors.delete(id); emitRoom(id, {type: "editor_changed", id: null}); }
        emitRoom(id, {type: "participant_idle", id: participant});
      }
      return stopped ? [] : addressed;
    };

  /** Rooms with chains of turns running; a room is idle when its last chain ends. */
  const chains = new Map<string, number>();
  /** Run `first`, then whoever the replies address, up to `limit` rounds of
   *  bots answering bots, like ConcurrentRoom::run. Null means unlimited:
   *  the chain ends when no reply addresses anyone new, or Stop is pressed. */
  const runChain = async (id: string, first: string[], sequential: boolean, limit: number | null) => {
    chains.set(id, (chains.get(id) ?? 0) + 1);
    try {
      let wave = first;
      let inTurn = sequential;
      for (let hops = 0; wave.length > 0; hops++) {
        const replies: string[][] = [];
        if (inTurn) for (const target of wave) replies.push(await runPreview(id, target));
        else replies.push(...await Promise.all(wave.map((target) => runPreview(id, target))));
        const next = [...new Set(replies.flat())].filter((target) => rooms.get(id)?.participants.some((p) => p.id === target));
        if (next.length === 0) break;
        if (limit !== null && hops >= limit) { emitRoom(id, { type: "hop_limit_reached", limit, next }); break; }
        wave = next;
        inTurn = true;
      }
    } finally {
      const left = (chains.get(id) ?? 1) - 1;
      if (left > 0) chains.set(id, left);
      else { chains.delete(id); emitRoom(id, { type: "idle" }); }
    }
  };

  const postPreview = async (id: string, text: string, targets: string[], keepDefault = false, skills?: string[]) => {
    const room = rooms.get(id);
    if (!room) throw new Error(`no group chat with id ${id}`);
    if (targets.some(target => !room.participants.some(p => p.id === target))) throw new Error("a message recipient is no longer in this room");
    if (!keepDefault) room.last = targets;
    emitRoom(id, {type: "message_added", message: {seq: room.seq++, speaker: {kind: "human"}, text, ...(skills?.length ? { skills } : {}), at: Date.now()}});
    await runChain(id, targets, room.options.policy === "round_robin", room.options.max_bot_hops);
  };

  return {
    demo: true,
    listToolServers: async () => ["x-mcp", "hyperliquid", "computer-use"].map(token => ({token, label: token, aliases: []})),
    toolInventory: async () => ({ servers: ["x-mcp", "hyperliquid", "computer-use"].map(token => ({token, label: token, aliases: []})), checked_at_ms: Date.now(), source: "live" }),
    refreshToolServers: async () => ({ servers: ["x-mcp", "hyperliquid", "computer-use"].map(token => ({token, label: token, aliases: []})), checked_at_ms: Date.now(), source: "live" }),
    detectAgents: async () => [
      { key: "claude", label: "Claude Code", program: "claude", found: true },
      { key: "codex", label: "Codex", program: "codex", found: true },
      { key: "gemini", label: "Antigravity / Gemini", program: "agy", found: false },
      { key: "grok", label: "Grok", program: "grok", found: false },
      { key: "muse", label: "Muse Code", program: "muse", found: false },
    ],
    pickFolder: async () => null,
    pickPath: async () => null,
    startupFolders: async () => [],
    sessionLoad: async () => JSON.parse(localStorage.getItem("apex-deck.demo.session.v1") ?? "null"),
    sessionSave: async (session) => { localStorage.setItem("apex-deck.demo.session.v1", JSON.stringify(session)); },
    settingsLoad: async () => JSON.parse(localStorage.getItem("apex-deck.demo.settings.v1") ?? "null"),
    settingsSave: async (settings) => { localStorage.setItem("apex-deck.demo.settings.v1", JSON.stringify(settings)); },
    artifactsLoad: async (room) => JSON.parse(localStorage.getItem(`apex-deck.demo.artifacts.${room}`) ?? "null"),
    artifactsSave: async (room, artifacts) => { localStorage.setItem(`apex-deck.demo.artifacts.${room}`, JSON.stringify(artifacts)); },
    artifactsLoadVersioned: async (room) => {
      const raw = localStorage.getItem(`apex-deck.demo.artifacts.${room}`);
      return { revision: raw === null ? "missing" : `file:${raw}`, file: JSON.parse(raw ?? "null") };
    },
    artifactsSaveVersioned: async (room, file, revision) => {
      const key = `apex-deck.demo.artifacts.${room}`;
      const current = localStorage.getItem(key);
      const currentRevision = current === null ? "missing" : `file:${current}`;
      if (revision !== currentRevision) return { status: "conflict", revision: currentRevision, file: JSON.parse(current ?? "null") };
      const raw = JSON.stringify(file);
      localStorage.setItem(key, raw);
      return { status: "saved", revision: `file:${raw}`, file };
    },
    answersLoad: async (room) => JSON.parse(localStorage.getItem(`apex-deck.demo.answers.${room}`) ?? "null"),
    roomSteps: async () => null,
    answerSave: async (room, key, fingerprint, inputs, revision) => {
      // As answer_save does: a stale revision changes nothing and gets the newer entry back.
      const name = `apex-deck.demo.answers.${room}`;
      const file: AnswersFile = JSON.parse(localStorage.getItem(name) ?? "null") ?? { version: 1, cards: {} };
      const current = file.cards[key];
      if (current && current.revision !== revision) return { conflict: current };
      const saved = { fingerprint, inputs, revision: (current?.revision ?? 0) + 1, at: Date.now() };
      file.cards[key] = saved;
      localStorage.setItem(name, JSON.stringify(file));
      return { saved };
    },
    artifactSave: async (name, contents) => {
      const url = URL.createObjectURL(new Blob([contents]));
      const link = document.createElement("a");
      link.href = url;
      link.download = name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      return name;
    },
    artifactOpenExternal: async (name, contents) => {
      const type = name.endsWith(".svg") ? "image/svg+xml" : name.endsWith(".md") ? "text/plain" : "text/html";
      window.open(URL.createObjectURL(new Blob([contents], { type })), "_blank", "noopener");
    },
    // A browser can't read another site's headers, so a few well-known sites
    // stand in for "refused", and anything that fails to fetch is unreachable.
    previewProbe: async (address) => {
      const host = new URL(address).hostname;
      if (/(^|\.)(github\.com|google\.com)$/.test(host)) return { kind: "refused" };
      try {
        await fetch(address, { mode: "no-cors", cache: "no-store" });
        return { kind: "ok" };
      } catch {
        return { kind: "unreachable", reason: "Nothing is answering there." };
      }
    },
    dataFolder: async () => "Browser storage (preview mode)",
    envPresent: async (names) => names.map(() => false),
    apiKeyStatus: async (names) => names.map((name) => demoKeys.has(name) ? "saved" : "missing"),
    apiKeySave: async (name) => { demoKeys.add(name); },
    apiKeyRemove: async (name) => { demoKeys.delete(name); },
    ...demoProviders(),

    ptySpawn: async ({ id, agent }) => {
      const what = agent ? `${agent} (browser demo)` : "shell (browser demo)";
      // Agents name what they are doing in the terminal's title, as Claude Code does.
      const title = agent ? "\x1b]0;\u2733 Reading the project\x07" : "";
      setTimeout(() => emitData(id, `${title}\x1b[2m${what}: keys are echoed, nothing runs. Try ask, work, long, title, serve, exit or fail.\x1b[0m\r\n$ `), 30);
    },
    ptyList: async () => [],
    ptyRename: async () => {},
    ptyAttach: async (id) => ({ id, output: "", cursor: 0, state: "exited", exitCode: null }),
    ptyWrite: async (id, data) => {
      if (endedPtys.has(id)) throw new Error(`no terminal with id ${id}`);
      emitData(id, data.replace(/\r/g, "\r\n$ ").replace(/\x7f/g, "\b \b"));
      // Preview only: typing "ask" then Enter shows an approval prompt, "work"
      // prints for a few seconds and "long" for 90 seconds, so the attention
      // states and working times can be seen.
      typedSoFar.set(id, ((typedSoFar.get(id) ?? "") + data).slice(-12));
      const line = typedSoFar.get(id) ?? "";
      if (line.endsWith("ask\r")) setTimeout(() => emitData(id, "\r\n Do you want to create hello.txt?\r\n \u276f 1. Yes\r\n   2. No\r\n"), 300);
      // "serve" prints a dev server's address, in colour as Vite does, so the Preview chip can be seen.
      if (line.endsWith("serve\r")) setTimeout(() => emitData(id, "\r\n  \x1b[32mVITE\x1b[39m ready in 120 ms\r\n\r\n  \u279c  Local:   \x1b[36mhttp://localhost:\x1b[1m5174\x1b[22m/\x1b[39m\r\n$ "), 300);
      if (line.endsWith("work\r")) {
        for (let i = 1; i <= 40; i++) setTimeout(() => emitData(id, `\r\ncompiling module ${i} of 40 ...`), 2000 + i * 100);
        setTimeout(() => emitData(id, "\r\nFinished.\r\n$ "), 6200);
      }
      if (line.endsWith("long\r")) {
        for (let i = 1; i <= 180; i++) setTimeout(() => emitData(id, `\r\nstep ${i} of 180 ...`), i * 500);
        setTimeout(() => emitData(id, "\r\nFinished.\r\n$ "), 181 * 500);
      }
      // "title" retitles the terminal 20 times a second, as a spinner does, so
      // the four-a-second limit can be seen; it settles on the last title.
      if (line.endsWith("title\r")) {
        const frames = "\u280b\u2819\u2839\u2838\u283c\u2834\u2826\u2827\u2807\u280f";
        for (let i = 0; i < 20; i++) setTimeout(() => emitData(id, `\x1b]0;${frames[i % frames.length]} Writing tests for auth (${i + 1} of 20)\x07`), i * 50);
        setTimeout(() => emitData(id, "\x1b]0;\u2733 Writing tests for auth\x07"), 1100);
      }
      // "exit" ends the pretend program cleanly. "fail" ends it with code 1
      // two seconds later, so you can look away and see the Failed flag.
      if (line.endsWith("exit\r")) setTimeout(() => emitExit(id, 0), 100);
      if (line.endsWith("fail\r")) setTimeout(() => emitExit(id, 1), 2000);
    },
    ptyResize: async () => {},
    ptyKill: async (id) => {
      endedPtys.add(id);
    },
    onPtyData: async (cb) => {
      dataListeners.add(cb);
      return () => dataListeners.delete(cb);
    },
    onPtyExit: async (cb) => {
      exitListeners.add(cb);
      return () => exitListeners.delete(cb);
    },
    onPtyRenamed: async () => () => {},

    roomCreate: async (id, participants, options) => {
      const saved = JSON.parse(localStorage.getItem(`apex-deck.demo.room.${id}`) ?? "null");
      const room = saved ?? { participants: [...participants], options, transcript: [], seq: 0, stopped: false, last: [] };
      room.stopped = false;
      rooms.set(id, room);
      saveRoom(id);
      setTimeout(() => reportMeters(id, room.participants), 50);
      return { participants: [...room.participants], options: { ...room.options }, transcript: [...room.transcript], compaction: room.compaction ?? null, curations: structuredClone(room.curations ?? []), pins: room.pins ?? [], allowed: room.allowed ?? [], usage: room.usage ?? {} };
    },
    apiModels: async (baseUrl) => {
      if (baseUrl.includes("11434")) return [{ id: "llama3" }, { id: "qwen2.5-coder" }];
      throw new Error(`could not reach ${baseUrl}/models (browser demo)`);
    },
    apiBalance: async () => null,
    apiQuote: async () => null,
    modelMetrics: async () => null,
    agentModels: async () => [],
    // The demo shows the countdowns and the switch, and never uses a reset by itself.
    autoResetsGet: async () => ({ ...demoAutoResets }),
    autoResetsSet: async (enabled) => ({ ...(demoAutoResets = { ...demoAutoResets, enabled }) }),
    autoResetsSeen: async () => ({ ...demoAutoResets }),
    roomPlanReset: async (room, tool, credit) => {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const credits = demoCredits[tool];
      if (!credits || !isPlanTool(tool)) throw new Error("only Codex and Claude offer usage resets");
      const index = credit ? credits.credits.findIndex((c) => c.id === credit) : 0;
      if (credits.available === 0 || index < 0) return "no_credit";
      if (planUsed[tool] === 0) return "nothing_to_reset";
      credits.credits.splice(index, 1);
      credits.available -= 1;
      planUsed[tool] = 0;
      reportPlan(room, tool);
      return "reset";
    },
    personaDraft: async (_writer, idea) => {
      await new Promise((resolve) => setTimeout(resolve, 600));
      return { name: "Sketch", persona: `You are Sketch, a stand-in written by the browser demo for: ${idea.trim().slice(0, 80)}` };
    },
    flagAttention: async (count) => {
      document.title = count > 0 ? `(${count}) Apex Deck` : "Apex Deck";
    },
    // The browser has no dock; the console says what the desktop app would do.
    requestCriticalAttention: async () => {
      console.info("[preview] Critical attention requested");
    },
    openTarget: async (target) => {
      if (/^https?:/.test(target)) window.open(target, "_blank", "noopener");
      else throw new Error("files cannot be opened in the browser demo");
    },
    workspaceRead: async () => null,
    designRead: async () => null,
    designSave: async () => { throw new Error("Design saving requires a connected host"); },
    pathsExist: async (targets) => targets.map(() => false),
    listFolder: async () => { throw new Error("folders cannot be listed in the browser demo"); },
    createFolder: async () => { throw new Error("folders cannot be created in the browser demo"); },
    fileRead: async () => { throw new Error("Files can't be read in the browser demo"); },
    fileFind: async () => { throw new Error("Find isn't available in the browser demo"); },
    fileSearch: async () => { throw new Error("Search isn't available in the browser demo"); },
    fileCreate: async () => { throw new Error("File actions aren't available in the browser demo"); },
    fileWrite: async () => { throw new Error("File actions aren't available in the browser demo"); },
    fileRename: async () => { throw new Error("File actions aren't available in the browser demo"); },
    fileDuplicate: async () => { throw new Error("File actions aren't available in the browser demo"); },
    fileTrash: async () => { throw new Error("File actions aren't available in the browser demo"); },
    botCopiesSetCheck: async () => { throw new Error("Checks aren't available in the browser demo"); },
    worktreeManaged: async () => [],
    worktreeList: async () => { throw new Error("Worktrees aren't available in the browser demo"); },
    worktreeAdd: async () => { throw new Error("Worktrees aren't available in the browser demo"); },
    worktreeRemove: async () => { throw new Error("Worktrees aren't available in the browser demo"); },
    worktreeForget: async () => { throw new Error("Worktrees aren't available in the browser demo"); },
    worktreePrune: async () => { throw new Error("Worktrees aren't available in the browser demo"); },
    roomTargets: async (id, text) => targetsFor(id, text),
    roomRefreshPlans: async () => {},
    roomApplyAccess: async () => {},
    roomPost: async (id, text, _answers, skills) => postPreview(id, text, targetsFor(id, text), false, skills),
    postCapabilities: async () => ({keep_default_v1:true}),
    roomPostTo: async (id, text, targets, _answers, _voice, keepDefault, _respectHolds, skills) => {
      if (!rooms.has(id) || targets.some(target => !rooms.get(id)!.participants.some(p => p.id === target))) throw new Error("a message recipient is no longer in this room");
      void postPreview(id, text, targets, keepDefault, skills).catch(error => emitRoom(id, {type: "failed", id: "storage", error: String(error)}));
    },
    roomTurn: async (id, participants, hops) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      if (participants.some((target) => !room.participants.some((p) => p.id === target))) throw new Error("that participant is no longer in this room");
      void runChain(id, [...new Set(participants)], true, hops ?? room.options.max_bot_hops);
    },
    roomStop: async (id, participant) => stopPreview(id, participant),
    roomDecide: async (_id, request, approve, always = false, _skip) => {
      const answer = asks.get(request);
      if (!answer) throw new Error("that request is no longer waiting for an answer");
      asks.delete(request);
      answer(approve, always);
    },
    // Preview bots only pretend to plan; the switch is kept and announced.
    roomSetPlan: async (id, on) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      if (Boolean(room.plan) === on) return;
      room.plan = on;
      emitRoom(id, { type: "plan_changed", on });
    },
    // Preview bots never ask questions.
    roomAnswer: async () => { throw new Error("that question is no longer waiting for an answer"); },
    roomForgetAllowed: async (id, rule) => {
      const room = rooms.get(id);
      if (!room?.allowed?.some(r => sameRule(r, rule))) throw new Error("that was no longer always allowed");
      room.allowed = room.allowed.filter(r => !sameRule(r, rule));
      saveRoom(id);
      emitRoom(id, { type: "allowed_changed", allowed: room.allowed });
    },
    roomSetOptions: async (id, options) => {
      const room = rooms.get(id);
      if (room) room.options = options;
      saveRoom(id);
    },
    roomAddParticipant: async (id, participant) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      if (room.participants.some((p) => p.id === participant.id)) {
        throw new Error(`a participant with the id \`${participant.id}\` is already in this chat`);
      }
      room.participants.push(participant);
      saveRoom(id);
      emitRoom(id, { type: "participants_changed", participants: [...room.participants] });
      setTimeout(() => reportMeters(id, [participant]), 50);
    },
    roomUpdateParticipant: async (id, participant, base) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      if (!room.participants.some((p) => p.id === participant.id)) {
        throw new Error(`no participant with the id \`${participant.id}\` is in this chat`);
      }
      const current = room.participants.find(p => p.id === participant.id)!;
      const saved = base ? mergeParticipant(current, base, participant) : participant;
      room.participants = room.participants.map((p) => (p.id === participant.id ? saved : p));
      saveRoom(id);
      emitRoom(id, { type: "participant_changed", participant: saved });
      return saved;
    },
    roomRemoveParticipant: async (id, participant) => {
      const room = rooms.get(id);
      if (room) room.participants = room.participants.filter((p) => p.id !== participant);
      saveRoom(id);
      if (room) emitRoom(id, { type: "participants_changed", participants: [...room.participants] });
    },
    roomDiff: async (id) => {
      const room = rooms.get(id);
      const [first, second] = room?.participants ?? [];
      const patch = "--- a/src/App.tsx\n+++ b/src/App.tsx\n@@ -1,2 +1,2 @@\n-const title = \"Deck\";\n+const title = \"Apex Deck\";\n export default App;\n";
      const files = [
        { path: "src/App.tsx", added: 1, removed: 1, patch, by: first ? [first.id] : [] },
        { path: "README.md", added: 3, removed: 0, patch: "+## Commands\n+\n+/pin, /diff, /fork, /export\n", by: [first, second].filter(Boolean).map((p) => p.id) },
        { path: "package-lock.json", added: 12, removed: 4, patch: "", by: [] },
      ];
      // Preview only: after a message with "big diff" in it, a 2,400-line
      // file joins the list, so Ask for review's "One file per patch" can be seen.
      if (room?.transcript.some((m) => m.speaker.kind === "human" && /big diff/i.test(m.text))) {
        files.push({ path: "dist/bundle.js", added: 2400, removed: 0, by: [],
          patch: "--- a/dist/bundle.js\n+++ b/dist/bundle.js\n@@ -0,0 +1,2400 @@\n" + Array.from({ length: 2400 }, (_, i) => `+line ${i + 1}\n`).join("") });
      }
      return { note: "Preview: these changes are made up. The desktop app reads them from git.", files };
    },

    exportThread: async (fileName, contents) => {
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([contents], { type: "text/plain" }));
      link.download = fileName;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 1000);
      return null;
    },
    exportPdf: async () => { throw new Error("PDFs are saved in the desktop app"); },
    // The browser keeps no files, so the "path" is only a name to show.
    saveAttachment: async (_room, name) => `/preview/attachments/${name}`,
    copyAttachment: async (_room, path) => path,
    generateImage: async () => { throw new Error("Pictures are made in the desktop app"); },
    importReplyImage: async (_room, path) => path,
    libraryList: async () => [],
    libraryRemove: async () => {},
    libraryRename: async () => {},
    readAttachment: async () => { throw new Error("Pictures are shown in the desktop app"); },
    onFileDrop: async () => () => {},
    snapshotDrop: async () => { throw new Error('Only a file dropped on this window can be read.'); },
    roomPin: async (id, fact) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      const pins: string[] = (room.pins ??= []);
      const trimmed = fact.trim();
      if (!trimmed) throw new Error("type the fact after /pin");
      if ([...trimmed].length > 500) throw new Error("pins can be at most 500 characters");
      if (pins.includes(trimmed)) throw new Error("that is already pinned");
      pins.push(trimmed);
      saveRoom(id);
      return [...pins];
    },
    roomFork: async (source, target, upto) => {
      const sourceData = localStorage.getItem(`apex-deck.demo.room.${source}`);
      if (!sourceData) throw new Error("send a message before forking this thread");
      if (localStorage.getItem(`apex-deck.demo.room.${target}`)) throw new Error("a thread with that id already exists");
      const fork = JSON.parse(sourceData);
      const length = fork.transcript.length;
      const cutoff = upto === null ? length : Math.max(0, Math.min(length, upto));
      fork.transcript = fork.transcript.slice(0, cutoff);
      fork.curations = (fork.curations ?? []).filter((c: Curation) => c.at <= cutoff);
      if (fork.compaction?.upto > cutoff) fork.compaction = null;
      if (cutoff < length) fork.last = [];
      if (fork.changes) fork.changes = fork.changes.filter((change: { seq: number }) => change.seq < cutoff);
      fork.seq = cutoff;
      fork.stopped = false;
      // As in the desktop app, a fork starts without the source's Always allow rules and token totals.
      delete fork.allowed;
      delete fork.usage;
      localStorage.setItem(`apex-deck.demo.room.${target}`, JSON.stringify(fork));
      const artifacts = localStorage.getItem(`apex-deck.demo.artifacts.${source}`);
      if (artifacts) localStorage.setItem(`apex-deck.demo.artifacts.${target}`, artifacts);
      const answers = localStorage.getItem(`apex-deck.demo.answers.${source}`);
      if (answers) localStorage.setItem(`apex-deck.demo.answers.${target}`, answers);
    },
    roomImport: async (id, snapshot, _cwd, replace = false) => {
      if (replace) { rooms.delete(id); localStorage.removeItem(`apex-deck.demo.room.${id}`); }
      if (rooms.has(id) || localStorage.getItem(`apex-deck.demo.room.${id}`)) throw new Error("a thread with that id already exists");
      const transcript = snapshot.transcript ?? [];
      localStorage.setItem(`apex-deck.demo.room.${id}`, JSON.stringify({
        participants: snapshot.participants ?? [], options: snapshot.options, transcript, compaction: snapshot.compaction ?? null, curations: snapshot.curations ?? [],
        pins: snapshot.pins ?? [], seq: transcript.length, stopped: false, last: [],
      }));
    },
    roomUnpin: async (id, index) => {
      const room = rooms.get(id);
      if (!Number.isInteger(index) || index < 0 || !room?.pins?.[index]) throw new Error("that pin is gone");
      room.pins.splice(index, 1);
      saveRoom(id);
      return [...room.pins];
    },
    roomClear: async (id) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      room.transcript = [];
      room.compaction = null;
      room.curations = [];
      room.seq = 0;
      room.last = [];
      saveRoom(id);
    },
    roomRewind: async (id, upto) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      if (upto >= room.transcript.length) return;
      room.transcript = room.transcript.slice(0, upto);
      room.curations = (room.curations ?? []).filter(c => c.at <= upto);
      if (room.compaction && room.compaction.upto > upto) room.compaction = null;
      room.seq = upto;
      room.last = [];
      saveRoom(id);
    },
    roomRevertPlan: async () => ({ available: false, note: "The browser preview has no files to put back, so only the chat goes back.", files: [], skipped: [], effects: [] }),
    roomRevert: async (id, at, _bot, chat) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      if (chat && at < room.transcript.length) {
        room.transcript = room.transcript.slice(0, at);
        room.curations = (room.curations ?? []).filter(c => c.at <= at);
        if (room.compaction && room.compaction.upto > at) room.compaction = null;
        room.seq = at;
        room.last = [];
        saveRoom(id);
      }
      return [];
    },
    roomCompact: async (id) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      const by = room.participants.find((p) => p.id === room.last[0]) ?? room.participants[0];
      if (!by) throw new Error("add a participant before compacting");
      const upto = room.transcript.length;
      if (upto === (room.compaction?.upto ?? 0)) throw new Error("there is nothing new to summarize");
      emitRoom(id, { type: "turn_started", id: by.id });
      await sleep(400);
      const summary = `Preview summary of ${upto} messages. The desktop app asks ${by.display_name} to write the real one.`;
      room.compaction = { summary, upto };
      saveRoom(id);
      // The summary is far smaller than what it replaces.
      for (const p of room.participants) contextUsed.set(`${id}:${p.id}`, 9_000);
      emitRoom(id, { type: "compacted", id: by.id, summary, upto });
    },
    // Preview only: deterministic picks for exercising chat notes, never a model evaluation.
    roomCurate: async (id) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      const by = room.participants.find(p => p.id === room.last[0]) ?? room.participants[0];
      if (!by) throw new Error("add a participant before curating");
      const upto = room.compaction?.upto ?? 0;
      const pins = new Set((room.pins ?? []).map(pinSource));
      const eligible = room.transcript.slice(upto, Math.max(upto, room.transcript.length - 20)).filter(message =>
        !pins.has(message.seq) && (message.speaker.kind !== "human" || [...message.text].length <= 2_000) &&
        !(room.curations ?? []).some(c => c.undone == null && c.hidden.some(([a, b]) => a <= message.seq && message.seq <= b)));
      if (!eligible.length) throw new Error("there is nothing old enough to hide");
      let stopped = false;
      const key = `${id}:${by.id}`;
      const cancel = () => { stopped = true; };
      cancellations.set(key, cancel);
      emitRoom(id, { type: "turn_started", id: by.id });
      emitRoom(id, { type: "activity", id: by.id, text: "Choosing what to hide" });
      try {
        await sleep(400);
        if (stopped || rooms.get(id) !== room) return { by: by.id, status: "stopped" };
        const picks = eligible.slice(0, Math.ceil(eligible.length / 2));
        const hidden: [number, number][] = [];
        for (const message of picks) {
          const last = hidden.at(-1);
          if (last && last[1] + 1 === message.seq) last[1] = message.seq;
          else hidden.push([message.seq, message.seq]);
        }
        (room.curations ??= []).push({ by: by.id, at: room.transcript.length, hidden,
          reason: "Preview picks the oldest half of eligible messages. The desktop app asks an agent to choose.", when: Date.now() });
        saveRoom(id);
        emitRoom(id, { type: "curations_changed", curations: structuredClone(room.curations) });
        return { by: by.id, status: "hidden", count: picks.length, unchecked: 0 };
      } finally {
        if (cancellations.get(key) === cancel) cancellations.delete(key);
        if (rooms.get(id) === room) {
          emitRoom(id, { type: "participant_idle", id: by.id });
          emitRoom(id, { type: "idle" });
        }
      }
    },
    roomCurateUndo: async (id) => {
      const room = rooms.get(id);
      if (!room) throw new Error(`no group chat with id ${id}`);
      let restored = 0, sealed = 0;
      for (const curation of room.curations ?? []) {
        if (curation.undone != null) continue;
        const count = curation.hidden.reduce((total, [a, b]) => total + b - a + 1, 0);
        if (curation.at <= (room.compaction?.upto ?? 0)) sealed += count;
        else { restored += count; curation.undone = Date.now(); }
      }
      saveRoom(id);
      if (restored > 0) emitRoom(id, { type: "curations_changed", curations: structuredClone(room.curations ?? []) });
      return { restored, sealed };
    },
    roomClose: async (id) => {
      stopPreview(id);
      rooms.delete(id);
    },
    roomDelete: async (id) => {
      rooms.delete(id);
      localStorage.removeItem(`apex-deck.demo.room.${id}`);
      localStorage.removeItem(`apex-deck.demo.artifacts.${id}`);
      localStorage.removeItem(`apex-deck.demo.answers.${id}`);
    },
    onRoomEvent: async (cb) => {
      roomListeners.add(cb);
      return () => roomListeners.delete(cb);
    },
    // The browser has no window to close or app to quit. To see the question
    // in the preview, run apexDeckPreviewQuit() in the developer console.
    onQuitRequested: async (cb) => {
      const page = window as unknown as { apexDeckPreviewQuit?: () => void };
      let request = 0;
      const ask = () => cb(++request);
      page.apexDeckPreviewQuit = ask;
      return () => { if (page.apexDeckPreviewQuit === ask) delete page.apexDeckPreviewQuit; };
    },
    quitHeard: async () => {},
    quitApp: async () => { console.info("Preview: the desktop app would quit now."); },
    quitStopsWork: true,
    call: async (...request) => { throw new Error(`The preview has no host to run ${request[0]}.`); },
  };
}

let cached: Promise<Backend> | null = null;

export function getBackend(): Promise<Backend> {
  const bridge = typeof window !== "undefined" ? window.apexDeck : undefined;
  cached ??= bridge ? electronBackend(bridge) : Promise.resolve(demoBackend());
  return cached;
}
