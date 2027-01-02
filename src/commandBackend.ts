import type { HostCommandArgs } from "./daemon/requests.ts";
import type { AttachmentReadOptions } from "./attachmentRead.ts";
import type { AnswerSaveResult } from "./interactiveAnswers/contract.ts";
// The Backend as commands to a host plus a shell. The host (apex-daemon)
// runs the commands; the shell does what belongs to the machine
// with the screen: dialogs, saved files, the dock, file drops and quitting.

import type { Backend, KeyState, LibraryItem } from "./backend";
import { apiModelList } from "./models.ts";
import { mentionedWords } from "./recipients.ts";
import type { AgentInfo, AppSession, CurationUndo, CurateReply, FilePreview, FileSearchResult, FolderListing, ModelChoice, ModelMetrics, PersonaDraftResult, PhoneStatus, PhoneView, PreviewProbe, RevertPlan, RoomEvent, RoomSnapshot, ThreadDiff, ToolInventorySnapshot, ToolServer, WorktreeList, Worktree } from "./types";

/** How commands reach the host and its events come back. */
export interface Transport {
  supports?(capability: string): boolean;
  call<T>(...request: HostCommandArgs): Promise<T>;
  listen<T>(event: string, cb: (payload: T) => void): Promise<() => void>;
  saveAttachment(room: string, name: string, bytes: Uint8Array): Promise<string>;
  readAttachment(path: string, options?: AttachmentReadOptions): Promise<ArrayBuffer>;
}

export type Shell = Pick<Backend, "pickFolder" | "pickPath" | "startupFolders" | "artifactSave"
  | "artifactOpenExternal" | "exportThread" | "exportPdf" | "openTarget" | "copyAttachment" | "flagAttention"
  | "requestCriticalAttention" | "onFileDrop" | "snapshotDrop" | "onQuitRequested" | "quitHeard" | "quitApp"
  | "quitStopsWork">;

export function commandBackend(transport: Transport, shell: Shell): Backend {
  const call = transport.call.bind(transport);
  async function listToolServers(room: string, agent: string) {
    try {
      return await call<ToolServer[]>("list_tool_servers", { room, agent });
    } catch (error) {
      if (String(error).includes("Tool inventory is not loaded yet.")) return [];
      throw error;
    }
  }
  return {
    demo: false,
    ...shell,
    supports: capability => transport.supports?.(capability) === true,
    call: transport.call.bind(transport),
    phone: {
      status: () => call<PhoneStatus>("phone_status"),
      start: () => call<PhoneStatus>("phone_start"),
      stop: () => call<PhoneStatus>("phone_stop"),
      view: (since) => call<PhoneView>("phone_view", { since }),
      input: (input, geometry) => call<PhoneStatus>("phone_human", { input, ...(geometry ? { geometry } : {}) }),
      devices: () => call<import("./types").PhoneDevice[]>("phone_devices"),
      control: (control) => call<import("./types").PhoneControlReply>("phone_control", { control }),
      giveBack: () => call<PhoneStatus>("phone_give_back"),
      chatQueued: (room) => call<void>("phone_chat_queued", { room }),
    },
    listToolServers,
    toolInventory: async (room, agent) => {
      try {
        return await call<ToolInventorySnapshot>("tool_inventory", { room, agent });
      } catch (error) {
        if (!String(error).includes("unknown variant `tool_inventory`")) throw error;
        const servers = await listToolServers(room, agent);
        return { servers, checked_at_ms: null, source: "none" };
      }
    },
    refreshToolServers: async (room, agent) => {
      try {
        return await call<ToolInventorySnapshot>("refresh_tool_servers", { room, agent });
      } catch (error) {
        if (!String(error).includes("unknown variant `refresh_tool_servers`")) throw error;
        throw new Error("Update the Apex Deck service on this host to refresh tools.");
      }
    },
    detectAgents: () => call<AgentInfo[]>("agents_detect"),
    sessionLoad: () => call<AppSession | null>("session_load"),
    sessionSave: (session) => call("session_save", { session }),
    onAssistantTasksChanged: (cb) => transport.listen("assistant-tasks-changed", cb),
    onSessionChanged: (cb) => transport.listen<AppSession>("session-changed", cb),
    onAssistantNavigate: cb => transport.listen("ui-navigate", cb),
    onAssistantChanged: cb => transport.listen("personal-changed", cb),
    onAssistantStream: cb => transport.listen("personal-stream", cb),
    onThreadCatalogChanged: (cb) => transport.listen("thread-catalog-changed", cb),
    settingsLoad: () => call<unknown>("settings_load"),
    settingsSave: (settings) => call("settings_save", { settings }),
    onSettingsChanged: (cb) => transport.listen("settings-changed", cb),
    artifactsLoad: (room) => call<unknown>("artifacts_load", { room }),
    artifactsSave: (room, artifacts) => call("artifacts_save", { room, artifacts }),
    artifactsLoadVersioned: (room) => call("artifacts_load", { room, withRevision: true }),
    artifactsSaveVersioned: (room, artifacts, revision) => call("artifacts_save", { room, artifacts, revision }),
    answersLoad: (room) => call<unknown>("answers_load", { room }),
    roomSteps: (room, seq) => call<unknown>("room_steps", { room, seq }),
    answerSave: (room, key, fingerprint, inputs, revision) => call<AnswerSaveResult>("answer_save", { room, key, fingerprint, inputs, revision }),
    dataFolder: () => call<string>("data_folder"),
    envPresent: (names) => call<boolean[]>("env_present", { names }),
    providerList: () => call<import("./backend").ProviderConnection[]>("provider_list", {}),
    providerSave: ({ id, name, baseUrl, needsKey }) => call<import("./backend").ProviderConnection>("provider_save", { ...(id === undefined ? {} : { id }), name, baseUrl, needsKey }),
    providerRemove: (id, anyway = false) => call("provider_remove", { id, anyway }),
    providerKeySet: (id, baseUrl, key) => call<import("./backend").ProviderConnection>("provider_key_set", { id, baseUrl, key }),
    providerKeyRemove: (id) => call<import("./backend").ProviderConnection>("provider_key_remove", { id }),
    providerModels: (id) => call<import("./types").ApiModel[]>("provider_models", { id }),
    providerLoginList: () => call<import("./backend").ProviderLogin[]>("provider_login_list", {}),
    providerLoginStart: (tool, store) => call<import("./backend").ProviderLoginProgress>("provider_login_start", { tool, store }),
    providerLoginStatus: (id) => call<import("./backend").ProviderLoginProgress>("provider_login_status", { id }),
    providerLoginSubmit: (id, code) => call<import("./backend").ProviderLoginProgress>("provider_login_submit", { id, code }),
    providerLoginCancel: (id) => call("provider_login_cancel", { id }),
    onProvidersChanged: (cb) => transport.listen("providers-changed", () => cb()),
    apiKeyStatus: (names) => call<KeyState[]>("api_key_status", { names }),
    apiKeySave: (name, key) => call("api_key_save", { name, key }),
    apiKeyRemove: (name) => call("api_key_remove", { name }),
    previewProbe: (address) => call<PreviewProbe>("preview_probe", { address }),

    ptySpawn: (o) => call("pty_spawn", { id: o.id, agent: o.agent ?? null, cwd: o.cwd ?? null, name: o.name ?? null, cols: o.cols, rows: o.rows }),
    ptyList: (query) => call("pty_list", { query: query ?? null }),
    ptyRename: (id, name) => call("pty_rename", { id, name }),
    ptyAttach: (id) => call("pty_attach", { id }),
    ptyWrite: (id, data) => call("pty_write", { id, data }),
    ptyResize: (id, cols, rows) => call("pty_resize", { id, cols, rows }),
    ptyKill: (id) => call("pty_kill", { id }),
    onPtyData: (cb) => transport.listen<{ id: string; data: string; cursor: number }>("pty-data", (p) => cb(p.id, p.data, p.cursor)),
    onPtyExit: (cb) => transport.listen<{ id: string; code: number | null }>("pty-exit", (p) => cb(p.id, p.code)),
    onPtyRenamed: (cb) => transport.listen<{ id: string; name: string }>("pty-renamed", (p) => cb(p.id, p.name)),

    codeRunStart: (o) => call("code_run_start", { id: o.id, command: o.command, cwd: o.cwd ?? null }),
    codeRunStop: (id) => call<boolean>("code_run_stop", { id }),
    onCodeRunOutput: (cb) => transport.listen<{ id: string; data: string }>("code-run-output", (p) => cb(p.id, p.data)),
    onCodeRunExit: (cb) => transport.listen<{ id: string; code: number | null }>("code-run-exit", (p) => cb(p.id, p.code)),

    roomCreate: (id, participants, options, cwd) => call<RoomSnapshot>("room_create", { id, participants, options, cwd: cwd || null }),
    roomState: (id) => call("room_state", { id }),
    apiModels: async (baseUrl, apiKeyEnv) => apiModelList(await call<unknown>("api_models", { baseUrl, apiKeyEnv })),
    apiBalance: async (baseUrl, apiKeyEnv) => {
      const amount = await call<unknown>("api_balance", { baseUrl, apiKeyEnv });
      return typeof amount === "number" && Number.isFinite(amount) ? amount : null;
    },
    modelMetrics: async (model, efforts, current, local) => {
      const metrics = await call<unknown>("model_metrics", { model, efforts, current, local });
      return metrics && typeof metrics === "object" ? metrics as ModelMetrics : null;
    },
    apiQuote: async (baseUrl, apiKeyEnv, model, media) => {
      const amount = await call<unknown>("api_quote", { baseUrl, apiKeyEnv, model, media });
      return typeof amount === "number" && Number.isFinite(amount) ? amount : null;
    },
    roomBotModels: async (room, participant) => apiModelList(await call<unknown>("room_bot_models", { room, participant })),
    agentBotModels: async (participant) => apiModelList(await call<unknown>("agent_bot_models", { participant })),
    roomBotBalance: async (room, participant) => {
      const amount = await call<unknown>("room_bot_balance", { room, participant });
      return typeof amount === "number" && Number.isFinite(amount) ? amount : null;
    },
    roomPlanReset: (room, tool, credit, key, account) => call("room_plan_reset", { room, tool, credit, key, ...(account === undefined ? {} : { account: account ?? "" }) }),
    usageSnapshot: () => call<import("./types").UsageSnapshot>("usage_snapshot", {}),
    usagePlanReset: (tool, credit, key, account) => call<import("./types").UsageResetReply>("usage_plan_reset", { tool, credit, key, ...(account === undefined ? {} : { account: account ?? "" }) }),
    autoResetsGet: () => call<import("./types").AutoResetsState>("auto_resets_get", {}),
    autoResetsSet: (enabled) => call<import("./types").AutoResetsState>("auto_resets_set", { enabled }),
    autoResetsSeen: (notice, results) => call<import("./types").AutoResetsState>("auto_resets_seen", { notice, results }),
    onAutoResetsChanged: (cb) => transport.listen("auto-resets-changed", () => cb()),
    financeSnapshot: () => call<import("./types").FinanceSnapshot>("finance_snapshot", {}),
    financeKeysSave: (clientId, secret) => call<import("./types").FinanceSnapshot>("finance_keys_save", { clientId, secret }),
    financeKeysRemove: () => call<import("./types").FinanceSnapshot>("finance_keys_remove", {}),
    financeLinkBegin: (hostBrowser = false, options) => call<import("./types").FinanceLinkSession>("finance_link_begin", options?.inAppReturn ? { hostBrowser, inAppReturn: true } : { hostBrowser }),
    financeLinkComplete: (linkToken) => call<import("./types").FinanceLinkCompleteReply>("finance_link_complete", { linkToken }),
    financeLinkExchange: (publicToken, institutionId, institutionName) => call<import("./types").FinanceSnapshot>("finance_link_exchange", { publicToken, institutionId, institutionName }),
    financeSync: (itemId = null) => call<import("./types").FinanceSnapshot>("finance_sync", { itemId }),
    financeItemUnlink: (itemId) => call<import("./types").FinanceSnapshot>("finance_item_unlink", { itemId }),
    onFinanceChanged: (cb) => transport.listen("finance-changed", () => cb()),
    onSkillsChanged: (cb) => transport.listen("skills-changed", () => cb()),
    agentModels: (tool) => call<ModelChoice[]>("agent_models", { tool }),
    personaDraft: (writer, idea, taken) => call<PersonaDraftResult>("persona_draft", { writer, idea, taken }),
    workspaceRead: (target, cwd) => call<string | null>("workspace_read", { target, cwd }),
    pathsExist: (targets, cwd) => call<boolean[]>("paths_exist", { targets, cwd }),
    listFolder: (path) => call<FolderListing>("folder_list", { path }),
    createFolder: (parent, name) => call<FolderListing>("folder_create", { parent, name }),
    designRead: (path, cwd) => call<string | null>("design_read", { path, cwd }),
    designSave: (path, cwd, expected, source) => call<string>("design_save", { path, cwd, expected, source }),
    fileRead: (root, path) => call<FilePreview>("file_read", { root, path }),
    fileFind: (root, query) => call<string[]>("file_find", { root, query }),
    fileSearch: (root, query, caseSensitive, folder) => call<FileSearchResult>("file_search", { root, query, caseSensitive, folder }),
    fileCreate: (root, parent, name, folder) => call<string>("file_create", { root, parent, name, folder }),
    fileWrite: (root, path, text, expected) => call<string>("file_write", { root, path, text, expected }),
    fileRename: (root, path, name) => call<string>("file_rename", { root, path, name }),
    fileDuplicate: (root, path) => call<string>("file_duplicate", { root, path }),
    fileTrash: (root, path) => call<void>("file_trash", { root, path }),
    botCopiesSetCheck: (root, cmd) => call("bot_copies_set_check", { root, cmd }),
    worktreeManaged: () => call<{ project: string; path: string; branch: string; managed: boolean }[]>("worktree_managed"),
    worktreeList: (path) => call<WorktreeList>("worktree_list", { path }),
    worktreeAdd: (path, request) => call<Worktree>("worktree_add", { path, ...request }),
    worktreeRemove: (path, worktree, force) => call("worktree_remove", { path, worktree, force }),
    worktreeForget: (path, worktree, force) => call("worktree_forget", { path, worktree, force }),
    worktreePrune: (path) => call("worktree_prune", { path }),
    roomPost: (id, text, interactiveAnswers, skills) => call("room_post", { id, text, ...(interactiveAnswers === undefined ? {} : { interactive_answers: interactiveAnswers }), ...(skills?.length ? { skills } : {}) }),
    // Only the @names decide who answers, so only they are sent: a draft stays here until Send.
    roomTargets: (id, text) => call<string[]>("room_targets", { id, text: mentionedWords(text).map((word) => `@${word}`).join(" ") }),
    roomRefreshPlans: (id) => call<void>("room_refresh_plans", { id }),
    roomApplyAccess: (id, participant) => call<void>("room_apply_access", { id, participant }),
    roomPostTo: (id, text, targets, interactiveAnswers, voice, keepDefault, respectParticipantHolds, skills, reopenAfterAttempts) => call("room_post_to", { id, text, targets, ...voice, ...(respectParticipantHolds ? { respectParticipantHolds } : {}), ...(interactiveAnswers === undefined ? {} : { interactive_answers: interactiveAnswers }), ...(keepDefault ? {keep_default: true} : {}), ...(skills?.length ? { skills } : {}), ...(reopenAfterAttempts ? { reopenAfterAttempts } : {}) }),
    roomTurn: (id, participants, hops, interactiveAnswers) => call("room_turn", { id, participants, hops, ...(interactiveAnswers === undefined ? {} : { interactive_answers: interactiveAnswers }) }),
    voiceCapabilities: () => call("voice_capabilities", {}),
    postCapabilities: () => call("post_capabilities", {}),
    roomHoldPause: (id, participant) => call("room_hold_pause", { id, participant }),
    roomHoldPost: (id, participant, messageId, text, interactiveAnswers, keepDefault, skills) =>
      call("room_hold_post", { id, participant, messageId, text, interactiveAnswers, keepDefault, ...(skills?.length ? { skills } : {}) }),
    roomHoldResume: (id, participant, pauseId) => call("room_hold_resume", { id, participant, pauseId }),
    roomHoldEdit: (id, participant, pauseId, messageId, text) =>
      call("room_hold_edit", { id, participant, pauseId, messageId, text }),
    roomHoldRemove: (id, participant, pauseId, messageId) =>
      call("room_hold_remove", { id, participant, pauseId, messageId }),
    roomStopRequest: (id, participant, client_turn_id) => call("room_stop_request", { id, participant, clientTurnId: client_turn_id }),
    roomStop: (id, participant, steerAttempt) => call("room_stop", { id, participant: participant ?? null, ...(steerAttempt === undefined ? {} : { steerAttempt }) }),
    roomDecide: (id, request, approve, always = false, skip) => call("room_decide", { id, request, approve, always, ...(skip ? { skip } : {}) }),
    roomAnswer: (id, request, answers) => call("room_answer", { id, request, answers }),
    roomSetPlan: (id, on) => call("room_set_plan", { id, on }),
    roomSetOptions: (id, options) => call("room_set_options", { id, options }),
    roomForgetAllowed: (id, rule) => call("room_forget_allowed", { id, rule }),
    roomAddParticipant: (id, participant) => call("room_add_participant", { id, participant }),
    roomUpdateParticipant: (id, participant, base, folder) => call("room_update_participant", {
      id, participant, ...(base ? { base, old_level: base.access } : {}), ...(folder === undefined ? {} : { folder }),
    }),
    roomRemoveParticipant: (id, participant) => call("room_remove_participant", { id, participant }),
    roomClear: (id) => call("room_clear", { id }),
    roomRewind: (id, upto) => call("room_rewind", { id, upto }),
    roomRevertPlan: (id, at, bot) => call<RevertPlan>("room_revert_plan", { id, at, bot }),
    roomRevert: (id, at, bot, chat, files) => call<string[]>("room_revert", { id, at, bot, chat, files }),
    roomDiff: (id) => call<ThreadDiff>("room_diff", { id }),
    saveAttachment: (room, name, bytes) => transport.saveAttachment(room, name, bytes),
    generateImage: (room, provider, prompt) => call<string>("generate_image", { room, provider, prompt }),
    importReplyImage: (room, path, by) => call<string>("import_reply_image", { room, path, by }),
    libraryList: () => call<LibraryItem[]>("library_list", {}),
    libraryRemove: (file) => call<void>("library_remove", { file }),
    libraryRename: (file, name) => call<void>("library_rename", { file, name }),
    readAttachment: (path, options) => transport.readAttachment(path, options),
    roomPin: (id, fact) => call<string[]>("room_pin", { id, fact }),
    roomUnpin: (id, index) => call<string[]>("room_unpin", { id, index }),
    roomFork: (source, target, upto) => call("room_fork", { source, target, upto }),
    roomImport: (id, snapshot, cwd, replace = false) => call("room_import", { id, snapshot, cwd: cwd || null, replace }),
    roomCompact: (id) => call("room_compact", { id }),
    roomCurate: (id) => call<CurateReply>("room_curate", { id }),
    roomCurateUndo: (id) => call<CurationUndo>("room_curate_undo", { id }),
    roomClose: (id) => call("room_close", { id }),
    roomDelete: (id, confirmationToken?: string) => call("room_delete", confirmationToken ? { id, confirmationToken } : { id }),
    onRoomRunnerChanged: (cb) => transport.listen<{room: string; snapshot: import("./runner/types.ts").RunnerSnapshot | null}>("room-runner-changed", p => cb(p.room,p.snapshot)),
    roomRunnerState: (id) => call("room_runner_state", { id }),
    // Older hosts don't know the command; the sidebar's Scheduled list just stays empty.
    roomRunnersList: () => (call as <T>(...request: [string, Record<string, never>]) => Promise<T>)<{ runners?: Record<string, import("./runner/types.ts").RunnerSnapshot> } | Record<string, import("./runner/types.ts").RunnerSnapshot>>("room_runners_list", {})
      .then((res) => (res && typeof res === "object" && "runners" in res && res.runners && typeof res.runners === "object" ? res.runners as Record<string, import("./runner/types.ts").RunnerSnapshot> : {}))
      .catch(() => ({})),
    onRoomBackgroundCommandsChanged: (cb) => transport.listen<{ room: string; commands: import("./types").BackgroundCommand[]; hostNow?: number }>("room-background-commands-changed", (p) => cb(p.room, Array.isArray(p.commands) ? p.commands : [], typeof p.hostNow === "number" ? p.hostNow : Date.now())),
    roomBackgroundCommandsList: () => (call as <T>(...request: [string, Record<string, never>]) => Promise<T>)<{ commands?: Record<string, import("./types").BackgroundCommand[]>; hostNow?: number }>("room_background_commands_list", {})
      .then((res) => ({
        commands: res && typeof res === "object" && res.commands && typeof res.commands === "object" ? res.commands : {},
        hostNow: res && typeof res === "object" && typeof res.hostNow === "number" ? res.hostNow : Date.now(),
      }))
      .catch(() => ({ commands: {}, hostNow: Date.now() })),
    roomApprovalsList: () => call("room_approvals_list", {}),
    roomRunnerStart: (roomId, _runnerId, revision, requestId, payload) => call("room_runner_start", { id: roomId, requestId, expectedRoomRevision:revision, runner: payload }),
    roomRunnerAction: (roomId, runnerId, revision, requestId, action) => call("room_runner_action", { id: roomId, runnerId, expectedRevision: revision, requestId, action }),
    onRoomEvent: (cb) => transport.listen<{ room: string; event: RoomEvent; recovery_seq?: number }>("room-event", (p) => cb(p.room, p.recovery_seq == null ? p.event : { ...p.event, recovery_seq: p.recovery_seq })),
  };
}
