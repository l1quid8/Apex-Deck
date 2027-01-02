//! Every command a client can send the host, as data. The desktop calls
//! `Host` methods directly; the daemon reads these from the wire and hands
//! them to `Host::call`.
//!
//! A command is `{ "cmd": "<name>", "args": { ... } }`. Names are the desktop
//! command names, and argument names are what the desktop UI passes to
//! `invoke` (camelCase), so a remote backend sends exactly the same objects.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use apex_core::{
    Access, AgentTool, AllowedRule, ParticipantConfig, ParticipantId, RoomOptions, RoomSnapshot,
};
use base64::Engine;
use serde::Deserialize;
use serde_json::Value;

use crate::Host;

/// A Work room can use complete desktop configs or selections from this host's phone roster.
#[derive(schemars::JsonSchema, Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum WorkParticipants {
    Configs(Vec<ParticipantConfig>),
    Saved { profiles: Vec<String> },
}

#[derive(schemars::JsonSchema, Debug, Clone, Deserialize)]
#[serde(
    tag = "cmd",
    content = "args",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
// Commands arrive one at a time from the UI and are matched once, so the
// largest payload stays inline: a box would add an indirection to every
// command to shrink a value that is built, matched and dropped in one call.
#[allow(clippy::large_enum_variant)]
pub enum Command {
    /// Exact root-attested command; never an arbitrary nested command.
    ProvenanceExecute {
        receipt: apex_provenance::Signed,
    },
    SessionLoad {},
    AlfredSelection { request: crate::textedit::Request },
    DeckViewerOffer { id: String },
    DeckViewerDesktop { request: crate::deck_viewer::DesktopRequest },
    DeckViewerPhone {
        expected_host_id: String,
        request: crate::deck_viewer::PhoneRequest,
        #[serde(skip)]
        endpoint: Option<String>,
    },
    AgentProfileList {},
    ProviderSetupBegin {
        provider: String,
        method: String,
    },
    BackendStop {
        boot_id: String,
    },
    AgentProfileSave {
        #[serde(flatten)]
        input: crate::agent_profiles::SaveProfile,
    },
    SessionSave {
        session: Value,
    },
    /// The same save, refused if it would change the saved agent profiles.
    /// Lets the protected Linux window save layout without a broker receipt.
    SessionSaveLayout {
        session: Value,
    },
    SettingsLoad {},
    SettingsSave { settings: Value },
    SettingsCodeModeSet { enabled: bool },
    SettingsReplySuggestionsSet { mode: crate::reply_suggestions::Mode },
    /// The Emoji Telemetry & Simplification layer on this machine: off, minimal or full.
    SettingsTelemetryLayerSet { mode: apex_core::telemetry_layer::TelemetryLayerMode },
    /// Whether Full-access agents are told to open pull requests themselves.
    SettingsAgentsOpenPullRequestsSet { enabled: bool },
    /// Whether Deck automatically compacts overflowing context and retries mid-turn.
    SettingsAutoCompactSet { enabled: bool },
    /// Agent copies on this machine: on or off, and 1 to 4 per agent per thread.
    SettingsAgentCopiesSet {
        enabled: bool,
        max_per_agent: usize,
    },
    /// With `withRevision: true`, `{revision, file}`; otherwise the raw saved file or null.
    ArtifactsLoad {
        room: String,
        #[serde(default)]
        with_revision: bool,
    },
    /// With `revision`, a compare-and-save returning `{status, revision, file}`;
    /// without it, the legacy unconditional save returning null.
    ArtifactsSave {
        room: String,
        artifacts: Value,
        #[serde(default)]
        revision: Option<String>,
    },
    AnswersLoad {
        room: String,
    },
    /// The steps index, one reply's steps (`seq`), or one turn that ended without a reply (`ended`: its index in the `ended` list).
    RoomSteps {
        room: String,
        #[serde(default)]
        seq: Option<usize>,
        #[serde(default)]
        ended: Option<usize>,
    },
    AnswerSave {
        room: String,
        key: String,
        fingerprint: String,
        inputs: serde_json::Map<String, Value>,
        revision: u64,
    },
    MonitorList {},
    MonitorGet {
        workspace_id: String,
    },
    AssistantHandoffPrepare {
        #[serde(flatten)]
        input: crate::assistant_tasks::HandoffPreparation,
    },
    AssistantOverview {
        #[serde(flatten)]
        input: crate::assistant_overview::OverviewInput,
    },
    AssistantMessage {
        #[serde(flatten)]
        input: crate::assistant_service::AssistantMessageInput,
    },
    /// Review diffs are left out unless asked for: one can be megabytes and the phone never shows them.
    AssistantTasksList {
        owner: crate::assistant_tasks::TaskOwner,
        #[serde(default)]
        request_id: Option<String>,
        #[serde(default)]
        include_diffs: bool,
    },
    AssistantTaskAction {
        #[serde(flatten)]
        input: crate::assistant_service::AssistantActionInput,
    },
    ProjectTaskLifecycle {
        #[serde(flatten)]
        input: crate::personal_task_lifecycle::ProjectLifecycleInput,
    },
    /// Snapshot pre-provenance ledgers (originals untouched) and describe an import. Read-only.
    LegacyImportPreview {},
    /// Import exactly the previewed legacy sources, bound by their sha256. Protected.
    LegacyImportApply {
        snapshot: String,
        sources: std::collections::BTreeMap<String, String>,
    },
    /// One full legacy transcript from a hashed snapshot, labelled unverified. Read-only.
    LegacyImportHistory {
        snapshot: String,
        request_id: String,
    },
    MonitorSuggestSources {
        cwd: String,
    },
    ProjectMemoryList {
        #[serde(flatten)]
        input: crate::project_memory_service::ReadNotes,
    },
    ProjectMemorySave {
        #[serde(flatten)]
        input: crate::project_memory_service::SaveNotes,
    },
    ProjectMemoryForget {
        #[serde(flatten)]
        input: crate::project_memory_service::ForgetNote,
    },
    ProjectMemoryStage {
        #[serde(flatten)]
        input: crate::project_memory_service::StageNote,
    },
    ProjectMemoryPromote {
        #[serde(flatten)]
        input: crate::project_memory_service::PromoteNote,
    },
    PersonalList {},
    PersonalGet {
        assistant_id: String,
    },
    PersonalWorkerHealth {
        assistant_id: String,
    },
    /// The work steps behind a published personal assistant reply.
    PersonalSteps {
        assistant_id: String,
        event_id: String,
    },
    PersonalCreate {
        #[serde(skip)]
        creator: Option<crate::owner_transfer::DevicePeer>,
        #[serde(default)]
        expected_host_id: Option<String>,
        #[serde(flatten)]
        input: crate::personal::CreateInput,
    },
    /// An assistant proposes project work. Creates a proposal; never dispatches.
    PersonalProjectDelegate {
        #[serde(flatten)]
        input: crate::assistant_delegation::DelegationInput,
    },
    PersonalProjectDelegateUi {
        #[serde(flatten)]
        input: crate::assistant_delegation::DelegationInput,
    },
    PersonalProjectProposeUi {
        #[serde(flatten)]
        input: crate::assistant_delegation::DelegationInput,
    },
    PersonalSend {
        assistant_id: String,
        request_id: String,
        text: String,
        #[serde(default)]
        view_context: Option<crate::personal::PersonalViewContext>,
    },
    PersonalSendChecked {
        assistant_id: String,
        expected_host_id: String,
        after_event: u64,
        request_id: String,
        text: String,
        #[serde(default)]
        view_context: Option<crate::personal::PersonalViewContext>,
    },
    PersonalReact {
        assistant_id: String,
        message_id: String,
        emoji: String,
        enabled: bool,
    },
    PersonalApprovalOptions {
        assistant_id: String,
        decision_id: String,
        params_hash: String,
    },
    PersonalDecideAlways {
        assistant_id: String,
        request_id: String,
        decision_id: String,
        params_hash: String,
        expected_revision: u64,
        capability: crate::personal::permissions::Capability,
        scope: crate::personal::permissions::Scope,
    },
    PersonalChatReplyChecked {
        #[serde(flatten)]
        input: crate::personal::controls::CheckedChatReply,
    },
    PersonalDecideChecked {
        #[serde(flatten)]
        input: crate::personal::controls::CheckedDecision,
    },
    PersonalDecide {
        assistant_id: String,
        request_id: String,
        decision_id: String,
        params_hash: String,
        approve: bool,
    },
    PersonalTransfer {
        #[serde(default)]
        expected_host_id: Option<String>,
        request: crate::owner_transfer::Request,
        #[serde(skip)]
        endpoint: Option<crate::owner_transfer::DevicePeer>,
    },
    PersonalArchive {
        assistant_id: String,
        expected_revision: u64,
        archived: bool,
    },
    PersonalTaskLifecycle {
        #[serde(flatten)]
        input: crate::personal_task_lifecycle::LifecycleInput,
    },
    PersonalTodo {
        #[serde(flatten)]
        input: crate::personal_todos::TodoInput,
    },
    PersonalReplyCancel {
        assistant_id: String,
        request_id: String,
        event_id: String,
        #[serde(default)]
        expected_host_id: Option<String>,
        #[serde(default)]
        expected_request_id: Option<String>,
    },
    PersonalCancelChecked {
        #[serde(flatten)]
        input: crate::personal::controls::CheckedCancellation,
    },
    PersonalCancel {
        assistant_id: String,
        request_id: String,
        task_id: String,
    },
    PersonalPause {
        assistant_id: String,
        request_id: String,
        paused: bool,
    },
    PersonalConversationNew {
        assistant_id: String,
    },
    PersonalScheduleCancel {
        assistant_id: String,
        request_id: String,
        schedule_id: String,
    },
    PersonalHandoffOptions {
        assistant_id: String,
        draft_id: String,
    },
    PersonalHandoffQuestion {
        assistant_id: String,
        task_id: String,
    },
    PersonalHandoffSelect {
        #[serde(flatten)]
        input: crate::personal_handoff::HandoffSelectInput,
    },
    PersonalHandoffControl {
        #[serde(flatten)]
        input: crate::personal_handoff::HandoffControlInput,
    },
    PersonalAvatarOptions {
        owner: crate::assistant_avatar::Owner,
    },
    PersonalAvatarGenerate {
        #[serde(flatten)]
        input: crate::assistant_avatar::Generate,
    },
    PersonalAvatarStatus {
        owner: crate::assistant_avatar::Owner,
        generation_id: String,
    },
    PersonalAvatarCancel {
        owner: crate::assistant_avatar::Owner,
        generation_id: String,
    },
    PersonalAvatarAsset {
        assistant_id: Option<String>,
        owner: Option<crate::assistant_avatar::Owner>,
        generation_id: Option<String>,
        asset_id: String,
        sha256: String,
    },
    PersonalWorkspaceConfigure {
        #[serde(flatten)]
        input: crate::personal_workspace::Configure,
    },
    PersonalConfigure {
        assistant_id: String,
        settings: crate::personal_settings::Settings,
    },
    PersonalPermissionSet {
        assistant_id: String,
        expected_revision: u64,
        capability: crate::personal::permissions::Capability,
        scope: crate::personal::permissions::Scope,
        mode: crate::personal::permissions::GrantMode,
        delegate: bool,
    },
    PersonalRuleAdd {
        assistant_id: String,
        text: String,
        class: crate::personal::ToolClass,
        mode: crate::personal::ActionMode,
    },
    PersonalRuleRemove {
        assistant_id: String,
        rule_id: String,
    },
    PersonalMemoryAdd {
        assistant_id: String,
        text: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    PersonalMemoryCorrect {
        assistant_id: String,
        fact_id: String,
        text: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    PersonalMemoryForget {
        assistant_id: String,
        fact_id: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    PersonalNoticesSeen {
        assistant_id: String,
        up_to: u64,
    },
    PersonalPushInfo {},
    PersonalPushRegister {
        assistant_id: String,
        token: String,
        #[serde(default)]
        topic: Option<String>,
        #[serde(default)]
        receipt: Option<String>,
    },
    /// Sendblue (iMessage) as a second way to reach one assistant.
    PersonalSendblueStatus {
        assistant_id: String,
    },
    PersonalSendblueConfigure {
        assistant_id: String,
        #[serde(flatten)]
        input: crate::personal_sendblue::Configure,
    },
    PersonalSendblueTest {
        assistant_id: String,
    },
    PersonalSendblueDisconnect {
        assistant_id: String,
    },
    PersonalMachineCopy {
        #[serde(flatten)]
        input: crate::personal_worker::machine::service::MachineCopy,
        #[serde(skip)]
        endpoint: Option<String>,
    },
    PersonalMachineService {
        assistant_id: String,
        host_id: String,
        grant_id: String,
        request: crate::personal_worker::machine::service::MachineRequest,
        #[serde(skip)]
        endpoint: Option<String>,
    },
    PersonalProjectBridge {
        assistant_id: String,
        expected_host_id: String,
        grant_id: String,
        request: crate::remote_projects::Bridge,
        #[serde(skip)]
        endpoint: Option<String>,
    },
    PersonalProjectRequest {
        assistant_id: String,
        expected_host_id: String,
        grant_id: String,
        request: crate::remote_projects::Action,
        #[serde(skip)]
        endpoint: Option<String>,
    },
    PersonalMachineLink {
        assistant_id: String,
        host_id: String,
        name: String,
        folder: String,
    },
    PersonalMachineUnlink {
        assistant_id: String,
        host_id: String,
    },
    PersonalMachineClaim {
        assistant_id: String,
        host_id: String,
    },
    PersonalMachineResult {
        assistant_id: String,
        host_id: String,
        #[serde(flatten)]
        result: crate::personal_worker::machine::RemoteResult,
    },
    PersonalMachineAllow {
        assistant_id: String,
        assistant_host_id: String,
        folder: String,
    },
    PersonalMachineAllowed {},
    PersonalExecuteLocal {
        assistant_id: String,
        assistant_host_id: String,
        operation: crate::personal::OperationSpec,
    },
    PersonalConnectors {},
    /// Opens the person's browser surface. Needs a protected receipt or a verified device.
    PersonalBrowserSession {},
    PersonalBrowserView {
        session: String,
    },
    PersonalBrowserTakeOver {
        session: String,
        on: bool,
    },
    PersonalBrowserInput {
        session: String,
        input: crate::personal_worker::browser::Input,
    },
    BrowserTabs {
        session: String,
    },
    BrowserTabOpen {
        session: String,
        #[serde(default)]
        url: Option<String>,
    },
    BrowserTabClose {
        session: String,
        tab: String,
    },
    BrowserTabControl {
        session: String,
        tab: String,
        take: bool,
    },
    BrowserTabShare {
        session: String,
        tab: String,
        thread: String,
        share: bool,
    },
    BrowserTabFrame {
        session: String,
        tab: String,
        after: u64,
    },
    BrowserTabInput {
        session: String,
        tab: String,
        events: Vec<crate::personal_worker::browser::Event>,
    },
    BrowserTabResize {
        session: String,
        tab: String,
        width: u32,
        height: u32,
        scale: f64,
    },
    BrowserTabUpload {
        session: String,
        tab: String,
        name: String,
        data: String,
    },
    BrowserTabStop {
        session: String,
        tab: String,
    },
    ComputerStatus {},
    ComputerSetup {},
    ComputerSetEnabled {
        enabled: bool,
    },
    ComputerSetAppPrompts {
        skip: bool,
    },
    ComputerSetActionLabels {
        enabled: bool,
    },
    ComputerSetCursorOverlay {
        prefs: serde_json::Value,
    },
    ComputerSetCursorImage {
        #[serde(alias = "image_base64")]
        image_base64: String,
        #[serde(default, alias = "hotspot_x")]
        hotspot_x: Option<f64>,
        #[serde(default, alias = "hotspot_y")]
        hotspot_y: Option<f64>,
    },
    ComputerResetCursorOverlay {},
    PhoneStatus {},
    PhoneStart {},
    PhoneStop {},
    PhoneView {
        since: u64,
    },
    PhoneHuman {
        input: crate::phone::Input,
        #[serde(default)]
        geometry: Option<crate::phone::Geometry>,
    },
    PhoneDevices {},
    PhoneControl {
        control: crate::phone::Control,
    },
    PhoneGiveBack {},
    PhoneBot {
        room: String,
        bot: String,
        name: String,
        request: crate::phone::BotRequest,
    },
    PhoneChatQueued {
        room: String,
    },
    /// An agent's `"$APEX_DECK_BIN" task start`: its work onto its own branch.
    TaskStart {
        room: String,
        bot: String,
        branch: String,
        #[serde(default)]
        repo: Option<String>,
    },
    TaskStatus {
        room: String,
        bot: String,
    },
    TaskDelegate {
        room: String,
        bot: String,
        turn: String,
        target: String,
        assignment: String,
    },
    /// An agent's `task run`: Deck runs a long command and wakes the agent with its result.
    TaskRun {
        room: String,
        bot: String,
        turn: String,
        cwd: String,
        argv: Vec<String>,
        #[serde(default)]
        env: Vec<(String, String)>,
    },
    MonitorAssign {
        workspace_id: String,
        cwd: String,
        host_id: String,
        text: String,
        #[serde(default)]
        files: Vec<String>,
        #[serde(default)]
        threads: Vec<String>,
        profile: apex_core::ParticipantConfig,
        #[serde(default)]
        only_if_absent: bool,
    },
    MonitorSourcesUpdate {
        workspace_id: String,
        cwd: String,
        host_id: String,
        conversation_id: String,
        #[serde(default)]
        files: Vec<String>,
        #[serde(default)]
        threads: Vec<String>,
        mode: String,
    },
    MonitorProfileUpdate {
        workspace_id: String,
        cwd: String,
        host_id: String,
        conversation_id: String,
        revision: u64,
        profile: ParticipantConfig,
    },
    MonitorMessage {
        workspace_id: String,
        text: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        host_id: Option<String>,
        #[serde(default)]
        conversation_id: Option<String>,
    },
    MonitorReact {
        workspace_id: String,
        message_id: String,
        emoji: String,
        enabled: bool,
        cwd: String,
        host_id: String,
        conversation_id: String,
    },
    MonitorConnect {
        workspace_id: String,
        cwd: String,
        host_id: String,
    },
    MonitorWatchSave {
        workspace_id: String,
        cwd: String,
        host_id: String,
        conversation_id: String,
        watch_revision: u64,
        text: String,
        #[serde(default)]
        files: Vec<String>,
        #[serde(default)]
        threads: Vec<String>,
        profile: ParticipantConfig,
        #[serde(default)]
        start: bool,
    },
    MonitorWatchStop {
        workspace_id: String,
        cwd: String,
        host_id: String,
        conversation_id: String,
    },
    MonitorPause {
        workspace_id: String,
        paused: bool,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        host_id: Option<String>,
        #[serde(default)]
        conversation_id: Option<String>,
    },
    MonitorCheckNow {
        workspace_id: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        host_id: Option<String>,
        #[serde(default)]
        conversation_id: Option<String>,
    },
    MonitorResolve {
        workspace_id: String,
        finding_id: String,
        status: String,
        #[serde(default)]
        snoozed_until: Option<u64>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        host_id: Option<String>,
        #[serde(default)]
        conversation_id: Option<String>,
    },
    ArtifactExport {
        name: String,
        contents: String,
        path: Option<String>,
    },
    PreviewProbe {
        address: String,
    },
    DataFolder {},
    EnvPresent {
        names: Vec<String>,
    },
    /// Where each named API key comes from on this machine. Never the key.
    ApiKeyStatus {
        names: Vec<String>,
    },
    ApiKeySave {
        name: String,
        key: String,
    },
    ApiKeyRemove {
        name: String,
    },
    /// The API providers set up on this machine, each with whether it has a key. Never the key.
    ProviderList {},
    /// Add a provider, or change the one called `id`.
    ProviderSave {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        name: String,
        base_url: String,
        needs_key: bool,
    },
    /// Take a provider off, with its key. Refused while a saved agent uses it, and
    /// while a thread does unless `anyway` is set.
    ProviderRemove {
        id: String,
        #[serde(default)]
        anyway: bool,
    },
    /// File a provider's key. The answer says only that there is one. `base_url` is
    /// the address the person was shown; the key is refused if it has changed.
    ProviderKeySet {
        id: String,
        base_url: String,
        key: crate::provider_connections::KeyText,
    },
    ProviderKeyRemove {
        id: String,
    },
    ProviderModels {
        id: String,
    },
    /// The coding tools here and whether each is signed in to a subscription. Never the login.
    ProviderLoginList {},
    /// Start signing a tool in. The answer has the page to open.
    ProviderLoginStart {
        tool: AgentTool,
        store: apex_adapters::provider_login::LoginStore,
    },
    ProviderLoginStatus {
        id: String,
    },
    /// Hand over the code that the tool's page showed.
    ProviderLoginSubmit {
        id: String,
        code: crate::provider_logins::CodeText,
    },
    ProviderLoginCancel {
        id: String,
    },
    RoomDelete {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirmation_token: Option<String>,
    },
    RoomDeletePreview {
        id: String,
    },
    SubThreadCreate {
        parent_id: String,
        id: String,
        #[serde(default)]
        title: Option<String>,
        /// The agent reply to start from, by transcript index. Sent with
        /// `from_origin_seq` or not at all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_seq: Option<usize>,
        /// That reply's `originSeq` (or `seq` when it has none), so a reply that moved is caught.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_origin_seq: Option<usize>,
    },
    /// An agent's own command line reading the parent of its sub-thread.
    ThreadParentRead {
        room: String,
        bot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recent: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    LinkedThreadQuery {
        source_id: String,
        target_id: String,
        question: String,
    },
    StartupFolders {},
    AgentsDetect {},
    ListToolServers {
        room: String,
        agent: String,
    },
    ToolInventory {
        room: String,
        agent: String,
    },
    RefreshToolServers {
        room: String,
        agent: String,
    },
    PtySpawn {
        id: String,
        agent: Option<String>,
        cwd: Option<String>,
        #[serde(default)]
        name: Option<String>,
        cols: u16,
        rows: u16,
    },
    PtyList {
        #[serde(default)]
        query: Option<String>,
    },
    PtyRename {
        id: String,
        name: String,
    },
    PtyAttach {
        id: String,
    },
    PtyWrite {
        id: String,
        data: String,
    },
    PtyResize {
        id: String,
        cols: u16,
        rows: u16,
    },
    PtyKill {
        id: String,
    },
    CodeRunStart {
        id: String,
        command: String,
        #[serde(default)]
        cwd: Option<String>,
    },
    CodeRunStop {
        id: String,
    },
    RoomDiff {
        id: String,
    },
    RoomGitStatus {
        id: String,
    },
    RoomReplyDecision {
        id: String,
    },
    RoomReplyDecisionDismiss {
        id: String,
        key: String,
    },
    /// Pull request cards under an assistant's recent replies.
    PersonalShipOffers {
        assistant_id: String,
    },
    PersonalHome {
        assistant_id: String,
    },
    PersonalWatchSet {
        assistant_id: String,
        request_id: String,
        watch_id: String,
        on: bool,
    },
    PersonalProposalDecide {
        assistant_id: String,
        message_id: String,
        accept: bool,
    },
    PersonalAdminTrustSet {
        assistant_id: String,
        trust: crate::personal_admin::AdminTrustTier,
    },
    PersonalAdminExecute {
        assistant_id: String,
        #[serde(default)]
        event_id: Option<String>,
        #[serde(flatten)]
        call: crate::personal_admin::AdminToolCall,
    },
    PersonalAdminUndo {
        assistant_id: String,
        receipt_id: String,
    },
    /// The Ship it tap on such a card, for the commit it showed.
    PersonalShip {
        assistant_id: String,
        pr: u64,
        repo: String,
        head: String,
    },
    RoomThreadGitAction {
        id: String,
        action: crate::thread_git::ThreadGitAction,
    },
    RoomGitAction {
        id: String,
        action: crate::git_changes::Action,
    },
    RoomFork {
        source: String,
        target: String,
        upto: Option<usize>,
    },
    /// A thread's snapshot made into a new room here: a fork to this machine, or a thread moved before it started.
    /// With `replace`, a room already called `id` here is written over in one step and then closed, as when a thread that hasn't started moves to another folder.
    RoomImport {
        id: String,
        snapshot: RoomSnapshot,
        cwd: Option<String>,
        replace: Option<bool>,
        #[serde(default)]
        expected_room_revision: Option<u64>,
    },
    ExportThread {
        file_name: String,
        contents: String,
    },
    /// The desktop sends raw bytes; over the wire `data` is base64.
    SaveAttachment {
        room: String,
        name: String,
        data: String,
    },
    CopyAttachment {
        room: String,
        path: String,
    },
    GenerateImage {
        room: String,
        provider: String,
        prompt: String,
    },
    /// One of the person's AIs writes a name and persona for a new agent. Nothing is saved.
    PersonaDraft {
        writer: ParticipantConfig,
        idea: String,
        #[serde(default)]
        taken: Vec<String>,
    },
    /// `{skills: [{id, title, description, mine}], skipped: [{folder, why}], agentsLoad}`.
    SkillsList {},
    /// One skill in full, bundled or the person's own.
    SkillRead { id: String },
    /// Save a new skill, or with `id` replace one of the person's own.
    SkillSave {
        #[serde(default)]
        id: Option<String>,
        skill: crate::skills::SkillInput,
    },
    SkillDelete { id: String },
    /// Copy a skill to this machine's Downloads folder; returns where it went.
    SkillExport { id: String },
    /// One of the person's AIs drafts or redrafts a skill. Nothing is saved.
    SkillDraft {
        writer: ParticipantConfig,
        request: crate::skill_draft::SkillBrief,
    },
    /// Try an unsaved skill on a prompt; returns the reply. Nothing is saved.
    SkillTest {
        tester: ParticipantConfig,
        skill: crate::skills::SkillInput,
        prompt: String,
    },
    /// Whether agents may look up and load skills themselves.
    SettingsSkillsSet { agents_load: bool },
    /// `"$APEX_DECK_BIN" skill`: an agent looks up skills. Only from this machine.
    AgentSkill {
        room: String,
        bot: String,
        tool: String,
        #[serde(default)]
        args: Value,
    },
    /// Without an offset, returns base64. With one, returns a bounded page { data, total }.
    ReadAttachment {
        path: String,
        #[serde(default)]
        offset: Option<u64>,
    },
    /// `by` is the bot that made it, for the Library.
    ImportReplyImage {
        room: String,
        path: String,
        by: Option<String>,
    },
    LibraryList {},
    LibraryRemove {
        file: String,
    },
    LibraryRename {
        file: String,
        name: String,
    },
    RoomMount {
        id: String,
        cwd: String,
    },
    FolderAccept {
        path: String,
        who: Option<String>,
    },
    FolderWithdraw {
        path: String,
    },
    TrustStatus {},
    RoomCreate {
        id: String,
        participants: WorkParticipants,
        options: RoomOptions,
        cwd: Option<String>,
    },
    ChatProfiles {},
    ChatList {},
    ProjectList {},
    ProjectTriageFeedback {
        #[serde(flatten)]
        feedback: crate::triage::Feedback,
    },
    ProjectTriageQueue {
        root: String,
    },
    ProjectTriageReviewers {
        root: String,
        repository: String,
        number: u64,
        base_head: String,
        head: String,
    },
    ProjectTriageDispatchReview {
        root: String,
        repository: String,
        number: u64,
        base_head: String,
        head: String,
        reviewer: String,
        #[serde(default)]
        body: String,
    },
    ProjectTriageDiff {
        root: String,
        repository: String,
        number: u64,
        base_head: Option<String>,
        head: String,
    },
    ProjectTriageReview {
        root: String,
        repository: String,
        number: u64,
        base_head: Option<String>,
        head: String,
        event: crate::triage::ReviewEvent,
        body: String,
    },
    ProjectTriageMerge {
        root: String,
        repository: String,
        number: u64,
        base_head: String,
        head: String,
    },
    ProjectTriageReady {
        root: String,
        repository: String,
        number: u64,
        base_head: String,
        head: String,
    },
    ProjectAdd {
        path: String,
        #[serde(default)]
        name: Option<String>,
    },
    ProjectRename {
        path: String,
        name: String,
    },
    ProjectRemove {
        path: String,
    },
    ChatCreate {
        id: String,
        participants: Vec<crate::chat_bots::ChatBotRequest>,
        options: RoomOptions,
        #[serde(default)]
        title: Option<String>,
    },
    RoomSetTrashed {
        id: String,
        trashed: bool,
    },
    ChatUpdateMeta {
        id: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        archived: Option<bool>,
        #[serde(default)]
        moved_to: Option<Option<crate::storage::ChatMovedTo>>,
    },
    ChatAddParticipant {
        id: String,
        participant: crate::chat_bots::ChatBotRequest,
    },
    ChatUpdateParticipant {
        id: String,
        participant: ParticipantId,
        patch: crate::chat_bots::ChatBotPatch,
    },
    ChatRemoveParticipant {
        id: String,
        participant: ParticipantId,
    },
    ChatImport {
        id: String,
        #[serde(alias = "move_id")]
        move_id: String,
        #[serde(default)]
        title: Option<String>,
        participants: Vec<crate::chat_bots::ChatBotRequest>,
        entries: Vec<apex_core::Message>,
        #[serde(default)]
        options: RoomOptions,
    },
    ChatMessageClaim {
        id: String,
        #[serde(alias = "client_message_id")]
        client_message_id: String,
    },
    ChatMergeHistory {
        id: String,
        entries: Vec<apex_core::Message>,
    },
    /// Turn a chat into a Work thread in one store write. The phone picks both
    /// ids up front so a retried request lands on the same Work room instead of
    /// making a second one.
    ChatPromote {
        /// The chat being promoted. Must be `Kind::Chat`.
        source: String,
        /// Id for the new Work room, chosen by the caller.
        target: String,
        /// Folder the Work room runs in: absolute, existing, owned by this
        /// machine's user, and never inside the app's own data folder.
        cwd: String,
        /// Copy history through this message index (inclusive). All messages
        /// when absent.
        #[serde(default)]
        upto: Option<usize>,
        /// Bot id -> Access for the Work room. A bot left out gets `read`,
        /// because a chat is talk-only and read is the smallest step up.
        #[serde(default)]
        access: Option<BTreeMap<String, Access>>,
        /// Repeat the same request (app closed mid-move, retry) and get the
        /// same Work room back instead of a second one.
        #[serde(default)]
        request_id: Option<String>,
    },
    /// Fence off an unconfirmed `chat_promote` so the phone can start a
    /// different one: the reply says the move already happened, or that this
    /// request id will now be refused.
    ChatPromoteAbandon { source: String, #[serde(alias = "request_id")] request_id: String },
    RoomState { id: String },
    RoomPost {
        id: String,
        text: String,
        #[serde(default, alias = "interactive_answers")]
        interactive_answers: Option<bool>,
        #[serde(default, alias = "client_message_id")]
        client_message_id: Option<String>,
        #[serde(default)]
        skills: Vec<String>,
    },
    /// Unattended print-mode (`apex -p`) turn. Access is enforced inside the daemon.
    PrintTurn {
        #[serde(default)]
        folder: Option<String>,
        #[serde(default)]
        thread: Option<String>,
        #[serde(default)]
        agent: Option<String>,
        prompt: String,
        #[serde(default)]
        grant: Option<String>,
        #[serde(default)]
        allow: Vec<String>,
        #[serde(default, alias = "client_turn_id")]
        client_turn_id: Option<String>,
    },
    RoomTargets {
        id: String,
        text: String,
    },
    PrintGrantCreate {
        #[serde(flatten)]
        input: crate::print_grants::CreatePrintGrant,
    },
    PrintGrantRevoke {
        id: String,
    },
    PrintGrantList {},
    RoomRefreshPlans { id: String },
    RoomApplyAccess { id: String, participant: ParticipantId },
    RoomPostTo {
        id: String,
        text: String,
        targets: Vec<ParticipantId>,
        #[serde(default)]
        respect_participant_holds: bool,
        #[serde(default, alias = "keep_default")]
        keep_default: bool,
        #[serde(default, alias = "interactive_answers")]
        interactive_answers: Option<bool>,
        #[serde(default, alias = "client_turn_id")]
        client_turn_id: Option<String>,
        #[serde(default, alias = "max_bot_hops")]
        max_bot_hops: Option<usize>,
        #[serde(default, alias = "client_message_id")]
        client_message_id: Option<String>,
        #[serde(default)]
        decision_key: Option<String>,
        #[serde(default)]
        skills: Vec<String>,
        // Start a stopped or finished job again with this message, if it still
        // has this many attempts.
        #[serde(default)]
        reopen_after_attempts: Option<usize>,
    },
    /// Work-thread participant Stop, with a hold shared by modern clients.
    RoomHoldPause {
        id: String,
        participant: ParticipantId,
    },
    /// Fixed-recipient typed Work send. The host decides whether to hold it.
    RoomHoldPost {
        id: String,
        participant: ParticipantId,
        message_id: String,
        text: String,
        #[serde(default)]
        interactive_answers: Option<bool>,
        #[serde(default)]
        keep_default: bool,
        #[serde(default)]
        skills: Vec<String>,
    },
    RoomHoldResume {
        id: String,
        participant: ParticipantId,
        pause_id: String,
    },
    RoomHoldEdit {
        id: String,
        participant: ParticipantId,
        pause_id: String,
        message_id: String,
        text: String,
    },
    RoomHoldRemove {
        id: String,
        participant: ParticipantId,
        pause_id: String,
        message_id: String,
    },
    PostCapabilities {},
    VoiceCapabilities {},
    RoomStopRequest {
        id: String,
        participant: ParticipantId,
        #[serde(alias = "client_turn_id")]
        client_turn_id: String,
    },
    RoomTurn {
        id: String,
        participants: Vec<ParticipantId>,
        hops: Option<usize>,
        #[serde(default, alias = "interactive_answers")]
        interactive_answers: Option<bool>,
    },
    RoomStop {
        id: String,
        participant: Option<ParticipantId>,
        // Steer in a job's thread: how many attempts the job had. Its workers
        // stop for the next message, and the job itself isn't cancelled.
        #[serde(default)]
        steer_attempt: Option<usize>,
    },
    RoomDecide {
        id: String,
        request: String,
        approve: bool,
        always: Option<bool>,
        skip: Option<Vec<String>>,
    },
    RoomSetPlan {
        id: String,
        on: bool,
    },
    RoomAnswer {
        id: String,
        request: String,
        answers: Option<Vec<Vec<String>>>,
    },
    RoomForgetAllowed {
        id: String,
        rule: AllowedRule,
    },
    RoomSetOptions {
        id: String,
        options: RoomOptions,
    },
    RoomAddParticipant {
        id: String,
        participant: ParticipantConfig,
    },
    RoomUpdateParticipant {
        id: String,
        participant: ParticipantConfig,
        #[serde(default)]
        base: Option<ParticipantConfig>,
        #[serde(default, alias = "old_level")]
        old_level: Option<Access>,
        #[serde(default)]
        folder: Option<String>,
    },
    RoomRemoveParticipant {
        id: String,
        participant: ParticipantId,
    },
    /// Stop an agent copy if it is working and take it out of the thread.
    /// Its branch, pull request and folders stay. Copies only.
    RoomDismissAgentCopy {
        id: String,
        participant: ParticipantId,
    },
    RoomClear {
        id: String,
    },
    RoomRewind {
        id: String,
        upto: usize,
    },
    RoomRevertPlan {
        id: String,
        at: usize,
        bot: Option<ParticipantId>,
    },
    RoomRevert {
        id: String,
        at: usize,
        bot: Option<ParticipantId>,
        chat: bool,
        files: Vec<String>,
    },
    RoomPin {
        id: String,
        fact: String,
    },
    RoomUnpin {
        id: String,
        index: usize,
    },
    RoomCompact {
        id: String,
    },
    RoomCurate {
        id: String,
    },
    RoomCurateUndo {
        id: String,
    },
    RoomClose {
        id: String,
    },
    ApiModels {
        base_url: String,
        api_key_env: Option<String>,
    },
    ApiBalance {
        base_url: String,
        api_key_env: Option<String>,
    },
    ApiQuote {
        base_url: String,
        api_key_env: Option<String>,
        model: String,
        #[serde(default)]
        media: Option<apex_core::MediaSettings>,
    },
    ModelMetrics {
        model: String,
        efforts: Vec<String>,
        #[serde(default)]
        current: Option<String>,
        local: bool,
    },
    AgentModels {
        tool: AgentTool,
    },
    RoomBotModels {
        room: String,
        participant: ParticipantId,
    },
    AgentBotModels {
        participant: ParticipantId,
    },
    RoomBotBalance {
        room: String,
        participant: ParticipantId,
    },
    RoomPlanReset {
        room: String,
        tool: AgentTool,
        #[serde(default)]
        credit: Option<String>,
        #[serde(default)]
        key: Option<String>,
        /// The mark the credit was shown with.
        #[serde(default)]
        account: Option<String>,
    },
    UsageSnapshot {},
    UsagePlanReset {
        tool: AgentTool,
        #[serde(default)]
        credit: Option<String>,
        #[serde(default)]
        key: Option<String>,
        /// The mark the credit was shown with.
        #[serde(default)]
        account: Option<String>,
    },
    AutoResetsGet {},
    AutoResetsSet {
        enabled: bool,
    },
    /// Put away the first-use notice, results, or both.
    AutoResetsSeen {
        #[serde(default)]
        notice: bool,
        #[serde(default)]
        results: Vec<String>,
    },
    FinanceSnapshot {},
    FinanceKeysSave {
        client_id: String,
        secret: String,
    },
    FinanceKeysRemove {},
    FinanceLinkBegin {
        #[serde(default)]
        host_browser: bool,
        /// Ask Plaid to finish on Deck's fixed in-app address so an in-app
        /// sheet or window can close itself. Old clients omit it.
        #[serde(default)]
        in_app_return: bool,
    },
    FinanceLinkComplete {
        link_token: String,
    },
    FinanceLinkExchange {
        public_token: String,
        #[serde(default)]
        institution_id: Option<String>,
        #[serde(default)]
        institution_name: Option<String>,
    },
    FinanceSync {
        #[serde(default)]
        item_id: Option<String>,
    },
    FinanceItemUnlink {
        item_id: String,
    },
    OpenTarget {
        target: String,
        cwd: Option<String>,
        reveal: Option<bool>,
    },
    WorkspaceRead {
        target: String,
        cwd: Option<String>,
    },
    PathsExist {
        targets: Vec<String>,
        cwd: Option<String>,
    },
    FolderList {
        path: Option<String>,
    },
    FolderCreate {
        parent: Option<String>,
        name: String,
    },
    FileRead {
        root: String,
        path: String,
    },
    FileFind {
        root: String,
        query: String,
    },
    FileSearch {
        root: String,
        query: String,
        case_sensitive: bool,
        folder: Option<String>,
    },
    /// Mark this connection as allowed to search. Protected: the proof is
    /// checked per kind of connection before this runs (see `policy`).
    SearchOpen {},
    /// Refused unless this connection holds a live grant from `search_open`.
    Search {
        #[serde(flatten)]
        request: crate::search::SearchRequest,
    },
    /// Cancels only this connection's own request in `lane`.
    SearchCancel {
        lane: crate::search::SearchLane,
    },
    FileCreate {
        root: String,
        parent: String,
        name: String,
        folder: bool,
    },
    FileWrite {
        root: String,
        path: String,
        text: String,
        expected: Option<String>,
    },
    DesignRead {
        path: String,
        cwd: String,
    },
    DesignSave {
        path: String,
        cwd: String,
        expected: Option<String>,
        source: String,
    },
    FileRename {
        root: String,
        path: String,
        name: String,
    },
    FileDuplicate {
        root: String,
        path: String,
    },
    FileTrash {
        root: String,
        path: String,
    },
    WorktreeManaged {},
    WorktreeList {
        path: String,
    },
    BotCopiesSetCheck {
        root: String,
        cmd: Option<String>,
    },
    WorktreeAdd {
        path: String,
        branch: String,
        new_branch: bool,
        base: Option<String>,
        folder: Option<String>,
    },
    WorktreeRemove {
        path: String,
        worktree: String,
        force: bool,
    },
    WorktreeForget {
        path: String,
        worktree: String,
        force: bool,
    },
    WorktreePrune {
        path: String,
    },
    RoomRunnerStart {
        #[serde(flatten)]
        input: crate::runner::service::RunnerStartInput,
    },
    RoomRunnerAction {
        #[serde(flatten)]
        input: crate::runner::service::RunnerActionInput,
    },
    RoomRunnerState {
        id: String,
    },
    RoomRunnersList {},
    /// Every thread's active `task run` background commands, keyed by room id.
    RoomBackgroundCommandsList {},
    /// Every thread's pending approvals (IDs only), keyed by room id.
    RoomApprovalsList {},
    QuitHeard {
        request: u64,
    },
    /// Confirms the quit; the shell that owns the window does the exiting.
    QuitApp {},
    ModRead {
        dir: String,
    },
    ModInstall {
        source: String,
    },
    ModProcessRun {
        argv: Vec<String>,
        cwd: Option<String>,
        stdin: Option<String>,
        timeout_ms: Option<u64>,
    },
    ModHttpFetch {
        url: String,
        method: Option<String>,
        headers: Option<HashMap<String, String>>,
        body: Option<String>,
    },
    ModFsWrite {
        path: String,
        text: String,
    },
    ModFsStat {
        path: String,
        resolve: Option<bool>,
    },
    ModEnvGet {
        name: String,
    },
}

/// What `Command::policy` answers for one command. Both bits are decided
/// per variant, so adding a command means writing them down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Needs a provenance receipt from the installed UI before the host runs it.
    pub provenance: bool,
    /// May be submitted by the Linux terminal app over the local socket
    /// (after the jail's boot probe passed; see `local_linux_cli_admitted`).
    pub linux_cli: bool,
}

impl Policy {
    pub const OPEN: Policy = Policy { provenance: false, linux_cli: false };
    pub const PROTECTED: Policy = Policy { provenance: true, linux_cli: false };
    pub const OPEN_TERMINAL: Policy = Policy { provenance: false, linux_cli: true };
    pub const PROTECTED_TERMINAL: Policy = Policy { provenance: true, linux_cli: true };
}

impl Command {
    fn from_device_json(intent: Value, peer: &str, revision: u64) -> Result<Self, String> {
        let mut command = Self::from_json(intent)?;
        if let Self::PersonalMachineService { endpoint, .. } | Self::PersonalMachineCopy { endpoint, .. }
            | Self::PersonalProjectBridge { endpoint, .. } | Self::PersonalProjectRequest { endpoint, .. }
            | Self::DeckViewerPhone { endpoint, .. } = &mut command {
            *endpoint = Some(peer.to_owned());
        }
        if let Self::PersonalTransfer { endpoint, .. } | Self::PersonalCreate { creator: endpoint, .. } = &mut command {
            *endpoint = Some(crate::owner_transfer::DevicePeer { id: peer.to_owned(), revision });
        }
        Ok(command)
    }

    /// How the host admits this command. Every variant is named here on
    /// purpose, with no catch-all arm: a new command does not compile until
    /// someone has decided both answers for it. "Open" is a decision, never
    /// a default. (The device tier lives in `apex-daemon`'s `authority.rs`,
    /// which is exhaustive in the same way.)
    pub fn policy(&self) -> Policy {
        use Command::*;
        match self {
            // Even on Linux, grant administration requires the exact signed
            // receipt. The same-user terminal/jail exception is insufficient.
            PrintGrantCreate { .. } | PrintGrantRevoke { .. } => Policy::PROTECTED,
            PrintGrantList {} => Policy::OPEN,
            AlfredSelection { .. } | DeckViewerOffer { .. } => Policy::PROTECTED,
            DeckViewerDesktop { .. } | DeckViewerPhone { .. } => Policy::OPEN,
            // Protected, and the Linux terminal app may submit them (room-scoped,
            // see `local_linux_cli_room`).
            ProviderSetupBegin { .. }
            | AgentProfileSave { .. }
            | RoomImport { .. }
            | RoomCreate { .. }
            | RoomSetTrashed { .. }
            | RoomDecide { .. }
            | RoomSetPlan { .. }
            | RoomAnswer { .. }
            | RoomSetOptions { .. }
            | RoomAddParticipant { .. }
            | RoomUpdateParticipant { .. }
            | RoomRemoveParticipant { .. }
            | RoomRunnerStart { .. }
            | RoomRunnerAction { .. } => Policy::PROTECTED_TERMINAL,
            // The terminal app may send these without a receipt: a plain post,
            // read-only print turn, and bounded attachment bytes into one thread.
            SaveAttachment { .. } | RoomPost { .. } | PrintTurn { .. } => Policy::OPEN_TERMINAL,
            // Protected: changes what a bot may do, acts for the person, spends,
            // or rewrites a ledger. Needs a receipt from the installed UI (or the
            // broker's device path); a bare same-user socket is refused.
            BackendStop { .. }
            | AssistantMessage { .. }
            | AssistantTaskAction { .. }
            | ProjectTaskLifecycle { .. }
            | LegacyImportApply { .. }
            | ProjectMemorySave { .. }
            | ProjectMemoryForget { .. }
            | ProjectMemoryStage { .. }
            | ProjectMemoryPromote { .. }
            | PersonalCreate { .. }
            | PersonalProjectDelegate { .. }
            | PersonalProjectDelegateUi { .. }
            | PersonalProjectProposeUi { .. }
            | PersonalSend { .. }
            | PersonalSendChecked { .. }
            | PersonalDecideAlways { .. }
            | PersonalChatReplyChecked { .. }
            | PersonalDecideChecked { .. }
            | PersonalDecide { .. }
            | PersonalTransfer { .. }
            | PersonalArchive { .. }
            | PersonalTaskLifecycle { .. }
            | PersonalTodo { .. }
            | PersonalReplyCancel { .. }
            | PersonalCancelChecked { .. }
            | PersonalCancel { .. }
            | PersonalPause { .. }
            | PersonalScheduleCancel { .. }
            | PersonalHandoffSelect { .. }
            | PersonalHandoffControl { .. }
            | PersonalAvatarGenerate { .. }
            | PersonalAvatarCancel { .. }
            | PersonalWorkspaceConfigure { .. }
            | PersonalConfigure { .. }
            | PersonalPermissionSet { .. }
            | PersonalRuleAdd { .. }
            | PersonalRuleRemove { .. }
            | PersonalMemoryAdd { .. }
            | PersonalMemoryCorrect { .. }
            | PersonalMemoryForget { .. }
            | PersonalMachineService { .. }
            | PersonalMachineCopy { .. }
            | PersonalProjectBridge { .. }
            | PersonalProjectRequest { .. }
            | PersonalMachineLink { .. }
            | PersonalMachineUnlink { .. }
            | PersonalMachineClaim { .. }
            | PersonalMachineAllow { .. }
            | PersonalBrowserSession { .. }
            | ComputerSetup { .. }
            | ComputerSetEnabled { .. }
            | ComputerSetAppPrompts { .. }
            | ComputerSetActionLabels { .. }
            | RoomThreadGitAction { .. }
            | PersonalShip { .. }
            | PersonalAdminTrustSet { .. }
            | PersonalWatchSet { .. }
            | PersonalProposalDecide { .. }
            | PersonalAdminExecute { .. }
            | PersonalAdminUndo { .. }
            | RoomFork { .. }
            | RoomMount { .. }
            | ChatPromote { .. }
            | RoomForgetAllowed { .. }
            | PersonalSendblueConfigure { .. }
            | PersonalSendblueTest { .. }
            | PersonalSendblueDisconnect { .. } => Policy::PROTECTED,
            // Search returns text from every thread, so opening it needs the
            // same proof as acting for the person. It is not on the terminal
            // surface: a same-user socket peer on Linux (SSH, the terminal
            // app, a Full-access agent) cannot open it; a paired device can.
            ProjectTriageFeedback { .. }
            | ProjectTriageQueue { .. }
            | ProjectTriageDiff { .. }
            | ProjectTriageReview { .. }
            | ProjectTriageReviewers { .. }
            | ProjectTriageDispatchReview { .. }
            | ProjectTriageMerge { .. }
            | ProjectTriageReady { .. }
            | SearchOpen { .. }
            | SubThreadCreate { .. }
            | LinkedThreadQuery { .. }
            | RefreshToolServers { .. } => Policy::PROTECTED,
            // Open at this gate, and useless without a grant: the search
            // module refuses both before any store is read.
            Search { .. } | SearchCancel { .. } => Policy::OPEN,
            // Open: reads, this Mac's own desktop plumbing, chat-room posts and
            // anything the device tier alone governs.
            // Provenance
            ProvenanceExecute { .. } => Policy::OPEN,
            // Session
            SessionLoad { .. } | SessionSave { .. } | SessionSaveLayout { .. } | SettingsLoad { .. } | SettingsSave { .. } | SettingsCodeModeSet { .. } | SettingsReplySuggestionsSet { .. } | SettingsTelemetryLayerSet { .. } | SettingsAgentsOpenPullRequestsSet { .. } | SettingsAutoCompactSet { .. } | SettingsAgentCopiesSet { .. } => Policy::OPEN,
            // Agent
            AgentProfileList { .. }
            | AgentsDetect { .. }
            | PersonaDraft { .. }
            | SkillsList { .. }
            | SkillRead { .. }
            | SkillSave { .. }
            | SkillDelete { .. }
            | SkillExport { .. }
            | SkillDraft { .. }
            | SkillTest { .. }
            | SettingsSkillsSet { .. }
            | AgentSkill { .. }
            | ModelMetrics { .. }
            | AgentModels { .. }
            | AgentBotModels { .. } => Policy::OPEN,
            // Artifacts
            ArtifactsLoad { .. }
            | ArtifactsSave { .. }
            | AnswersLoad { .. }
            | AnswerSave { .. }
            | ArtifactExport { .. } => Policy::OPEN,
            // Room
            RoomSteps { .. }
            | RoomDelete { .. }
            | RoomDeletePreview { .. }
            | ListToolServers { .. }
            | ToolInventory { .. }
            | RoomDiff { .. }
            | RoomGitStatus { .. }
            | RoomGitAction { .. }
            | RoomState { .. }
            | RoomReplyDecision { .. }
            | RoomReplyDecisionDismiss { .. }
            | PersonalShipOffers { .. }
            | PersonalHome { .. }
            | RoomTargets { .. }
            | RoomRefreshPlans { .. }
            | RoomApplyAccess { .. }
            | RoomPostTo { .. }
            | PostCapabilities { .. }
            | VoiceCapabilities { .. }
            | RoomHoldPause { .. }
            | RoomHoldPost { .. }
            | RoomHoldResume { .. }
            | RoomHoldEdit { .. }
            | RoomHoldRemove { .. }
            | RoomStopRequest { .. }
            | RoomTurn { .. }
            | RoomStop { .. }
            | RoomClear { .. }
            | RoomRewind { .. }
            | RoomRevertPlan { .. }
            | RoomRevert { .. }
            | RoomPin { .. }
            | RoomUnpin { .. }
            | RoomCompact { .. }
            | RoomCurate { .. }
            | RoomCurateUndo { .. }
            | RoomClose { .. }
            | RoomBotModels { .. }
            | RoomBotBalance { .. }
            | RoomPlanReset { .. }
            | RoomRunnerState { .. }
            | RoomRunnersList {}
            | RoomBackgroundCommandsList {}
            | RoomApprovalsList {}
            | RoomDismissAgentCopy { .. }
            | UsageSnapshot { .. }
            | UsagePlanReset { .. }
            | AutoResetsGet { .. }
            | AutoResetsSet { .. }
            | AutoResetsSeen { .. }
            | FinanceSnapshot { .. }
            | FinanceKeysSave { .. }
            | FinanceKeysRemove { .. }
            | FinanceLinkBegin { .. }
            | FinanceLinkComplete { .. }
            | FinanceLinkExchange { .. }
            | FinanceSync { .. }
            | FinanceItemUnlink { .. } => Policy::OPEN,
            // Monitor
            MonitorList { .. }
            | MonitorGet { .. }
            | MonitorSuggestSources { .. }
            | MonitorAssign { .. }
            | MonitorSourcesUpdate { .. }
            | MonitorProfileUpdate { .. }
            | MonitorMessage { .. }
            | MonitorReact { .. }
            | MonitorConnect { .. }
            | MonitorWatchSave { .. }
            | MonitorWatchStop { .. }
            | MonitorPause { .. }
            | MonitorCheckNow { .. }
            | MonitorResolve { .. } => Policy::OPEN,
            // Assistant
            AssistantHandoffPrepare { .. }
            | AssistantOverview { .. }
            | AssistantTasksList { .. } => Policy::OPEN,
            // Legacy
            LegacyImportPreview { .. } | LegacyImportHistory { .. } => Policy::OPEN,
            // Project
            ProjectMemoryList { .. }
            | ProjectList { .. }
            | ProjectAdd { .. }
            | ProjectRename { .. }
            | ProjectRemove { .. } => Policy::OPEN,
            // Personal
            PersonalList { .. }
            | PersonalGet { .. }
            | PersonalWorkerHealth { .. }
            | PersonalSteps { .. }
            | PersonalReact { .. }
            | PersonalApprovalOptions { .. }
            | PersonalConversationNew { .. }
            | PersonalHandoffOptions { .. }
            | PersonalHandoffQuestion { .. }
            | PersonalAvatarOptions { .. }
            | PersonalAvatarStatus { .. }
            | PersonalAvatarAsset { .. }
            | PersonalNoticesSeen { .. }
            | PersonalPushInfo { .. }
            | PersonalPushRegister { .. }
            | PersonalMachineResult { .. }
            | PersonalMachineAllowed { .. }
            | PersonalExecuteLocal { .. }
            | PersonalConnectors { .. }
            | PersonalBrowserView { .. }
            | PersonalBrowserTakeOver { .. }
            | PersonalBrowserInput { .. }
            | PersonalSendblueStatus { .. } => Policy::OPEN,
            // Browser
            BrowserTabs { .. }
            | BrowserTabOpen { .. }
            | BrowserTabClose { .. }
            | BrowserTabControl { .. }
            | BrowserTabShare { .. }
            | BrowserTabFrame { .. }
            | BrowserTabInput { .. }
            | BrowserTabResize { .. }
            | BrowserTabUpload { .. }
            | BrowserTabStop { .. } => Policy::OPEN,
            // Computer
            ComputerStatus { .. }
            | ComputerSetCursorOverlay { .. }
            | ComputerSetCursorImage { .. }
            | ComputerResetCursorOverlay { .. } => Policy::OPEN,
            // Phone
            PhoneStatus { .. }
            | PhoneStart { .. }
            | PhoneStop { .. }
            | PhoneView { .. }
            | PhoneHuman { .. }
            | PhoneDevices { .. }
            | PhoneControl { .. }
            | PhoneGiveBack { .. }
            | PhoneBot { .. }
            | PhoneChatQueued { .. } => Policy::OPEN,
            // Task branches: an agent's own command line, like the phone's
            TaskStart { .. } | TaskStatus { .. } | TaskDelegate { .. } | TaskRun { .. }
            | ThreadParentRead { .. } => {
                Policy::OPEN
            }
            // Local
            PreviewProbe { .. } | TrustStatus { .. } | OpenTarget { .. } => Policy::OPEN,
            // Api
            DataFolder { .. }
            | EnvPresent { .. }
            | ApiKeyStatus { .. }
            | ApiKeySave { .. }
            | ApiKeyRemove { .. }
            // Open, never protected: a receipt would keep the key in the journal.
            // What a phone may reach is held by `provider_connections`.
            | ProviderList { .. }
            | ProviderSave { .. }
            | ProviderRemove { .. }
            | ProviderKeySet { .. }
            | ProviderKeyRemove { .. }
            | ProviderModels { .. }
            | ProviderLoginList { .. }
            | ProviderLoginStart { .. }
            | ProviderLoginStatus { .. }
            | ProviderLoginSubmit { .. }
            | ProviderLoginCancel { .. }
            | ApiModels { .. }
            | ApiBalance { .. }
            | ApiQuote { .. } => Policy::OPEN,
            // File
            StartupFolders { .. }
            | FolderAccept { .. }
            | FolderWithdraw { .. }
            | WorkspaceRead { .. }
            | PathsExist { .. }
            | FolderList { .. }
            | FolderCreate { .. }
            | FileRead { .. }
            | FileFind { .. }
            | FileSearch { .. }
            | FileCreate { .. }
            | FileWrite { .. }
            | DesignRead { .. }
            | DesignSave { .. }
            | FileRename { .. }
            | FileDuplicate { .. }
            | FileTrash { .. }
            | WorktreeManaged {}
            | WorktreeList { .. }
            | BotCopiesSetCheck { .. }
            | WorktreeAdd { .. }
            | WorktreeRemove { .. }
            | WorktreeForget { .. }
            | WorktreePrune { .. } => Policy::OPEN,
            // Pty
            PtySpawn { .. }
            | PtyList { .. }
            | PtyRename { .. }
            | PtyAttach { .. }
            | PtyWrite { .. }
            | PtyResize { .. }
            | PtyKill { .. }
            | CodeRunStart { .. }
            | CodeRunStop { .. } => Policy::OPEN,
            // Library
            ExportThread { .. }
            | CopyAttachment { .. }
            | GenerateImage { .. }
            | ReadAttachment { .. }
            | ImportReplyImage { .. }
            | LibraryList { .. }
            | LibraryRemove { .. }
            | LibraryRename { .. } => Policy::OPEN,
            // Chat
            ChatProfiles { .. }
            | ChatList { .. }
            | ChatCreate { .. }
            | ChatUpdateMeta { .. }
            | ChatAddParticipant { .. }
            | ChatUpdateParticipant { .. }
            | ChatRemoveParticipant { .. }
            | ChatImport { .. }
            | ChatMessageClaim { .. }
            | ChatMergeHistory { .. }
            | ChatPromoteAbandon { .. } => Policy::OPEN,
            // Quit
            QuitHeard { .. } | QuitApp { .. } => Policy::OPEN,
            // Mod
            ModRead { .. }
            | ModInstall { .. }
            | ModProcessRun { .. }
            | ModHttpFetch { .. }
            | ModFsWrite { .. }
            | ModFsStat { .. }
            | ModEnvGet { .. } => Policy::OPEN,
        }
    }

    /// Whether this command needs a provenance receipt before it runs.
    pub fn requires_provenance(&self) -> bool {
        self.policy().provenance
    }

    /// Read a command from `{ "cmd", "args" }`. A command without arguments
    /// may leave `args` out.
    pub fn from_json(mut value: Value) -> Result<Command, String> {
        if let Value::Object(fields) = &mut value {
            // The signed envelope binds this delivery key. It is transport
            // metadata, not a field injected into strict command DTOs.
            fields.remove("provenanceRequestId");
            fields
                .entry("args")
                .or_insert_with(|| Value::Object(Default::default()));
        }
        serde_json::from_value(value).map_err(|e| e.to_string())
    }
}

/// The terminal app's typed actions: protected submissions plus bounded
/// thread-scoped attachment bytes. No arbitrary host-path copying or reads.
/// Never broker admin, device grants, pairing, personal assistant or updates.
/// Decided per variant in `Command::policy`.
/// Open elsewhere, but on Linux a local caller needs a paired device or the
/// installed window's broker receipt to run these, because they can raise
/// access (apex-daemon `authority::access_effect`). A receipt is extra proof,
/// never a substitute for one of the PROTECTED commands' own checks.
pub fn attested_on_linux(command: &Command) -> bool {
    matches!(
        command,
        Command::SessionSave { .. }
            | Command::SettingsSave { .. }
            | Command::FolderAccept { .. }
            | Command::SettingsCodeModeSet { .. }
            | Command::SettingsAgentCopiesSet { .. }
            | Command::SkillSave { .. }
            | Command::SkillDelete { .. }
            | Command::SettingsSkillsSet { .. }
            | Command::MonitorWatchSave { .. }
            | Command::ProviderSave { .. }
    )
}

/// What a consumed broker receipt may carry: the protected surface, the
/// Linux-attested saves above, and assistant-room posts.
fn receipt_admits(command: &Command) -> bool {
    command.requires_provenance()
        || attested_on_linux(command)
        || matches!(
            command,
            Command::RoomPost { .. } | Command::RoomPostTo { .. } | Command::RoomTurn { .. }
        )
}

pub fn local_linux_cli_surface(command: &Command) -> bool {
    command.policy().linux_cli
}

/// The room a terminal-surface command targets. Keep in step with
/// `local_linux_cli_surface`; the test below checks every room command.
fn local_linux_cli_room(command: &Command) -> Option<&str> {
    match command {
        Command::RoomPost { id, .. }
        | Command::RoomDecide { id, .. }
        | Command::RoomAnswer { id, .. }
        | Command::RoomSetPlan { id, .. }
        | Command::RoomAddParticipant { id, .. }
        | Command::RoomUpdateParticipant { id, .. }
        | Command::RoomRemoveParticipant { id, .. }
        | Command::RoomSetOptions { id, .. }
        | Command::RoomCreate { id, .. }
        | Command::RoomSetTrashed { id, .. }
        | Command::RoomImport { id, .. } => Some(id),
        Command::RoomRunnerStart { input } => Some(&input.id),
        Command::RoomRunnerAction { input } => Some(&input.id),
        Command::SaveAttachment { room, .. } => Some(room),
        Command::PrintTurn { thread, .. } => thread.as_deref(),
        _ => None,
    }
}

/// Only the recorded boot verdict counts. `linux_jail::state()` can say Works
/// just because bubblewrap is installed; that is not proof the jail holds.
#[cfg(unix)]
pub fn local_linux_cli_admitted() -> Result<(), String> {
    use apex_adapters::linux_jail::{recorded_probe_state, JailState};
    match recorded_probe_state() {
        Some(JailState::Works) => Ok(()),
        Some(JailState::Fails(why)) => Err(format!("The terminal app can't act on this Linux machine because the agent jail failed its startup check: {why}")),
        None => Err("The terminal app can't act on this Linux machine yet: the agent jail hasn't finished its startup check.".into()),
    }
}

/// The agent jail is a unix module; a same-user local caller is never admitted
/// through it elsewhere.
#[cfg(not(unix))]
pub fn local_linux_cli_admitted() -> Result<(), String> {
    Err("The terminal app can't act on this machine through the Linux agent jail: there is none here.".into())
}

fn reply<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| "The key store stopped answering.".to_string())?
}

/// Cancellation signal tied to a daemon client connection. Cancelled when the
/// client disconnects so in-flight admission (such as `print_turn`) aborts
/// instead of starting work after the caller has already exited.
#[derive(Debug, Default)]
pub struct SessionCancel {
    cancelled: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

impl SessionCancel {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn cancel(&self) {
        if !self
            .cancelled
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            self.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Register the waiter before checking `is_cancelled` so a
            // concurrent `cancel()` cannot slip between the check and `.await`.
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// Who is calling, as the transport knows it. None of these fields are ever read
/// from a command: the daemon supplies them, so no frame and no receipt can set them.
#[derive(Debug, Clone)]
pub struct Caller {
    pub capability: apex_core::GeneratedUiCapability,
    /// The daemon's id for the connection this command arrived on. `None` for
    /// an in-process call, which therefore can never hold a search grant.
    pub session: Option<Arc<str>>,
    /// Cancelled when the caller's connection closes. Always `None` for
    /// in-process calls.
    pub cancel: Option<Arc<SessionCancel>>,
}

impl Caller {
    /// A caller with no connection: `Host::call` and other in-process paths.
    pub fn in_process(capability: apex_core::GeneratedUiCapability) -> Self {
        Self {
            capability,
            session: None,
            cancel: None,
        }
    }
}

impl Host {
    /// Run `command` and answer with what the matching method returns, as JSON.
    pub async fn call(self: &Arc<Self>, command: Command) -> Result<Value, String> {
        self.call_with_client_capability(command, apex_core::GeneratedUiCapability::Unsupported)
            .await
    }

    /// An in-process call with a client capability and no connection.
    pub async fn call_with_client_capability(self: &Arc<Self>, command: Command, capability: apex_core::GeneratedUiCapability) -> Result<Value, String> {
        self.call_from(command, Caller::in_process(capability)).await
    }

    /// Session context is supplied by the authenticated transport, never from
    /// a command argument or durable room setting. This host does not execute UI.
    pub async fn call_from(self: &Arc<Self>, command: Command, caller: Caller) -> Result<Value, String> {
        #[cfg(feature="test-support")]
        if crate::test_support::isolated(self.data_dir())
            && !matches!(command, Command::PrintGrantCreate { .. } | Command::PrintGrantRevoke { .. }) {
            return self.dispatch_command(command,caller).await;
        }
        #[cfg(all(debug_assertions, feature = "dev-hmr"))]
        if crate::dev_hmr::is_registered(self.data_dir()) {
            if crate::dev_hmr::admits_command(&command) {
                return self.dispatch_command(command, caller).await;
            }
            return Err("Broker receipts and standalone backend stop are disabled in unprivileged Dev HMR mode.".into());
        }
        use Command::*;
        let needs_receipt = |command:&Command| -> Result<bool,String> {
            if command.requires_provenance() {
                return Ok(true);
            }
            match command {
                RoomPost{id,..}|RoomPostTo{id,..}|RoomTurn{id,..} => Ok(self.assistant_tasks.execution(id).map_err(|e|e.to_string())?.is_some()),
                _ => Ok(false),
            }
        };
        let mut source_key=None;
        let command = match command {
            ProvenanceExecute { receipt } => {
                let data_dir = self.data_dir().to_path_buf();
                let original = blocking(move || apex_provenance::io::consume(&receipt, &data_dir)).await?;
                source_key=Some(original.key);
                let command = Command::from_json(original.command)?;
                if !receipt_admits(&command) { return Err("Attested command is outside the protected submission surface".into()); }
                command
            }
            // A connection that reached this machine without a receipt (SSH,
            // the WebSocket token, the local socket) is told what would work.
            SearchOpen {} => return Err(if caller.session.is_some() { crate::search::SEARCH_NEEDS_PAIRING } else { crate::search::SEARCH_REFUSED }.into()),
            ProjectTriageFeedback { .. } | ProjectTriageQueue { .. } | ProjectTriageDiff { .. } | ProjectTriageReview { .. }
            | ProjectTriageReviewers { .. } | ProjectTriageDispatchReview { .. } | ProjectTriageMerge { .. } if caller.session.is_some() => {
                return Err(crate::triage::TRIAGE_NEEDS_PAIRING.into())
            }
            command if needs_receipt(&command)? => return Err("A protected provenance receipt from the installed Apex UI is required; local socket and CLI access do not establish human origin.".into()),
            command => command,
        };
        let result=self.dispatch_command(command,caller).await;
        if let Some(key)=source_key {
            let folder=self.data_dir().to_path_buf();
            let reason=result.as_ref().err().cloned();
            blocking(move||apex_provenance::io::finish(&folder,&key,reason.as_deref())).await
                .map_err(|e|format!("The command may have completed, but its protected outcome could not be recorded. Do not retry automatically: {e}"))?;
        }
        result
    }

    /// Called only with the peer ID from the daemon's authenticated iroh
    /// session. Ordinary local/CLI calls retain the public receipt gate above.
    pub async fn call_from_device(self: &Arc<Self>, intent: Value, endpoint: String, revision: u64, session: String, request_id: u64, capability: apex_core::GeneratedUiCapability) -> Result<Value, String> {
        let command = Command::from_device_json(intent.clone(), &endpoint, revision)?;
        if matches!(command, Command::PrintGrantCreate { .. } | Command::PrintGrantRevoke { .. } | Command::PrintGrantList {}) {
            return Err("Print grant management requires the local installed app or signed terminal.".into());
        }
        if matches!(command, Command::ProvenanceExecute { .. }) { return Err("A paired phone cannot execute desktop receipts".into()); }
        // Linux has no signed Mac broker. Preserve its existing public command
        // gate: ordinary reads/chat work, protected commands still need a receipt.
        // The session is the daemon's own id for this connection, the same one
        // the device receipt below is bound to.
        let caller = Caller { capability, session: Some(Arc::from(session.as_str())), cancel: None };
        if cfg!(target_os = "linux") {
            // The one exception: a chat becoming a Work thread. There is no
            // receipt to check here, so the machine's own folder list is the
            // authorization — see `apex-daemon allow-root`.
            if self.device_folder_command(&command)? {
                return self.dispatch_command(command, caller).await;
            }
            // The daemon already checked this device's full grant, and it's all a receipt would prove here.
            if matches!(command, Command::PersonalBrowserSession {}) {
                return self.dispatch_command(command, caller).await;
            }
            return self.call_from(command, caller).await;
        }
        #[cfg(feature="test-support")]
        if crate::test_support::isolated(self.data_dir()) { return self.dispatch_command(command, caller).await; }
        #[cfg(all(debug_assertions, feature = "dev-hmr"))]
        if crate::dev_hmr::is_registered(self.data_dir()) { return self.call_from(command, caller).await; }
        let assistant_room = match intent["args"]["id"].as_str() {
            Some(id) => self.assistant_tasks.execution(id).map_err(|e| e.to_string())?.is_some(),
            None => false,
        };
        let protected = command.requires_provenance() || (assistant_room && matches!(command, Command::RoomPost { .. } | Command::RoomPostTo { .. } | Command::RoomTurn { .. }));
        if !protected { return self.call_from(command, caller).await; }
        let folder = self.data_dir().to_path_buf();
        let receipt = blocking(move || apex_provenance::io::consume_device(&folder, &endpoint, &session, request_id, intent, assistant_room)).await?;
        let result = self.dispatch_command(command, caller).await;
        let folder = self.data_dir().to_path_buf();
        let reason = result.as_ref().err().cloned();
        blocking(move || apex_provenance::io::finish(&folder, &receipt.key, reason.as_deref())).await
            .map_err(|e| format!("The phone command may have completed, but its protected outcome could not be recorded. Do not retry automatically: {e}"))?;
        result
    }

    /// The Linux device route, after transport authentication. `check` is
    /// supplied by the daemon, never deserialized from the command, and reads
    /// the current grant, trust epoch and confinement state again at mutation.
    pub async fn call_from_confined_device(
        self: &Arc<Self>, intent: Value, caller: Caller, endpoint: String, revision: u64,
        check: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    ) -> Result<Value, String> {
        let command = Command::from_device_json(intent, &endpoint, revision)?;
        if matches!(command, Command::PrintGrantCreate { .. } | Command::PrintGrantRevoke { .. } | Command::PrintGrantList {}) {
            return Err("Print grant management requires the local installed app or signed terminal.".into());
        }
        if matches!(command, Command::ProvenanceExecute { .. }) {
            return Err("A paired phone cannot execute desktop receipts".into());
        }
        check()?;
        match command {
            Command::RoomUpdateParticipant { id, participant, base, old_level, folder } => {
                reply(self.room_update_participant_from_device(id, participant, base, old_level, folder, check.as_ref()).await?)
            }
            Command::RoomAddParticipant { id, participant } => {
                let authorize = || { check()?; Ok(None) };
                reply(self.room_add_participant_from(id, participant, true, &authorize).await?)
            }
            command => {
                // Folder picks retain the machine's explicit allowed-root
                // boundary; that allow-list never supplies raise authority.
                self.device_folder_command(&command)?;
                self.dispatch_command(command, caller).await
            }
        }
    }

    /// Linux only, called by the daemon for a same-user local socket peer.
    /// Linux keeps its ledgers as plain files owned by this user, so no socket
    /// check can prove a human typed the command. The boundary is the agent
    /// jail: every launch below Full is refused unless the boot probe passed,
    /// and a jailed process cannot create a Unix socket at all. So once that
    /// probe has really run and passed, the terminal app's typed surface is
    /// admitted here. Anything else keeps the ordinary receipt gate.
    pub async fn call_from_local_linux_cli(self: &Arc<Self>, command: Command, caller: Caller) -> Result<Value, String> {
        if !cfg!(target_os = "linux") || !local_linux_cli_surface(&command) {
            return self.call_from(command, caller).await;
        }
        local_linux_cli_admitted()?;
        // Personal-assistant execution rooms keep their own protected route for
        // every command, not just posts: approvals, answers, participants,
        // settings and runners there still need the assistant's receipt.
        if let Some(id) = local_linux_cli_room(&command) {
            if self.assistant_tasks.execution(id).map_err(|e| e.to_string())?.is_some() {
                if matches!(&command, Command::SaveAttachment { .. }) {
                    return Err("Terminal attachment import is unavailable for a protected assistant execution room.".into());
                }
                return self.call_from(command, caller).await;
            }
        }
        self.dispatch_command(command, caller).await
    }

    // Tests of downstream behavior explicitly assume a previously verified UI
    // intent. Admission/forgery tests use the real public call() entry point.
    #[cfg(test)]
    pub(crate) async fn call_assuming_verified_ui_for_test(
        self: &Arc<Self>,
        command: Command,
    ) -> Result<Value, String> {
        self.dispatch_command(
            command,
            Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
        )
        .await
    }
    #[cfg(test)]
    pub(crate) async fn call_with_client_capability_assuming_verified_ui_for_test(
        self: &Arc<Self>,
        command: Command,
        capability: apex_core::GeneratedUiCapability,
    ) -> Result<Value, String> {
        self.dispatch_command(command, Caller::in_process(capability))
            .await
    }
    /// As if the installed UI's proof had been checked, for the connection
    /// `session`. Admission tests use the real entry points instead.
    #[cfg(test)]
    pub(crate) async fn call_from_session_assuming_verified_ui_for_test(
        self: &Arc<Self>,
        command: Command,
        session: &str,
    ) -> Result<Value, String> {
        self.dispatch_command(
            command,
            Caller {
                capability: apex_core::GeneratedUiCapability::Unsupported,
                session: Some(Arc::from(session)),
                cancel: None,
            },
        )
        .await
    }
    fn send_assistant_message(
        self: &Arc<Self>,
        assistant_id: &str,
        request_id: &str,
        text: &str,
        view_context: Option<crate::personal::PersonalViewContext>,
        window: Option<crate::personal::DeliveryWindow>,
    ) -> Result<Value, String> {
        let accepted = self.personal_send_guarded(assistant_id, request_id, text, view_context, window)?;
        if !accepted.duplicate {
            self.relay_ship_later(assistant_id, &accepted.event_id, text);
        }
        reply(accepted)
    }

    fn dispatch_command(
        self: &Arc<Self>,
        command: Command,
        caller: Caller,
    ) -> impl std::future::Future<Output = Result<Value, String>> + '_ {
        Box::pin(self.dispatch_command_inner(command, caller))
    }

    async fn dispatch_command_inner(
        self: &Arc<Self>,
        command: Command,
        caller: Caller,
    ) -> Result<Value, String> {
        use Command::*;
        let capability = caller.capability;
        match command {
            ProvenanceExecute { .. } => {
                return Err("Nested provenance commands are forbidden".into())
            }
            SessionLoad {} => reply(self.session_load()?),
            AlfredSelection { request } => self.alfred_selection(request, caller.cancel.ok_or("Use the local Mac app.")?).await,
            DeckViewerOffer { id } => self.deck_viewer.open(caller.session.as_deref().ok_or("Open a Deck window.")?, id, std::time::Instant::now()),
            DeckViewerDesktop { request } => self.deck_viewer.desktop(caller.session.as_deref().ok_or("Open a Deck window.")?, request, std::time::Instant::now()),
            DeckViewerPhone { expected_host_id, request, endpoint } => {
                if self.local_host_id()? != expected_host_id { return Err("The paired computer changed.".into()); }
                self.deck_viewer.phone(caller.session.as_deref().ok_or("Pair this device.")?, endpoint.as_deref().ok_or("Pair this device.")?, request, std::time::Instant::now())
            }
            SessionSave { session } => reply(self.session_save(session)?),
            SessionSaveLayout { session } => reply(self.session_save_layout(session)?),
            AgentProfileList {} => self.agent_profile_list(),
            BackendStop { .. } => {
                Err("Backend stop receipts are accepted only on standalone backend control".into())
            }
            ProviderSetupBegin { provider, method } => {
                if !matches!(
                    (provider.as_str(), method.as_str()),
                    ("codex", "reuse" | "browser" | "device")
                        | ("claude", "reuse" | "subscription")
                ) {
                    return Err("Unsupported provider sign-in method".into());
                }
                Ok(serde_json::json!({"provider":provider,"method":method,"authorized":true}))
            }
            AgentProfileSave { input } => self.agent_profile_save(input),
            SettingsLoad {} => reply(self.settings_load()?),
            SettingsSave { settings } => reply(self.settings_save(settings)?),
            SettingsCodeModeSet { enabled } => reply(self.settings_code_mode_set(enabled)?),
            SettingsReplySuggestionsSet { mode } => reply(self.settings_reply_suggestions_set(mode)?),
            SettingsTelemetryLayerSet { mode } => reply(self.settings_telemetry_layer_set(mode)?),
            SettingsAgentsOpenPullRequestsSet { enabled } => reply(self.settings_agents_open_pull_requests_set(enabled)?),
            SettingsAutoCompactSet { enabled } => reply(self.settings_auto_compact_set(enabled)?),
            SettingsAgentCopiesSet { enabled, max_per_agent } => reply(self.settings_agent_copies_set(enabled, max_per_agent)?),
            ArtifactsLoad { room, with_revision: true } => reply(self.artifacts_load_with_revision(room)?),
            ArtifactsLoad { room, with_revision: false } => reply(self.artifacts_load(room)?),
            ArtifactsSave { room, artifacts, revision: Some(revision) } => reply(self.artifacts_save_if(room, artifacts, revision)?),
            ArtifactsSave { room, artifacts, revision: None } => reply(self.artifacts_save(room, artifacts)?),
            AnswersLoad { room } => reply(self.answers_load(room)?),
            RoomSteps { room, seq, ended } => reply(self.steps_load(room, seq, ended)?),
            AnswerSave {
                room,
                key,
                fingerprint,
                inputs,
                revision,
            } => reply(self.answer_save(room, key, fingerprint, inputs, revision)?),
            MonitorList {} => reply(self.monitor_list()?),
            MonitorGet { workspace_id } => reply(self.monitor_get(&workspace_id)?),
            AssistantHandoffPrepare { input } => {
                reply(self.assistant_handoff_prepare(input).await?)
            }
            AssistantOverview { input } => reply(self.assistant_overview(input).await?),
            AssistantMessage { input } => reply(self.assistant_message(input).await?),
            AssistantTasksList {
                owner,
                request_id,
                include_diffs,
            } => {
                let mut snapshot = self.assistant_tasks_list(owner.clone(), include_diffs)?;
                if let Some(request_id) = request_id {
                    snapshot["request"] = self.assistant_request_receipt(&owner, &request_id)?;
                }
                reply(snapshot)
            }
            AssistantTaskAction { input } => reply(self.assistant_task_action(input).await?),
            LegacyImportPreview {} => {
                let host = Arc::clone(self);
                reply(blocking(move || host.legacy_import_preview()).await?)
            }
            LegacyImportApply { snapshot, sources } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.legacy_import_apply(snapshot, sources)).await?)
            }
            LegacyImportHistory {
                snapshot,
                request_id,
            } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.legacy_import_history(snapshot, request_id)).await?)
            }
            PersonalList {} => {
                let list = self.personal_list()?;
                let views: Vec<crate::personal::PersonalAssistantView> = list
                    .iter()
                    .map(crate::personal::PersonalAssistantView::from)
                    .collect();
                reply(views)
            }
            PersonalWorkerHealth { assistant_id } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.personal_worker_health(&assistant_id)).await?)
            }
            PersonalGet { assistant_id } => {
                let a = self.personal_get(&assistant_id)?;
                reply(crate::personal::PersonalAssistantView::from(&a))
            }
            PersonalSteps {
                assistant_id,
                event_id,
            } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.personal_steps(&assistant_id, &event_id)).await?)
            }
            PersonalCreate { mut input, expected_host_id, creator } => {
                let creator = creator.filter(|_| expected_host_id.is_some() && self.supports_agent_locations());
                if let Some(expected) = expected_host_id {
                    if self.local_host_id()? != expected { return Err("The paired machine changed. Reopen setup.".into()); }
                    if input.workspace_version != Some(4) { return Err("Use workspace setup to create on a paired machine.".into()); }
                }
                if input.workspace_version == Some(4) {
                    // Validate the complete runtime selection before any durable insertion.
                    let snapshot: crate::personal::PersonalAssistant = serde_json::from_value(serde_json::json!({"id":"creation-validation","hostId":self.local_host_id()?,"name":input.name,"style":"","profile":null,"allowedFolders":[],"paused":false,"revision":0,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).map_err(|e|e.to_string())?;
                    input.profile = self
                        .workspace_profile(
                            &snapshot,
                            crate::personal_workspace::parse_profile(
                                serde_json::to_value(input.profile).map_err(|e| e.to_string())?,
                            )?,
                        )
                        .await?;
                }
                let host = Arc::clone(self);
                let created = blocking(move || host.personal_create_for(input, creator)).await?;
                reply(crate::personal::PersonalAssistantView::from(&created))
            }
            PersonalProjectDelegate { input } => {
                reply(self.personal_project_delegate(input).await?)
            }
            PersonalProjectDelegateUi { input } => reply(self.personal_project_delegate_ui(input)?),
            PersonalProjectProposeUi { input } => reply(self.personal_project_propose_ui(input)?),
            PersonalSend {
                assistant_id,
                request_id,
                text,
                view_context,
            } => self.send_assistant_message(&assistant_id, &request_id, &text, view_context, None),
            PersonalSendChecked {
                assistant_id,
                expected_host_id,
                after_event,
                request_id,
                text,
                view_context,
            } => self.send_assistant_message(
                &assistant_id, &request_id, &text, view_context,
                Some(crate::personal::DeliveryWindow { expected_host_id, after_event }),
            ),
            PersonalReact {
                assistant_id,
                message_id,
                emoji,
                enabled,
            } => {
                let a = self.personal_react(&assistant_id, &message_id, &emoji, enabled)?;
                reply(
                    serde_json::json!({"assistant": crate::personal::PersonalAssistantView::from(&a)}),
                )
            }
            PersonalApprovalOptions {
                assistant_id,
                decision_id,
                params_hash,
            } => {
                reply(self.personal_approval_options(&assistant_id, &decision_id, &params_hash)?)
            }
            PersonalDecideAlways {
                assistant_id,
                request_id,
                decision_id,
                params_hash,
                expected_revision,
                capability,
                scope,
            } => reply(self.personal_decide_always(
                &assistant_id,
                &request_id,
                &decision_id,
                &params_hash,
                expected_revision,
                capability,
                scope,
            )?),
            PersonalChatReplyChecked { input } => {
                if matches!(&input.target, crate::personal::controls::ChatReplyTarget::Handoff { .. }) {
                    reply(self.personal_handoff_chat_checked(input).await?)
                } else {
                    reply(self.personal_chat_reply_checked(input)?)
                }
            }
            PersonalDecideChecked { input } => reply(self.personal_decide_checked(input)?),
            PersonalDecide {
                assistant_id,
                request_id,
                decision_id,
                params_hash,
                approve,
            } => reply(self.personal_decide(
                &assistant_id,
                &request_id,
                &decision_id,
                &params_hash,
                approve,
            )?),
            PersonalTransfer { request, expected_host_id, endpoint } => {
                let host = Arc::clone(self);
                blocking(move || host.transfer_command(request, expected_host_id, endpoint)).await
            }
            PersonalArchive {
                assistant_id,
                expected_revision,
                archived,
            } => reply(self.personal_archive(&assistant_id, expected_revision, archived)?),
            PersonalTaskLifecycle { input } => reply(self.personal_task_lifecycle(input).await?),
            PersonalTodo { input } => reply(self.personal_todo(input)?),
            ProjectTaskLifecycle { input } => reply(self.project_task_lifecycle(input).await?),
            PersonalReplyCancel {
                assistant_id,
                request_id,
                event_id,
                expected_host_id,
                expected_request_id,
            } => match (expected_host_id, expected_request_id) {
                (None, None) => reply(self.personal_reply_cancel(&assistant_id, &request_id, &event_id)?),
                (Some(host), Some(original)) => reply(self.personal_reply_cancel_guarded(
                    &assistant_id, &request_id, &event_id, Some((&host, &original)),
                )?),
                _ => Err("Verify both the assistant machine and the original reply before stopping it.".into()),
            },
            PersonalCancelChecked { input } => reply(self.personal_cancel_checked(input)?),
            PersonalCancel {
                assistant_id,
                request_id,
                task_id,
            } => reply(self.personal_cancel(&assistant_id, &request_id, &task_id)?),
            PersonalConversationNew { assistant_id } => {
                reply(self.personal_conversation_new(&assistant_id)?)
            }
            PersonalPause {
                assistant_id,
                request_id,
                paused,
            } => {
                let accepted = self.personal_pause(&assistant_id, &request_id, paused)?;
                if !paused {
                    self.redispatch_recovered_queued()?;
                }
                reply(accepted)
            }
            PersonalScheduleCancel {
                assistant_id,
                request_id,
                schedule_id,
            } => reply(self.personal_schedule_cancel(&assistant_id, &request_id, &schedule_id)?),
            PersonalHandoffOptions {
                assistant_id,
                draft_id,
            } => reply(self.personal_handoff_options_impl(&assistant_id, &draft_id)?),
            PersonalHandoffQuestion {
                assistant_id,
                task_id,
            } => reply(self.personal_handoff_question_impl(&assistant_id, &task_id)?),
            PersonalHandoffSelect { input } => reply(self.personal_handoff_select_impl(input)?),
            PersonalHandoffControl { input } => {
                reply(self.personal_handoff_control_impl(input).await?)
            }
            ProjectMemoryList { input } => reply(self.project_memory_list(input)?),
            ProjectMemorySave { input } => reply(self.project_memory_save(input)?),
            ProjectMemoryForget { input } => reply(self.project_memory_forget(input)?),
            ProjectMemoryStage { input } => reply(self.project_memory_stage(input)?),
            ProjectMemoryPromote { input } => reply(self.project_memory_promote(input)?),
            PersonalAvatarOptions { owner } => reply(self.personal_avatar_options(owner).await?),
            PersonalAvatarGenerate { input } => reply(self.personal_avatar_generate(input).await?),
            PersonalAvatarStatus {
                owner,
                generation_id,
            } => reply(self.personal_avatar_status(owner, generation_id)?),
            PersonalAvatarCancel {
                owner,
                generation_id,
            } => reply(self.personal_avatar_cancel(owner, generation_id)?),
            PersonalAvatarAsset {
                assistant_id,
                owner,
                generation_id,
                asset_id,
                sha256,
            } => self.personal_avatar_asset(assistant_id, owner, generation_id, asset_id, sha256),
            PersonalWorkspaceConfigure { input } => {
                reply(self.personal_workspace_configure(input).await?)
            }
            PersonalConfigure {
                assistant_id,
                settings,
            } => reply(self.personal_configure(&assistant_id, settings)?),
            PersonalPermissionSet {
                assistant_id,
                expected_revision,
                capability,
                scope,
                mode,
                delegate,
            } => reply(self.personal_permission_set(
                &assistant_id,
                expected_revision,
                capability,
                scope,
                mode,
                delegate,
            )?),
            PersonalRuleAdd {
                assistant_id,
                text,
                class,
                mode,
            } => reply(self.personal_rule_add(&assistant_id, &text, class, mode)?),
            PersonalRuleRemove {
                assistant_id,
                rule_id,
            } => reply(self.personal_rule_remove(&assistant_id, &rule_id)?),
            PersonalMemoryAdd {
                assistant_id,
                text,
                expected_revision,
            } => reply(self.personal_memory_add_at_revision(
                &assistant_id,
                &text,
                expected_revision,
            )?),
            PersonalMemoryCorrect {
                assistant_id,
                fact_id,
                text,
                expected_revision,
            } => reply(self.personal_memory_correct_at_revision(
                &assistant_id,
                &fact_id,
                &text,
                expected_revision,
            )?),
            PersonalMemoryForget {
                assistant_id,
                fact_id,
                expected_revision,
            } => reply(self.personal_memory_forget_at_revision(
                &assistant_id,
                &fact_id,
                expected_revision,
            )?),
            PersonalNoticesSeen {
                assistant_id,
                up_to,
            } => reply(self.personal_notices_seen(&assistant_id, up_to)?),
            PersonalPushInfo {} => reply(self.personal_push_info()?),
            PersonalPushRegister {
                assistant_id,
                token,
                topic,
                receipt,
            } => reply(self.personal_push_register(
                &assistant_id,
                &token,
                topic.as_deref(),
                receipt.as_deref(),
            )?),
            PersonalSendblueStatus { assistant_id } => {
                reply(self.personal_sendblue_status(&assistant_id)?)
            }
            PersonalSendblueConfigure {
                assistant_id,
                input,
            } => reply(
                self.personal_sendblue_configure(&assistant_id, input)
                    .await?,
            ),
            PersonalSendblueTest { assistant_id } => {
                reply(self.personal_sendblue_test(&assistant_id).await?)
            }
            PersonalSendblueDisconnect { assistant_id } => {
                reply(self.personal_sendblue_disconnect(&assistant_id).await?)
            }
            PersonalMachineCopy { input, endpoint } => {
                let endpoint = endpoint.ok_or("Attach a copy from a paired device.")?;
                reply(self.personal_machine_copy(&endpoint, input)?)
            }
            PersonalMachineService { assistant_id, host_id, grant_id, request, endpoint } => {
                let endpoint = endpoint.ok_or("Use a verified paired computer for folder requests.")?;
                reply(self.personal_machine_service(&assistant_id, &host_id, &endpoint, &grant_id, request)?)
            }
            PersonalProjectBridge { assistant_id, expected_host_id, grant_id, request, endpoint } => {
                let peer = endpoint.ok_or("Link projects only from a paired computer.")?;
                reply(self.remote_project_bridge(&assistant_id, &expected_host_id, &peer, &grant_id, request)?)
            }
            PersonalProjectRequest { assistant_id, expected_host_id, grant_id, request, endpoint } => {
                if endpoint.is_none() { return Err("Request project work from a paired device.".into()); }
                reply(self.remote_project_request(&assistant_id, &expected_host_id, &grant_id, request)?)
            }
            PersonalMachineLink {
                assistant_id,
                host_id,
                name,
                folder,
            } => reply(self.personal_machine_link(&assistant_id, &host_id, &name, &folder)?),
            PersonalMachineUnlink {
                assistant_id,
                host_id,
            } => reply(self.personal_machine_unlink(&assistant_id, &host_id)?),
            PersonalMachineClaim {
                assistant_id,
                host_id,
            } => reply(self.personal_machine_claim(&assistant_id, &host_id)?),
            PersonalMachineResult {
                assistant_id,
                host_id,
                result,
            } => reply(self.personal_machine_result(&assistant_id, &host_id, result)?),
            PersonalMachineAllow {
                assistant_id,
                assistant_host_id,
                folder,
            } => {
                let host = Arc::clone(self);
                reply(
                    blocking(move || {
                        host.personal_machine_allow(&assistant_id, &assistant_host_id, &folder)
                    })
                    .await?,
                )
            }
            PersonalMachineAllowed {} => reply(self.personal_machine_allowed()?),
            PersonalExecuteLocal {
                assistant_id,
                assistant_host_id,
                operation,
            } => reply(
                self.personal_execute_local(&assistant_id, &assistant_host_id, operation)
                    .await?,
            ),
            PersonalConnectors {} => {
                reply(blocking(|| Ok(crate::personal_worker::connectors::status())).await?)
            }
            PersonalBrowserSession {} => reply(
                serde_json::json!({ "session": crate::personal_worker::browser::session_open() }),
            ),
            PersonalBrowserView { session } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.personal_browser_view().await?)
            }
            PersonalBrowserTakeOver { session, on } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.personal_browser_take_over(on).await?)
            }
            PersonalBrowserInput { session, input } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.personal_browser_input(input).await?)
            }
            BrowserTabs { session } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tabs().await?)
            }
            BrowserTabOpen { session, url } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_open(url).await?)
            }
            BrowserTabClose { session, tab } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_close(tab).await?)
            }
            BrowserTabControl { session, tab, take } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_control(tab, take).await?)
            }
            BrowserTabShare {
                session,
                tab,
                thread,
                share,
            } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_share(tab, thread, share).await?)
            }
            BrowserTabFrame {
                session,
                tab,
                after,
            } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_frame(tab, after).await?)
            }
            BrowserTabInput {
                session,
                tab,
                events,
            } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_input(tab, events).await?)
            }
            BrowserTabResize {
                session,
                tab,
                width,
                height,
                scale,
            } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_resize(tab, width, height, scale).await?)
            }
            BrowserTabUpload {
                session,
                tab,
                name,
                data,
            } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_upload(tab, name, data).await?)
            }
            BrowserTabStop { session, tab } => {
                crate::personal_worker::browser::session_check(&session)?;
                reply(self.browser_tab_stop(tab).await?)
            }
            ComputerStatus {} => reply(self.computer_status().await),
            ComputerSetup {} => reply(self.computer_setup().await?),
            ComputerSetActionLabels { enabled } => {
                reply(self.computer_set_action_labels(enabled).await?)
            }
            ComputerSetEnabled { enabled } => reply(self.computer_set_enabled(enabled).await?),
            ComputerSetAppPrompts { skip } => reply(self.computer_set_app_prompts(skip).await?),
            ComputerSetCursorOverlay { prefs } => {
                reply(self.computer_set_cursor_overlay(prefs).await?)
            }
            ComputerSetCursorImage {
                image_base64,
                hotspot_x,
                hotspot_y,
            } => reply(
                self.computer_set_cursor_image(image_base64, hotspot_x, hotspot_y)
                    .await?,
            ),
            ComputerResetCursorOverlay {} => reply(self.computer_reset_cursor_overlay().await?),
            PhoneStatus {} => reply(self.phone.status()),
            PhoneStart {} => reply(self.phone.start()),
            PhoneStop {} => reply(self.phone.stop().await?),
            PhoneView { since } => reply(self.phone.view(since)),
            PhoneHuman { input, geometry } => reply(self.phone.human_at(input, geometry).await?),
            PhoneDevices {} => reply(self.phone.devices().await?),
            PhoneControl { control } => reply(self.phone.human_control(control).await?),
            PhoneGiveBack {} => reply(self.phone.give_back()),
            PhoneBot {
                room,
                bot,
                name,
                request,
            } => reply(
                self.phone
                    .bot(crate::phone::BotId { room, bot, name }, request)
                    .await?,
            ),
            PhoneChatQueued { room } => {
                self.phone.chat_queued(&room);
                reply(())
            }
            TaskStart {
                room,
                bot,
                branch,
                repo,
            } => reply(Arc::clone(self).task_start(room, bot, branch, repo).await?),
            TaskStatus { room, bot } => reply(self.task_status(room, bot)?),
            TaskDelegate {
                room,
                bot,
                turn,
                target,
                assignment,
            } => reply(
                self.task_delegate(room, bot, turn, target, assignment)
                    .await?,
            ),
            TaskRun {
                room,
                bot,
                turn,
                cwd,
                argv,
                env,
            } => reply(self.task_run(room, bot, turn, cwd, argv, env).await?),
            MonitorSuggestSources { cwd } => {
                reply(serde_json::json!({ "files": self.monitor_suggest_sources(&cwd)? }))
            }
            MonitorAssign {
                workspace_id,
                cwd,
                host_id,
                text,
                files,
                threads,
                profile,
                only_if_absent,
            } => {
                let host = Arc::clone(self);
                let assignment = crate::monitor_commands::Assignment {
                    workspace_id,
                    cwd,
                    host_id,
                    text,
                    files,
                    threads,
                    profile,
                };
                reply(
                    blocking(move || host.monitor_assign_if_absent(assignment, only_if_absent))
                        .await?,
                )
            }
            MonitorSourcesUpdate {
                workspace_id,
                cwd,
                host_id,
                conversation_id,
                files,
                threads,
                mode,
            } => {
                let host = Arc::clone(self);
                // Chats deleted since they were picked are dropped, and listed once so the app can say so.
                let (monitor, removed) = blocking(move || {
                    host.monitor_sources_update_report(
                        &workspace_id,
                        &cwd,
                        &host_id,
                        &conversation_id,
                        files,
                        threads,
                        &mode,
                    )
                })
                .await?;
                let mut value = serde_json::to_value(&monitor).map_err(|e| e.to_string())?;
                value["removedThreads"] = serde_json::json!(removed);
                reply(value)
            }
            MonitorProfileUpdate {
                workspace_id,
                cwd,
                host_id,
                conversation_id,
                revision,
                profile,
            } => reply(self.monitor_profile_update(
                &workspace_id,
                crate::monitor_commands::MonitorOwner {
                    cwd,
                    host_id,
                    conversation_id,
                },
                revision,
                profile,
            )?),
            MonitorMessage {
                workspace_id,
                text,
                cwd,
                host_id,
                conversation_id,
            } => {
                let owner =
                    crate::monitor_commands::MonitorOwner::optional(cwd, host_id, conversation_id)?;
                reply(self.monitor_message_owned(&workspace_id, owner, &text)?)
            }
            MonitorConnect {
                workspace_id,
                cwd,
                host_id,
            } => {
                let host = self.clone();
                reply(blocking(move || host.monitor_connect(workspace_id, cwd, host_id)).await?)
            }
            MonitorWatchSave {
                workspace_id,
                cwd,
                host_id,
                conversation_id,
                watch_revision,
                text,
                files,
                threads,
                profile,
                start,
            } => {
                let host = self.clone();
                let owner = crate::monitor_commands::MonitorOwner {
                    cwd,
                    host_id,
                    conversation_id,
                };
                let settings = crate::monitor_commands::WatchSettings {
                    text,
                    files,
                    threads,
                    profile,
                };
                reply(
                    blocking(move || {
                        host.monitor_watch_save(
                            &workspace_id,
                            owner,
                            watch_revision,
                            settings,
                            start,
                        )
                    })
                    .await?,
                )
            }
            MonitorWatchStop {
                workspace_id,
                cwd,
                host_id,
                conversation_id,
            } => reply(self.monitor_watch_stop(
                &workspace_id,
                crate::monitor_commands::MonitorOwner {
                    cwd,
                    host_id,
                    conversation_id,
                },
            )?),
            MonitorReact {
                workspace_id,
                message_id,
                emoji,
                enabled,
                cwd,
                host_id,
                conversation_id,
            } => {
                let owner = crate::monitor_commands::MonitorOwner {
                    cwd,
                    host_id,
                    conversation_id,
                };
                reply(self.monitor_react_owned(
                    &workspace_id,
                    owner,
                    &message_id,
                    &emoji,
                    enabled,
                )?)
            }
            MonitorPause {
                workspace_id,
                paused,
                cwd,
                host_id,
                conversation_id,
            } => {
                let owner =
                    crate::monitor_commands::MonitorOwner::optional(cwd, host_id, conversation_id)?;
                reply(self.monitor_pause_owned(&workspace_id, owner, paused)?)
            }
            MonitorCheckNow {
                workspace_id,
                cwd,
                host_id,
                conversation_id,
            } => {
                let owner =
                    crate::monitor_commands::MonitorOwner::optional(cwd, host_id, conversation_id)?;
                reply(self.monitor_check_now_owned(&workspace_id, owner)?)
            }
            MonitorResolve {
                workspace_id,
                finding_id,
                status,
                snoozed_until,
                cwd,
                host_id,
                conversation_id,
            } => {
                let owner =
                    crate::monitor_commands::MonitorOwner::optional(cwd, host_id, conversation_id)?;
                reply(self.monitor_resolve_owned(
                    &workspace_id,
                    owner,
                    &finding_id,
                    &status,
                    snoozed_until,
                )?)
            }
            ArtifactExport {
                name,
                contents,
                path,
            } => reply(self.artifact_export(name, contents, path)?),
            PreviewProbe { address } => reply(self.preview_probe(address).await?),
            DataFolder {} => reply(self.data_folder()),
            EnvPresent { names } => reply(self.env_present(names)),
            // The Keychain can be slow to answer, so keep it off the async threads.
            ApiKeyStatus { names } => {
                reply(blocking(move || apex_adapters::keys::try_status(&names)).await?)
            }
            ApiKeySave { name, key } => {
                reply(blocking(move || apex_adapters::keys::save(&name, &key)).await?)
            }
            ApiKeyRemove { name } => {
                reply(blocking(move || apex_adapters::keys::remove(&name)).await?)
            }
            ProviderList {} => {
                let host = Arc::clone(self);
                reply(blocking(move || host.provider_list()).await?)
            }
            ProviderSave { id, name, base_url, needs_key } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.provider_save(id, name, base_url, needs_key)).await?)
            }
            ProviderRemove { id, anyway } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.provider_remove(id, anyway)).await?)
            }
            ProviderKeySet { id, base_url, key } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.provider_key_set(id, base_url, key)).await?)
            }
            ProviderKeyRemove { id } => {
                let host = Arc::clone(self);
                reply(blocking(move || host.provider_key_remove(id)).await?)
            }
            ProviderModels { id } => reply(self.provider_models(id).await?),
            ProviderLoginList {} => reply(self.provider_login_list().await),
            ProviderLoginStart { tool, store } => reply(self.provider_login_start(tool, store).await?),
            ProviderLoginStatus { id } => reply(self.provider_login_status(&id)?),
            ProviderLoginSubmit { id, code } => reply(self.provider_login_submit(&id, code)?),
            ProviderLoginCancel { id } => {
                self.provider_login_cancel(&id);
                Ok(Value::Null)
            }
            RoomDelete { id, confirmation_token } => {
                reply(self.room_delete_owned_confirmed(id, confirmation_token).await?)
            }
            RoomDeletePreview { id } => reply(self.room_delete_preview(id)?),
            SubThreadCreate { parent_id, id, title, from_seq, from_origin_seq } => {
                let anchor = crate::sub_threads::SubThreadAnchor::from_request(from_seq, from_origin_seq)?;
                reply(self.sub_thread_create(parent_id, id, title, anchor)?)
            }
            ThreadParentRead { room, bot, recent, message } => {
                reply(self.thread_parent_read(room, bot, recent, message)?)
            }
            LinkedThreadQuery { source_id, target_id, question } => {
                reply(self.linked_thread_query(source_id, target_id, question)?)
            }
            StartupFolders {} => reply(self.startup_folders()),
            AgentsDetect {} => reply(self.agents_detect()),
            ListToolServers { room, agent } => reply(self.list_tool_servers(room, agent).await?),
            ToolInventory { room, agent } => reply(self.tool_inventory(room, agent).await?),
            RefreshToolServers { room, agent } => {
                reply(self.refresh_tool_servers(room, agent).await?)
            }
            PtySpawn {
                id,
                agent,
                cwd,
                name,
                cols,
                rows,
            } => reply(self.pty_spawn(id, agent, cwd, name, cols, rows)?),
            PtyList { query } => reply(self.pty_list(query)),
            PtyRename { id, name } => reply(self.pty_rename(id, name)?),
            PtyAttach { id } => reply(self.pty_attach(id)?),
            PtyWrite { id, data } => reply(self.pty_write(id, data)?),
            PtyResize { id, cols, rows } => reply(self.pty_resize(id, cols, rows)?),
            PtyKill { id } => {
                self.pty_kill(id);
                reply(())
            }
            CodeRunStart { id, command, cwd } => reply(self.code_run_start(id, command, cwd)?),
            CodeRunStop { id } => reply(self.code_run_stop(id)),
            RoomDiff { id } => reply(self.room_diff(id).await?),
            RoomGitStatus { id } => reply(self.room_git_status(id).await?),
            RoomReplyDecision { id } => reply(self.room_reply_decision(id).await?),
            RoomReplyDecisionDismiss { id, key } => {
                reply(self.room_reply_decision_dismiss(id, key)?)
            }
            PersonalHome { assistant_id } => reply(self.personal_home(&assistant_id)?),
            PersonalWatchSet { assistant_id, request_id, watch_id, on } => {
                reply(self.personal_watch_set(&assistant_id, &request_id, &watch_id, on)?)
            }
            PersonalProposalDecide { assistant_id, message_id, accept } => {
                reply(self.personal_proposal_decide(&assistant_id, &message_id, accept)?)
            }
            PersonalAdminTrustSet {
                assistant_id,
                trust,
            } => reply(self.personal_admin_set_trust(&assistant_id, trust).await?),
            PersonalAdminExecute {
                assistant_id,
                event_id,
                call,
            } => reply(
                self.personal_admin_execute(&assistant_id, event_id, call)
                    .await?,
            ),
            PersonalAdminUndo {
                assistant_id,
                receipt_id,
            } => reply(self.personal_admin_undo(&assistant_id, &receipt_id).await?),
            PersonalShipOffers { assistant_id } => {
                reply(self.personal_ship_offers(assistant_id).await?)
            }
            PersonalShip {
                assistant_id,
                pr,
                repo,
                head,
            } => reply(self.personal_ship(assistant_id, pr, repo, head).await?),
            RoomThreadGitAction { id, action } => {
                reply(self.room_thread_git_action(id, action).await?)
            }
            RoomGitAction { id, action } => reply(self.room_git_action(id, action).await?),
            RoomFork {
                source,
                target,
                upto,
            } => reply(self.room_fork(source, target, upto)?),
            RoomImport {
                id,
                snapshot,
                cwd,
                replace,
                expected_room_revision,
            } => reply(self.room_import_checked(
                id,
                snapshot,
                cwd,
                replace.unwrap_or(false),
                expected_room_revision,
            )?),
            ExportThread {
                file_name,
                contents,
            } => reply(self.export_thread(file_name, contents)?),
            SaveAttachment { room, name, data } => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|e| format!("the attachment could not be read: {e}"))?;
                reply(self.save_attachment(&room, &name, &bytes)?)
            }
            CopyAttachment { room, path } => reply(self.copy_attachment(room, path)?),
            GenerateImage {
                room,
                provider,
                prompt,
            } => reply(self.generate_image(room, provider, prompt).await?),
            SkillsList {} => reply(self.skills.list()),
            SkillRead { id } => reply(self.skills.read(&id)?),
            SkillSave { id, skill } => reply(self.skill_save(id, skill)?),
            SkillDelete { id } => reply(self.skill_delete(&id)?),
            SkillExport { id } => reply(self.skill_export(&id)?),
            SkillDraft { writer, request } => reply(Box::pin(crate::skill_draft::write(writer, request)).await?),
            SkillTest { tester, skill, prompt } => reply(Box::pin(crate::skill_draft::test(tester, skill, prompt)).await?),
            SettingsSkillsSet { agents_load } => reply(self.settings_skills_set(agents_load)?),
            AgentSkill { room, bot, tool, args } => reply(self.agent_skill(&room, &bot, &tool, &args)?),
            PersonaDraft {
                writer,
                idea,
                taken,
            } => reply(crate::persona_draft::write(writer, idea, taken).await?),
            ReadAttachment { path, offset } => {
                let (bytes, total) = self.read_attachment_range(&path, offset)?;
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                if offset.is_some() {
                    reply(serde_json::json!({ "data": data, "total": total }))
                } else {
                    reply(data)
                }
            }
            ImportReplyImage { room, path, by } => reply(self.import_reply_image(room, path, by)?),
            LibraryList {} => reply(self.library_list()?),
            LibraryRemove { file } => reply(self.library_remove(file)?),
            LibraryRename { file, name } => reply(self.library_rename(file, name)?),
            RoomMount { id, cwd } => reply(self.room_mount(id, cwd)?),
            RoomCreate {
                id,
                participants,
                options,
                cwd,
            } => {
                let configs = match participants {
                    WorkParticipants::Configs(configs) => configs,
                    WorkParticipants::Saved { profiles } => {
                        let saved = self.chat_saved_profiles()?;
                        profiles
                            .into_iter()
                            .map(|profile| {
                                crate::chat_bots::resolve(
                                    &saved,
                                    crate::chat_bots::ChatBotRequest {
                                        profile,
                                        ..Default::default()
                                    },
                                )
                            })
                            .collect::<Result<Vec<_>, _>>()?
                    }
                };
                reply(self.room_create(id, configs, options, cwd)?)
            }
            ChatProfiles {} => reply(self.chat_profiles()?),
            ChatList {} => reply(self.chat_list()?),
            ProjectList {} => reply(self.project_list()?),
            ProjectTriageFeedback { feedback } => reply(self.triage_feedback(feedback).await?),
            ProjectTriageQueue { root } => reply(self.triage_queue(&root).await?),
            ProjectTriageReviewers {
                root,
                repository,
                number,
                base_head,
                head,
            } => reply(
                self.triage_reviewers(&root, &repository, number, &base_head, &head)
                    .await?,
            ),
            ProjectTriageDispatchReview {
                root,
                repository,
                number,
                base_head,
                head,
                reviewer,
                body,
            } => reply(
                self.triage_dispatch_review(
                    &root,
                    &repository,
                    number,
                    &base_head,
                    &head,
                    &reviewer,
                    &body,
                )
                .await?,
            ),
            ProjectTriageDiff {
                root,
                repository,
                number,
                base_head,
                head,
            } => reply(
                self.triage_diff(&root, &repository, number, base_head.as_deref(), &head)
                    .await?,
            ),
            ProjectTriageReview {
                root,
                repository,
                number,
                base_head,
                head,
                event,
                body,
            } => reply(
                self.triage_review(
                    &root,
                    &repository,
                    number,
                    base_head.as_deref(),
                    &head,
                    event,
                    &body,
                )
                .await?,
            ),
            ProjectTriageMerge {
                root,
                repository,
                number,
                base_head,
                head,
            } => reply(
                self.triage_merge(&root, &repository, number, &base_head, &head)
                    .await?,
            ),
            ProjectTriageReady {
                root,
                repository,
                number,
                base_head,
                head,
            } => reply(
                self.triage_ready(&root, &repository, number, &base_head, &head)
                    .await?,
            ),
            ProjectAdd { path, name } => reply(self.project_change(path, name, "add")?),
            ProjectRename { path, name } => {
                reply(self.project_change(path, Some(name), "rename")?)
            }
            ProjectRemove { path } => reply(self.project_change(path, None, "remove")?),
            ChatCreate {
                id,
                title,
                participants,
                options,
            } => reply(self.chat_create(id, title, participants, options)?),
            RoomSetTrashed { id, trashed } => reply(self.room_set_trashed(id, trashed)?),
            ChatUpdateMeta {
                id,
                title,
                archived,
                moved_to,
            } => reply(self.chat_update_meta(id, title, archived, moved_to)?),
            ChatAddParticipant { id, participant } => {
                reply(self.chat_add_participant(id, participant).await?)
            }
            ChatUpdateParticipant {
                id,
                participant,
                patch,
            } => reply(self.chat_update_participant(id, participant, patch).await?),
            ChatRemoveParticipant { id, participant } => {
                reply(self.chat_remove_participant(id, participant).await?)
            }
            ChatImport {
                id,
                move_id,
                title,
                participants,
                entries,
                options,
            } => reply(self.chat_import(id, move_id, title, participants, entries, options)?),
            ChatMessageClaim {
                id,
                client_message_id,
            } => reply(self.chat_message_claim(id, client_message_id).await?),
            ChatMergeHistory { id, entries } => reply(self.chat_merge_history(id, entries).await?),
            ChatPromote {
                source,
                target,
                cwd,
                upto,
                access,
                request_id,
            } => reply(self.chat_promote(source, target, cwd, upto, access, request_id)?),
            ChatPromoteAbandon { source, request_id } => {
                reply(self.chat_promote_abandon(source, request_id)?)
            }
            RoomState { id } => reply(self.room_state(id)?),
            RoomPost { id, text, interactive_answers, client_message_id, skills } => match client_message_id {
                // A missing saved room must fail before routing: treating it as
                // Work would bypass durable chat acceptance and mutate memory.
                // Work sends retain task continuation, Revert snapshots, and
                // requested-server validation in the existing post handlers.
                // Chat delivery acknowledges durable acceptance while replies stream.
                Some(request_id) if self.store().room(&id)?.ok_or("This room has no saved data")?.snapshot.kind.is_chat() => reply(self.room_client_post_with_skills(id, text, skills, None, request_id, false, true, None, interactive_answers, capability, false, crate::host::ClientTurn::Normal, &|| Ok(())).await?),
                _ => reply(self.room_post_with_skills(id, text, skills, interactive_answers, capability).await?),
            },
            PrintTurn {
                folder,
                thread,
                agent,
                prompt,
                grant,
                allow,
                client_turn_id,
            } => reply(
                self.print_turn_with_cancel(
                    folder,
                    thread,
                    agent,
                    prompt,
                    grant,
                    allow,
                    client_turn_id,
                    caller.cancel,
                )
                .await?,
            ),
            RoomTargets { id, text } => reply(self.room_targets(id, text).await?),
            PrintGrantCreate { input } => {
                let host = Arc::clone(self);
                blocking(move || reply(host.print_grant_create(input)?)).await
            }
            PrintGrantRevoke { id } => {
                let host = Arc::clone(self);
                blocking(move || reply(host.print_grants.revoke(&id)?)).await
            }
            PrintGrantList {} => {
                let host = Arc::clone(self);
                blocking(move || host.print_grant_list()).await
            }
            RoomRefreshPlans { id } => reply(self.room_refresh_plans(id)?),
            RoomApplyAccess { id, participant } => reply(self.room_apply_access(id, participant).await?),
            RoomPostTo { id, text, targets, interactive_answers, client_turn_id, max_bot_hops, client_message_id, keep_default, decision_key, respect_participant_holds, skills, reopen_after_attempts } => {
                if let Some(key) = decision_key {
                    return reply(
                        self.answer_reply_question(id, key, text, targets, capability)
                            .await?,
                    );
                }
                if let Some(request_id) = client_turn_id {
                    if max_bot_hops != Some(0) || targets.len() != 1 { return Err("voice requires one recipient and max_bot_hops=0".into()); }
                    if client_message_id.as_ref().is_some_and(|id| id != &request_id) { return Err("voice and client message IDs must match".into()); }
                    reply(self.room_client_post_with_skills(id, text, skills, Some(targets), request_id, true, true, max_bot_hops, interactive_answers, capability, keep_default, crate::host::ClientTurn::Normal, &|| Ok(())).await?)
                } else {
                    match client_message_id {
                        Some(request_id) if self.store().room(&id)?.ok_or("This room has no saved data")?.snapshot.kind.is_chat() => reply(self.room_client_post_with_skills(id, text, skills, Some(targets), request_id, false, true, max_bot_hops, interactive_answers, capability, keep_default, crate::host::ClientTurn::Normal, &|| Ok(())).await?),
                        _ => reply(self.room_post_to_with_skills(id, text, skills, targets, interactive_answers, capability, keep_default, respect_participant_holds, reopen_after_attempts).await?),
                    }
                }
            }
            RoomHoldPause { id, participant } => self.room_hold_pause(id, participant).await,
            RoomHoldPost { id, participant, message_id, text, interactive_answers, keep_default, skills } => {
                let held = apex_core::HeldMessage { id: message_id, text, interactive_answers, keep_default, skills };
                self.room_hold_post(id, participant, held, capability).await
            }
            RoomHoldResume {
                id,
                participant,
                pause_id,
            } => self.room_hold_resume(id, participant, pause_id).await,
            RoomHoldEdit {
                id,
                participant,
                pause_id,
                message_id,
                text,
            } => {
                self.room_hold_edit(id, participant, pause_id, message_id, Some(text))
                    .await
            }
            RoomHoldRemove {
                id,
                participant,
                pause_id,
                message_id,
            } => {
                self.room_hold_edit(id, participant, pause_id, message_id, None)
                    .await
            }
            PostCapabilities {} => {
                reply(serde_json::json!({"keep_default_v1": true, "participant_holds_v1": true}))
            }
            VoiceCapabilities {} => reply(serde_json::json!({"voice_turn_correlation_v1": true})),
            RoomStopRequest {
                id,
                participant,
                client_turn_id,
            } => reply(self.room_voice_stop(id, participant, client_turn_id)?),
            RoomTurn {
                id,
                participants,
                hops,
                interactive_answers,
            } => reply(
                self.room_turn_with_answer_guidance(
                    id,
                    participants,
                    hops,
                    interactive_answers,
                    capability,
                )
                .await?,
            ),
            RoomStop { id, participant, steer_attempt } => {
                if !steer_attempt.is_some_and(|attempts| self.steer_task(&id, attempts)) {
                    self.room_stop_checked(id, participant)?;
                }
                reply(())
            }
            RoomDecide {
                id,
                request,
                approve,
                always,
                skip,
            } => reply(self.room_decide(id, request, approve, always, skip)?),
            RoomSetPlan { id, on } => reply(self.room_set_plan(id, on)?),
            RoomAnswer {
                id,
                request,
                answers,
            } => reply(self.room_answer(id, request, answers)?),
            RoomForgetAllowed { id, rule } => reply(self.room_forget_allowed(id, rule)?),
            RoomSetOptions { id, options } => reply(self.room_set_options(id, options).await?),
            RoomAddParticipant { id, participant } => {
                reply(self.room_add_participant_from(id, participant, true, &|| Ok(None)).await?)
            }
            RoomUpdateParticipant {
                id,
                participant,
                base,
                ..
            } => reply(
                self.room_update_participant_from(id, participant, base)
                    .await?,
            ),
            RoomRemoveParticipant { id, participant } => {
                reply(self.room_remove_participant_from(id, participant, true, &|| Ok(None)).await?)
            }
            RoomDismissAgentCopy { id, participant } => {
                reply(self.room_dismiss_agent_copy(id, participant).await?)
            }
            RoomClear { id } => reply(self.room_clear(id).await?),
            RoomRewind { id, upto } => reply(self.room_rewind(id, upto).await?),
            RoomRevertPlan { id, at, bot } => reply(self.room_revert_plan(id, at, bot).await?),
            RoomRevert {
                id,
                at,
                bot,
                chat,
                files,
            } => reply(self.room_revert(id, at, bot, chat, files).await?),
            RoomPin { id, fact } => reply(self.room_pin(id, fact).await?),
            RoomUnpin { id, index } => reply(self.room_unpin(id, index).await?),
            RoomCompact { id } => reply(self.room_compact(id).await?),
            RoomCurate { id } => reply(self.room_curate(id).await?),
            RoomCurateUndo { id } => reply(self.room_curate_undo(id).await?),
            RoomClose { id } => {
                self.room_close(id);
                reply(())
            }
            ApiModels {
                base_url,
                api_key_env,
            } => reply(self.api_models(base_url, api_key_env).await?),
            ApiBalance {
                base_url,
                api_key_env,
            } => reply(self.api_balance(base_url, api_key_env).await?),
            ApiQuote {
                base_url,
                api_key_env,
                model,
                media,
            } => reply(self.api_quote(base_url, api_key_env, model, media).await?),
            ModelMetrics {
                model,
                efforts,
                current,
                local,
            } => reply(self.model_metrics(model, efforts, current, local).await?),
            AgentModels { tool } => reply(self.reported_agent_models(tool).await),
            RoomBotModels { room, participant } => {
                reply(self.room_bot_models(&room, &participant).await?)
            }
            AgentBotModels { participant } => reply(self.agent_bot_models(&participant).await?),
            RoomBotBalance { room, participant } => {
                reply(self.room_bot_balance(&room, &participant).await?)
            }
            RoomPlanReset {
                room,
                tool,
                credit,
                key,
                account,
            } => reply(self.room_plan_reset(&room, tool, credit, key, account).await?),
            UsageSnapshot {} => reply(self.usage_snapshot().await?),
            UsagePlanReset { tool, credit, key, account } => {
                reply(self.usage_plan_reset(tool, credit, key, account).await?)
            }
            AutoResetsGet {} => reply(self.auto_resets_get()),
            AutoResetsSet { enabled } => reply(self.auto_resets_set(enabled)?),
            AutoResetsSeen { notice, results } => reply(self.auto_resets_seen(notice, &results)?),
            FinanceSnapshot {} => reply(self.finance_snapshot().await?),
            FinanceKeysSave { client_id, secret } => {
                reply(self.finance_keys_save(client_id, secret).await?)
            }
            FinanceKeysRemove {} => reply(self.finance_keys_remove().await?),
            FinanceLinkBegin {
                host_browser,
                in_app_return,
            } => reply(self.finance_link_begin(host_browser, in_app_return).await?),
            FinanceLinkComplete { link_token } => {
                reply(self.finance_link_complete(link_token).await?)
            }
            FinanceLinkExchange {
                public_token,
                institution_id,
                institution_name,
            } => reply(
                self.finance_link_exchange(public_token, institution_id, institution_name)
                    .await?,
            ),
            FinanceSync { item_id } => reply(self.finance_sync(item_id).await?),
            FinanceItemUnlink { item_id } => reply(self.finance_item_unlink(item_id).await?),
            OpenTarget {
                target,
                cwd,
                reveal,
            } => reply(self.open_target(target, cwd, reveal)?),
            WorkspaceRead { target, cwd } => reply(self.workspace_read(target, cwd)),
            PathsExist { targets, cwd } => reply(self.paths_exist(targets, cwd)),
            FolderList { path } => reply(self.folder_list(path)?),
            FolderCreate { parent, name } => reply(self.folder_create(parent, name)?),
            FileRead { root, path } => reply(self.file_read(root, path).await?),
            FileFind { root, query } => reply(self.file_find(root, query).await?),
            FileSearch {
                root,
                query,
                case_sensitive,
                folder,
            } => reply(
                self.file_search(root, query, case_sensitive, folder)
                    .await?,
            ),
            SearchOpen {} => reply(self.search.open(caller.session.as_ref())?),
            Search { request } => reply(self.search_run(caller.session, request).await?),
            SearchCancel { lane } => reply(self.search.cancel(caller.session.as_ref(), lane)?),
            FileCreate {
                root,
                parent,
                name,
                folder,
            } => reply(self.file_create(root, parent, name, folder).await?),
            FileWrite {
                root,
                path,
                text,
                expected,
            } => reply(self.file_write(root, path, text, expected).await?),
            DesignRead { path, cwd } => reply(self.design_read(path, cwd).await?),
            DesignSave {
                path,
                cwd,
                expected,
                source,
            } => reply(self.design_save(path, cwd, expected, source).await?),
            FileRename { root, path, name } => reply(self.file_rename(root, path, name).await?),
            FileDuplicate { root, path } => reply(self.file_duplicate(root, path).await?),
            FileTrash { root, path } => reply(self.file_trash(root, path).await?),
            BotCopiesSetCheck { root, cmd } => reply(self.bot_copies_set_check(root, cmd).await?),
            WorktreeManaged {} => reply(self.worktree_managed().await?),
            WorktreeList { path } => reply(self.worktree_list(path).await?),
            WorktreeAdd {
                path,
                branch,
                new_branch,
                base,
                folder,
            } => reply(
                self.worktree_add(
                    path,
                    crate::worktrees::AddRequest {
                        branch,
                        new_branch,
                        base,
                        folder,
                    },
                )
                .await?,
            ),
            WorktreeRemove {
                path,
                worktree,
                force,
            } => reply(self.worktree_remove(path, worktree, force).await?),
            WorktreeForget {
                path,
                worktree,
                force,
            } => reply(self.worktree_forget(path, worktree, force).await?),
            WorktreePrune { path } => reply(self.worktree_prune(path).await?),
            RoomRunnerStart { input } => reply(self.room_runner_start(input).await?),
            RoomRunnerAction { input } => reply(self.room_runner_action(input).await?),
            RoomRunnerState { id } => reply(self.room_runner_state(id)?),
            RoomRunnersList {} => reply(self.room_runners_list()?),
            RoomBackgroundCommandsList {} => reply(self.room_background_commands_list()),
            RoomApprovalsList {} => reply(self.room_approvals_list()),
            QuitHeard { request } => {
                self.quit_heard(request);
                reply(())
            }
            QuitApp {} => {
                self.quit_confirm();
                reply(())
            }
            ModRead { dir } => reply(self.mod_read(dir)?),
            ModInstall { source } => reply(self.mod_install(source).await?),
            ModProcessRun {
                argv,
                cwd,
                stdin,
                timeout_ms,
            } => reply(self.mod_process_run(argv, cwd, stdin, timeout_ms).await?),
            ModHttpFetch {
                url,
                method,
                headers,
                body,
            } => reply(self.mod_http_fetch(url, method, headers, body).await?),
            ModFsWrite { path, text } => reply(self.mod_fs_write(path, text)?),
            ModFsStat { path, resolve } => reply(self.mod_fs_stat(path, resolve)?),
            ModEnvGet { name } => reply(self.mod_env_get(name)),
            FolderAccept { path, who } => reply(self.folder_accept(path, who)?),
            FolderWithdraw { path } => reply(self.folder_withdraw(path)?),
            TrustStatus {} => reply(self.trust_status()?),
        }
    }
}

/// Every command name, read from the enum itself (serde lists the variants
/// when it meets an unknown one). For tests that compare clients with it.
pub fn names() -> Vec<String> {
    let error = Command::from_json(serde_json::json!({ "cmd": "\u{0}" })).unwrap_err();
    let listed = error
        .split_once("expected one of ")
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    listed
        .split(", ")
        .map(|name| name.trim_matches(|c| c == '`' || c == ' ').to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostPaths;
    use serde_json::json;

    #[test]
    fn curate_commands_parse() {
        let curate = Command::from_json(json!({"cmd":"room_curate","args":{"id":"r"}})).unwrap();
        assert!(matches!(curate, Command::RoomCurate { id } if id == "r"));
        let undo = Command::from_json(json!({"cmd":"room_curate_undo","args":{"id":"r"}})).unwrap();
        assert!(matches!(undo, Command::RoomCurateUndo { id } if id == "r"));
    }

    /// There is no Stop, Stopped or Resume: stopping an agent's output ends
    /// its computer use, and switching Unified Computer Use off ends all of it.
    #[test]
    fn computer_stop_is_not_a_command() {
        assert!(Command::from_json(json!({"cmd":"computer_stop","args":{}})).is_err());
        assert!(!names().iter().any(|name| name == "computer_stop"));
    }

    #[test]
    fn the_policy_table_agrees_with_the_wrappers_the_daemon_and_cli_call() {
        let probe = |cmd: &str, args: serde_json::Value| {
            Command::from_json(json!({"cmd": cmd, "args": args})).unwrap()
        };
        let cases = [
            (
                probe("room_post", json!({"id":"r","text":"hi"})),
                Policy::OPEN_TERMINAL,
            ),
            (
                probe(
                    "save_attachment",
                    json!({"room":"r","name":"n.txt","data":"aGk="}),
                ),
                Policy::OPEN_TERMINAL,
            ),
            (
                probe(
                    "room_decide",
                    json!({"id":"r","request":"q","approve":true}),
                ),
                Policy::PROTECTED_TERMINAL,
            ),
            (
                probe("room_set_plan", json!({"id":"r","on":true})),
                Policy::PROTECTED_TERMINAL,
            ),
            (
                probe(
                    "personal_send",
                    json!({"assistantId":"p","requestId":"q","text":"hi"}),
                ),
                Policy::PROTECTED,
            ),
            (
                probe(
                    "personal_send_checked",
                    json!({"assistantId":"p","expectedHostId":"owner","afterEvent":1,"requestId":"q","text":"hi"}),
                ),
                Policy::PROTECTED,
            ),
            (
                probe("computer_set_enabled", json!({"enabled":true})),
                Policy::PROTECTED,
            ),
            (
                probe("alfred_selection", json!({"request":{"kind":"check"}})),
                Policy::PROTECTED,
            ),
            // An agent's tool path must never switch app prompts off for itself.
            (
                probe("computer_set_app_prompts", json!({"skip":true})),
                Policy::PROTECTED,
            ),
            (
                probe("file_read", json!({"root":"/tmp","path":"x"})),
                Policy::OPEN,
            ),
            (probe("room_state", json!({"id":"r"})), Policy::OPEN),
        ];
        for (command, want) in &cases {
            assert_eq!(command.policy(), *want, "{command:?}");
            assert_eq!(command.requires_provenance(), want.provenance);
            assert_eq!(local_linux_cli_surface(command), want.linux_cli);
        }
    }

    #[test]
    fn terminal_attachment_surface_is_room_scoped_and_cannot_copy_or_read_host_paths() {
        let save = Command::from_json(json!({"cmd":"save_attachment","args":{"room":"thread","name":"notes.txt","data":"aGk="}})).unwrap();
        assert!(local_linux_cli_surface(&save));
        assert_eq!(local_linux_cli_room(&save), Some("thread"));
        for value in [
            json!({"cmd":"copy_attachment","args":{"room":"thread","path":"/etc/passwd"}}),
            json!({"cmd":"read_attachment","args":{"path":"/etc/passwd"}}),
        ] {
            let command = Command::from_json(value).unwrap();
            assert!(!local_linux_cli_surface(&command));
            assert_eq!(local_linux_cli_room(&command), None);
        }
    }

    /// Linux terminal admission on the production host (no isolated fixture):
    /// a real Work room is created and its Plan saved only after the recorded
    /// jail probe passed; a missing or failed probe refuses without changing
    /// anything; assistant execution rooms keep the receipt gate for every
    /// room command the terminal can send.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_local_cli_admission_saves_real_changes_only_after_the_probe() {
        use crate::assistant_tasks::{HumanRequest, TaskMode, TaskOwner};
        use apex_adapters::linux_jail::{self, JailState};
        // Project commands in other tests can publish a real probe verdict
        // while this test is simulating an unfinished startup check.
        const CHILD: &str = "APEX_TEST_LINUX_CLI_ADMISSION_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "command::tests::linux_local_cli_admission_saves_real_changes_only_after_the_probe",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let data =
            std::env::temp_dir().join(format!("apex-linux-cli-admission-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let cwd = data.join("workspace");
        std::fs::create_dir_all(&cwd).unwrap();
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let options = serde_json::to_value(apex_core::RoomOptions::default()).unwrap();
        let cli = |value: Value| {
            runtime.block_on(host.call_from_local_linux_cli(
                Command::from_json(value).unwrap(),
                Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
            ))
        };
        let create = |id: &str| json!({"cmd":"room_create","args":{"id":id,"participants":[],"options":options,"cwd":cwd.to_string_lossy()}});
        let plan = |on: bool| json!({"cmd":"room_set_plan","args":{"id":"cli","on":on}});
        let saved_plan = || {
            host.store()
                .room("cli")
                .unwrap()
                .map(|room| room.snapshot.plan)
        };
        let attachment = || json!({"cmd":"save_attachment","args":{"room":"cli","name":"notes.txt","data":"aGk="}});

        linux_jail::set_state_for_test(None);
        assert!(cli(create("cli"))
            .unwrap_err()
            .contains("hasn't finished its startup check"));
        assert!(cli(attachment())
            .unwrap_err()
            .contains("hasn't finished its startup check"));
        linux_jail::record_probe_state(JailState::Fails("no bubblewrap".into()));
        assert!(cli(create("cli"))
            .unwrap_err()
            .contains("failed its startup check: no bubblewrap"));
        assert_eq!(saved_plan(), None, "a refused create must not save a room");

        linux_jail::record_probe_state(JailState::Works);
        cli(create("cli")).unwrap();
        cli(plan(true)).unwrap();
        assert_eq!(saved_plan(), Some(true));
        let saved = cli(attachment()).unwrap().as_str().unwrap().to_owned();
        assert_eq!(std::fs::read(saved).unwrap(), b"hi");

        for state in [None, Some(JailState::Fails("probe failed".into()))] {
            linux_jail::set_state_for_test(state);
            assert!(cli(plan(false)).unwrap_err().contains("startup check"));
            assert_eq!(
                saved_plan(),
                Some(true),
                "a refused change must leave the saved Plan alone"
            );
        }

        // An assistant execution room: every room command still needs the receipt.
        linux_jail::record_probe_state(JailState::Works);
        let owner = TaskOwner {
            workspace_id: "workspace".into(),
            cwd: cwd.to_string_lossy().into_owned(),
            host_id: "host".into(),
            conversation_id: "parent".into(),
        };
        let task = host
            .assistant_tasks
            .submit_human_request(
                HumanRequest {
                    request_id: "linux-cli".into(),
                    owner: owner.clone(),
                    text: "work".into(),
                    destination: None,
                },
                "work".into(),
                None,
            )
            .unwrap();
        host.assistant_tasks
            .bind_execution(
                &task.id,
                task.revision,
                &owner,
                "cli".into(),
                TaskMode::ReadOnly,
                None,
            )
            .unwrap();
        assert!(cli(attachment())
            .unwrap_err()
            .contains("protected assistant execution room"));
        let participant = json!({"id":"a","display_name":"A","backend":{"kind":"agent","tool":"codex"},"access":"read"});
        for value in [
            json!({"cmd":"room_post","args":{"id":"cli","text":"hi"}}),
            json!({"cmd":"room_decide","args":{"id":"cli","request":"q","approve":true}}),
            json!({"cmd":"room_answer","args":{"id":"cli","request":"q","answers":[["yes"]]}}),
            plan(false),
            json!({"cmd":"room_set_options","args":{"id":"cli","options":options}}),
            json!({"cmd":"room_add_participant","args":{"id":"cli","participant":participant}}),
            json!({"cmd":"room_update_participant","args":{"id":"cli","participant":participant}}),
            json!({"cmd":"room_remove_participant","args":{"id":"cli","participant":"a"}}),
            create("cli"),
            json!({"cmd":"room_runner_start","args":{"id":"cli","requestId":"r","runner":{"schemaVersion":1,"kind":"goal","objective":"x","workers":["a"],"limits":{"schemaVersion":1,"maxTurns":1,"maxInvocations":1,"lifetimeMs":60000}}}}),
            json!({"cmd":"room_runner_action","args":{"id":"cli","runnerId":"r","expectedRevision":1,"requestId":"a","action":{"action":"resume"}}}),
        ] {
            let error = cli(value.clone()).unwrap_err();
            assert!(
                error.contains("protected provenance receipt"),
                "{value}: {error}"
            );
        }
        assert_eq!(saved_plan(), Some(true));
        assert!(!data.join("room-runners-v1.json").exists());
        linux_jail::set_state_for_test(None);
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn provenance_unverified_command_is_refused_before_any_mutation() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data =
            std::env::temp_dir().join(format!("apex-provenance-host-{}", std::process::id()));
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let command = Command::from_json(json!({"cmd":"personal_send","args":{"assistantId":"nonexistent","requestId":"r","text":"forge a human request"}})).unwrap();
        let error = runtime.block_on(host.call(command)).unwrap_err();
        assert!(error.contains("protected provenance receipt"), "{error}");
        let delegation = Command::from_json(json!({"cmd":"personal_project_delegate_ui","args":{"assistantId":"nonexistent","project":{"hostId":"host","workspaceId":"workspace","cwd":"/repo"},"sourceEventId":"","delegationId":"ui-task","brief":"Inspect login","destination":{"threadId":"thread","workers":["worker"],"newThread":false},"mode":"read_only","expectedRevision":1}})).unwrap();
        let error = runtime.block_on(host.call(delegation)).unwrap_err();
        assert!(error.contains("protected provenance receipt"), "{error}");
        let proposal = Command::from_json(json!({"cmd":"personal_project_propose_ui","args":{"assistantId":"nonexistent","project":{"hostId":"host","workspaceId":"workspace","cwd":"/repo"},"sourceEventId":"","delegationId":"ui-proposal","brief":"Inspect login","destination":{"threadId":"thread","workers":["worker"],"newThread":false},"mode":"read_only","expectedRevision":1}})).unwrap();
        let error = runtime.block_on(host.call(proposal)).unwrap_err();
        assert!(error.contains("protected provenance receipt"), "{error}");
        for value in [
            json!({"cmd":"refresh_tool_servers","args":{"room":"r","agent":"claude"}}),
            json!({"cmd":"room_runner_start","args":{"id":"r","requestId":"forged","runner":{"schemaVersion":1,"kind":"goal","objective":"unauthorized","workers":["w"],"limits":{"schemaVersion":1,"maxTurns":1,"maxInvocations":1,"lifetimeMs":60000}}}}),
            json!({"cmd":"room_runner_action","args":{"id":"r","runnerId":"r","expectedRevision":1,"requestId":"forged-action","action":{"action":"resume"}}}),
        ] {
            let error = runtime
                .block_on(host.call(Command::from_json(value).unwrap()))
                .unwrap_err();
            assert!(error.contains("protected provenance receipt"), "{error}");
        }
        assert!(!data.join("room-runners-v1.json").exists());
        assert!(!data.join("assistant-conversations-v1.json").exists());
        assert!(!crate::authority_file::fixture_path(
            &data.join("assistant-conversations-v1.json")
        )
        .exists());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn turn_answer_preference_accepts_existing_snake_case_transport_arguments() {
        let post = Command::from_json(
            json!({"cmd":"room_post","args":{"id":"r","text":"hi","interactive_answers":false}}),
        )
        .unwrap();
        assert!(matches!(
            post,
            Command::RoomPost {
                interactive_answers: Some(false),
                ..
            }
        ));
        let post_to = Command::from_json(json!({"cmd":"room_post_to","args":{"id":"r","text":"hi","targets":["bot"],"interactive_answers":false}})).unwrap();
        assert!(matches!(
            post_to,
            Command::RoomPostTo {
                interactive_answers: Some(false),
                ..
            }
        ));
        let retry = Command::from_json(json!({"cmd":"room_turn","args":{"id":"r","participants":["bot"],"interactive_answers":false}})).unwrap();
        assert!(matches!(
            retry,
            Command::RoomTurn {
                interactive_answers: Some(false),
                ..
            }
        ));
    }

    #[test]
    fn task_list_leaves_out_diffs_unless_asked() {
        let phone = Command::from_json(json!({"cmd":"assistant_tasks_list","args":{"owner":{"workspaceId":"w","cwd":"/p","hostId":"local","conversationId":"c"}}})).unwrap();
        assert!(
            matches!(
                phone,
                Command::AssistantTasksList {
                    include_diffs: false,
                    ..
                }
            ),
            "a client that never asks gets the small list"
        );
        let desktop = Command::from_json(json!({"cmd":"assistant_tasks_list","args":{"owner":{"workspaceId":"w","cwd":"/p","hostId":"local","conversationId":"c"},"includeDiffs":true}})).unwrap();
        assert!(matches!(
            desktop,
            Command::AssistantTasksList {
                include_diffs: true,
                ..
            }
        ));
    }

    #[test]
    fn phone_commands_parse() {
        let bot = Command::from_json(json!({"cmd": "phone_bot", "args": {"room": "r", "bot": "a", "name": "Ann", "request": {"kind": "act", "input": {"kind": "tap", "x": 5, "y": 6}}}})).unwrap();
        assert!(
            matches!(bot, Command::PhoneBot { ref room, ref request, .. } if room == "r" && *request == crate::phone::BotRequest::Act { input: crate::phone::Input::Tap { x: 5, y: 6 } })
        );
        assert!(matches!(
            Command::from_json(json!({"cmd": "phone_view", "args": {"since": 3}})).unwrap(),
            Command::PhoneView { since: 3 }
        ));
        assert!(matches!(
            Command::from_json(json!({"cmd": "phone_give_back", "args": {}})).unwrap(),
            Command::PhoneGiveBack {}
        ));
    }

    #[test]
    fn arguments_use_the_names_the_desktop_ui_sends() {
        let command = Command::from_json(
            json!({ "cmd": "api_models", "args": { "baseUrl": "http://x", "apiKeyEnv": "KEY" } }),
        )
        .unwrap();
        assert!(
            matches!(command, Command::ApiModels { base_url, api_key_env: Some(key) } if base_url == "http://x" && key == "KEY")
        );
        let command = Command::from_json(json!({ "cmd": "api_quote", "args": { "baseUrl": "http://x", "apiKeyEnv": "KEY", "model": "m", "media": { "duration": "5s" } } })).unwrap();
        assert!(
            matches!(command, Command::ApiQuote { model, media: Some(media), .. } if model == "m" && media.duration.as_deref() == Some("5s"))
        );
        let command = Command::from_json(
            json!({ "cmd": "api_balance", "args": { "baseUrl": "http://x", "apiKeyEnv": "KEY" } }),
        )
        .unwrap();
        assert!(
            matches!(command, Command::ApiBalance { base_url, api_key_env: Some(key) } if base_url == "http://x" && key == "KEY")
        );
        let command = Command::from_json(json!({ "cmd": "model_metrics", "args": { "model": "gpt-6.1-sol", "efforts": ["low", "high"], "current": "high", "local": false } })).unwrap();
        assert!(
            matches!(command, Command::ModelMetrics { model, efforts, current: Some(current), local: false } if model == "gpt-6.1-sol" && efforts == ["low", "high"] && current == "high")
        );
        let command = Command::from_json(
            json!({ "cmd": "export_thread", "args": { "fileName": "a.md", "contents": "x" } }),
        )
        .unwrap();
        assert!(matches!(command, Command::ExportThread { file_name, .. } if file_name == "a.md"));
        let command = Command::from_json(json!({ "cmd": "room_post_to", "args": { "id": "r", "text": "hi", "targets": ["null"] } })).unwrap();
        assert!(
            matches!(command, Command::RoomPostTo { targets, .. } if targets == vec![ParticipantId::new("null")])
        );
        assert!(matches!(
            Command::from_json(json!({ "cmd": "monitor_list" })).unwrap(),
            Command::MonitorList {}
        ));
        assert!(
            matches!(Command::from_json(json!({ "cmd": "monitor_get", "args": { "workspaceId": "workspace" } })).unwrap(), Command::MonitorGet { workspace_id } if workspace_id == "workspace")
        );
        let command = Command::from_json(
            json!({ "cmd": "monitor_suggest_sources", "args": { "cwd": "/project" } }),
        )
        .unwrap();
        assert!(matches!(command, Command::MonitorSuggestSources { cwd } if cwd == "/project"));
        let command = Command::from_json(json!({ "cmd": "monitor_sources_update", "args": { "workspaceId": "w", "cwd": "/project", "hostId": "local", "conversationId": "c", "files": ["README.md"], "threads": ["r"], "mode": "add" } })).unwrap();
        assert!(
            matches!(command, Command::MonitorSourcesUpdate { workspace_id, cwd, host_id, conversation_id, files, threads, mode } if workspace_id == "w" && cwd == "/project" && host_id == "local" && conversation_id == "c" && files == ["README.md"] && threads == ["r"] && mode == "add")
        );
        let profile = json!({ "id": "helper", "display_name": "Helper", "backend": { "kind": "open_ai_compatible", "base_url": "http://x", "model": "m" } });
        let command = Command::from_json(json!({ "cmd": "monitor_assign", "args": { "workspaceId": "w", "cwd": "/p", "hostId": "local", "text": "t", "files": ["a.md"], "threads": ["r"], "profile": profile } })).unwrap();
        assert!(
            matches!(command, Command::MonitorAssign { workspace_id, host_id, files, threads, .. } if workspace_id == "w" && host_id == "local" && files == ["a.md"] && threads == ["r"])
        );
        let command = Command::from_json(json!({ "cmd": "monitor_resolve", "args": { "workspaceId": "w", "findingId": "f", "status": "snoozed", "snoozedUntil": 5 } })).unwrap();
        assert!(
            matches!(command, Command::MonitorResolve { finding_id, snoozed_until: Some(5), .. } if finding_id == "f")
        );
        assert!(matches!(
            Command::from_json(
                json!({ "cmd": "monitor_check_now", "args": { "workspaceId": "w" } })
            )
            .unwrap(),
            Command::MonitorCheckNow { .. }
        ));
        assert!(
            matches!(Command::from_json(json!({ "cmd": "monitor_pause", "args": { "workspaceId": "w", "paused": true, "cwd": "/p", "hostId": "h", "conversationId": "c" } })).unwrap(), Command::MonitorPause { cwd: Some(cwd), host_id: Some(host), conversation_id: Some(conversation), .. } if cwd == "/p" && host == "h" && conversation == "c")
        );
    }

    #[test]
    fn a_command_without_arguments_may_leave_them_out() {
        assert!(matches!(
            Command::from_json(json!({ "cmd": "data_folder" })),
            Ok(Command::DataFolder {})
        ));
        assert!(matches!(
            Command::from_json(json!({ "cmd": "data_folder", "args": {} })),
            Ok(Command::DataFolder {})
        ));
    }

    #[test]
    fn unknown_commands_and_bad_arguments_are_errors() {
        assert!(Command::from_json(json!({ "cmd": "rm_rf" }))
            .unwrap_err()
            .contains("unknown variant"));
        assert!(
            Command::from_json(json!({ "cmd": "pty_write", "args": { "id": "p" } }))
                .unwrap_err()
                .contains("data")
        );
    }

    #[test]
    fn terminal_list_and_attach_commands_deserialize() {
        assert!(matches!(
            Command::from_json(json!({ "cmd": "pty_list" })).unwrap(),
            Command::PtyList { query: None }
        ));
        assert!(
            matches!(Command::from_json(json!({ "cmd": "pty_attach", "args": { "id": "pane-1" } })).unwrap(), Command::PtyAttach { id } if id == "pane-1")
        );
        assert!(
            matches!(Command::from_json(json!({ "cmd": "pty_rename", "args": { "id": "pane-1", "name": "dev server" } })).unwrap(), Command::PtyRename { id, name } if id == "pane-1" && name == "dev server")
        );
    }

    #[test]
    fn handoff_preparation_command_deserializes_exact_payload() {
        let command = Command::from_json(json!({"cmd":"assistant_handoff_prepare","args":{"requestId":"child","batchId":"batch","owner":{"workspaceId":"w","cwd":"/p","hostId":"h","conversationId":"c"},"revision":2,"originalRequest":"Ask Null to fix login","brief":"Fix login","destination":{"threadId":"t","workers":["null"],"newThread":false},"mode":"isolated","reviewCriteria":[]}})).unwrap();
        assert!(
            matches!(command, Command::AssistantHandoffPrepare { input } if input.batch_id == "batch" && input.revision == 2)
        );
    }

    #[test]
    fn chat_promote_accepts_per_bot_access_and_a_request_id() {
        let command = Command::from_json(json!({"cmd":"chat_promote","args":{"source":"chat-1","target":"work-1","cwd":"/srv/denver-trip","upto":42,"access":{"null":"full","jigga":"read"},"requestId":"move-1"}})).unwrap();
        let Command::ChatPromote {
            source,
            target,
            cwd,
            upto,
            access,
            request_id,
        } = command
        else {
            panic!("wrong command")
        };
        assert_eq!(
            (
                source.as_str(),
                target.as_str(),
                cwd.as_str(),
                upto,
                request_id.as_deref()
            ),
            (
                "chat-1",
                "work-1",
                "/srv/denver-trip",
                Some(42),
                Some("move-1")
            )
        );
        let access = access.expect("access map");
        assert_eq!(access.get("null"), Some(&Access::Full));
        assert_eq!(access.get("jigga"), Some(&Access::Read));
        // A phone that sends only the three required fields still parses.
        let bare = Command::from_json(json!({"cmd":"chat_promote","args":{"source":"chat-1","target":"work-1","cwd":"/repo"}})).unwrap();
        assert!(matches!(
            bare,
            Command::ChatPromote {
                upto: None,
                access: None,
                request_id: None,
                ..
            }
        ));
        // Access outside the four the room understands is refused at the wire.
        assert!(Command::from_json(json!({"cmd":"chat_promote","args":{"source":"c","target":"w","cwd":"/repo","access":{"null":"root"}}})).is_err());
    }

    #[test]
    fn computer_set_cursor_image_deserializes_canonical_and_legacy() {
        // Canonical camelCase from UI
        let canonical = Command::from_json(json!({
            "cmd": "computer_set_cursor_image",
            "args": {
                "imageBase64": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNiAAAABgADNjd8qAAAAABJRU5ErkJggg==",
                "hotspotX": 12.0,
                "hotspotY": 14.0
            }
        })).expect("canonical key should deserialize");
        let Command::ComputerSetCursorImage {
            image_base64,
            hotspot_x,
            hotspot_y,
        } = canonical
        else {
            panic!("expected ComputerSetCursorImage");
        };
        assert!(image_base64.starts_with("iVBOR"));
        assert_eq!(hotspot_x, Some(12.0));
        assert_eq!(hotspot_y, Some(14.0));

        // Legacy snake_case format
        let legacy = Command::from_json(json!({
            "cmd": "computer_set_cursor_image",
            "args": {
                "image_base64": "iVBORw0KGgoAAAANSUhEUg==",
                "hotspot_x": 0.0,
                "hotspot_y": 0.0
            }
        }))
        .expect("legacy key should deserialize");
        let Command::ComputerSetCursorImage {
            image_base64: leg_b64,
            hotspot_x: leg_x,
            hotspot_y: leg_y,
        } = legacy
        else {
            panic!("expected ComputerSetCursorImage");
        };
        assert_eq!(leg_b64, "iVBORw0KGgoAAAANSUhEUg==");
        assert_eq!(leg_x, Some(0.0));
        assert_eq!(leg_y, Some(0.0));

        // Duplicate field: sending both imageBase64 and image_base64 fails serde deserialization
        let dup = Command::from_json(json!({
            "cmd": "computer_set_cursor_image",
            "args": {
                "imageBase64": "abc",
                "image_base64": "abc"
            }
        }));
        assert!(
            dup.is_err(),
            "duplicate alias fields must be rejected by serde"
        );
    }

    /// The socket is open to anything running as this user, including bots with a shell.
    #[tokio::test]
    async fn a_raw_local_caller_cannot_reach_the_persons_browser() {
        let folder =
            std::env::temp_dir().join(format!("apex-browser-authority-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let host = Host::new(
            crate::HostPaths {
                data: folder.clone(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        let session =
            Command::from_json(serde_json::json!({ "cmd": "personal_browser_session" })).unwrap();
        assert!(host
            .call(session)
            .await
            .unwrap_err()
            .contains("protected provenance receipt"));
        for (cmd, args) in [
            ("browser_tabs", serde_json::json!({})),
            ("browser_tab_open", serde_json::json!({})),
            (
                "browser_tab_share",
                serde_json::json!({ "tab": "t", "thread": "r", "share": true }),
            ),
            (
                "browser_tab_control",
                serde_json::json!({ "tab": "t", "take": true }),
            ),
            (
                "browser_tab_frame",
                serde_json::json!({ "tab": "t", "after": 0 }),
            ),
            (
                "browser_tab_input",
                serde_json::json!({ "tab": "t", "events": [{ "kind": "reload" }] }),
            ),
            ("browser_tab_stop", serde_json::json!({ "tab": "t" })),
            ("personal_browser_view", serde_json::json!({})),
            (
                "personal_browser_take_over",
                serde_json::json!({ "on": true }),
            ),
            (
                "personal_browser_input",
                serde_json::json!({ "input": { "kind": "back" } }),
            ),
        ] {
            let mut args = args;
            assert!(
                Command::from_json(serde_json::json!({ "cmd": cmd, "args": args })).is_err(),
                "{cmd} needs a session"
            );
            args["session"] = serde_json::json!("guessed");
            let command =
                Command::from_json(serde_json::json!({ "cmd": cmd, "args": args })).unwrap();
            assert_eq!(
                host.call(command).await.unwrap_err(),
                "browser_session_required",
                "{cmd}"
            );
        }
        let issued = host
            .call_assuming_verified_ui_for_test(Command::PersonalBrowserSession {})
            .await
            .unwrap();
        let session = issued["session"].as_str().unwrap();
        let reply = host
            .call(Command::BrowserTabFrame {
                session: session.into(),
                tab: "missing".into(),
                after: 0,
            })
            .await;
        assert_eq!(
            reply.unwrap_err(),
            "tab_not_found",
            "the UI's session passes the gate"
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn names_lists_every_command() {
        let names = names();
        assert_eq!(names.len(), 354);
        for name in [
            "code_run_start",
            "code_run_stop",
            "personal_push_info",
            "alfred_selection",
            "deck_viewer_offer",
            "deck_viewer_desktop",
            "deck_viewer_phone",
            "personal_worker_health",
            "personal_send_checked",
            "personal_machine_service",
            "personal_machine_copy",
            "personal_project_request",
            "personal_project_bridge",
            "personal_chat_reply_checked",
            "personal_decide_checked",
            "personal_cancel_checked",
            "personal_transfer",
            "personal_home",
            "personal_watch_set",
            "personal_proposal_decide",
            "worktree_managed",
            "folder_create",
            "settings_telemetry_layer_set",
            "settings_agents_open_pull_requests_set",
            "settings_auto_compact_set",
            "room_delete_preview",
            "sub_thread_create",
            "linked_thread_query",
            "usage_snapshot",
            "usage_plan_reset",
            "auto_resets_get",
            "auto_resets_set",
            "auto_resets_seen",
            "provider_list",
            "provider_save",
            "provider_remove",
            "provider_key_set",
            "provider_key_remove",
            "provider_models",
            "provider_login_list",
            "provider_login_start",
            "provider_login_status",
            "provider_login_submit",
            "provider_login_cancel",
            "finance_snapshot",
            "finance_keys_save",
            "finance_keys_remove",
            "finance_link_begin",
            "finance_link_complete",
            "finance_link_exchange",
            "finance_sync",
            "finance_item_unlink",
            "project_triage_feedback",
            "task_delegate",
            "task_run",
            "project_triage_queue",
            "project_triage_diff",
            "project_triage_review",
            "project_triage_reviewers",
            "project_triage_dispatch_review",
            "project_triage_merge",
            "project_triage_ready",
            "print_grant_create",
            "print_grant_revoke",
            "print_grant_list",
            "print_turn",
            "design_read",
            "design_save",
            "session_save_layout",
            "search_open",
            "search",
            "search_cancel",
            "personal_handoff_select",
            "personal_handoff_control",
            "personal_handoff_options",
            "personal_handoff_question",
            "room_hold_pause",
            "room_hold_post",
            "room_hold_resume",
            "room_hold_edit",
            "room_hold_remove",
            "room_refresh_plans",
            "room_apply_access",
            "room_curate",
            "room_curate_undo",
            "chat_profiles",
            "agent_profile_list",
            "agent_profile_save",
            "provider_setup_begin",
            "chat_list",
            "chat_create",
            "chat_update_meta",
            "chat_add_participant",
            "chat_update_participant",
            "chat_remove_participant",
            "chat_import",
            "chat_message_claim",
            "chat_merge_history",
            "chat_promote",
            "chat_promote_abandon",
        ] {
            assert!(names.contains(&name.to_owned()), "{name}");
        }
        assert!(names.contains(&"model_metrics".to_string()));
        for name in ["phone_devices", "phone_control"] {
            assert!(names.contains(&name.to_owned()));
        }
        assert!(names.contains(&"bot_copies_set_check".to_string()));
        for name in [
            "personal_task_lifecycle",
            "personal_reply_cancel",
            "personal_archive",
        ] {
            assert!(names.contains(&name.to_owned()));
        }
        for name in [
            "personal_avatar_options",
            "personal_avatar_generate",
            "personal_avatar_status",
            "personal_avatar_cancel",
            "personal_avatar_asset",
        ] {
            assert!(names.contains(&name.to_owned()));
        }
        for name in [
            "legacy_import_preview",
            "legacy_import_apply",
            "legacy_import_history",
        ] {
            assert!(names.contains(&name.to_owned()));
        }
        for name in [
            "project_memory_list",
            "project_memory_save",
            "project_memory_forget",
            "project_memory_stage",
            "project_memory_promote",
        ] {
            assert!(names.contains(&name.to_owned()));
        }
        assert!(names.contains(&"room_plan_reset".to_string()));
        assert!(names.contains(&"room_runners_list".to_string()));
        assert!(names.contains(&"room_background_commands_list".to_string()));
        assert!(names.contains(&"room_approvals_list".to_string()));
        assert!(names.contains(&"voice_capabilities".to_string()));
        assert!(names.contains(&"post_capabilities".to_string()));
        assert!(names.contains(&"room_stop_request".to_string()));
        assert!(names.contains(&"room_bot_models".to_string()));
        assert!(names.contains(&"agent_bot_models".to_string()));
        assert!(names.contains(&"file_write".to_string()));
        assert!(names.contains(&"answers_load".to_string()));
        assert!(names.contains(&"personal_project_delegate".to_string()));
        assert!(names.contains(&"personal_project_delegate_ui".to_string()));
        assert!(names.contains(&"personal_project_propose_ui".to_string()));
        assert!(names.contains(&"answer_save".to_string()));
        assert!(names.contains(&"room_steps".to_string()));
        assert!(names.contains(&"personal_steps".to_string()));
        assert!(names.contains(&"personal_workspace_configure".to_string()));
        assert!(names.contains(&"personal_send".to_string()));
        assert!(names.contains(&"personal_send_checked".to_string()));
        assert!(names.contains(&"personal_react".to_string()));
        assert!(names.contains(&"monitor_react".to_string()));
        assert!(names.contains(&"assistant_overview".to_string()));
        assert!(names.contains(&"api_quote".to_string()));
        assert!(names.contains(&"room_answer".to_string()));
        assert!(names.contains(&"room_import".to_string()));
        assert!(names.contains(&"room_set_plan".to_string()));
        assert!(names.contains(&"room_state".to_string()));
        assert!(names.contains(&"room_mount".to_string()));
        assert!(names.contains(&"session_load".to_string()));
        assert!(names.contains(&"mod_env_get".to_string()));
        assert!(names.contains(&"monitor_list".to_string()));
        assert!(names.contains(&"monitor_get".to_string()));
        for phone in [
            "phone_status",
            "phone_start",
            "phone_stop",
            "phone_view",
            "phone_human",
            "phone_give_back",
            "phone_bot",
            "phone_chat_queued",
            "task_start",
            "task_status",
        ] {
            assert!(names.contains(&phone.to_string()), "{phone}");
        }
        assert!(names.contains(&"monitor_suggest_sources".to_string()));
        for write in [
            "monitor_assign",
            "monitor_connect",
            "monitor_watch_save",
            "monitor_watch_stop",
            "monitor_sources_update",
            "monitor_message",
            "monitor_pause",
            "monitor_check_now",
            "monitor_resolve",
        ] {
            assert!(names.contains(&write.to_string()), "{write}");
        }
    }

    /// The names in `call("…")` and `invoke<T>("…")` in a UI source file.
    fn sent_by(source: &str) -> Vec<&str> {
        let mut sent = Vec::new();
        for (at, _) in source.match_indices("(\"") {
            let mut before = &source[..at];
            // Step back over a type argument, which may hold `<…>` of its own.
            if before.ends_with('>') {
                let mut depth = 0;
                let Some(open) = before.char_indices().rev().find(|&(_, c)| {
                    depth += match c {
                        '>' => 1,
                        '<' => -1,
                        _ => 0,
                    };
                    depth == 0
                }) else {
                    continue;
                };
                before = &before[..open.0];
            }
            if before.ends_with(".call") || before.ends_with(" call") || before.ends_with(" invoke")
            {
                let name = &source[at + 2..];
                sent.push(&name[..name.find('"').unwrap()]);
            }
        }
        sent
    }

    /// The Electron UI sends commands to the daemon by name, so each one it
    /// sends must be one the host takes.
    #[test]
    fn every_command_the_ui_sends_is_one_the_host_takes() {
        let names = names();
        let sent: Vec<&str> = [
            include_str!("../../../src/commandBackend.ts"),
            include_str!("../../../src/electronShell.ts"),
            include_str!("../../../src/mods/host.ts"),
        ]
        .into_iter()
        .flat_map(sent_by)
        .collect();
        assert!(sent.len() > 40, "only found {sent:?}");
        let unknown: Vec<&&str> = sent
            .iter()
            .filter(|name| !names.iter().any(|n| n == *name))
            .collect();
        assert!(
            unknown.is_empty(),
            "the host has no command named {unknown:?}"
        );
    }

    #[test]
    fn call_answers_with_the_methods_result_as_json() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let data = std::env::temp_dir().join(format!("apex-host-call-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let call = |value: Value| runtime.block_on(host.call(Command::from_json(value).unwrap()));

        assert_eq!(
            call(json!({ "cmd": "data_folder" })),
            Ok(json!(data.join("saved-chats-v1").to_string_lossy()))
        );
        assert_eq!(call(json!({ "cmd": "session_load" })), Ok(Value::Null));
        assert_eq!(
            call(json!({ "cmd": "session_save", "args": { "session": { "version": 1 } } })),
            Ok(Value::Null)
        );
        assert_eq!(
            call(json!({ "cmd": "session_load" })),
            Ok(json!({ "version": 1 }))
        );
        let saved = call(json!({ "cmd": "save_attachment", "args": { "room": "r", "name": "a.txt", "data": "aGk=" } })).unwrap();
        assert_eq!(
            call(json!({ "cmd": "read_attachment", "args": { "path": saved } })),
            Ok(json!("aGk="))
        );
        // A supported large file spans multiple pages, each below the smallest
        // transport frame. The final page starts exactly at its raw byte offset.
        let movie = data.join("library").join("large.mp4");
        std::fs::create_dir_all(movie.parent().unwrap()).unwrap();
        let mut contents = vec![0; 3 * 1024 * 1024];
        contents.extend_from_slice(b"hi");
        std::fs::write(&movie, &contents).unwrap();
        let page = |offset: u64| {
            call(json!({ "cmd": "read_attachment", "args": { "path": movie, "offset": offset } }))
        };
        let first = page(0).unwrap();
        assert_eq!(first["total"], contents.len());
        assert_eq!(first["data"].as_str().unwrap().len(), 4 * 1024 * 1024);
        assert_eq!(
            page(3 * 1024 * 1024),
            Ok(json!({"data": "aGk=", "total": contents.len()}))
        );
        assert!(page(contents.len() as u64 + 1).is_err());
        let picture = call(json!({ "cmd": "save_attachment", "args": { "room": "r", "name": "a.png", "data": "iVBORw0KGgo=" } })).unwrap();
        let kept = call(
            json!({ "cmd": "import_reply_image", "args": { "room": "r", "path": picture, "by": "Null" } }),
        );
        assert!(kept.is_ok(), "{kept:?}");
        let library = call(json!({ "cmd": "library_list" })).unwrap();
        assert_eq!(library[0]["bytes"], json!(8), "{library}");
        assert_eq!(
            call(json!({ "cmd": "room_post", "args": { "id": "nope", "text": "hi" } })),
            Err("no group chat with id nope".into())
        );
        let project = data.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("README.md"), "not returned").unwrap();
        assert_eq!(call(json!({ "cmd": "monitor_suggest_sources", "args": { "cwd": project.to_string_lossy() } })).unwrap(), json!({ "files": ["README.md"] }));
        let saved_chats = std::fs::canonicalize(data.join("saved-chats-v1"))
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let listed =
            call(json!({ "cmd": "folder_list", "args": { "path": data.to_string_lossy() } }))
                .unwrap();
        assert!(
            listed["folders"]
                .as_array()
                .unwrap()
                .contains(&json!("saved-chats-v1")),
            "{listed}"
        );
        assert_eq!(listed["truncated"], json!(false));
        assert_eq!(
            call(json!({ "cmd": "folder_list", "args": { "path": saved_chats } })).unwrap()["path"],
            json!(saved_chats)
        );
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn local_model_metrics_never_download() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let data =
            std::env::temp_dir().join(format!("apex-host-model-metrics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let args = json!({ "cmd": "model_metrics", "args": { "model": "gpt-6.1-sol", "efforts": [], "current": null, "local": true } });
        assert_eq!(
            runtime.block_on(host.call(Command::from_json(args).unwrap())),
            Ok(Value::Null)
        );
        assert!(
            !data.join("model-metrics.json").exists(),
            "a local model with no override must not start a download"
        );
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn monitor_mutations_reject_stale_owner_guards_and_keep_legacy_calls() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data = std::env::temp_dir().join(format!(
            "apex-host-monitor-guard-{}-{nonce}",
            std::process::id()
        ));
        let first_project = data.join("first");
        let second_project = data.join("second");
        std::fs::create_dir_all(&first_project).unwrap();
        std::fs::create_dir_all(&second_project).unwrap();
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let call = |value: Value| runtime.block_on(host.call(Command::from_json(value).unwrap()));
        let profile = json!({ "id": "helper", "display_name": "Helper", "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:9", "model": "m" } });
        let assign = |cwd: &std::path::Path, text: &str, only_if_absent: bool| {
            json!({
                "cmd": "monitor_assign", "args": { "workspaceId": "w", "cwd": cwd.to_string_lossy(), "hostId": "local", "text": text, "profile": profile, "onlyIfAbsent": only_if_absent }
            })
        };
        let first = call(assign(&first_project, "first responsibility", false)).unwrap();
        assert!(call(assign(&first_project, "must not replace", true)).is_err());
        assert_eq!(
            call(json!({ "cmd": "monitor_get", "args": { "workspaceId": "w" } })).unwrap(),
            first
        );

        let second = call(assign(&second_project, "second responsibility", false)).unwrap();
        let stale = json!({ "cwd": first["cwd"], "hostId": first["hostId"], "conversationId": first["conversationId"] });
        let guarded = |cmd: &str, mut args: Value| {
            args.as_object_mut()
                .unwrap()
                .extend(stale.as_object().unwrap().clone());
            json!({ "cmd": cmd, "args": args })
        };
        for command in [
            guarded(
                "monitor_message",
                json!({ "workspaceId": "w", "text": "stale redirect" }),
            ),
            guarded(
                "monitor_pause",
                json!({ "workspaceId": "w", "paused": true }),
            ),
            guarded("monitor_check_now", json!({ "workspaceId": "w" })),
            guarded(
                "monitor_resolve",
                json!({ "workspaceId": "w", "findingId": "gone", "status": "resolved" }),
            ),
        ] {
            assert!(call(command).is_err());
            assert_eq!(
                call(json!({ "cmd": "monitor_get", "args": { "workspaceId": "w" } })).unwrap(),
                second
            );
        }
        assert!(call(json!({ "cmd": "monitor_pause", "args": { "workspaceId": "w", "paused": true, "cwd": second["cwd"] } })).is_err());
        assert_eq!(
            call(json!({ "cmd": "monitor_get", "args": { "workspaceId": "w" } })).unwrap(),
            second
        );
        let third = call(assign(&second_project, "third responsibility", false)).unwrap();
        let stale_conversation = json!({ "cwd": second["cwd"], "hostId": second["hostId"], "conversationId": second["conversationId"] });
        let mut pause_args = json!({ "workspaceId": "w", "paused": true });
        pause_args
            .as_object_mut()
            .unwrap()
            .extend(stale_conversation.as_object().unwrap().clone());
        assert!(call(json!({ "cmd": "monitor_pause", "args": pause_args })).is_err());
        assert_eq!(
            call(json!({ "cmd": "monitor_get", "args": { "workspaceId": "w" } })).unwrap(),
            third
        );
        let legacy = call(json!({ "cmd": "monitor_message", "args": { "workspaceId": "w", "text": "legacy call" } })).unwrap();
        assert_eq!(
            legacy["messages"].as_array().unwrap().last().unwrap()["text"],
            "legacy call"
        );
        let null_guard = call(json!({ "cmd": "monitor_pause", "args": { "workspaceId": "w", "paused": true, "cwd": null, "hostId": null, "conversationId": null } })).unwrap();
        assert_eq!(null_guard["paused"], true);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn monitor_reads_return_empty_null_persisted_findings_and_corruption_errors() {
        use crate::monitor::{Finding, MonitorDocument, ProjectMonitor};
        use crate::storage::Store;
        use std::time::{SystemTime, UNIX_EPOCH};

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data =
            std::env::temp_dir().join(format!("apex-host-monitors-{}-{nonce}", std::process::id()));
        let paths = HostPaths {
            data: data.clone(),
            downloads: None,
        };
        let host = Host::new(paths.clone(), runtime.handle().clone());
        let call = |host: &Arc<Host>, value: Value| {
            runtime.block_on(host.call(Command::from_json(value).unwrap()))
        };

        assert_eq!(call(&host, json!({ "cmd": "monitor_list" })), Ok(json!([])));
        assert_eq!(
            call(
                &host,
                json!({ "cmd": "monitor_get", "args": { "workspaceId": "missing" } })
            ),
            Ok(Value::Null)
        );

        let mut monitor = ProjectMonitor::new(
            "workspace-a".into(),
            "conversation-a".into(),
            "/workspace".into(),
            "host-a".into(),
            "profile-a".into(),
            "Keep the project healthy".into(),
            vec![],
            vec![],
            10,
        );
        let finding = Finding {
            id: "finding-a".into(),
            summary: "Build is failing".into(),
            reason: "The latest build reported an error".into(),
            confidence: "high".into(),
            next_step: "Inspect the compiler output".into(),
            evidence: vec![],
            status: "open".into(),
            first_seen_at: 11,
            last_seen_at: 12,
            last_notified_at: None,
            snoozed_until: None,
            deadline_at: None,
            deadline_assessed_at: None,
        };
        monitor.findings.push(finding.clone());
        let store = Store::new(data.join("saved-chats-v1"));
        store
            .save_monitors(&MonitorDocument {
                version: 1,
                monitors: vec![monitor.clone()],
            })
            .unwrap();

        // A fresh host simulates an owner host recreated after restart. Reads must come
        // from disk directly and retain attention details such as findings.
        drop(host);
        let reopened = Host::new(paths, runtime.handle().clone());
        let listed = call(&reopened, json!({ "cmd": "monitor_list" })).unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 1);
        assert_eq!(listed[0]["workspaceId"], json!("workspace-a"));
        assert_eq!(listed[0]["findings"][0]["id"], json!("finding-a"));
        assert_eq!(listed[0]["findings"][0]["summary"], json!(finding.summary));
        assert_eq!(
            call(
                &reopened,
                json!({ "cmd": "monitor_get", "args": { "workspaceId": "workspace-a" } })
            ),
            Ok(json!(monitor))
        );
        assert_eq!(
            call(
                &reopened,
                json!({ "cmd": "monitor_get", "args": { "workspaceId": "other" } })
            ),
            Ok(Value::Null)
        );

        std::fs::write(
            data.join("saved-chats-v1").join("monitor.json"),
            "broken document",
        )
        .unwrap();
        assert!(call(&reopened, json!({ "cmd": "monitor_list" }))
            .unwrap_err()
            .contains("Could not read saved data"));
        assert!(call(
            &reopened,
            json!({ "cmd": "monitor_get", "args": { "workspaceId": "workspace-a" } })
        )
        .unwrap_err()
        .contains("Could not read saved data"));
        assert_eq!(
            std::fs::read_to_string(data.join("saved-chats-v1").join("monitor.json")).unwrap(),
            "broken document"
        );
        let _ = std::fs::remove_dir_all(data);
    }
}

#[cfg(test)]
mod linux_attested_saves {
    use super::*;
    use serde_json::json;
    fn cmd(name: &str, args: Value) -> Command {
        Command::from_json(json!({"cmd": name, "args": args})).unwrap()
    }

    #[test]
    fn receipts_may_carry_the_raising_saves_but_the_layout_save_needs_none() {
        for (name, args) in [
            ("session_save", json!({"session": {}})),
            ("settings_save", json!({"settings": {}})),
            ("settings_code_mode_set", json!({"enabled": true})),
            (
                "settings_agent_copies_set",
                json!({"enabled": true, "maxPerAgent": 4}),
            ),
            ("skill_save", json!({"skill": {"title": "T", "description": "D", "instructions": "I"}})),
            ("skill_delete", json!({"id": "my-t"})),
            ("settings_skills_set", json!({"agentsLoad": true})),
            ("provider_save", json!({"id": "p-1", "name": "P", "baseUrl": "https://p.example/v1", "needsKey": true})),
        ] {
            let command = cmd(name, args);
            assert!(
                attested_on_linux(&command) && receipt_admits(&command),
                "{name}"
            );
            // Still open elsewhere: a receipt is extra proof on Linux, not a new requirement on the Mac.
            assert!(!command.requires_provenance(), "{name}");
        }
        let layout = cmd("session_save_layout", json!({"session": {}}));
        assert!(
            !attested_on_linux(&layout)
                && !receipt_admits(&layout)
                && !layout.requires_provenance()
        );
        assert!(
            !local_linux_cli_surface(&layout),
            "the terminal surface gains nothing"
        );
        assert!(!receipt_admits(&cmd("session_load", json!({}))));
    }
}
