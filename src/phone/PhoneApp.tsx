import { DEFAULT_REASONING_ICON, type ReasoningIconStyle } from "../reasoningIcons";
import { ReasoningIconPicker } from "../ReasoningIconPicker";
import { ReasoningIconContext } from "../ReasoningIcon";
import { usePhoneSending } from "./usePhoneSending";
import { MAX_STEPS_SHOWN, PhoneActivitySteps, PhoneWorkingTurn } from './PhoneWorkingTurn';
import { phoneCompanionMode } from './phoneCompanion';
import { LinkedMedia } from '../media/LinkedMedia';
import { PhoneComposerRow } from '../ThreadComposer';
import { fitPhoneComposer } from '../fit';
import { addTokenUsage } from "../tokenUsage";
import { resetKeys, spendOnce } from "../resetCredits";
import { gatewayPlan, planProvider, planModel } from "../gatewayTelemetry";
import '../runner/runner.css';
import { useRunner } from '../runner/useRunner.ts';
import { useRunnerOffer, type RunnerOffer } from '../runner/useRunnerOffer.ts';
import { mutateRunnerDetailed, runnerCommand, runnerAction } from '../runner/client.ts';
import { oneAtATime, runnerAsk, runnerStatus, type RunnerAnswer } from '../runner/ask.ts';
import { runnerNote } from '../runner/notes.ts';
import { runnerAnswerTalk, runnerTalk, runThreadName, type RunnerOutcome } from '../runner/talk.ts';
import { RunnerNoteLine, RunnerStartedLabel } from '../runner/RunnerNoteLine.tsx';
import { RunnerProgressLine } from '../runner/RunnerProgressLine.tsx';
import { RunnerQuestion } from '../runner/RunnerQuestion.tsx';
import { RunnerStartBar } from '../runner/RunnerStartBar.tsx';
import { RunnerSheet } from './RunnerSheet.tsx';
import { defaultLimitsForKind, formatInterval, type RunnerKind, type RunnerSnapshot, type RunnerActionTag, type RunnerLimits, type RunnerConfig } from '../runner/types.ts';
import { parseComposer, postable, type Command as SlashCommand } from '../commands.ts';
import { CLEAR_BUSY, CLEARED, chatCommandRefusal, commandRefusal, imageLabel, imageMessage, unknownCommand } from "../commandRules";
import { curateNotice, failedNotice, undoNotice } from "../curationNotes";
import { exportFileName, exportJson, exportMarkdown, type ThreadExport } from "../exportThread";
import { shareThreadFile } from "./threadShare";
import { EMPTY_FEEDBACK_NOTICE, FEEDBACK_NOTICE_MS, expireFeedbackNotice, nextFeedbackNotice, type FeedbackNotice } from "./feedbackNotice";
import { alfredComputers } from "./alfredComputers";
import { discardAlfredTextDraftsForMachine, moveAlfredDraftMachine, rememberAlfredDraftHost } from "./alfredTextDraft";
import { createPhoneVoice, personalVoiceLane, type PhoneVoice } from './phoneVoice.ts';
import { setMachineReader } from '../voice/coordinator.ts';
import { PhoneInterruptedWorkReply, PhoneParticipantHold, type PhoneHoldAction } from "./PhoneParticipantHold";
import { interruptedWorkReplies } from "../workParticipantHolds";
import { postFromPhone } from './phonePost.ts';
import { keepAwake, observeCalls, callAvailable, restoreCapture } from './callScreen.ts';
import { VoiceCall, PhoneCallBar, usePhoneCallSlot, type PhoneVoiceWho } from './VoiceCall.tsx';
import { composerButton } from '../voice/callView.ts';
import { Capacitor } from "@capacitor/core";
import { App } from "@capacitor/app";
import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type ReactNode, type RefObject } from "react";

import { botChangeGate, botSendGate } from "../phoneBots";
import { AppearanceSettings } from "../AppearanceSettings";
import { MachinePage } from "./MachinePage";
import { PhoneCodeReview, ReviewAttentionWatch } from "./PhoneCodeReview";
import { PhoneAppPermissionsScreen, PhoneComputerUseScreen, usePhoneComputerStatus } from "./ComputerUseSettings";
import { defaultAppearanceSettings, type AppearanceSettings as AppearanceState } from "../themes";
import { loadPhoneReasoningIcon, savePhoneReasoningIcon, applyPhoneTheme, loadPhoneAppearance, savePhoneAppearance, loadPhoneChipStyle, savePhoneChipStyle, loadPhoneReplyNames, savePhoneReplyNames, loadPhoneThreadPulls, savePhoneThreadPulls, loadPhoneThinkingIndicator, savePhoneThinkingIndicator } from "./appearance";
import type { ThinkingIndicator } from "../thinkingMotion";
import { ChipStylePicker } from "../ChipStylePicker";
import { ThinkingIndicatorControls } from "../ThinkingIndicatorControls";
import type { ChipStyle } from "../botChip";
import { ApprovalCard } from "../ApprovalCard";
import { Avatar } from "../Avatar";
import { createAssistantAvatarApi } from "../assistantAvatar";
import { AssistantWorkspaceAvatar } from "../AssistantWorkspaceAvatar";
import { hasPhoneActions, observeShortcuts, PhoneActions } from "./PhoneActions";
import type { PhoneLaunch } from "./phonePlan";
import { AlfredWorkerReply } from "./AlfredWorkerReply";
import { missingQuestionThread, notificationDecision, sameNotificationChoice, type AlfredQuestionLink } from "./alfredQuestion";
import { assistantIdentityKey } from "../assistantIdentity";
import { retainedConversationMessages } from "../assistantConversation";
import { assistantDisplayName } from "../assistantName";
import { ApexAgentSources } from "../ApexAgentSources";
import { ApexAgentAll } from "../ApexAgentAll";
import { delegatedDecisionRow } from "../workspaceTasks";
import "../apex-agent-dock.css";
import { PhoneAssistantEditor, PhoneAssistantRoster, type EditorTarget } from "./PhoneAssistantRoster";
import { PairedAlfred, UnavailableAlfred } from "../alfred/SharedAlfred";
import { sameAssistant } from "../alfred/sharedOwner";
import { isWorkAnswer } from "../alfred/chatWork.ts";
import { usePhoneProjectChanges } from "./usePhoneProjectChanges.ts";
import { usePersonalAssistants } from "../usePersonalAssistants.ts";
import { formatAppBuildLine, formatDevServerLine } from "./buildSummary";
import { collectPhoneTasks, phoneTaskBackend, phoneHandoffTasks, onAlfredThreadRoute, backReturnsToAlfred, type AlfredThreadRoute } from "./taskFeed.ts";
import { currentAssistantRegistry, emptyAssistantRegistry, jobThreadProps, mergeAssistantPanes, reduceAssistantSnapshot, type AssistantRegistryState, type AssistantVisiblePane } from "../assistantRegistry";
import { ReasoningSlider } from "../ReasoningSlider";
import { SPEED_OPTIONS, speedHint } from "../speed";
import { accessOptions, followHeldAccess, heldAccess, holdAccess, readHeldAccess, rejoinHeldAccess, replyMark, saveHeldAccess, type HeldAccess } from "../accessChange";
import { latestSaveQueue } from "../settingsSave";
import { accessPick, turnSaver, type AccessPick, type TurnSave } from "./turnSave";
import { backgroundCommandLabel, elapsed, phoneQueueCopy, replaceHostBackgroundCommands } from "../composerStatus";
import { legacyAppearance } from "../identicon";
import { Markdown } from "../Markdown";
import { SavedSteps, WorkSteps, InterruptedSteps } from "../WorkSteps.tsx";
import { createStepsIndexLoader, dropStepsFrom, readReplySteps, rememberSteps, savedEntry } from "../workSteps.ts";
import { PreparingCard } from "../interactiveAnswers/AnswerCard.tsx";
import { CARD_LANGUAGE } from "../interactiveAnswers/contract.ts";
import { PhoneGeneratedCard } from "./PhoneGeneratedCard";
import { nativeCards } from "./generatedCards";
import { cardVersions, discussDraft, latestGeneratedCard } from "../interactiveAnswers/share.ts";
import { ThreadCard } from "../interactiveAnswers/ThreadCard.tsx";
import { QuestionForm } from "../QuestionForm";
import { ReplyNextSteps } from "../ReplyNextSteps";
import { PhonePictures } from "./PhonePictures";
import { PhoneMedia } from "./PhoneMedia";
import type { MediaRead } from "../media/useMediaUrl";
import { PictureCache, pictureBlock } from "./pictureRules";
import { mediaKind } from "../media";
import { checkingImages, imageInputNotice } from "../imageInput";
import { attachedAudio, attachedImages, attachedVideos, isImage, replyAudio, replyImages, replyVideos } from "../attachments";
import { applyQuestionEvent, formView, questionOnly, restoreQuestions, type Offer, type ThreadAsks } from "../questions";
import { withAttachments } from "../attachments";
import { loadTldr, saveTldr, splitTldr, tldrFor, wiggle, withTldr } from "../tldr";
import { appendToolToken } from "../composerMenu";
import { deckSkillCategory, deckSkillTitle, getDeckSkill, MAX_MESSAGE_SKILLS, searchDeckSkills, type DeckSkill } from "../deckSkills";
import { DeckSkillsSettings } from "../DeckSkillsSettings";
import { skillStudio } from "../skillStudio";
import { useMySkills } from "../useMySkills";
import "../deck-skills.css";
import { threadHistoryTexts } from "../composerHistory";
import { useComposerHistory } from "../useComposerHistory";
import { chooseOutcome, pickerMatches, pickerRows, workInRows, type PickerRow } from "../destinations";
import { flushSync } from "react-dom";
import { assistantComposerDraftFor, prefillAssistantComposer, setAssistantComposerField } from "../assistantComposerDrafts.ts";
import { alfredTextDraftFor } from "./alfredTextDraft.ts";
import { DraftFiles, joinNote, SharePicker, type SharedNote } from "./SharePicker";
import { listShareBatches, loadSharedBatch, mergeSharedFiles, tooLongForAssistant, watchShareInbox, type ShareDestination } from "./shareInbox";
import { ShareDrafts } from "./shareDrafts";
import { buildNotice, dotState, helperNotice } from "../hostFacts";
import type { HostConnection } from "../hostConnections";
import { workspaceFamily, workspaceHost } from "../hostSession";
import { PullMark } from "../PullMark";
import { watchThreadReconnect } from "./threadReconnect";
import { openPhoneHost, type PhoneHost } from "../phoneBackend";
import { watchBackgroundCommands } from "./watchBackgroundCommands";
import { createApprovalTracker } from "./watchApprovals";
import { PhoneTerminal } from "./PhoneTerminal";
import { phoneShell } from "../phoneShell";
import { giveBack, needsFirstQueueRead, queueHears, queueSync, queuedSticky, queuedViews, type QueuedView } from "../phoneQueue";
import { ParticipantQueues, type ParticipantMessage } from "../turnQueue";
import { applyProgressEvent, restoreProgress, type TurnProgress } from "../turnProgress.ts";
import { applyCutEvent, applyTurnEvent, busyAfter, cutLine, cutOff, endedLine, resumeCut, turnWords, workingFrom, type PhoneCuts, type PhoneWorking } from "../phoneWorking";
import {
  addMachine, editMachine, approvalWhere, botMeters, crewOpen, downLine, draftVisible, forkLine, loadMachines, machinesKey, mentionPicks, newThreadGate,
  apiModelChoices, apiProviderName, botGroups, modelChoices, pickMention, pillMeter, pressNewThread, reasoningLevels, refusalLine, removeMachine, saveMachines, settingsLine, tagFromBar, threadCount,
  pillDrag, pillPullReveal, threadSend, threadTitleFromMessage, tokenWords, toolLine, toolRows, toolSearch, withPhoneChange, phoneSpeed,
  connectionKey, isPaired, withHints, readHostIds, withMacHostIds, savedStatusEmojis,
  type DirectMachine, type Machine, type PairedMachine, type MeterRow, type TurnChange, type LinkStatus, type LinkView, type MachineKind,
} from "../phoneRules";
import { asksOnlyNewCopyOf, mentionTarget, recipientName } from "../recipients";
import { mentionFor } from "../slug";
import { ageWords, homeShort, hostTints, sidebarSections } from "../sidebarModel";
import { webSocketConnect } from "../daemon/webSocketLink";
import { FinalError, LOST, type Connect } from "../daemon/client";
import { irohConnect } from "../daemon/irohLink";
import { remotePlugin, type Route } from "./remotePlugin";
import { clearRemoteMode, defaultAddHow, PAIR_MACHINE_HINT, startAutomatic, whenAutomatic } from "./automatic";
import { AddHowPicker } from "./AddHow";
import { RemoteSsh } from "./RemoteSsh";
import { setupRuns, signInId, sshPlugin, type SetupRuns } from "./sshNative";
import { resolveAppChannel } from "./appChannel";
import { PairSheet } from "./PairSheet";
import { PhoneLibrary } from "./PhoneLibrary";
import { ComposerPanel, type ComposerAttachment } from "./ComposerPanel";
import { composerPlanDisabledReason, readCapturedFiles, readClipboardFiles, setPlanBeforeContinuation } from "./composerPanelModel";
import { ThreadList, WithPull } from "./ThreadList";
import { chatOutboxRows, chatRights, chatRoute, machineThreadKey, pickOpenPane, projectChats, threadKey, type ChatRights } from "./chatRoutes";
import { parseAbandon, promoteHolds, promoteKey, promoteRequest, readPromoteTickets, settleForPromote, withoutTicket, writePromoteTickets } from "../chatPromote.ts";
import { CHAT_CATALOG_KEY, LEGACY_GATEWAY_KEY, LEGACY_HISTORY_KEY, botNames, chatRows, chatTitle, findRoom, legacyChats, legacyEntries, newChatStart, parseChatEntry, parseChatList, parseChatProfiles, promotedWork, readCatalog, rememberLast, withListedChatResponse, withoutHosts, withRoom, type ChatCatalog, type ChatEntry, type ChatProfile, type LegacyChat } from "../chatCatalog";
import { ChatBotsBody, ChatRows, ChatWhereBody, DrivePicker, LegacyImportBody, MoveToWorkBody, NewChatBody, NewMenuBody, TalkOnlyRow, type ChatMachineView } from "./ChatSheets";
import { PhoneArtifacts } from "./ArtifactSheet";
import { MediaPinContext } from "../media/MediaView";
import { usePhonePins } from "../media/artifactPins";
import { LockRow } from "./LockRow";
import { PhoneOfflineQueue } from "./PhoneOfflineQueue";
import { deleteThreadGate, deleteThreadWords, removeThreadFrom } from "./threadDelete";
import { canNavigateThreadCitation, isThreadCitationUrl, noteStartedHere, ONE_LEVEL_MAX, originRef, parentThread, type ParentThread, type ParsedThreadCitationLink, parseThreadCitationLink, placeSubThreads, resolveThreadCitationSeq, startedAtPlace, type StartedHere, SUB_THREADS_ANCHOR_CAPABILITY, START_NEW_SUB_THREAD, SUB_THREADS_CAPABILITY, subThreadAnchor, subThreadKey, subThreadTargets, subThreadUsed, type SubThreadAnchor, type SubThreadDeletePreview, type SubThreadRequest, type SubThreadRow, type SubThreadTarget } from "../subThreads";
import { ParentThreadLink, SubThreadLinks } from "../SubThreadLinks";
import { AgentSheet, type AgentCloseGuard } from "./AgentSheet";
import { cacheLayout, layoutOnly, LiveAgents, watchAgents, loadSheetTemplates, threadAgentOptions } from "./liveAgents";
import { draftAgents, resolveDraftRoster, workDraftRoster, removeAgent, saveAgentDraft, type AgentSave } from "./agentEdit";
import { createPhoneChatDelivery } from "./phoneChatDelivery";
import { carriedEntry } from "../threadState";
import { leftBehindWords, type ChatDeliveryStatus } from "../chatDelivery";
import { forkedPane, forkUpto } from "./messageFork";
import { GoBackAsk, MessageActions, type GoingBack } from "./MessageActions";
import { PickedText } from "./PickedText";
import { cutBack, outgoingText, putBackLine, quotesBack, withQuote } from "./messageTools";
import { useThreadPinActions } from "../thread/useThreadPinActions";
import { messagePinChange, type PinChange } from "../thread/threadActions";
import { pinSource, pinText } from "../messagePins";
import { handOffChoices, handOffLabel, MORE_DETAILS, moreDetailsText, partQuote, quoteFor, quoteTarget, type ReplyQuote } from "../reply";
import { applyHistoryChange, historyConfirmation, planHistoryChange, retryBot } from "../threadHistoryActions";
import { failedLine, saveGoBackAlways, type GoBack } from "../revertConfirm";
import { archivedDetail, foldChoice, machineNote, readFolds, threadState } from "./threadListRules";
import { discoverWorkspaces, reconcileWorkPanes, workPresentation } from "../workThreadMetadata.ts";
import { changeProject } from "../projectLifecycle.ts";
import { closeTrashedPanes, setThreadTrashed, trashRows, withoutTrashedPanes } from "../threadTrash.ts";
import { WORKER_THREADS, confirmOriginalRemoval, matchesAlfredThread, originalAgent, teammate, teammateBlock, teammateHint, workerControlBlock, workerMemberBlock, workerTrashBlock } from "../workerThread.ts";
import { stepDraft } from "./stepDraft";
import { edgeSwipe, neighbour, roomFits, stripPlace, swipeBlocked, swipeIntent, swipeLostCapture, swipeRelease } from "./threadSwipe";
import { afterClose, openKeyParts, openStrip, pruneOpenThreads, readOpenThreads, withOpenThread, withoutOpenThread, writeOpenThreads, type OpenKey } from "./openThreads";
import { removeProjectFrom, removeProjectWords, restoreProjectTo, type RemovedProject } from "./projectRemoval";
import { recordThreadSend, serialEdits, stopProjectPanes } from "./sessionEdits";
import { UNDO_MS } from "../closing";
import type { PhoneLibraryMachine } from "./libraryMachines";
import { identityFor, pairingDeviceLabel, parsePairingLink, scansAtLaunch, startPairing, withPairedMachine, type Paired } from "./pairing";
import { resolveBackAction } from "./androidNavigation";
import { backLayers, useBackLayer } from "../backLayers";
import { createPairingGate, openIncomingLinks, reserveLocal, routePairingLink, settlePairing, shouldAutoScan, takeScan, type LinkOutcome, type PairingGate } from "./incomingLinks";
import { ScanCodeButton } from "./ScanCodeButton";
import { qrScanner } from "./remotePlugin";
import { createRoomRecovery, createRoomTotalsRefresh, loadRoomState, logMessageCollision, messageCollision, representedRoomEvent, roomDeletedForGood, trackShownNumbers } from "../roomRecovery";
import { phoneTrace, roughKb } from "./phoneTrace";
import { copyAge, createThreadCopies, loadRetryDelay, RESUME_CHECK_MS, SLOW_LOAD_MS, whenSlow } from "./threadCopies";
import { ConnectionLog } from "./ConnectionLog";
import { mergePhoneSessionChange } from "../sessionSync";
import type { AssistantTaskOwner, AssistantTaskSnapshot } from "../assistantTaskModel";
import type { ProjectMonitor } from "../apexAgentModel";
import { folderCopyText } from "../threadCopy";
import { ReplyDecisionCard, useReplyOffer } from "../ReplyDecisionCard";
import { ReplySuggestionsSetting } from "../ReplySuggestionsSetting";
import { TelemetryLayerSetting } from "../TelemetryLayerSetting";
import { AutoCompactSetting } from "../AutoCompactSetting";
import { AgentsOpenPullRequestsSetting } from "../AgentsOpenPullRequestsSetting";
import { decisionPlace, visibleReply } from "../replyDecision";
import { PhoneThreadGit } from "./PhoneThreadGit";
import { WorktreeSheet, WorktreesPane, copyNeedsYou, useWorktrees, type WorktreesState } from "./WorktreesPane";
import { draftWorktrees, newBelow, samePath, tailPath, worktreeName } from "./worktrees";
import { mountWorktree } from "../worktreeMount";
import { copyText } from "../copyText";
import { historyHasAttachments, placeThread, MoveRefused } from "../threadMove";
import { mergePlan, percent } from "../battery";
import { planKey, planOf, planRefreshEvery } from "../plans";
import { DEFAULT_REPLY_NAMES, modelSetting, modelWords, replyHeading, REPLY_NAME_CHOICES, type ReplyNames } from "../replyNames";
import type { Access, AgentTool, ApiModel, AppSession, BackgroundCommand, FolderListing, Message, ModelChoice, NextStep, Pane, ParticipantConfig, PlanWindow, ResetCredits, RoomEvent, RoomOptions, RoomSnapshot, RoomState, Speed, TokenTotals, ToolServer, TurnPolicy, Workspace, Worktree } from "../types";
import { createFolderUnsupported, folderRows, plainListing, plainPath } from "../typedPath";
import { addFolders } from "../workspaces";
import {
  ArrowDown, ArrowLeft, ArrowUp, Check, CheckCircle, ChevronDown, ChevronLeft, ChevronRight, ChevronUp, Eye, EyeOff, Folder, GitBranch, Globe, Laptop, Lock, MessageSquare,
  SectionGrid, SectionThread, More, Plug, Plus, Settings, X, Lightning, AskAccess, EditAccess, FullAccess,
} from "./icons";
import { PhoneResets } from "./PhoneResets";
import { AgentMenuUsage } from "./AgentMenuUsage";
import { compactAgentSpeed, toggleAgentSpeed } from "./agentMenu";
import { resolveMessage, type MergedHit, type MessageTarget } from "../globalSearch";
import { PhoneMore } from "./PhoneMore";
import { PhoneUsage } from "./PhoneUsage";
import { PhoneFinance, type FinancePage } from "./PhoneFinance";
import { loadFinanceShowBalances, saveFinanceShowBalances } from "./financePrivacy";
import { applyReadingPlace, isAtBottom, namedPlace, placeInThread, readReadingPlace, type ReadingPlace } from "../transcriptPlace";
import { agentLabel, changeRoster, copiesUnderOriginals, copyOriginalId, speakerLabel, threadNames, type ThreadRoster } from "../copyNames";

const NO_ASKS: ThreadAsks = { questions: [], offer: null };
/** Pictures shown lately, across threads, so swiping back doesn't fetch them again. */
const PICTURES = new PictureCache();

const SESSION_KEY = "apex-deck.phone.session.v1";
const DRAFT_KEY = "apex-deck.phone.drafts.v1";
const FOLDS_KEY = "apex-deck.phone.folds.v1";
/** The bot bar under a thread's title: "shut" when folded into the title bar. One choice for every thread, kept on this phone. */
const CREW_KEY = "apex-deck.phone.crew.v1";
const ACCESS_HELD_KEY = "apex-deck.phone.access-held.v1";

/** The media query for a phone on its side. phone.css compacts the bars under the same one. */
const SHORT_SCREEN = "(orientation: landscape) and (max-height: 500px)";
function useShortScreen(): boolean {
  const [short, setShort] = useState(() => typeof window !== "undefined" && !!window.matchMedia?.(SHORT_SCREEN).matches);
  useEffect(() => {
    const query = window.matchMedia?.(SHORT_SCREEN);
    if (!query) return;
    const update = () => setShort(query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);
  return short;
}
/** The threads open on this phone, in the order they were opened: swiping moves through these and no others. */
const OPEN_KEY = "apex-deck.phone.openThreads.v1";
const NEW_THREAD: RoomOptions = { policy: "mention", max_bot_hops: null, status_emojis: false };
/** A machine's saved Status emojis choice for new threads; older machines fall back to off. */
async function hostStatusEmojis(backend: PhoneHost["backend"]): Promise<boolean> {
  try { return savedStatusEmojis(await backend.call<unknown>("settings_load")); }
  catch { return false; }
}
/** A new thread on a machine takes its saved Status emojis choice; older machines fall back to off. */
async function machineNewThread(backend: PhoneHost["backend"]): Promise<RoomOptions> {
  return { ...NEW_THREAD, status_emojis: await hostStatusEmojis(backend) };
}

type Tab = "alfred" | "more" | "review" | "threads" | "agents" | "code" | "library" | "usage" | "finance" | "machines" | "machine" | "computer" | "app-permissions" | "settings" | "appearance" | "log";
type Draft = { text: string; files: ComposerAttachment[]; skills?: string[] };
/** A message on its way, as it was in the box: its text and files, and the quotes with their Send to. */
type QueuedDraft = { draft: Draft; quotes: ReplyQuote[]; inBox: boolean; imageWarning?: string; failed?: boolean };
type Pending = {
  id: string; workspaceId: string; agents?: string[];
  /** The worktree chosen to start in. Unset means the project's own folder. */
  tree?: string;
};
type Ask = { paneId: string; workspaceId: string };
const NO_PROFILES: ParticipantConfig[] = [];
type SheetKind = "project" | "where" | "worktree" | "tools";
/** A bot in the open thread, with the pattern and colour it has on the desktop. */
type Person = { id: string; display_name: string; look: { seed: string; color: string } };
const NO_CUTS: PhoneCuts = {};
/** How long a message's Copy reads "Copied", as on the desktop. */
const COPIED_MS = 1500;
/** The thread a button was drawn for: a room id and the machine it came from. */
type ShownThread = { id: string; hostId: string };
type SavedStepsFor = { id: string; hostId: string; index: import("../types").StepsIndex | null };
type Room = ThreadRoster<Person> & {
  /** Authenticated connection that delivered this snapshot. Never inferred from a cached transcript. */
  cardSession?: string;
  assistantTaskId?: string | null;
  holds?: RoomSnapshot["participantHolds"];
  interrupted?: ReturnType<typeof interruptedWorkReplies>;
  /** The room and the machine it came from: two machines can each have a room with the same id. */
  id: string; hostId: string; runId?: string; messages: Message[]; approvals: { id: string; request: string; action: import("../types").ProposedAction }[]; asks: ThreadAsks; plan: boolean; policy: TurnPolicy;
  /** Each bot's turn in progress, with its reply so far. */
  working: PhoneWorking;
  progress?: TurnProgress;
  /** The bots as saved in the thread, for what each runs on. */
  configs: ParticipantConfig[];
  /** Context each bot's latest request filled, and each provider's plan, as reported while the thread is open. */
  fill: Record<string, { used: number; window: number; estimated?: boolean }>;
  /** Keyed by plans.ts's planKey: a provider's figure, or one model's own quota group. */
  plans: Record<string, PlanWindow[]>;
  /** Usage resets each provider granted, as last reported; kept when a report doesn't list them. */
  credits: Partial<Record<AgentTool, ResetCredits>>;
  /** Tokens each bot has used in this thread, as saved with it and added to after each turn. */
  used: Record<string, TokenTotals>;
  /** Pinned for every model in the thread; a pinned message keeps its seq. */
  pins: string[];
  /** Where /compact cut in: the models see `summary` instead of the messages before `upto`. A saved one does not say who wrote it. */
  compaction: { by: string | null; summary: string; upto: number } | null;
  /** What this sub-thread was started from, as its machine saved it. */
  startedFrom?: RoomSnapshot["subThreadSeed"];
  /** The folder the thread works in, as its machine said when it loaded. */
  cwd?: string | null;
  /** The copy kept from the last visit, shown while the fresh one loads. It has no approvals, questions or
   *  working bots, so nothing on it can be acted on until the machine's answer replaces it. */
  stale?: boolean;
};
/** What a bar pill shows for one bot: context left as a hairline, and whether its plan is nearly used up. */
type PillMeter = { context: number | null; low: boolean; planLow: boolean };
/** Long-press or ⋯ on a row, + at the top of Threads, renaming a thread, or checking it for updates. */
type Menu = { kind: "thread"; id: string; hostId?: string } | { kind: "project"; id: string } | { kind: "new" } | { kind: "fork"; id: string; hostId?: string } | { kind: "draft-bots" } | { kind: "rename"; id: string; hostId?: string; text: string } | { kind: "bots"; id: string; hostId?: string }
  | { kind: "artifacts"; id: string; hostId?: string; artifact?: string } | { kind: "delete"; id: string; hostId?: string; preview?: SubThreadDeletePreview; previewLoading?: boolean; previewError?: string } | { kind: "archived" } | { kind: "trash" } | { kind: "remove"; id: string };
/** What a chat adds to the thread view: its banner and the messages its outbox still holds. */
interface ChatThreadExtras {
  banner: ReactNode;
  outbox: { id: string; text: string; line: string; kind: ChatDeliveryStatus["kind"]; canRetry: boolean; canSendAnyway: boolean; canTakeBack: boolean }[];
  onRetry(id: string): void; onSendAnyway(id: string): void;
  /** Put a message that never left the phone back in the box. */
  onTakeBack(id: string): void;
}

type Browse = {
  hostId: string;
  path: string | null;
  listing: FolderListing | null;
  error: string;
  /** Copy of this project, so the folder keeps the project's name. */
  projectName: string | null;
  family?: string;
  macCopy: boolean;
  /** After the folder is saved, point this thread at it. The thread itself, not its id: another machine can have one with the same id, and the saved list can lack it. */
  pane: Pane | null;
  /** What happens once the folder is saved, instead of pointing the thread at it: a new thread there, or a fork of `pane`. */
  then?: "start" | "fork";
};

const emptyDraft = (): Draft => ({ text: "", files: [], skills: [] });
const ALFRED_START_SCREEN_KEY = "apex-deck.phone.alfred-start-screen";

const words = (error: unknown) => String(error).replace(/^Error: /, "");
const tabName = (tab: Tab) => tab === "review" ? "Code Review" : tab[0].toUpperCase() + tab.slice(1);
/** ageWords says "now" for under a minute, which takes no "ago". */
const activeWords = (age: string) => age === "now" ? "Active now" : `Active ${age} ago`;
const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
/** The stand-in project a machine's chats open under, and the one for a Work thread made from a chat. */
const chatSpace = (hostId: string) => `chats:${hostId}`;
const isChatSpace = (id: string) => id.startsWith("chats:");
const workSpace = (hostId: string, cwd: string) => `chat-work:${hostId}:${cwd}`;

function toLink(status: HostConnection["status"]): LinkStatus {
  const dot = dotState(status);
  if (dot === "on") return "online";
  if (dot === "off") return "offline";
  return "connecting";
}

// A reconciled cache can include VPS catalog rows absent from the Mac layout.
type PhoneSession = AppSession & { macPaneIds?: string[]; macPaneKeys?: string[] };
const macLayout = (session: AppSession): PhoneSession => ({
  ...layoutOnly(session),
  macPaneIds: session.panes.map(pane => pane.id),
  macPaneKeys: session.panes.map(pane => {
    const workspace = session.workspaces.find(item => item.id === pane.workspaceId);
    const hostId = (pane as AssistantVisiblePane).hostId ?? (workspace ? workspaceHost(workspace) : "");
    return machineThreadKey(hostId, pane.id);
  }),
});
const WORK_FLAGS_KEY = "apex-deck.phone.work-flags.v1";
type WorkFlags = { pinned?: boolean; unread?: boolean };
function readWorkFlags(): Record<string, WorkFlags> {
  try {
    const flags = JSON.parse(localStorage.getItem(WORK_FLAGS_KEY) ?? "{}");
    return flags && typeof flags === "object" && !Array.isArray(flags) ? flags : {};
  }
  catch { return {}; }
}

function readSession(): PhoneSession | null {
  try {
    const parsed = JSON.parse(localStorage.getItem(SESSION_KEY) ?? "") as PhoneSession;
    if (parsed?.version !== 1 || !Array.isArray(parsed.workspaces) || !Array.isArray(parsed.panes)) return null;
    cacheLayout(localStorage, SESSION_KEY, parsed);
    return layoutOnly(parsed);
  } catch {
    return null;
  }
}

function readDrafts(): Record<string, Draft> {
  try {
    const parsed = JSON.parse(sessionStorage.getItem(DRAFT_KEY) ?? "{}") as Record<string, string>;
    return Object.fromEntries(Object.entries(parsed).filter((entry): entry is [string, string] => typeof entry[1] === "string").map(([id, text]) => [id, { text, files: [] }]));
  } catch {
    return {};
  }
}

const toPerson = (config: ParticipantConfig): Person => ({ id: config.id, display_name: config.display_name, look: config.appearance ?? legacyAppearance(config.id) });

function withRoster(room: Room, configs: ParticipantConfig[]): Room {
  return { ...room, configs, ...changeRoster(room, configs.map(toPerson)) };
}

function roomAgentLabel(room: Room | null | undefined, id: string): string {
  return agentLabel(id, room?.participants ?? [], room?.formerParticipants);
}
const TOOL_WORDS: Record<string, string> = { claude_code: "Claude Code", codex: "Codex", gemini: "Antigravity", grok: "Grok", muse: "Muse Code" };
/** What a saved bot runs on, in a few words. */
function toolWords(config: ParticipantConfig): string {
  const backend = config.backend;
  if (backend.kind === "agent") return [TOOL_WORDS[backend.tool] ?? backend.tool, backend.model].filter(Boolean).join(" · ");
  if (backend.kind === "open_ai_compatible") return [apiProviderName(config), backend.model].filter(Boolean).join(" · ");
  if (backend.kind === "cli") return backend.program;
  return "Scripted";
}

/**
 * A bot pill: tap to tag, hold or pull down to open its details. The pull is short and mostly
 * straight down; sideways goes to the bar's scroll. The chip follows the finger a little.
 */
type BotPullPreview = { reveal: number; sheet: HTMLDivElement | null };
type BotPull = { anchor: HTMLElement; preview?: BotPullPreview };
type BotPanel = { id: string; pull?: BotPull };

function paintPillReveal(preview: BotPullPreview) {
  preview.sheet?.style.setProperty("--agent-mask", `max(0px, calc(100% - ${preview.reveal}px))`);
}

function usePillPress(scope: string) {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const start = useRef<{ anchor: HTMLElement; x: number; y: number; pointer: number; moved: boolean; preview: BotPullPreview | null } | null>(null);
  const skipClick = useRef<string | null>(null);
  const clear = () => { if (timer.current) clearTimeout(timer.current); timer.current = null; };
  const resetChip = (anchor: HTMLElement) => {
    anchor.removeAttribute("data-pulling");
    anchor.style.removeProperty("--pull");
  };
  const end = () => {
    clear();
    if (start.current) resetChip(start.current.anchor);
    start.current = null;
  };
  useEffect(() => () => { end(); skipClick.current = null; }, [scope]);
  return {
    bind: (who: string, show: (placement: BotPull | null) => void, tap: () => void) => {
      const open = (anchor: HTMLElement) => {
        skipClick.current = who;
        end();
        show({ anchor });
      };
      const cancel = (event: ReactPointerEvent<HTMLElement>) => {
        const from = start.current;
        if (!from || from.pointer !== event.pointerId) return;
        skipClick.current = who;
        end();
        if (from.preview) show(null);
      };
      return {
        onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
          if (!event.isPrimary || event.button !== 0 || start.current) return;
          skipClick.current = null;
          const anchor = event.currentTarget;
          start.current = { anchor, x: event.clientX, y: event.clientY, pointer: event.pointerId, moved: false, preview: null };
          if (event.pointerType === "mouse") anchor.setPointerCapture?.(event.pointerId);
          timer.current = setTimeout(() => open(anchor), 500);
        },
        onPointerMove: (event: ReactPointerEvent<HTMLElement>) => {
          const from = start.current;
          if (!from || from.pointer !== event.pointerId) return;
          const dx = event.clientX - from.x, dy = event.clientY - from.y;
          if (pillDrag(dx, dy) === "scroll") { cancel(event); return; }
          if (Math.hypot(dx, dy) > 6) { clear(); from.moved = true; }
          const reveal = pillPullReveal(dx, dy);
          if (reveal === null) {
            if (from.preview) {
              resetChip(from.anchor);
              from.preview = null;
              show(null);
            }
            return;
          }
          from.anchor.style.setProperty("--pull", `${Math.min(dy, 28)}px`);
          // Mount the preview once. Further movement only paints the chip and the sheet.
          if (!from.preview) {
            from.anchor.setAttribute("data-pulling", "");
            from.preview = { reveal, sheet: null };
            show({ anchor: from.anchor, preview: from.preview });
            return;
          }
          from.preview.reveal = reveal;
          paintPillReveal(from.preview);
        },
        onPointerUp: (event: ReactPointerEvent<HTMLElement>) => {
          const from = start.current;
          if (!from || from.pointer !== event.pointerId) return;
          const dx = event.clientX - from.x, dy = event.clientY - from.y;
          if (pillDrag(dx, dy) === "open") { navigator.vibrate?.(8); open(event.currentTarget); return; }
          if (from.moved || Math.hypot(dx, dy) > 6) skipClick.current = who;
          end();
          if (from.preview) show(null);
        },
        onPointerCancel: cancel,
        onLostPointerCapture: cancel,
        onContextMenu: (event: React.MouseEvent<HTMLElement>) => { event.preventDefault(); open(event.currentTarget); },
        onKeyDown: (event: React.KeyboardEvent<HTMLElement>) => {
          if (event.key === "ArrowDown") { event.preventDefault(); open(event.currentTarget); }
        },
        onClick: (event: React.MouseEvent<HTMLElement>) => {
          if (event.detail && skipClick.current === who) { skipClick.current = null; return; }
          tap();
        },
      };
    },
  };
}

/** Each SSH server's key as this phone first saw it. Public, so it needn't be secret. */
const SERVER_KEYS = "apex.phone.serverKeys";
const readServerKeys = (): Record<string, string> => {
  try { return JSON.parse(localStorage.getItem(SERVER_KEYS) ?? "{}") as Record<string, string>; } catch { return {}; }
};

export function PhoneApp() {
  const [appearance, setAppearance] = useState<AppearanceState>(() => {
    try { return loadPhoneAppearance(localStorage); } catch { return defaultAppearanceSettings(); }
  });
  const [appearanceSaveError, setAppearanceSaveError] = useState(false);
  const [chipStyle, setChipStyle] = useState<ChipStyle>(() => {
    try { return loadPhoneChipStyle(localStorage); } catch { return "classic"; }
  });
  const [chipSaveError, setChipSaveError] = useState(false);
  const changeChipStyle = (next: ChipStyle) => {
    setChipStyle(next);
    try { setChipSaveError(!savePhoneChipStyle(localStorage, next)); }
    catch { setChipSaveError(true); }
  };
  const [reasoningIcon, setReasoningIcon] = useState<ReasoningIconStyle>(() => {
    try { return loadPhoneReasoningIcon(localStorage); } catch { return DEFAULT_REASONING_ICON; }
  });
  const [iconSaveError, setIconSaveError] = useState(false);
  const changeReasoningIcon = (next: ReasoningIconStyle) => {
    setReasoningIcon(next);
    try { setIconSaveError(!savePhoneReasoningIcon(localStorage, next)); }
    catch { setIconSaveError(true); }
  };
  // What the heading over a reply names, saved on this phone like the chip style.
  const [replyNames, setReplyNames] = useState<ReplyNames>(() => {
    try { return loadPhoneReplyNames(localStorage); } catch { return DEFAULT_REPLY_NAMES; }
  });
  const [replyNamesSaveError, setReplyNamesSaveError] = useState(false);
  const changeReplyNames = (next: ReplyNames) => {
    setReplyNames(next);
    try { setReplyNamesSaveError(!savePhoneReplyNames(localStorage, next)); }
    catch { setReplyNamesSaveError(true); }
  };
  // Whether the thread list shows pull requests, saved on this phone like the chip style.
  const [threadPulls, setThreadPulls] = useState(() => {
    try { return loadPhoneThreadPulls(localStorage); } catch { return true; }
  });
  const [threadPullsSaveError, setThreadPullsSaveError] = useState(false);
  const changeThreadPulls = (shown: boolean) => {
    setThreadPulls(shown);
    try { setThreadPullsSaveError(!savePhoneThreadPulls(localStorage, shown)); }
    catch { setThreadPullsSaveError(true); }
  };
  // The busy shape beside a working bot, saved on this phone like the chip style.
  const [thinkingIndicator, setThinkingIndicator] = useState<ThinkingIndicator>(() => {
    try { return loadPhoneThinkingIndicator(localStorage); } catch { return loadPhoneThinkingIndicator({ getItem: () => null }); }
  });
  const [thinkingSaveError, setThinkingSaveError] = useState(false);
  const changeThinkingIndicator = (next: ThinkingIndicator) => {
    setThinkingIndicator(next);
    try { setThinkingSaveError(!savePhoneThinkingIndicator(localStorage, next)); }
    catch { setThinkingSaveError(true); }
  };
  // Chats: each machine lists its own, and this phone keeps the merged list so it shows with a machine off.
  /** The reply whose receipt the host accepted, for the open thread's phone Git actions. */
  const [gitReceipt, setGitReceipt] = useState<{ key: string; seq: number } | null>(null);
  const [catalog, setCatalog] = useState<ChatCatalog>(() => { try { return readCatalog(localStorage.getItem(CHAT_CATALOG_KEY)); } catch { return readCatalog(null); } });
  useEffect(() => { try { localStorage.setItem(CHAT_CATALOG_KEY, JSON.stringify(catalog)); } catch { /* the list still shows from memory */ } }, [catalog]);
  const [chatsFolded, setChatsFolded] = useState(false);
  const [chatsArchived, setChatsArchived] = useState(false);
  /** The chat sheets over a chat or the list. */
  const [chatSheet, setChatSheet] = useState<null | { kind: "new" | "new-chat" | "where" | "bots" | "move" | "menu" | "work-menu" | "rename" | "legacy"; hostId?: string; id?: string; text?: string }>(null);
  // Each machine's saved bots, asked for when a sheet needs them. Kept for this run only.
  const chatProfiles = useRef(new Map<string, ChatProfile[]>());
  // Messages from the retired Local chat screen that hold real replies. Kept until copied or discarded.
  const [legacy, setLegacy] = useState<LegacyChat[]>(() => { try { return legacyChats(localStorage.getItem(LEGACY_HISTORY_KEY)); } catch { return []; } });
  const legacyAsked = useRef(false);
  const settingsReturn = useRef<Tab>("threads");
  /** Machines opens from Threads (Pair) or from Settings; its back button returns there. */
  const machinesReturn = useRef<Tab>("threads");
  useLayoutEffect(() => applyPhoneTheme(document.documentElement, appearance.current.appearance), [appearance]);
  const changeAppearance = (next: AppearanceState) => {
    setAppearance(next);
    try { setAppearanceSaveError(!savePhoneAppearance(localStorage, next)); }
    catch { setAppearanceSaveError(true); }
  };
  const [machines, setMachines] = useState<Machine[]>(() => loadMachines(typeof localStorage === "undefined" ? null : localStorage.getItem(machinesKey())));
  const [hosts, setHosts] = useState<PhoneHost[]>([]);
  const [pairedEndpoint, setPairedEndpoint] = useState<string | null>(null);
  const pairedMachineFor = (endpoint: string) => machines.find(m => isPaired(m) && m.hostEndpointId === endpoint);
  const pairedRoute = pairedEndpoint && pairedMachineFor(pairedEndpoint)?.id;
  const plugin = useMemo(() => remotePlugin(), []);
  /** One Automatic setup for this launch. The old Direct only key is deleted, not read. */
  const automaticReady = useRef<Promise<void> | null>(null);
  if (automaticReady.current === null) {
    try { clearRemoteMode(localStorage); } catch { /* storage may be unavailable; nothing is read back */ }
    automaticReady.current = startAutomatic(plugin);
  }
  const ready = automaticReady.current;
  const deviceLabel = useMemo(() => pairingDeviceLabel(Capacitor.getPlatform()), []);
  const ssh = useMemo(() => sshPlugin(), []);
  /** Add a machine over SSH. Lives here so the run outlasts the sheet it started in. */
  const sshRuns = useMemo<SetupRuns | null>(() => (ssh && plugin ? setupRuns(() => ({
    connect: (request, known) => ssh.connect(request, known),
    channel: resolveAppChannel,
    releaseTag: import.meta.env.VITE_SSH_RELEASE_TAG || undefined,
    knownKey: (hostPort) => readServerKeys()[hostPort] ?? null,
    rememberKey: (hostPort, fingerprint) => { try { localStorage.setItem(SERVER_KEYS, JSON.stringify({ ...readServerKeys(), [hostPort]: fingerprint })); } catch { /* the next connect trusts it again */ } },
    pair(link, onCode) {
      let settle: { resolve(paired: Paired): void; reject(error: Error): void };
      const done = new Promise<Paired>((resolve, reject) => { settle = { resolve, reject }; });
      let attempt: { cancel(): void } | null = null;
      let stopped = false;
      ready.then(() => {
        if (stopped) return;
        let allowCustomRelay = false;
        try {
          allowCustomRelay = parsePairingLink(link, undefined, { allowCustomRelay: true }).customRelay;
        } catch { /* native side still validates */ }
        attempt = startPairing(plugin, link, deviceLabel, (state) => {
          if (state.kind === "code") onCode(state.code).catch((error: Error) => { attempt?.cancel(); settle.reject(error); });
          else if (state.kind === "done") settle.resolve(state.paired);
          else if (state.kind === "failed") settle.reject(new Error(state.message));
        }, allowCustomRelay ? { allowCustomRelay: true } : undefined);
      }, (error: Error) => settle.reject(error));
      return { done, cancel() { stopped = true; attempt?.cancel(); settle.reject(new Error("Setup was stopped.")); } };
    },
    save(paired, request, os) {
      setPairedEndpoint(paired.hostEndpointId);
      setMachines((list) => {
        const made: PairedMachine = { ...identityFor(list, { name: request.label || paired.name, host: paired.hostEndpointId, os }), transport: "iroh", hostEndpointId: paired.hostEndpointId, addrs: paired.addrs, ...(paired.relay ? { relay: paired.relay } : {}), pairedAt: Date.now(), setup: { host: request.host, port: request.port, user: request.user, kept: request.keep, ...(request.channel ? { channel: request.channel } : {}) } };
        try { return withPairedMachine(list, made); } catch (error) { setNotice(words(error)); return list; }
      });
    },
    keep: (request) => ssh.keep(signInId(request), request),
  })) : null), [ssh, plugin, ready]);
  /** Direct or Relayed for each QR-paired machine that's connected. */
  const [routes, setRoutes] = useState<Record<string, Route | null>>({});
  /** The newest saved list, for addresses learned after a connection opened. */
  const machinesRef = useRef(machines);
  machinesRef.current = machines;
  const scanner = useMemo(() => qrScanner(), []);
  const [pairing, setPairing] = useState<{ link: string; kind: MachineKind; id: string; name: string; os: string; customRelay?: string; attempt: number } | null>(null);
  const pairingRef = useRef(pairing);
  pairingRef.current = pairing;
  const attemptSeq = useRef(0);
  const gateRef = useRef<PairingGate | null>(null);
  const noticeRef = useRef<(message: string) => void>(() => {});
  const [tick, setTick] = useState(0);
  const [session, setSession] = useState<PhoneSession | null>(readSession);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const pendingSessionEvents = useRef<AppSession[]>([]);
  const sessionEventVersion = useRef(0);
  const phoneSaveTag = useRef(`phone-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`);
  const phoneSaveSeq = useRef(0);
  /** An empty list at launch routes to Add a machine without auto-opening the camera. On a phone, that waits until a launch link has been ruled out. */
  const [startsOnAlfred, setStartsOnAlfred] = useState(() => {
    try { return localStorage.getItem(ALFRED_START_SCREEN_KEY) === "alfred"; }
    catch { return false; }
  });
  const [tab, setTab] = useState<Tab>(() => !Capacitor.isNativePlatform() && scansAtLaunch(machines.length, Boolean(plugin && scanner)) ? "machines" : startsOnAlfred && machines.length > 0 ? "alfred" : "threads");
  const [showFinanceBalances, setShowFinanceBalances] = useState(() => {
    try { return loadFinanceShowBalances(localStorage); }
    catch { return false; }
  });
  const [financePage, setFinancePage] = useState<FinancePage>("home");
  useEffect(() => {
    if (tab !== "finance") {
      setFinancePage("home");
    }
  }, [tab]);
  const toggleFinanceBalances = () => {
    setShowFinanceBalances((prev) => {
      const next = !prev;
      try { saveFinanceShowBalances(localStorage, next); }
      catch { /* lasts this session */ }
      return next;
    });
  };
  const toggleAlfredStartScreen = () => {
    try {
      if (startsOnAlfred) localStorage.removeItem(ALFRED_START_SCREEN_KEY);
      else localStorage.setItem(ALFRED_START_SCREEN_KEY, "alfred");
      setStartsOnAlfred(!startsOnAlfred);
      setNotice(startsOnAlfred ? "Threads is your start screen." : `${alfredName} is your start screen.`);
    } catch {
      setNotice("Could not save the start screen on this phone.");
    }
  };
  const [alfredEditor, setAlfredEditor] = useState<EditorTarget | null>(null);
  const [chooseAlfredHome, setChooseAlfredHome] = useState(false);
  const [phoneActionsOpen, setPhoneActionsOpen] = useState(false);
  const [phoneLaunch, setPhoneLaunch] = useState<PhoneLaunch | "blocked" | null>(null);
  useEffect(() => observeShortcuts(setPhoneLaunch), []);
  const [alfredCallVisible, setAlfredCallVisible] = useState(false);
  const [alfredCallReturn, setAlfredCallReturn] = useState<string | null>(null);
  const alfredReturn = useRef<Tab>("threads");
  const [questionLink, setQuestionLink] = useState<AlfredQuestionLink | null>(null);
  // A thread opened from Alfred's home or a handoff goes Back to Alfred.
  // Holds that exact thread, so a different thread opened afterwards never inherits the route.
  const threadFromAlfred = useRef<AlfredThreadRoute | null>(null);
  const openAlfred = useCallback(() => {
    setAlfredEditor(null);
    setQuestionLink(null);
    if (tab !== "alfred") alfredReturn.current = tab;
    setTab("alfred");
  }, [tab]);
  const linkResolve = useRef<((outcome: LinkOutcome) => void) | null>(null);
  const linkSeq = useRef(0);
  const [incomingLink, setIncomingLink] = useState<{ id: number; url: string; adding: true } | null>(null);
  const pairFromLinkRef = useRef<(url: string) => Promise<LinkOutcome>>(async () => "failed");
  pairFromLinkRef.current = (url) => new Promise((resolve) => {
    linkResolve.current = resolve;
    const route = routePairingLink();
    setIncomingLink({ id: ++linkSeq.current, url, adding: route.adding });
    setTab(route.tab);
  });
  const [terminalSwitcherOpen, setTerminalSwitcherOpen] = useState(false);
  // Tapping Code again used to resume the last terminal; Code now opens from More.
  const terminalResumeSignal = 0;
  const [terminalNeedsAnswer, setTerminalNeedsAnswer] = useState(false);
  const [reviewAttention, setReviewAttention] = useState(false);
  /** A terminal is open on the Code tab, so the header shows ‹ Code; the back button bumps the home signal. */
  const [terminalViewing, setTerminalViewing] = useState(false);
  const [terminalHomeSignal, setTerminalHomeSignal] = useState(0);
  const [openId, setOpenId] = useState<string | null>(null);
  // The machine of the open chat. Rooms are named by their machine, so two machines can both have one called `shared`.
  const [openHost, setOpenHost] = useState<string | null>(null);
  const [drafts, setDrafts] = useState<Record<string, Draft>>(readDrafts);
  /** The project removed a moment ago, with what Undo needs. Cleared when its time runs out. */
  const [projectUndo, setProjectUndo] = useState<{ undo: RemovedProject; name: string } | null>(null);
  const projectUndoTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const draftsRef = useRef(drafts);
  draftsRef.current = drafts;
  const [pending, setPending] = useState<Pending | null>(null);
  const pendingRef = useRef(pending);
  pendingRef.current = pending;
  const [pendingShares, setPendingShares] = useState<SharedNote[]>([]);
  const shared = pendingShares[0] ?? null;
  // Null shows destinations. An empty string shows all projects before any search.
  const [shareProjectQuery, setShareProjectQuery] = useState<string | null>(null);
  const [shareUndo, setShareUndo] = useState<SharedNote | null>(null);
  const shareUndoTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const shareUndoRef = useRef<SharedNote | null>(null);
  shareUndoRef.current = shareUndo;
  /** Where each shared note went and what is left of it, kept across restarts. */
  const shareDraftsRef = useRef<ShareDrafts | null>(null);
  const shareDrafts = (shareDraftsRef.current ??= new ShareDrafts());
  /** Shares already on screen, in a box or being asked about. */
  const shownShareIds = useRef(new Set<string>());
  const loadingShareIds = useRef(new Set<string>());
  const shareReadTries = useRef(new Map<string, number>());
  /** Shares placed with an assistant that isn't connected yet. */
  const waitingAlfredShares = useRef(new Map<string, { note: SharedNote; to: ShareDestination }>());
  /** Shares going out with the message each assistant is being sent. */
  const heldAlfredShares = useRef(new Map<string, string[]>());
  const syncShareInboxRef = useRef<() => Promise<void>>(async () => {});
  const discardShare = (note: SharedNote) => { if (note.batchId) void shareDrafts.finish([note.batchId]); };
  const dropShared = () => {
    if (!shared) return;
    if (shareUndoTimer.current) {
      clearTimeout(shareUndoTimer.current);
      shareUndoTimer.current = null;
    }
    // Any previous undo item that was still waiting is now permanently discarded.
    if (shareUndoRef.current) discardShare(shareUndoRef.current);
    const dismissed = shared;
    setPendingShares((list) => list.filter((item) => item !== dismissed));
    setShareUndo(dismissed);
    shareUndoTimer.current = setTimeout(() => {
      shareUndoTimer.current = null;
      if (shareUndoRef.current !== dismissed) return;
      discardShare(dismissed);
      setShareUndo(null);
    }, UNDO_MS);
  };
  const undoDropShared = () => {
    const restored = shareUndoRef.current;
    if (!restored) return;
    if (shareUndoTimer.current) { clearTimeout(shareUndoTimer.current); shareUndoTimer.current = null; }
    setShareUndo(null);
    setShareProjectQuery(null);
    setPendingShares((list) => [restored, ...list.filter((item) => !restored.batchId || item.batchId !== restored.batchId)]);
  };
  // TL;DR mode is a per-thread switch, kept on the phone like the desktop keeps it per chat.
  const [tldrs, setTldrs] = useState<Record<string, boolean>>({});
  const tldrOf = (id: string | null) => id !== null && (tldrs[id] ?? loadTldr(id));
  const setTldr = (id: string, on: boolean) => { saveTldr(id, on); setTldrs((all) => ({ ...all, [id]: on })); };
  const [folded, setFolded] = useState<Record<string, boolean>>(() => { try { return readFolds(localStorage.getItem(FOLDS_KEY)); } catch { return {}; } });
  useEffect(() => { try { localStorage.setItem(FOLDS_KEY, JSON.stringify(folded)); } catch { /* retain choices for this session */ } }, [folded]);
  // The threads open on this phone, in opening order: what a swipe moves through, and what ⋯ → Close
  // thread takes out. Saved, because iOS shuts apps down in the background and the set would otherwise
  // be empty on the way back.
  const [openThreads, setOpenThreads] = useState<OpenKey[]>(() => { try { return readOpenThreads(localStorage.getItem(OPEN_KEY)); } catch { return []; } });
  useEffect(() => {
    try { localStorage.setItem(OPEN_KEY, writeOpenThreads(openThreads)); } catch { /* the set lasts for this session */ }
  }, [openThreads]);
  const [noticeState, setNoticeState] = useState<FeedbackNotice>(EMPTY_FEEDBACK_NOTICE);
  const notice = noticeState.text;
  const setNotice = useCallback((message: string) => {
    setNoticeState((current) => nextFeedbackNotice(current, message));
  }, []);
  useEffect(() => {
    if (!noticeState.text) return;
    const id = noticeState.id;
    const timer = setTimeout(() => {
      setNoticeState((current) => expireFeedbackNotice(current, id));
    }, FEEDBACK_NOTICE_MS);
    return () => clearTimeout(timer);
  }, [noticeState.id, noticeState.text]);
  noticeRef.current = setNotice;
  if (gateRef.current === null) gateRef.current = createPairingGate((message) => noticeRef.current(message));
  // Release the slot now. `close` is false when the error should stay on screen.
  const settle = (outcome: LinkOutcome, close: boolean) => {
    const current = pairingRef.current;
    const resolve = linkResolve.current;
    linkResolve.current = null;
    if (current && gateRef.current) settlePairing(gateRef.current, current.link, outcome, resolve);
    else if (resolve) resolve(outcome);
    if (close) setPairing(null);
  };
  const endLink = (outcome: Exclude<LinkOutcome, "paired">) => settle(outcome, true);
  // Listener first, then the launch link, before the camera is allowed to open.
  useEffect(() => {
    if (!Capacitor.isNativePlatform()) return;
    const opened = openIncomingLinks({
      addListener: (event, listener) => App.addListener(event, listener),
      getLaunchUrl: () => App.getLaunchUrl(),
    }, (url) => pairFromLinkRef.current(url), {
      refuse: (message) => setNotice(message),
      invalid: (message) => setNotice(message),
      broken: (message) => setNotice(message),
      onShare: () => { void syncShareInboxRef.current(); },
      onAlfred: hasPhoneActions() ? setPhoneLaunch : undefined,
    }, gateRef.current!);
    let live = true;
    void opened.launch.then((url) => {
      if (!live) return;
      if (shouldAutoScan(url, machinesRef.current.length, Boolean(plugin && scanner))) {
        setTab("machines");
      }
    });
    return () => {
      live = false;
      opened.close();
    };
  }, [plugin, scanner]);
  const [ask, setAsk] = useState<Ask | null>(null);
  const [assistantWorkspaceId, setAssistantWorkspaceId] = useState<string | null>(null);
  const [assistantRegistry, setAssistantRegistry] = useState<AssistantRegistryState>(() => emptyAssistantRegistry());
  const [assistantOwners, setAssistantOwners] = useState<Record<string, AssistantTaskOwner>>({});
  const [assistantRegistryErrors, setAssistantRegistryErrors] = useState<Record<string, string>>({});
  const [botChange, setBotChange] = useState<{ roomId: string; botId: string; error: string; pending: boolean } | null>(null);
  const botChangeLock = useRef(false);
  /** The agent just kicked from its card, until Undo runs out. */
  const [kickUndo, setKickUndo] = useState<{ room: Room; chat: ChatEntry | null; config: ParticipantConfig; pending?: boolean; error?: string } | null>(null);
  const kickUndoTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const kickSession = useRef(0);
  const [sheet, setSheet] = useState<SheetKind | null>(null);
  /** The machine whose skills are open. */
  const [skillsOn, setSkillsOn] = useState<string | null>(null);
  const [composerOpen, setComposerOpen] = useState(false);
  const composerDestination = useRef<{ id: string | null; workspaceId: string | null } | null>(null);
  const pickerDraft = useRef<string | null>(null);
  const [pendingDraftPlans, setPendingDraftPlans] = useState<Record<string, boolean>>({});
  const pendingRoomIds = useRef<Record<string, Pane>>({});
  const [composerPlan, setComposerPlan] = useState<{ roomId: string | null; pending: boolean; error: string | null }>({ roomId: null, pending: false, error: null });
  const composerPlanLock = useRef(false);
  const [menu, setMenu] = useState<Menu | null>(null);
  /** The bot whose details are open, from holding it in the bot bar. */
  const [botPanel, setBotPanel] = useState<BotPanel | null>(null);
  const botPreview = !!botPanel?.pull?.preview;
  const botSheet = botPreview ? null : botPanel?.id ?? null;
  /** The agent the Agents tab is changing: an id, or null while making a new one. Null closes the sheet. */
  const [agentSheet, setAgentSheet] = useState<{ owner: LiveAgents; id: string | null } | null>(null);
  const agentClose = useRef<AgentCloseGuard | null>(null);
  const agentOpening = useRef(0);
  const agentHeld = useRef(false);
  const sheetProfiles = useRef<ParticipantConfig[]>([]);
  const sheetAgent = useRef<ParticipantConfig | null>(null);
  /** The bots the Mac offers, which a new agent starts from. Loaded when the sheet opens. */
  const [agentTemplates, setAgentTemplates] = useState<ChatProfile[] | null>(null);
  const [agentTemplatesProblem, setAgentTemplatesProblem] = useState("");
  /** Why the machine refused the last save, shown in the sheet so the sheet stays open. */
  const [agentSaveProblem, setAgentSaveProblem] = useState("");
  const [agentSaving, setAgentSaving] = useState(false);
  /** The Access each working agent's reply started with, for a change made during it. Kept here because the agent's sheet can close and reopen meanwhile. */
  const accessHeldRef = useRef<HeldAccess | null>(null);
  const accessHeld = (accessHeldRef.current ??= (() => { try { return readHeldAccess(localStorage.getItem(ACCESS_HELD_KEY)); } catch { return new Map(); } })());
  const keepAccessHeld = () => { try { localStorage.setItem(ACCESS_HELD_KEY, saveHeldAccess(accessHeld)); } catch { /* It lasts for this session. */ } };
  /** Hold what this reply runs on, and by which messages to know it again. The machine adds how far the agent has read. */
  const holdReplyAccess = (hostId: string, paneId: string, agent: string, turn: number | undefined, from: Access) => {
    const key = `${hostId}:${paneId}:${agent}`;
    const open = roomRef.current;
    holdAccess(accessHeld, key, turn, from, open?.id === paneId && open.hostId === hostId ? replyMark(open.messages, agent) : undefined);
    keepAccessHeld();
    void phoneHost(hostId)?.backend.call<RoomState>("room_state", { id: paneId }).then((state) => {
      const entry = accessHeld.get(key);
      const now = replyMark(state.snapshot.transcript, agent, state.snapshot.cursors ?? {});
      // The reply may have ended while this was on its way, and this would be the next one's.
      if (!entry?.mark || entry.turn !== turn || !state.active.includes(agent) || now.said !== entry.mark.said) return;
      entry.mark = now;
      keepAccessHeld();
    }).catch(() => {});
  };
  /** Models each machine's tools offer, asked for when a bot's sheet opens. Keyed by machine and tool. */
  const [offered, setOffered] = useState<Record<string, ModelChoice[]>>({});
  /** What each API account offers and has left, asked for through a bot on it. Keyed by machine and account. */
  const [apiOffered, setApiOffered] = useState<Record<string, { models?: ApiModel[]; balance?: number | null }>>({});
  /** One save line per bot, so its model and reasoning reach the machine in the order they were picked. */
  const turnSaves = useRef(new Map<string, (save: TurnSave) => Promise<void>>());
  const [crewShut, setCrewShut] = useState(() => { try { return localStorage.getItem(CREW_KEY) === "shut"; } catch { return false; } });
  const foldCrew = (shut: boolean) => {
    setCrewShut(shut);
    try { if (shut) localStorage.setItem(CREW_KEY, "shut"); else localStorage.removeItem(CREW_KEY); } catch { /* kept until the app closes */ }
  };
  const [query, setQuery] = useState("");
  const [tools, setTools] = useState<ToolServer[] | null>(null);
  const [toolQuery, setToolQuery] = useState("");
  const [toolTab, setToolTab] = useState<"skills" | "servers">("skills");
  const [browse, setBrowse] = useState<Browse | null>(null);
  /** The newest folder asked for, so a slow answer for an earlier one never replaces it. */
  const browseAsk = useRef(0);
  /** One folder at a time: a second tap must not save it, or fork into it, twice. */
  const savingFolder = useRef(false);
  const forking = useRef(false);
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [newFolderName, setNewFolderName] = useState("");
  const [createFolderBusy, setCreateFolderBusy] = useState(false);
  const [createFolderUnsupportedHost, setCreateFolderUnsupportedHost] = useState<string | null>(null);
  const [room, setRoom] = useState<Room | null>(null);
  /** Per thread: who was working when its machine dropped, with what they had written. Kept until each reply lands,
   *  through a reload or leaving the thread. */
  const [cuts, setCuts] = useState<Record<string, PhoneCuts>>({});
  /** Per thread: messages quoted in the box, waiting to go with the next message, as on the desktop. */
  const [quotes, setQuotes] = useState<Record<string, ReplyQuote[]>>({});
  /** The Retry or Revert question open under a message. */
  const [goingBack, setGoingBack] = useState<GoingBack | null>(null);
  /** Add to sub-thread's choice, when the open thread already has some: where the highlighted quote goes. */
  const [subThreadPick, setSubThreadPick] = useState<null | { key: string; parent: AssistantVisiblePane; hostId: string; anchor?: SubThreadAnchor; quote: ReplyQuote; targets: SubThreadTarget[] }>(null);
  /** A sub-thread is being made; a second tap does nothing. */
  const subThreadBusy = useRef(false);
  /** Where each sub-thread started on this phone came from, until its machine lists it. */
  const startedHere = useRef<StartedHere>(new Map());
  /** A pin or unpin is on its way; one at a time, as on the desktop. */
  const { actions: pinActions, pending: pinning } = useThreadPinActions();
  const [approvalStays, setApprovalStays] = useState<Record<string, boolean>>({});
  const newestPair = machines.filter(isPaired).sort((a, b) => b.pairedAt - a.pairedAt)[0];
  const [agentMachine, setAgentMachine] = useState<string | null>(null);
  const [codeMachine, setCodeMachine] = useState<string | null>(null);
  const lastPair = useRef(newestPair?.pairedAt);
  useLayoutEffect(() => {
    if (newestPair && newestPair.pairedAt !== lastPair.current) setAgentMachine(newestPair.id);
    lastPair.current = newestPair?.pairedAt;
  }, [newestPair]);
  const [detected, setDetected] = useState<{ owner: LiveAgents; tools: string[] } | null>(null);
  const [selectedMachineId, setSelectedMachineId] = useState<string | null>(null);
  const [repairSshOpen, setRepairSshOpen] = useState(0);
  /** Approval cards open on each machine, by thread id, from that machine's events. */
  const [waiting, setWaiting] = useState<Record<string, string[]>>({});
  /** Newest message seen per thread on this phone, so Recents moves without a save to the Mac per message. */
  const [seen, setSeen] = useState<Record<string, number>>({});
  /** Bots working in each thread, by thread id, from every machine's events. */
  const [busy, setBusy] = useState<Record<string, readonly string[]>>({});
  /** Active `task run` background commands per machine and thread. */
  const [bgCommands, setBgCommands] = useState<Record<string, readonly BackgroundCommand[]>>({});
  const bgWatchers = useRef(new Map<PhoneHost, ReturnType<typeof watchBackgroundCommands>>());
  // Only the tracker writes `waiting`.
  const [approvalTracker] = useState(() => createApprovalTracker((key, requests) => setWaiting((all) => {
    const now = all[key] ?? [];
    return now.length === requests.length && requests.every((request) => now.includes(request)) ? all : { ...all, [key]: requests };
  })));
  const approvalWatchers = useRef(new Map<PhoneHost, ReturnType<typeof approvalTracker.watch>>());
  /** Per-machine `hostNow - Date.now()` clock offset for background command timers. */
  const [bgHostOffset, setBgHostOffset] = useState<Record<string, number>>({});
  const watchingBots = useMemo(
    () => Object.fromEntries(Object.entries(bgCommands).map(([at, commands]) => [at, commands.map((cmd) => cmd.bot)])),
    [bgCommands],
  );
  /** Each thread's messages waiting for a bot to finish, as on the desktop. They live on the phone while the app is open. */
  const queues = useRef(new Map<string, ParticipantQueues>());
  /** Queues, and every thread's live state (working bots, queued rows, approvals, queued drafts), are kept by
   *  machine and thread: two machines can each have a thread with the same id, and one machine's events
   *  must never show, or be acted on, in the other's. */
  const queueKey = machineThreadKey;
  const [queued, setQueued] = useState<Record<string, { items: ParticipantMessage[]; paused: string[]; lost: boolean }>>({});
  /** What each queued message was typed as, by thread and text, so one that can't be sent goes back in the box with its files and quotes.
   *  `inBox` while Send is still waiting on it: the box keeps it until the machine has it or it is queued. */
  const queuedDrafts = useRef(new Map<string, QueuedDraft>());
  /** The queued message whose Steer now is asking first. */
  const [steerAsk, setSteerAsk] = useState<number | null>(null);
  /** Files still being read into a draft; Send waits for them. */
  const [reading, setReading] = useState<string[]>([]);
  const readingRef = useRef(reading);
  /** A sent draft's id → the thread it became, so a file that finishes reading late follows it. */
  const movedRef = useRef<Record<string, string>>({});
  const endRef = useRef<HTMLDivElement>(null);
  /** The open thread as last drawn, for names inside event handlers. */
  const roomRef = useRef<Room | null>(null);
  roomRef.current = room;
  /** Who holds each message number, counting messages accepted since the last draw. */
  const messageHolders = useRef(trackShownNumbers<Room>()).current;
  /** The last copy of each recently opened thread, by machine and thread, shown at once when it opens again. */
  const threadCopies = useRef(createThreadCopies<Room>());
  useEffect(() => { if (room && !room.stale) threadCopies.current.put(machineThreadKey(room.hostId, room.id), room); }, [room]);
  /** The open thread's load, while it hasn't arrived: on its way (slow once it passes 10 s), or failed and being tried again. */
  const [threadLoad, setThreadLoad] = useState<{ key: string; failed: string | null; slow?: boolean } | null>(null);
  const retryThreadLoad = useRef<() => void>(() => {});
  const machineKey = connectionKey(machines);

  useEffect(() => {
    try { localStorage.setItem(machinesKey(), saveMachines(machines)); } catch { /* the list lasts for this session */ }
  }, [machines]);

  useEffect(() => {
    const text = Object.fromEntries(Object.entries(drafts).map(([id, draft]) => [id, draft.text]));
    try { sessionStorage.setItem(DRAFT_KEY, JSON.stringify(text)); } catch { /* navigation within the page still keeps it */ }
  }, [drafts]);

  useEffect(() => {
    const linkTo = (machine: Machine): Connect => {
      if (!isPaired(machine)) return webSocketConnect(machine.url);
      if (!plugin) return () => Promise.reject(new FinalError(`${machine.name} was paired by QR code. Open it from the Apex Deck mobile app.`));
      const target = () => {
        const saved = machinesRef.current.find((item) => item.id === machine.id);
        return saved && isPaired(saved) ? saved : machine;
      };
      // Connection log: each switch between the direct link and the relay server.
      let lastRoute: string | null = null;
      const dial = irohConnect(target, plugin, (route) => {
        if (route && route !== lastRoute) phoneTrace().add(`${machine.name}: ${route === "direct" ? "direct link" : route === "relayed" ? "through the relay server" : "no route"}`);
        if (route) lastRoute = route;
        setRoutes((all) => all[machine.id] === route ? all : { ...all, [machine.id]: route });
      });
      return () => whenAutomatic(ready, dial);
    };
    const opened = machines.map((machine) => openPhoneHost(
      machine,
      linkTo(machine),
      phoneShell({ machineName: machine.name, openExternal: (url) => window.open(url, "_blank", "noopener") }),
      (welcome) => {
        if (!isPaired(machine)) return;
        setMachines((list) => list.map((item) => item.id === machine.id && isPaired(item) ? withHints(item, welcome.addrs, welcome.relay) : item));
      },
    ));
    setHosts(opened);
    const offs = opened.map((host) => host.connection.subscribe(() => {
      phoneVoiceRef.current?.checkPersonalScope();
      setTick((value) => value + 1);
    }));
    // Connection log: each change of a machine's connection, with why it dropped.
    opened.forEach((host) => {
      let was = "";
      const note = () => {
        const status = host.connection.get().status;
        if (status.kind === was) return;
        was = status.kind;
        const why = "reason" in status && status.reason ? ` (${status.reason})` : "";
        phoneTrace().add(`${host.machine.name}: ${status.kind}${why}`);
      };
      note();
      offs.push(host.connection.subscribe(note));
    });
    opened.forEach((host) => { host.start().catch(() => {}); });
    return () => { offs.forEach((off) => off()); opened.forEach((host) => host.close()); };
    // machineKey already covers every field that should reconnect.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [machineKey]);

  const reconnectRooms = useEffectEvent((hostId: string) => (session?.panes ?? []).filter(pane => {
    if (linkOfPane(pane)?.id !== hostId) return false;
    const key = queueKey(hostId, pane.id);
    // Keep the list read alive even if the user leaves the thread during its load.
    return busy[key]?.length || queues.current.get(key)?.unsent();
  }).map(pane => pane.id));

  // Every machine reports every thread's events, so the list can show activity and waiting approvals.
  useEffect(() => {
    let live = true;
    const stops: (() => void)[] = [];
    hosts.forEach((host) => {
      const reconnect = watchThreadReconnect(host, reconnectRooms, queues.current, (key, active) => {
        setBusy(all => ({ ...all, [key]: active }));
      });
      stops.push(reconnect.dispose);
      const approvals = approvalTracker.watch(host);
      approvalWatchers.current.set(host, approvals);
      stops.push(() => { approvals.stop(); approvalWatchers.current.delete(host); });
      const offscreenReads = new Map<string, ReturnType<typeof createRoomTotalsRefresh<RoomState>>>();
      stops.push(() => offscreenReads.forEach(read => read.dispose()));
      host.backend.onRoomEvent((id, event) => {
        const at = queueKey(host.machine.id, id);
        if (event.type === "message_added") setSeen((all) => ({ ...all, [at]: Date.now() }));
        setBusy((all) => { const now = all[at] ?? []; const next = busyAfter(now, event); return next === now ? all : { ...all, [at]: next }; });
        reconnect.hear(id, event);
        const queue = queues.current.get(at);
        if (queue) queueHears(queue, event);
        if (event.type === "state_changed" && host.supports("participant_holds_v1") && queue?.unsent() && openPaneRef.current !== at) {
          let read = offscreenReads.get(id);
          if (!read) {
            let reading: ParticipantQueues | undefined;
            read = createRoomTotalsRefresh({
              latestOnly: true,
              load: () => {
                reading = queues.current.get(at);
                return host.backend.call<RoomState>("room_state", { id });
              },
              apply: state => {
                if (reading && queues.current.get(at) === reading && openPaneRef.current !== at)
                  reading.syncHostHolds(state.snapshot.participantHolds?.participants ?? {});
              },
              fail: error => setNotice(words(error)),
            });
            offscreenReads.set(id, read);
          }
          void read.refresh();
        }
        approvals.hear(id, event);
      }).then((stop) => { if (live) stops.push(stop); else stop(); }).catch(() => {});
      const hostId = host.machine.id;
      const syncClock = (hostNow?: number) => {
        if (typeof hostNow !== "number") return;
        const offset = hostNow - Date.now();
        setBgHostOffset((all) => ({ ...all, [hostId]: offset }));
      };
      const watcher = watchBackgroundCommands(host, (rooms, hostNow) => {
        setBgCommands((all) => replaceHostBackgroundCommands(all, hostId, rooms));
        syncClock(hostNow);
      }, (id, commands, hostNow) => {
        const at = queueKey(hostId, id);
        setBgCommands((all) => {
          if (commands.length === 0) {
            if (!(at in all)) return all;
            const { [at]: _gone, ...rest } = all;
            return rest;
          }
          return { ...all, [at]: commands };
        });
        syncClock(hostNow);
      });
      bgWatchers.current.set(host, watcher);
      stops.push(() => { watcher.stop(); bgWatchers.current.delete(host); });
    });
    return () => { live = false; stops.forEach((stop) => stop()); };
  }, [hosts]);

  // Every paired machine's Library, whether or not its machine is online; PhoneLibrary shows each one's status.
  const libraryMachines = useMemo<PhoneLibraryMachine[]>(() => hosts.map((host) => ({
    id: host.machine.id, name: host.machine.name, backend: host.backend, connection: host.connection,
  })), [hosts]);

  const links: LinkView[] = hosts.map((host) => {
    const { status, helper, build } = host.connection.get();
    const mismatch = status.kind === "connected" ? buildNotice(host.machine.name, __APP_BUILD__, build) ?? helperNotice(host.machine.name, __APP_VERSION__, helper, false) : null;
    return {
      id: host.machine.id, name: host.machine.name, kind: host.machine.kind, status: toLink(status),
      ...(status.kind === "failed" ? { problem: refusalLine(host.machine.name, status.reason) } : {}),
      ...(mismatch ? { mismatch } : {}),
    };
  });
  const mac = links.find((link) => link.kind === "mac");
  const macHost = hosts.find((host) => host.machine.kind === "mac") ?? null;
  const rosters = useRef(new Map<PhoneHost, LiveAgents>());
  useLayoutEffect(() => {
    const current = rosters.current;
    const stops = hosts.map(host => {
      const stop = watchAgents(host, current, () => {
        chatProfiles.current.delete(host.machine.id);
        setTick(value => value + 1);
      });
      return () => {
        stop();
        chatProfiles.current.delete(host.machine.id);
      };
    });
    return () => stops.forEach(stop => stop());
  }, [hosts]);
  const rosterFor = (id: string) => {
    const target = hosts.find(host => host.machine.id === id);
    return target && rosters.current.get(target);
  };
  const macOnline = mac?.status === "online";
  const linkOf = (id: string) => links.find((link) => link.id === id) ?? null;
  const downWords = (id: string, name: string) => { const link = linkOf(id); return link ? downLine(link) : `Connecting to ${name}`; };
  const linkOfPane = (pane: Pane & { hostId?: string }) => { const workspace = (session?.workspaces ?? []).find((item) => item.id === pane.workspaceId); return workspace ? linkOf(pane.hostId ?? workspaceHost(workspace)) : null; };
  /** Where a bot is working, for Agents. A turn on a machine that dropped is cut off, not still going. */
  const botDoing = (id: string): { working: string | null; cutOff: string | null } => {
    const turns = (session?.panes ?? []).filter((pane) => { const link = linkOfPane(pane); return !pane.archived && link?.id === agentLink?.id && link != null && busy[queueKey(link.id, pane.id)]?.includes(id); });
    const live = turns.find((pane) => linkOfPane(pane)?.status === "online");
    if (live) return { working: live.title, cutOff: null };
    const lost = turns[0];
    return { working: null, cutOff: lost ? `Lost ${linkOfPane(lost)?.name ?? "its machine"} while working in ${lost.title}` : null };
  };

  useEffect(() => {
    if (!macHost || !macOnline) return;
    let live = true;
    pendingSessionEvents.current = [];
    const eventVersion = sessionEventVersion.current;
    macHost.backend.sessionLoad().then((loaded) => {
      if (!live || !loaded || loaded.version !== 1) return;
      const next = sessionEventVersion.current === eventVersion
        ? macLayout(loaded)
        : sessionRef.current ?? macLayout(pendingSessionEvents.current.reduce(
          (current, remote) => mergePhoneSessionChange(current, remote, { tag: phoneSaveTag.current, seq: phoneSaveSeq.current }),
          loaded,
        ));
      pendingSessionEvents.current = [];
      sessionRef.current = next;
      setSession(next);
      cacheLayout(localStorage, SESSION_KEY, next);
    }).catch(() => {});
    return () => { live = false; };
  }, [macHost, macOnline]);

  // Thread/project changes from the Mac and other phones update this phone's registry.
  // Machine pairing and presentation preferences remain in their phone-local stores.
  useEffect(() => {
    if (!macHost || !macOnline || !macHost.backend.onSessionChanged) return;
    let live = true;
    let stop = () => {};
    macHost.backend.onSessionChanged((remote) => {
      if (!live) return;
      const current = sessionRef.current;
      if (!current) { sessionEventVersion.current++; pendingSessionEvents.current.push(layoutOnly(remote)); return; }
      const next = mergePhoneSessionChange(current, remote, { tag: phoneSaveTag.current, seq: phoneSaveSeq.current });
      if (next === current) return;
      sessionEventVersion.current++;
      const updated = macLayout(next);
      sessionRef.current = updated;
      setSession(updated);
      cacheLayout(localStorage, SESSION_KEY, updated);
    }).then((unlisten) => { if (live) stop = unlisten; else unlisten(); }).catch(() => {});
    return () => { live = false; stop(); };
  }, [macHost, macOnline]);

  const onlineKey = links.filter((link) => link.status === "online").map((link) => link.id).join("\n");
  // A machine that drops holds its threads' queued messages until the person resumes them.
  useEffect(() => { queues.current.forEach((queue) => queue.availabilityChanged()); }, [onlineKey]);

  const presentation = useMemo(() => workPresentation(session?.workspaces ?? [], session?.panes ?? [], catalog, hostId => linkOf(hostId)?.status === 'online'), [session, catalog, onlineKey]);
  const workspaces = presentation.workspaces;
  const phoneHost = (id: string) => hosts.find((host) => host.machine.id === id) ?? null;
  // A reader per thread, kept stable so a picture's tile doesn't reload on every render.
  const pictureReaders = useRef(new Map<string, (path: string, by: string | null) => Promise<ArrayBuffer>>());
  // Pin on media in a thread saves it to that thread's Artifacts and opens the sheet on it.
  const pinFor = usePhonePins((id) => phoneHost(id)?.backend ?? null, (room, artifact) => setMenu({ kind: "artifacts", id: room, artifact }), setNotice);
  const readPictureFor = (hostId: string, paneId: string) => {
    const key = `${hostId}\n${paneId}`;
    let read = pictureReaders.current.get(key);
    if (!read) pictureReaders.current.set(key, read = (path, by) => PICTURES.get(`${key}\n${by ?? ""}\n${path}`, async () => {
      const host = hostsRef.current.find((item) => item.machine.id === hostId);
      if (!host) throw new Error("That machine isn't paired");
      // A reply's picture is copied into the thread's attachments first, as the Mac does, then read.
      return host.backend.readAttachment(by ? await host.backend.importReplyImage(paneId, path, by) : path);
    }));
    return read;
  };
  // Videos and songs skip the picture cache: they are big, and read in pages the person can wait on.
  const mediaReaders = useRef(new Map<string, (path: string, by: string | null, options?: Parameters<MediaRead>[1]) => Promise<ArrayBuffer>>());
  const readMediaFor = (hostId: string, paneId: string) => {
    const key = `${hostId}\n${paneId}`;
    let read = mediaReaders.current.get(key);
    if (!read) mediaReaders.current.set(key, read = async (path, by, options) => {
      const host = hostsRef.current.find((item) => item.machine.id === hostId);
      if (!host) throw new Error("That machine isn't paired");
      return host.backend.readAttachment(by ? await host.backend.importReplyImage(paneId, path, by) : path, options);
    });
    return read;
  };
  const assistantProjects = useMemo(() => workspaces.filter((workspace) => !workspace.hidden).map((workspace) => {
    const hostId = workspaceHost(workspace);
    return { workspace, link: linkOf(hostId), allowed: true };
  }), [workspaces, hosts, tick]);
  const visibleAssistantRegistry = useMemo(() => currentAssistantRegistry(assistantRegistry,
    Object.fromEntries(Object.entries(assistantOwners).filter(([workspaceId, owner]) => {
      const project = assistantProjects.find((item) => item.workspace.id === workspaceId);
      return !!project?.allowed && project.workspace.path === owner.cwd && workspaceHost(project.workspace) === owner.hostId;
    })),
  ), [assistantRegistry, assistantOwners, assistantProjects]);
  const savedPanes = session?.panes;
  const priorWorkCatalog = useRef(catalog);
  useEffect(() => {
    const previous = priorWorkCatalog.current;
    priorWorkCatalog.current = catalog;
    const saved = session?.workspaces ?? [];
    const projects = discoverWorkspaces(saved, catalog, hostId => hostId !== "local" && linkOf(hostId)?.status === "online", workSpace, folderName);
    if (!session && projects.length === 0) return;
    const base: PhoneSession = session ?? { version: 1, workspaces: [], panes: [], profiles: [], macPaneIds: [], macPaneKeys: [], activeWorkspace: null, focusedPane: null, section: "threads" };
    const reconciled = reconcileWorkPanes(base.panes, projects, catalog, previous, (hostId) => linkOf(hostId)?.status === "online", true);
    const nextPanes = closeTrashedPanes(reconciled, projects, catalog);
    if (nextPanes === base.panes && projects === saved) return;
    // Host metadata updates the phone's cache, never writes a stale layout back to the Mac.
    const next = { ...base, workspaces: projects, panes: nextPanes };
    sessionRef.current = next;
    setSession(next);
    cacheLayout(localStorage, SESSION_KEY, next);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [catalog, savedPanes, workspaces, onlineKey]);
  const [workFlags, setWorkFlags] = useState(readWorkFlags);
  const humanPanes = useMemo(() => presentation.panes.map(pane => {
    const hostId = linkOfPane(pane)?.id;
    const key = hostId && machineThreadKey(hostId, pane.id);
    const flags = key ? workFlags[key] : null;
    const activeAt = key ? seen[key] ?? 0 : 0;
    return {
      ...pane,
      ...(flags?.pinned !== undefined && { pinned: flags.pinned || undefined }),
      ...(flags?.unread !== undefined && { unread: flags.unread ? true as const : undefined }),
      ...(activeAt > (pane.activeAt ?? 0) && { activeAt }),
    };
  }), [presentation, seen, workFlags, hosts]);
  const panes = useMemo(() => withoutTrashedPanes(mergeAssistantPanes(humanPanes, visibleAssistantRegistry, workspaces, catalog, true), workspaces, catalog), [humanPanes, visibleAssistantRegistry, workspaces, catalog]);
  const sections = useMemo(() => sidebarSections(panes.filter(pane => !pane.assistantTaskHidden && !pane.assistantDraftFor), workspaces, "threads", new Set()), [panes, workspaces]);
  // The queue outlives renders, so it reads the machines and who is working as they are now.
  const hostsRef = useRef(hosts);
  hostsRef.current = hosts;

  // ---- Chats ------------------------------------------------------------------------------------
  // One controller for every chat. Its outbox and move journal are saved on this phone, so a
  // message typed while a machine is away waits here and survives the app closing.
  const [deliveryTick, setDeliveryTick] = useState(0);
  const deliveryRef = useRef<ReturnType<typeof createPhoneChatDelivery> | null>(null);
  if (!deliveryRef.current) deliveryRef.current = createPhoneChatDelivery({
    storage: localStorage,
    findHost: (id) => {
      const host = hostsRef.current.find((item) => item.machine.id === id);
      return host ? { machine: { id: host.machine.id, name: host.machine.name }, backend: { call: host.backend.call.bind(host.backend), supports: (capability) => host.supports(capability) }, connection: host.connection } : undefined;
    },
    onChange: () => setDeliveryTick((n) => n + 1),
    onError: (error) => setNotice(words(error)),
    // Without chat_delivery_v1 a machine ignores the message id, so a message waits instead of being marked as maybe sent.
    // A chat being moved to a Work thread, or already moved, keeps it too: it would land after the copy.
    canSend: (_chat, message) => { const host = hostsRef.current.find((item) => item.machine.id === message.machine.id); return !!host && host.supports("chat_rooms") && host.supports("chat_delivery_v1") && !promoteHolds(readPromoteTickets(localStorage), message.machine.id, message.room, findRoom(catalogRef.current, message.machine.id, message.room)?.promotedTo); },
  });
  const delivery = deliveryRef.current.controller;

  // A server paired here by QR code has an id of the phone's own; the Mac may
  // file its projects under a different id. Once the server answers, take the
  // Mac's id for the same daemon, so its projects show under it and no
  // leftover "Not paired" heading stays. The same change as editing the id.
  // Alfred drafts are filed under the Host's verified id; note it while it is known.
  // Remember each live PhoneHost's verified daemon hostId so linked assistant
  // machines stay matched to their paired entry while briefly offline.
  const knownHostIds = useRef(new WeakMap<PhoneHost, string>());
  useEffect(() => {
    for (const host of hosts) {
      const status = host.connection.get().status;
      if (status.kind === "connected" && status.hostId) {
        knownHostIds.current.set(host, status.hostId);
        rememberAlfredDraftHost(host.machine.id, status.hostId);
      }
    }
  }, [hosts, tick]);
  const macHostIds = useMemo(() => readHostIds(session?.hostIds), [session?.hostIds]);
  const macHostIdsKey = JSON.stringify(macHostIds);
  useEffect(() => {
    const macIds = JSON.parse(macHostIdsKey) as Record<string, string>;
    if (!Object.keys(macIds).length) return;
    const reached: Record<string, string> = {};
    for (const host of hosts) {
      const status = host.connection.get().status;
      if (status.kind === "connected" && status.hostId) reached[host.machine.id] = status.hostId;
    }
    const next = withMacHostIds(machines, macIds, reached);
    if (next === machines) return;
    next.forEach((machine, at) => moveAlfredDraftMachine(machines[at].id, machine.id));
    const renamed = next.filter((machine, at) => machine.id !== machines[at].id).map((machine) => machine.name);
    setMachines(next);
    phoneTrace().add(`Matched ${renamed.join(", ")} to the Mac's saved server`);
  }, [macHostIdsKey, hosts, machines, tick]);
  /** The saved list with the delivery record laid over it, so a moved chat shows only where it lives now. */
  const pairedKey = machines.map((machine) => machine.id).join("\n");
  const chatView = useMemo(() => projectChats(catalog, delivery.snapshot(), new Set(pairedKey ? pairedKey.split("\n") : [])),
    // The delivery record changes only through the controller, which bumps deliveryTick.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [catalog, deliveryTick, pairedKey]);
  // Chats, and the Work threads made from them, belong to their machine, not to the Mac's saved
  // session. They open in the same thread view through these stand-in threads and projects.
  const chatPlaces = useMemo(() => {
    const places: { panes: AssistantVisiblePane[]; workspaces: Workspace[] } = { panes: [], workspaces: [] };
    for (const [hostId, host] of Object.entries(chatView.hosts)) {
      places.workspaces.push({ id: chatSpace(hostId), name: "Chat", path: "", hostId });
      for (const row of host.rooms) {
        if (row.trashedAt || row.archived || row.movedTo || row.assistantTaskId) continue;
        if (row.kind === "chat") { places.panes.push({ id: row.id, workspaceId: chatSpace(hostId), kind: "chat", title: row.title, hostId, executionPath: "" }); continue; }
        if (!row.cwd) continue;
        const space = workSpace(hostId, row.cwd);
        if (!places.workspaces.some((item) => item.id === space)) places.workspaces.push({ id: space, name: row.folderName ?? folderName(row.cwd), path: row.cwd, hostId });
        places.panes.push({ id: row.id, workspaceId: space, kind: "chat", title: row.title, hostId, executionPath: row.cwd });
      }
    }
    return places;
  }, [chatView]);
  const sessionHost = (pane: AssistantVisiblePane) => { const workspace = workspaces.find((item) => item.id === pane.workspaceId); return pane.hostId ?? (workspace ? workspaceHost(workspace) : ""); };
  const openPane = pickOpenPane(panes, chatPlaces.panes, openId, openHost, sessionHost);
  const pendingWorkspace = workspaces.find((workspace) => workspace.id === pending?.workspaceId) ?? null;
  const viewingPending = pending !== null && openId === pending.id;
  const draftHostId = pendingWorkspace ? workspaceHost(pendingWorkspace) : null;
  const draftOwner = draftHostId ? rosterFor(draftHostId) : undefined;
  const [draftRoster, setDraftRoster] = useState<{ owner: LiveAgents; hostId: string; profiles: ParticipantConfig[] } | null>(null);
  const { profileHostId, profiles: draftProfiles } = resolveDraftRoster(draftHostId, rosterFor("local")?.profiles, draftRoster?.owner === draftOwner ? draftRoster : null);
  useEffect(() => {
    setDraftRoster(null);
    if (!profileHostId || !draftOwner) return;
    let live = true;
    chatProfilesOn(profileHostId).then(rows => {
      if (live && draftOwner.active) setDraftRoster({ owner: draftOwner, ...workDraftRoster(profileHostId, rows) });
    }).catch(error => { if (live) setNotice(words(error)); });
    return () => { live = false; };
  }, [profileHostId, draftOwner, draftOwner?.profiles]);
  const pendingAgents = draftAgents(draftProfiles, pending?.agents);
  const openWorkspace = viewingPending ? pendingWorkspace : workspaces.find((workspace) => workspace.id === openPane?.workspaceId) ?? chatPlaces.workspaces.find((workspace) => workspace.id === openPane?.workspaceId) ?? null;
  /** The open chat's row, when the open thread is a chat. Null for every Work thread. */
  const openChat = openPane && isChatSpace(openPane.workspaceId) && openPane.hostId ? findRoom(chatView, openPane.hostId, openPane.id) : null;
  /** The open Work thread when it was made from a chat: the machine lists it, not the Mac's saved session. */
  const openWork = openPane && !openChat && openPane.hostId && !panes.some((pane) => pane.id === openPane.id && sessionHost(pane) === openPane.hostId) ? findRoom(chatView, openPane.hostId, openPane.id) : null;
  const hostOf = (workspace: Workspace | null) => links.find((link) => link.id === (workspace ? workspaceHost(workspace) : "")) ?? null;
  const openHostId = openPane?.hostId ?? (openWorkspace ? workspaceHost(openWorkspace) : "");
  /** Where the open thread's draft, quotes and TL;DR are kept: its machine and its id, so a same-id thread
   *  on another machine never shares them. */
  const openKey = openPane ? threadKey(openPane, openHostId) : openId;
  const { sending, begin: beginSend, isSending } = usePhoneSending(openKey ?? "");
  const activeBox = useRef(openKey);
  activeBox.current = openKey;
  // Keep the latest failure for its own composer, even when a command already cleared the box.
  const sendFailures = useRef(new Map<string, string>());
  function reportSendFailure(key: string, message: string) {
    const target = movedRef.current[key] ?? key;
    if (activeBox.current === key || activeBox.current === target) setNotice(message);
    else sendFailures.current.set(target, message);
  }
  useEffect(() => {
    if (!openKey) return;
    const failure = sendFailures.current.get(openKey);
    if (!failure) return;
    sendFailures.current.delete(openKey);
    setNotice(failure);
  }, [openKey, setNotice]);
  const readingBox = (key: string) => movedRef.current[key] ?? key;
  const openPath = openPane?.executionPath ?? openPane?.mount ?? (viewingPending ? pending?.tree : undefined) ?? openWorkspace?.path ?? "";
  const openLink = linkOf(openHostId) ?? hostOf(openWorkspace);
  const codeLink = links.find(link => link.id === codeMachine) ?? openLink ?? mac ?? links[0] ?? null;
  const terminalCwd = (machineId: string) =>
    (openWorkspace && workspaceHost(openWorkspace) === machineId ? openWorkspace.path : null)
    ?? workspaces.find(workspace => workspaceHost(workspace) === machineId && workspace.path)?.path
    ?? null;
  const openSkillsBackend = openHostId ? phoneHost(openHostId)?.backend : undefined;
  const mySkills = useMySkills(openSkillsBackend, openLink?.status === "online");
  const skillsReady = openLink?.status === "online" && !!openSkillsBackend && skillStudio(openSkillsBackend).available();
  const openSkills = (hostId: string, create = false) => {
    const host = phoneHost(hostId);
    if (!host) return;
    if (create) skillStudio(host.backend).show("create");
    setSkillsOn(hostId);
  };
  const agentLink = links.find(link => link.id === agentMachine)
    ?? [openLink, selectedMachineId ? linkOf(selectedMachineId) : null].find(link => link && link.status === "online")
    ?? links.find(link => link.id === newestPair?.id && link.status === "online")
    ?? links.find(link => link.status === "online") ?? mac ?? links[0] ?? null;
  const agentOwner = agentLink ? rosterFor(agentLink.id) : undefined;
  const agentProfiles = agentOwner?.profiles ?? [];
  useEffect(() => {
    if (tab !== "agents" || !agentSheet || agentSheet.id !== null || agentSheet.owner !== agentOwner) return;
    return loadSheetTemplates(agentOwner, chatProfilesOn, setAgentTemplates, error => {
      setAgentTemplates([]);
      setAgentTemplatesProblem(words(error));
    });
  }, [tab, agentOwner, agentSheet]);
  // The open sheet's own machine. Its last loaded list stands in while that machine is reconnecting.
  const sheetOwner = agentSheet ? rosterFor(agentSheet.owner.host.machine.id) : undefined;
  if (agentSheet) {
    const loaded = sheetOwner?.ready ? sheetOwner : agentSheet.owner.ready ? agentSheet.owner : null;
    if (loaded) sheetProfiles.current = loaded.profiles;
  }
  const sheetGone = Boolean(agentSheet?.id && !sheetProfiles.current.some(profile => profile.id === agentSheet.id));
  // An agent removed elsewhere takes an unchanged sheet with it. A draft stays until it is discarded.
  useEffect(() => {
    if (sheetGone && !agentSaving && !agentClose.current?.atRisk) setAgentSheet(null);
  }, [sheetGone, agentSaving]);
  useEffect(() => {
    if (agentSheet && !agentSaving && sheetOwner?.ready && sheetOwner !== agentSheet.owner) setAgentSheet(current => current === agentSheet ? { ...agentSheet, owner: sheetOwner } : current);
  }, [agentSheet, agentSaving, sheetOwner, sheetOwner?.ready]);
  const personaDrafter = useMemo(() => agentSheet && agentSheet.owner.active
    ? agentSheet.owner.host.personaDrafter(() => agentSheet.owner.profiles, agentSheet.id, () => agentSheet.owner.disabledProviders ?? [])
    : undefined, [agentSheet, agentSheet?.owner.active]);
  useLayoutEffect(() => {
    // Once a save or delete was tried, a dropped connection must not take the draft with it.
    if (tab !== "agents" || !agentHeld.current) {
      setAgentSheet(null);
      setAgentTemplates(null);
    }
    setDetected(null);
    if (tab !== "agents" || !agentOwner) return;
    let live = true;
    agentOwner.host.backend.detectAgents().then(found => {
      if (live && agentOwner.active) setDetected({ owner: agentOwner, tools: found.filter(tool => tool.found).map(tool => tool.label) });
    }).catch(() => {});
    return () => { live = false; };
  }, [agentOwner, tab]);
  const cardHost = phoneHost(openHostId);
  const cardConnection = cardHost?.connection.get();
  const cardSession = cardConnection?.status.kind === "connected"
    ? JSON.stringify([cardConnection.status.hostId, cardConnection.seenAt, cardConnection.revision]) : undefined;
  function clearKickTimer() {
    if (kickUndoTimer.current !== null) clearTimeout(kickUndoTimer.current);
    kickUndoTimer.current = null;
  }
  useLayoutEffect(() => {
    setKickUndo(null);
    return () => {
      kickSession.current++;
      clearKickTimer();
    };
  }, [openHostId, openPane?.id, openPane?.assistantTaskId, cardSession]);
  const runnerBackend=phoneHost(openHostId)?.backend;
  const [runner,setRunner,runnerHostOffset]=useRunner(runnerBackend,openPane?.id??null);
  const [runnerMode,setRunnerMode]=useState<RunnerKind|null>(null);
  const [runnerInterval,setRunnerInterval]=useState(600);
  // Limits and workers are never asked for on this phone: the defaults and the thread's roster stand in.
  const [runnerConfig]=useState<RunnerConfig>({});
  // The sheet is the only place a run is managed; the composer never changes shape for it.
  const [runnerSheet,setRunnerSheet]=useState(false);
  const runnerClear=useRef<string|null>(null);
  const [runnerDiff,setRunnerDiff]=useState<import('../types.ts').ThreadDiff|null>(null);
  useEffect(()=>{runnerClear.current=null;setRunnerMode(null);setRunnerDiff(null);setRunnerSheet(false);},[openPane?.id]);
  const setRunnerSheetOpen=(open:boolean)=>{if(!open)runnerClear.current=null;setRunnerSheet(open);};
  const runnerUnfinished=!!runner&&!['completed','ended'].includes(runner.phase);
  const onRunnerAction=(action:RunnerActionTag,limits?:RunnerLimits)=>{
    if(!runnerBackend||!openPane||!runner)return;
    const clear=action==='end'&&runnerClear.current===runner.id;
    runnerClear.current=null;
    void runnerAction(runnerBackend,openPane.id,runner,action,limits,clear).then(next=>{setRunner(next);if(!next||next.dismissed)setRunnerSheet(false);}).catch(e=>setNotice(words(e)));
  };
  const armRunner=(kind:RunnerKind)=>{
    if(runnerUnfinished){setNotice(oneAtATime(runner!.kind));return;}
    if(room?.plan){setNotice('Turn off Plan before selecting Goal or Loop.');return;}
    setRunnerMode(kind);setComposerOpen(false);
  };
  const reviewRunnerChanges=()=>{
    if(!runnerBackend||!openPane)return;
    void runnerBackend.roomDiff(openPane.id).then(diff=>setRunnerDiff({...diff,files:diff.files.filter(file=>runner?.changedPaths?.some(path=>path===file.path||path.endsWith(`/${file.path}`))),note:"Files changed while this was running. Other edits made at the same time can be in here too, so look before you undo anything."})).catch(e=>setNotice(words(e)));
  };
  // A loop's cadence lives in the sheet: changing it edits the same run instead of restarting it.
  const updateRunnerInterval=(seconds:number)=>{
    if(!runner||!runnerBackend||!openPane)return;
    void mutateRunnerDetailed(runnerBackend,openPane.id,runner,'update_interval',undefined,seconds)
      .then(({applied,conflict})=>{
        if(conflict){setRunner(conflict);setNotice('This loop just changed, so the schedule stayed as it was. Try again.');return;}
        if(applied)setRunner(applied);
      })
      .catch(error=>setNotice(words(error)));
  };
  /** Show what came of telling a goal or loop something, unless another thread is open by now. */
  const showOutcome=({snapshot,notice}:RunnerOutcome)=>{
    if(snapshot)setRunner(current=>current?.id===snapshot.id?snapshot:current);
    if(notice)setNotice(notice);
  };
  /** A thread that a goal or loop starts takes its name from the goal, as on the desktop. */
  const nameFromRun=(pane:Pane,objective:string)=>{
    const title=runThreadName(pane.title,objective);
    if(title)void savePanePatch(pane,{title}).catch(()=>{});
  };
  // Starting from the detached bar: the objective is the draft, and nothing about limits is asked.
  const startRunner=({kind,objective,interval}:RunnerOffer)=>{
    if(!openPane||!openLink||!runnerBackend)return;
    const box=openKey??openPane.id;
    const sent=draftFor(box).text;
    const text=objective.trim();
    if(!text){setNotice(kind==='goal'?'Type the outcome first, then start the goal.':'Type the prompt first, then start the loop.');return;}
    const arg=kind==='loop'?`${formatInterval(interval)} ${text}`:`start ${text}`;
    void runnerBackend.roomTargets(openPane.id,arg)
      .then(workers=>runnerCommand(runnerBackend,openPane.id,kind,arg,workers,defaultLimitsForKind(kind),runnerConfig))
      .then(result=>{
        if(result.snapshot)setRunner(result.snapshot);
        if(result.confirmEnd){runnerClear.current=result.snapshot?.id??runner?.id??null;}
        if(result.message)setNotice(result.message);
        nameFromRun(openPane,text);
        clearCommand(box,sent);
        setRunnerMode(null);
      })
      .catch(error=>setNotice(words(error)));
  };

  const assistantWorkspace = workspaces.find((workspace) => workspace.id === assistantWorkspaceId) ?? null;
  // One collection discovers all paired machines; notifications select their exact durable owner.
  const personalCollection = usePersonalAssistants({
    hosts: hosts.map((host) => ({ id: host.machine.id, name: host.machine.name, remote: true,
      transport: isPaired(host.machine) ? "paired" : undefined, tier: host.tier })),
    hostBackend: (id) => { const host = phoneHost(id); if (!host) throw new Error("That machine isn't paired with this phone."); return host.backend; },
    offlineHost: (id) => phoneHost(id)?.connection.get().status.kind !== "connected",
    open: tab === "agents" || tab === "alfred", device: "phone",
    showChanges: (...args) => projectChanges.show(...args),
    onQueuedShares: (ids, status) => {
      if (status === "return") reofferShares((_, id) => ids.includes(id));
      else {
        for (const id of ids) shownShareIds.current.add(id);
        void shareDrafts.finish(ids);
      }
    },
    onOpen: (_ref, question) => {
      if (sameNotificationChoice(notificationTarget.current, question)) return;
      openAlfred();
      if (question) setQuestionLink(question);
    },
  });
  const personal = personalCollection.pendingLane() ?? (personalCollection.selected ? personalCollection.lane(personalCollection.selected) : personalCollection.emptyLane());
  const sharedUnavailable = !personal && sameAssistant(personalCollection.selected, personalCollection.shared?.ref);
  const setupHomes = personalCollection.hosts.flatMap(home => {
    if (home.state !== "empty" || !home.hostId) return [];
    const host = phoneHost(home.routeHostId);
    const status = host?.connection.get().status;
    return status?.kind === "connected" && status.hostId === home.hostId && host?.supports("assistant_workspace_v4")
      ? [{ routeId: home.routeHostId, hostId: home.hostId, name: home.name }] : [];
  });
  const personalRef = personal?.ref;
  const alfredHostRoute = personal?.routeHostId;
  const alfredRoomId = personalRef ? `assistant:${personalRef.assistantId}` : "";
  const openAlfredEditor = personalRef && alfredHostRoute && !personal.offline
    ? () => setAlfredEditor({ routeId: alfredHostRoute, hostId: personalRef.hostId, assistant: personalRef })
    : undefined;
  const alfredHost = alfredHostRoute ? phoneHost(alfredHostRoute) : null;
  const alfredHostStatus = alfredHost?.connection.get().status;
  const alfredBackend = alfredHostStatus?.kind === "connected" && alfredHostStatus.hostId === personalRef?.hostId ? alfredHost?.backend : undefined;
  const openAlfredThread = (id: string, source?: EditorTarget) => {
    const route = source?.routeId ?? alfredHostRoute;
    const owner = source?.assistant ?? personalRef;
    const status = route && phoneHost(route)?.connection.get().status;
    if (!owner || !route || !status || status.kind !== "connected" || status.hostId !== owner.hostId) {
      setNotice("Reconnect the assistant’s machine to open this thread.");
      return;
    }
    // Include closed session threads and rooms listed only by this machine.
    const pane = pickOpenPane(panes, chatPlaces.panes, id, route, sessionHost);
    if (!pane || pane.kind !== "chat") {
      setNotice("This thread is no longer available on this phone.");
      return;
    }
    if (!source && !matchesAlfredThread(id, pane, owner, handoffTasks, personal?.assistant?.delegatedWork)) {
      setNotice("This worker thread is unavailable. Refresh the project on its machine.");
      return;
    }
    if (source) personalCollection.select(owner);
    setAlfredEditor(null);
    setQuestionLink(null);
    threadFromAlfred.current = { hostId: route, id };
    setOpenHost(route);
    setOpenId(id);
    setTab("threads");
  };
  const alfredAvatarApi = useMemo(() => alfredBackend && createAssistantAvatarApi(alfredBackend), [alfredBackend]);
  const alfredName = personal?.assistant ? assistantDisplayName(personal.name) : "Alfred";
  const alfredLook = personal?.assistant?.look;
  const alfredFallback = legacyAppearance(personal?.assistant?.id ?? "alfred");
  const alfredAvatar = personal?.assistant && <Avatar
    seed={alfredLook?.seed ?? alfredFallback.seed} color={alfredLook?.color ?? alfredFallback.color} size="sm"
    assistant={personal.ref} image={alfredLook?.kind === "image" ? alfredLook.image : undefined} avatarApi={alfredAvatarApi}
  />;
  const taskHosts = useCallback(() => hostsRef.current, []);
  const taskRows = collectPhoneTasks({ assistants: personalCollection.assistants, registry: assistantRegistry, projects: assistantProjects, hosts, problems: assistantRegistryErrors });
  const handoffTasks = phoneHandoffTasks(taskRows, visibleAssistantRegistry, personal?.assistant ? {hostId:personal.assistant.hostId,assistantId:personal.assistant.id} : null);
  const linkedWorkerHost = questionLink && personal?.assistant && !personal.offline && personalRef
    && assistantIdentityKey(questionLink.assistant) === assistantIdentityKey(personalRef)
    ? hosts.find(candidate => {
      const status = candidate.connection.get().status;
      return status.kind === "connected" && status.hostId === questionLink.hostId;
    }) : undefined;
  // Consume only the action that iOS delivered. The current worker snapshot authorizes its answer.
  const notificationTarget = useRef(questionLink);
  notificationTarget.current = questionLink;
  const attemptedChoice = useRef<AlfredQuestionLink | null>(null);
  useEffect(() => {
    if (!questionLink?.choice || !linkedWorkerHost || attemptedChoice.current === questionLink) return;
    const host = linkedWorkerHost;
    const target = questionLink;
    attemptedChoice.current = target;
    void (async () => {
      const snapshot = await (host.backend.roomState?.(target.roomId) ?? host.backend.call<RoomState>("room_state", { id: target.roomId }));
      if (notificationTarget.current !== target) return;
      const identity = host.connection.get().status;
      if (identity.kind !== "connected" || identity.hostId !== target.hostId) {
        setQuestionLink(null);
        setNotice("Reconnect the worker’s machine to answer this question.");
        return;
      }
      const decision = notificationDecision(snapshot, target);
      if (decision.kind === "resolved") {
        setQuestionLink(null);
        setNotice("This question is no longer waiting for an answer.");
        return;
      }
      if (decision.kind === "changed") {
        setQuestionLink({ ...target, choice: undefined });
        setNotice("This question has changed. Check its current choices.");
        return;
      }
      await host.backend.roomAnswer(target.roomId, target.request, decision.answers);
      if (notificationTarget.current === target) setQuestionLink(null);
    })().catch(error => {
      if (notificationTarget.current !== target) return;
      if (missingQuestionThread(words(error), target.roomId)) setQuestionLink({ ...target, choice: undefined });
      else { setQuestionLink(null); setNotice(words(error)); }
    });
  }, [questionLink, linkedWorkerHost]);
  // Leaving that thread any other way ends the Back-to-Alfred route.
  useEffect(() => {
    if (!onAlfredThreadRoute(threadFromAlfred.current, openId, openHost)) threadFromAlfred.current = null;
  }, [openId, openHost]);
  const assistantWorkspaceHost = assistantWorkspace ? phoneHost(workspaceHost(assistantWorkspace)) : null;

  useEffect(() => {
    let live = true;
    const versions = new Map<string, number>();
    const eligible = assistantProjects.filter((project) => project.allowed && project.link?.status === "online");
    const refresh = async (project: typeof assistantProjects[number]) => {
      const host = hosts.find((item) => item.machine.id === workspaceHost(project.workspace));
      if (!host || project.link?.status !== "online") return;
      const version = (versions.get(project.workspace.id) ?? 0) + 1;
      versions.set(project.workspace.id, version);
      try {
        const connection = host.connection.get().status;
        const authenticatedHostId = connection.kind === "connected" ? connection.hostId : undefined;
        if (!authenticatedHostId) throw new Error("Reconnect to verify the project machine.");
        const monitor = await host.backend.call<ProjectMonitor | null>("monitor_get", { workspaceId: project.workspace.id });
        if (!live || versions.get(project.workspace.id) !== version) return;
        if (monitor && (monitor.workspaceId !== project.workspace.id || monitor.cwd !== project.workspace.path || monitor.hostId !== host.machine.id))
          throw new Error("The assistant returned an assignment for a different project folder or machine.");
        if (!monitor) {
          setAssistantOwners((all) => {
            if (!(project.workspace.id in all)) return all;
            const { [project.workspace.id]: _old, ...rest } = all;
            return rest;
          });
          setAssistantRegistryErrors((all) => { const { [project.workspace.id]: _old, ...rest } = all; return rest; });
          return;
        }
        const owner: AssistantTaskOwner = { workspaceId: monitor.workspaceId, cwd: monitor.cwd, hostId: monitor.hostId, conversationId: monitor.conversationId };
        setAssistantOwners((all) => JSON.stringify(all[project.workspace.id]) === JSON.stringify(owner)
          ? all : { ...all, [project.workspace.id]: owner });
        const snapshot = await host.backend.call<AssistantTaskSnapshot>("assistant_tasks_list", { owner });
        if (!live || versions.get(project.workspace.id) !== version) return;
        const identity = host.connection.get().status;
        if (identity.kind !== "connected" || !identity.hostId || identity.hostId !== authenticatedHostId) throw new Error("The project machine changed during task refresh.");
        setAssistantRegistry((state) => reduceAssistantSnapshot(state, owner, snapshot, Date.now(), identity.hostId));
        setAssistantRegistryErrors((all) => { const { [project.workspace.id]: _old, ...rest } = all; return rest; });
      } catch (error) {
        if (live && versions.get(project.workspace.id) === version) setAssistantRegistryErrors((all) => ({ ...all, [project.workspace.id]: words(error) }));
      }
    };
    eligible.forEach((project) => { void refresh(project); });
    const stops: (() => void)[] = [];
    for (const host of hosts) {
      const projects = eligible.filter((project) => workspaceHost(project.workspace) === host.machine.id);
      if (!projects.length || !host.backend.onAssistantTasksChanged) continue;
      void host.backend.onAssistantTasksChanged((payload) => {
        if (!live) return;
        const changed = payload as { workspaceId?: string } | null;
        for (const project of projects) if (!changed?.workspaceId || changed.workspaceId === project.workspace.id) void refresh(project);
      }).then((stop) => { if (live) stops.push(stop); else stop(); }).catch(() => {});
    }
    const timer = window.setInterval(() => eligible.forEach((project) => { void refresh(project); }), 30_000);
    return () => { live = false; clearInterval(timer); stops.forEach((stop) => stop()); };
  }, [assistantProjects, hosts]);

  const draftFor = (id: string) => drafts[id] ?? emptyDraft();
  const setDraft = (id: string, next: Draft) => setDrafts((all) => ({ ...all, [id]: next }));
  /** Empty a box once its command has run. Words typed meanwhile stay, and so do its files and skills. */
  const clearCommand = (id: string, sent: string) => setDrafts((all) => all[id]?.text === sent ? { ...all, [id]: { ...all[id], text: "" } } : all);

  useEffect(() => {
    const watch = deliveryRef.current!.watch(hosts.filter((host) => host.supports("chat_delivery_v1")).map((host) => ({ machine: { id: host.machine.id }, backend: host.backend, connection: host.connection })));
    return () => watch.stop();
    // Capabilities arrive with each welcome, so the online set re-mounts the watch too.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hosts, onlineKey]);
  const catalogRef = useRef(catalog);
  catalogRef.current = catalog;
  /** What this phone may do with chats on each machine: list, post, start or move one in. */
  const rightsOf = (hostId: string): ChatRights => {
    const host = phoneHost(hostId);
    if (!host) { const gone = "This machine isn't paired with this phone any more."; return { list: false, post: false, create: false, why: gone, postWhy: gone, queue: false, queueWhy: gone }; }
    return chatRights({ name: host.machine.name, online: linkOf(hostId)?.status === "online", rooms: host.supports("chat_rooms"), delivery: host.supports("chat_delivery_v1") });
  };
  /** Which machines can take a new chat from this phone, and why not when they can't. */
  const chatMachines: ChatMachineView[] = hosts.map((host) => {
    const rights = rightsOf(host.machine.id);
    return { roster: rosterFor(host.machine.id)?.profiles, id: host.machine.id, name: host.machine.name, status: linkOf(host.machine.id)?.status ?? "connecting", chats: rights.create, why: rights.why };
  });
  const chatMachine = (hostId: string): ChatMachineView => chatMachines.find((item) => item.id === hostId) ?? { id: hostId, name: chatView.hosts[hostId]?.name ?? "Unpaired machine", status: "offline", chats: false, why: "This machine isn't paired with this phone any more." };
  /** The chat the controller keeps for this room, followed to wherever it lives now. */
  const chatIdFor = (hostId: string, room: string) => chatRoute(delivery.snapshot(), hostId, room).chatId;
  /** Ask one machine for its chats. Null when it can't be asked right now. */
  async function refreshChats(hostId: string): Promise<ChatEntry[] | null> {
    const host = phoneHost(hostId);
    if (!host || !host.supports("chat_rooms") || toLink(host.connection.get().status) !== "online") return null;
    const askedAt = Date.now();
    const reply = await host.backend.call<unknown>("chat_list", {});
    const rows = parseChatList(hostId, reply);
    setCatalog((current) => withListedChatResponse(current, hostId, host.machine.name, reply, askedAt));
    return rows;
  }
  // Each machine is asked for its list when it comes online and whenever the person is back on the list.
  // Any paired level may list; a phone limited to some threads gets only those from the machine.
  const chatHostsKey = hosts.filter((host) => rightsOf(host.machine.id).list && linkOf(host.machine.id)?.status === "online").map((host) => host.machine.id).join("\n");
  // Always follow each machine's thread-catalog-changed events, even while a thread is open,
  // so host auto-titles, AI title upgrades, and renames from other devices appear live.
  useEffect(() => {
    const ids = chatHostsKey ? chatHostsKey.split("\n") : [];
    if (ids.length === 0) return;
    let live = true;
    const timers = new Map<string, number>();
    const soon = (hostId: string) => {
      if (!live || timers.has(hostId)) return;
      timers.set(hostId, window.setTimeout(() => { timers.delete(hostId); if (live) refreshChats(hostId).catch(() => {}); }, 150));
    };
    const stops: (() => void)[] = [];
    for (const hostId of ids) {
      const host = phoneHost(hostId);
      if (!host?.backend.onThreadCatalogChanged) continue;
      if (host.supports(WORKER_THREADS)) void host.backend.onAssistantTasksChanged?.(() => soon(hostId))
        .then(stop => { if (live) stops.push(stop); else stop(); }).catch(() => {});
      void host.backend.onThreadCatalogChanged(() => { soon(hostId); })
        .then((stop) => { if (live) stops.push(stop); else stop(); })
        .catch(() => {});
    }
    return () => { live = false; timers.forEach((id) => clearTimeout(id)); stops.forEach((stop) => stop()); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chatHostsKey]);
  useEffect(() => {
    if (openId !== null) return;
    const ids = chatHostsKey ? chatHostsKey.split("\n") : [];
    for (const hostId of ids) refreshChats(hostId).catch(() => { /* the saved list keeps showing */ });
    // While the list is open it stays current: a finished message on a machine asks that machine again
    // (at most once a second and a half), and every 30 s catches renames and archives made elsewhere.
    let live = true;
    const timers = new Map<string, number>();
    const soon = (hostId: string) => {
      if (!live || timers.has(hostId)) return;
      timers.set(hostId, window.setTimeout(() => { timers.delete(hostId); if (live) refreshChats(hostId).catch(() => {}); }, 1500));
    };
    const stops: (() => void)[] = [];
    for (const hostId of ids) {
      const host = phoneHost(hostId);
      if (!host) continue;
      void host.backend.onRoomEvent((room, raw) => {
        const event: RoomEvent = raw.type === "voice_event" ? raw.event : raw;
        if ((event.type === "message_added" || event.type === "idle") && findRoom(catalogRef.current, hostId, room)) soon(hostId);
      }).then((stop) => { if (live) stops.push(stop); else stop(); }).catch(() => {});
    }
    const timer = window.setInterval(() => ids.forEach(soon), 30_000);
    return () => { live = false; clearInterval(timer); timers.forEach((id) => clearTimeout(id)); stops.forEach((stop) => stop()); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chatHostsKey, openId === null]);
  const machineIds = machines.map((machine) => machine.id).join("\n");
  useEffect(() => { setCatalog((current) => withoutHosts(current, machineIds ? machineIds.split("\n") : [])); }, [machineIds]);
  /** A tool signs itself in the first time it runs, so the sign-in happens in a terminal on that machine. */
  async function signInOn(hostId: string, agent: string) {
    const host = phoneHost(hostId);
    if (!host) return;
    try {
      await host.backend.ptySpawn({ id: `signin-${crypto.randomUUID()}`, agent, name: "Sign in", cols: 80, rows: 24 });
      setChatSheet(null);
      setTab("code");
    } catch (error) { setNotice(words(error)); }
  }

  async function chatProfilesOn(hostId: string): Promise<ChatProfile[]> {
    const host = phoneHost(hostId);
    if (!host) throw new Error("That machine isn't paired with this phone.");
    const owner = rosters.current.get(host);
    if (!owner) throw new Error(`${host.machine.name} isn't connected.`);
    const before = owner.profiles;
    const list = parseChatProfiles(await host.backend.call<unknown>("chat_profiles", {}));
    if (!owner.active) throw new Error("The machine disconnected.");
    if (before === owner.profiles) chatProfiles.current.set(hostId, list);
    return list;
  }
  function openChatRow(row: Pick<ChatEntry, "hostId" | "id">) {
    setQuestionLink(null);
    setChatSheet(null);
    setMenu(null);
    setSheet(null);
    setTab("threads");
    setOpenHost(row.hostId);
    setOpenId(row.id);
  }
  // A chat that moved (here, or by the recovery that finishes a move after a lost answer) takes the open
  // screen with it, and its unsent draft too, so the header, banner and Send all name the same machine.
  useEffect(() => {
    if (!openPane || !openPane.hostId || !isChatSpace(openPane.workspaceId)) return;
    const route = chatRoute(delivery.snapshot(), openPane.hostId, openPane.id);
    if (!route.moved) return;
    const from = threadKey(openPane, openHostId);
    const to = JSON.stringify([route.hostId, route.room]);
    setDrafts((all) => all[from] && !all[to] ? { ...all, [to]: all[from] } : all);
    setOpenHost(route.hostId);
    setOpenId(route.room);
    refreshChats(route.hostId).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openPane?.id, openPane?.hostId, deliveryTick]);
  // A Work thread's draft, quotes and TL;DR were saved under its bare id before those keys named the
  // machine. Carry them over when it opens, before the first paint, so an upgrade loses no draft.
  useLayoutEffect(() => {
    if (!openPane || isChatSpace(openPane.workspaceId)) return;
    const now = threadKey(openPane, openHostId);
    setDrafts((all) => carriedEntry(all, now, openPane.id));
    setQuotes((all) => carriedEntry(all, now, openPane.id));
    if (tldrFor(now, openPane.id)) setTldrs((all) => ({ ...all, [now]: true }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openPane?.id, openPane?.hostId, openHostId]);
  async function startChat(hostId: string, profiles: string[]) {
    const host = phoneHost(hostId);
    if (!host) throw new Error("That machine isn't paired with this phone.");
    const id = `chat-${crypto.randomUUID()}`;
    const snapshot = await host.backend.call<RoomSnapshot>("chat_create", { id, title: "New chat", participants: profiles.map((profile) => ({ profile })), options: { policy: "everyone", max_bot_hops: 3, status_emojis: await hostStatusEmojis(host.backend) } });
    const row = parseChatEntry(hostId, { id, kind: "chat", title: "New chat", participants: snapshot.participants, updatedAt: Date.now(), archived: false, profiles: Object.fromEntries(snapshot.participants.map((bot, index) => [bot.id, profiles[index] ?? bot.id])) });
    setCatalog((current) => rememberLast(row ? withRoom(current, hostId, host.machine.name, row) : current, hostId, profiles));
    delivery.cacheChat({ id: chatIdFor(hostId, id), title: "New chat", machine: { id: hostId, name: host.machine.name }, room: id, profiles: row?.profiles ?? {}, snapshot: { ...snapshot, kind: "chat" } });
    refreshChats(hostId).catch(() => {});
    openChatRow({ hostId, id });
  }
  /** Start a talk-only chat with `promptDraft` prefilled in the composer (never auto-sent). */
  async function askAgentFromFinance(hostId: string, promptDraft: string) {
    const host = phoneHost(hostId);
    if (!host) throw new Error("That machine isn't paired with this phone.");
    const available = await chatProfilesOn(hostId);
    const usable = available.filter((p) => p.ok);
    const savedLast = catalogRef.current.last?.hostId === hostId ? catalogRef.current.last.profiles : [];
    const picked = savedLast.filter((id: string) => usable.some((p) => p.profile.id === id));
    const profiles: string[] = picked.length > 0 ? picked : usable[0] ? [usable[0].profile.id] : available[0] ? [available[0].profile.id] : [];
    if (profiles.length === 0) throw new Error(`Set up an agent on ${host.machine.name} first.`);
    const id = `chat-${crypto.randomUUID()}`;
    const snapshot = await host.backend.call<RoomSnapshot>("chat_create", {
      id,
      title: "New chat",
      participants: profiles.map((profile: string) => ({ profile })),
      options: { policy: "everyone", max_bot_hops: 3, status_emojis: await hostStatusEmojis(host.backend) },
    });
    const row = parseChatEntry(hostId, {
      id,
      kind: "chat",
      title: "New chat",
      participants: snapshot.participants,
      updatedAt: Date.now(),
      archived: false,
      profiles: Object.fromEntries(snapshot.participants.map((bot, index) => [bot.id, profiles[index] ?? bot.id])),
    });
    setCatalog((current) => rememberLast(row ? withRoom(current, hostId, host.machine.name, row) : current, hostId, profiles));
    delivery.cacheChat({
      id: chatIdFor(hostId, id),
      title: "New chat",
      machine: { id: hostId, name: host.machine.name },
      room: id,
      profiles: row?.profiles ?? {},
      snapshot: { ...snapshot, kind: "chat" },
    });
    const key = machineThreadKey(hostId, id);
    setDrafts((all) => ({ ...all, [key]: { text: promptDraft, files: [] } }));
    refreshChats(hostId).catch(() => {});
    openChatRow({ hostId, id });
  }
  async function updateChatMeta(row: ChatEntry, change: { title?: string; archived?: boolean }) {
    const host = phoneHost(row.hostId);
    if (!host || toLink(host.connection.get().status) !== "online") throw new Error(`${chatMachine(row.hostId).name} isn't connected. Nothing changed.`);
    const next = parseChatEntry(row.hostId, await host.backend.call<unknown>("chat_update_meta", { id: row.id, ...change }));
    setCatalog((current) => withRoom(current, row.hostId, host.machine.name, next ?? { ...row, ...change }));
    // The phone's kept copy carries the title too, since a move names the new chat from it.
    const kept = change.title !== undefined ? delivery.snapshot().chats[chatIdFor(row.hostId, row.id)] : undefined;
    if (kept && kept.machine.id === row.hostId && kept.room === row.id) {
      delivery.cacheChat({ id: kept.id, title: next?.title ?? change.title!, machine: kept.machine, room: kept.room, profiles: kept.snapshot.importProfiles ?? {}, snapshot: kept.snapshot });
    }
  }
  /** A chat's bot settings go through chat_update_participant: model, reasoning and Speed only. */
  function saveChatTurn(row: ChatEntry, botId: string) {
    const key = `chat:${row.hostId}:${row.id}:${botId}`;
    let save = turnSaves.current.get(key);
    if (!save) {
      save = latestSaveQueue<{ change: TurnChange; reported: ModelChoice[]; apiModels: ApiModel[] }>(async ({ change, reported, apiModels }) => {
        const host = phoneHost(row.hostId);
        const link = linkOf(row.hostId);
        if (!host || !link || link.status !== "online") throw new Error(link ? `${downLine(link)}. Nothing changed.` : "That machine isn't paired with this phone.");
        const saved = roomRef.current?.id === row.id && roomRef.current.hostId === row.hostId ? roomRef.current.configs.find((config) => config.id === botId) : undefined;
        if (!saved) throw new Error("This agent is no longer in the chat.");
        const next = withPhoneChange(saved, change, reported, apiModels);
        const model = (config: ParticipantConfig) => config.backend.kind === "agent" || config.backend.kind === "open_ai_compatible" ? config.backend.model : null;
        const patch: Record<string, unknown> = {};
        if (model(next) !== model(saved)) patch.model = model(next);
        if (next.effort !== saved.effort) patch.effort = next.effort;
        if ((next.speed ?? null) !== (saved.speed ?? null)) patch.speed = next.speed ?? null;
        if (Object.keys(patch).length === 0) return;
        const actual = await host.backend.call<ParticipantConfig>("chat_update_participant", { id: row.id, participant: botId, patch });
        setRoom((current) => current && current.id === row.id && current.hostId === row.hostId ? { ...current, configs: current.configs.map((config) => config.id === botId ? actual : config), participants: current.participants.map((person) => person.id === botId ? toPerson(actual) : person) } : current);
      });
      turnSaves.current.set(key, save);
    }
    return save;
  }
  async function changeChatBots(row: ChatEntry, change: { add: string } | { remove: string }) {
    const host = phoneHost(row.hostId);
    if (!host || toLink(host.connection.get().status) !== "online") throw new Error(`${chatMachine(row.hostId).name} isn't connected. Nothing changed.`);
    if ("add" in change) await host.backend.call("chat_add_participant", { id: row.id, participant: { profile: change.add } });
    else await host.backend.call("chat_remove_participant", { id: row.id, participant: change.remove });
    await refreshChats(row.hostId);
  }
  /** Move the whole group to another machine. Bots it doesn't have stay behind, and the notice says which. */
  async function moveChat(row: ChatEntry, toHostId: string, pending?: "wait" | "stop") {
    const to = chatMachine(toHostId);
    const chatId = chatIdFor(row.hostId, row.id);
    if (!delivery.snapshot().chats[chatId]) throw new Error(`Open this chat once while ${chatMachine(row.hostId).name} is connected, then move it.`);
    const moveId = await delivery.move(chatId, { id: to.id, name: to.name }, pending ? { pending } : {});
    const journal = delivery.snapshot().moves[moveId];
    const chat = delivery.snapshot().chats[chatId];
    await Promise.allSettled([refreshChats(row.hostId), refreshChats(toHostId)]);
    setChatSheet(null);
    if (chat) openChatRow({ hostId: chat.machine.id, id: chat.room });
    const left = journal ? leftBehindWords(journal, (botId) => row.bots.find((bot) => bot.id === botId)?.name) : [];
    setNotice(left.length ? `Moved to ${to.name}. ${left.join(" ")}` : `Moved to ${to.name}.`);
  }
  /** A move to a Work thread, saved on the phone before it is sent and kept until the machine confirms,
   *  so a retry gets the same thread with the same access. Nothing is sent if it can't be saved. */
  const [, setPromoteTick] = useState(0);
  const promoteTicket = (row: Pick<ChatEntry, "hostId" | "id">) => readPromoteTickets(localStorage)[promoteKey(row.hostId, row.id)];
  /** Drop one move's ticket, only if it is still that move: a late answer to an older one leaves its replacement alone. */
  function forgetPromote(row: Pick<ChatEntry, "hostId" | "id">, requestId: string) {
    const rest = withoutTicket(readPromoteTickets(localStorage), promoteKey(row.hostId, row.id), requestId);
    if (!rest) return;
    try { writePromoteTickets(localStorage, rest); } catch { /* kept: finishing it again is harmless */ }
    setPromoteTick((n) => n + 1);
  }
  async function promoteChat(row: ChatEntry, cwd: string, access: Record<string, Access>) {
    const host = phoneHost(row.hostId);
    if (!host || toLink(host.connection.get().status) !== "online") throw new Error(`${chatMachine(row.hostId).name} isn't connected. Nothing moved.`);
    // Queued messages go and uncertain ones are checked first, so the Work thread copies them. No await
    // between the check and saving the ticket, which holds sends to this chat from then on.
    await settleForPromote(delivery, chatIdFor(row.hostId, row.id), row.hostId, row.id, host.machine.name);
    const saved = readPromoteTickets(localStorage);
    const key = promoteKey(row.hostId, row.id);
    const { ticket, fresh } = promoteRequest(saved[key], cwd, access, () => ({ target: `pane-${crypto.randomUUID()}`, requestId: crypto.randomUUID() }));
    if (fresh) { writePromoteTickets(localStorage, { ...saved, [key]: ticket }); setPromoteTick((n) => n + 1); }
    const reply = await host.backend.call<{ work?: unknown; chat?: unknown }>("chat_promote", { source: row.id, target: ticket.target, cwd: ticket.cwd, access: ticket.access, requestId: ticket.requestId });
    const work = parseChatEntry(row.hostId, reply?.work);
    const chat = parseChatEntry(row.hostId, reply?.chat);
    if (!work) throw new Error(`${host.machine.name} didn't confirm the Work thread. Try again: the same move is reused.`);
    forgetPromote(row, ticket.requestId);
    setCatalog((current) => withRoom(chat ? withRoom(current, row.hostId, host.machine.name, chat) : current, row.hostId, host.machine.name, work));
    openChatRow({ hostId: row.hostId, id: work.id });
  }
  /** Drop an unconfirmed move, but only once the machine has fenced it off: it then refuses that request for
   *  good, even a copy still on its way, so the old Access can't land after new choices. If it already
   *  happened, open it instead. */
  async function startPromoteOver(row: ChatEntry) {
    const saved = promoteTicket(row);
    if (!saved) return;
    const host = phoneHost(row.hostId);
    if (!host || toLink(host.connection.get().status) !== "online") throw new Error(`${chatMachine(row.hostId).name} isn't connected. The move is kept until it can be checked.`);
    const outcome = parseAbandon(await host.backend.call<unknown>("chat_promote_abandon", { source: row.id, requestId: saved.requestId }));
    forgetPromote(row, saved.requestId);
    if (outcome.state === "done") {
      const work = parseChatEntry(row.hostId, outcome.work);
      const chat = parseChatEntry(row.hostId, outcome.chat);
      setCatalog((current) => { const next = chat ? withRoom(current, row.hostId, host.machine.name, chat) : current; return work ? withRoom(next, row.hostId, host.machine.name, work) : next; });
      setNotice("That move had already happened. Here is the Work thread.");
      if (work) openChatRow({ hostId: row.hostId, id: work.id });
    }
  }
  // The retired Local chat screen's history: offered once per launch, kept until copied or discarded.
  const dropLegacy = () => {
    try { localStorage.removeItem(LEGACY_HISTORY_KEY); localStorage.removeItem(LEGACY_GATEWAY_KEY); } catch { /* asked again next launch */ }
    setLegacy([]);
  };
  useEffect(() => {
    // History holding only canned previews is worth nothing, so it goes now.
    if (legacy.length === 0) { try { if (localStorage.getItem(LEGACY_HISTORY_KEY) !== null || localStorage.getItem(LEGACY_GATEWAY_KEY) !== null) dropLegacy(); } catch { /* nothing to drop */ } return; }
    if (legacyAsked.current || chatSheet || !chatMachines.some((item) => item.chats && item.status === "online")) return;
    legacyAsked.current = true;
    setChatSheet({ kind: "legacy" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [legacy.length, chatHostsKey]);
  async function importLegacy(hostId: string) {
    const host = phoneHost(hostId);
    if (!host) throw new Error("That machine isn't paired with this phone.");
    const profiles = (await chatProfilesOn(hostId)).filter((item) => item.ok);
    for (const chat of legacy) {
      const wanted = chat.bots.map((name) => profiles.find((item) => item.profile.display_name.toLowerCase() === name.toLowerCase() || item.profile.id === name.toLowerCase())).filter((item): item is ChatProfile => Boolean(item));
      // The move id makes a repeat return the chat already made, so a retry never copies twice.
      await host.backend.call("chat_import", { id: `chat-${crypto.randomUUID()}`, moveId: `legacy-${chat.id}`, title: chat.title, participants: wanted.map((item) => ({ profile: item.profile.id })), entries: legacyEntries(chat) });
    }
    dropLegacy();
    setChatSheet(null);
    await refreshChats(hostId).catch(() => {});
    setNotice(`Copied into Chats on ${host.machine.name}.`);
  }
  const voiceRoomsRef = useRef({ panes, workspaces });
  voiceRoomsRef.current = { panes, workspaces };
  const jobsRef = useRef(visibleAssistantRegistry);
  jobsRef.current = visibleAssistantRegistry;
  const resolvePersonalVoiceRoute = (hostId: string, roomId: string) =>
    personalVoiceLane(personalCollection.lane, hostId, roomId, phoneHost(hostId)?.connection.get().status);
  const personalVoiceRoute = useRef(resolvePersonalVoiceRoute);
  personalVoiceRoute.current = resolvePersonalVoiceRoute;
  const participantsRef = useRef(new Map<string, {id:string;display_name:string;media?:unknown}[]>());
  const screenRef = useRef({hostId:openHostId,roomId:openPane?.id ?? '',shown:tab==='threads' && openId!==null});
  screenRef.current = tab === "alfred"
    ? { hostId: alfredHostRoute ?? "", roomId: alfredRoomId, shown: alfredCallVisible }
    : { hostId: openHostId, roomId: openPane?.id ?? "", shown: tab === "threads" && openId !== null };
  if (room && openHostId) participantsRef.current.set(JSON.stringify([openHostId,room.id]),room.configs.map(p=>({id:p.id,display_name:p.display_name,media:p.media})));
  // Each thread's own bots and turn rule, as last seen on screen: a queue for a thread that is offscreen still routes
  // an untagged follow-up behind its own pending @tag, which its machine hasn't been sent yet and can't know about.
  const rostersRef = useRef(new Map<string, Pick<Room, "participants" | "policy">>());
  if (room) rostersRef.current.set(queueKey(room.hostId, room.id), { participants: room.participants, policy: room.policy });
  const workingName = (id: string, hostId: string, roomId: string) => {
    const name = rostersRef.current.get(queueKey(hostId, roomId))?.participants.find(p => p.id === id)?.display_name
      ?? findRoom(catalogRef.current, hostId, roomId)?.bots.find(p => p.id === id)?.name
      ?? rosterFor(hostId)?.profiles.find(p => p.id === id)?.display_name;
    return name ? speakerLabel(id, name) : "Agent";
  };
  const phoneVoiceRef = useRef<PhoneVoice | null>(null);
  if (!phoneVoiceRef.current) phoneVoiceRef.current=createPhoneVoice({
    callAvailable, restoreCapture,
    host:id=> {const h=hostsRef.current.find(h=>h.machine.id===id); if(!h)return null;return {name:h.machine.name,backend:h.backend,voice:h.voice,connectedOwner:()=>{const status=h.connection.get().status;return status.kind==="connected"?status.hostId:undefined;},canCall:()=>h.supports('voice_server_v1'),whenConnected:ms=>new Promise<void>((resolve,reject)=>{if(h.connection.get().status.kind==='connected'){resolve();return;}const timer=setTimeout(()=>{off();reject(Error(`Can't reach ${h.machine.name} right now.`));},ms);const off=h.connection.subscribe(()=>{if(h.connection.get().status.kind==='connected'){clearTimeout(timer);off();resolve();}});})};},
    queue:(host,room)=>queueFor(room,host),participants:(host,room)=>participantsRef.current.get(JSON.stringify([host,room]))??[],onScreen:(host,room)=>screenRef.current.shown&&screenRef.current.hostId===host&&screenRef.current.roomId===room,storage:localStorage,keepAwake,
    personalAssistant: (host, room) => personalVoiceRoute.current(host, room),
    roomTitle:(host,room)=>{
      const current=voiceRoomsRef.current;
      const pane=current.panes.find(p=>p.id===room);
      const project=current.workspaces.find(w=>w.id===pane?.workspaceId);
      return pane&&(pane.hostId??(project?workspaceHost(project):''))===host?pane.title:undefined;
    },
  });
  const phoneVoice=phoneVoiceRef.current;
  useEffect(() => phoneVoice.checkPersonalScope());
  useEffect(() => {
    if (tab === "alfred" && alfredCallVisible && alfredHostRoute && alfredRoomId && phoneVoice.canCall(alfredHostRoute))
      phoneVoice.threadOpened(alfredHostRoute, alfredRoomId);
  }, [tab, alfredCallVisible, alfredHostRoute, alfredRoomId, phoneVoice]);
  useEffect(() => {
    const off = observeCalls(phoneVoice.signal);
    return () => { off(); phoneVoice.leftScreen(); };
  }, [phoneVoice]);
  useEffect(()=>{if(openPane&&openHostId)phoneVoice.threadOpened(openHostId,openPane.id);},[openPane?.id,openHostId]);
  // Read aloud speaks with the Kokoro voice of the machine behind the chat on screen.
  const readAloudTarget = useRef<{ hostId: string; roomId: string } | null>(null);
  readAloudTarget.current = tab === "alfred"
    ? (alfredHostRoute && alfredRoomId ? { hostId: alfredHostRoute, roomId: alfredRoomId } : null)
    : (openHostId && openPane ? { hostId: openHostId, roomId: openPane.id } : null);
  useEffect(() => setMachineReader((text, onPlay) => {
    const target = readAloudTarget.current;
    return target ? phoneVoice.readAloud(target.hostId, target.roomId, text, onPlay) : null;
  }), [phoneVoice]);
  // Connection log: when the app leaves sight and comes back.
  useEffect(() => {
    const trace = phoneTrace();
    trace.add("app opened");
    const seen = () => { trace.add(document.hidden ? "app out of sight" : "app back in sight"); if (document.hidden) trace.flush(); };
    document.addEventListener("visibilitychange", seen);
    return () => document.removeEventListener("visibilitychange", seen);
  }, []);
  // Back in sight, each machine that still looks connected is asked for an answer at once. iOS pauses
  // the app in the background, and the link it comes back to can be dead while still looking open;
  // one that stays quiet is dropped and dialed again instead of holding every request.
  useEffect(() => {
    const back = () => {
      if (document.hidden) return;
      for (const host of hosts) {
        if (host.connection.get().status.kind !== "connected") continue;
        const began = Date.now();
        void host.check(RESUME_CHECK_MS).then((how) => {
          const name = host.machine.name;
          phoneTrace().add(how === "answered" ? `${name}: answered in ${Date.now() - began} ms`
            : how === "replaced" ? `${name}: no answer in ${RESUME_CHECK_MS / 1000} s; connecting again`
            : `${name}: not connected when checked`);
        });
      }
    };
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  }, [hosts]);
  const busyRef = useRef(busy);
  busyRef.current = busy;
  /** Put a queued message back in its thread's box, with the files and quotes it was sent with. */
  function takeBack(hostId: string, paneId: string, text: string) {
    const key = `${queueKey(hostId, paneId)}\u0000${text}`;
    const sent = queuedDrafts.current.get(key);
    const back = sent?.draft ?? { text: splitTldr(text).text, files: [] };
    const box = threadKey({ id: paneId }, hostId);
    queuedDrafts.current.delete(key);
    shareDrafts.returned(key, true);
    setDrafts((all) => ({ ...all, [box]: giveBack(all[box] ?? emptyDraft(), back) }));
    if (sent?.quotes.length) setQuotes((all) => ({ ...all, [box]: quotesBack(all[box] ?? [], sent.quotes) }));
  }
  /** A thread's queue, made the first time it is needed. A thread never changes machines once it has started. */
  function queueFor(paneId: string, hostId: string): ParticipantQueues {
    const made = queues.current.get(queueKey(hostId, paneId));
    if (made) return made;
    const host = () => hostsRef.current.find((item) => item.machine.id === hostId) ?? null;
    const backend = () => {
      const found = host();
      if (!found) throw new Error("This thread's machine isn't paired with this phone.");
      return found.backend;
    };
    /** A message that didn't go: give its draft back, and say where it is now. */
    const unsentDraft = (text: string, to: string[], error: unknown): unknown => {
      const sent = queuedDrafts.current.get(`${queueKey(hostId, paneId)}\u0000${text}`);
      // The queue holds these bots after a failure, as on the desktop. When the message is in the box again,
      // sending it again should just send, so let go of any bot with nothing else waiting once the queue has paused it.
      if (sent) setTimeout(() => { for (const bot of to) if (!queue.items.some((item) => item.to.includes(bot))) queue.resume(bot); }, 0);
      // Still in the box when Send is waiting on it; a message that had been queued goes back into it.
      if (sent?.inBox) { sent.failed = true; return new Error(`${words(error)}. Your message is still in the box.`); }
      if (sent) { takeBack(hostId, paneId, text); return new Error(`${words(error)}. Your message is back in the box.`); }
      return error;
    };
    const jobPane = () => voiceRoomsRef.current.panes.find(pane => pane.id === paneId && pane.assistantTaskId && pane.hostId === hostId);
    const sharedWork = () => !jobPane();
    const sharedDelivery = () => sharedWork() && !!host()?.supports("participant_holds_v1");
    const postMessage = async (text: string, to: string[], voice?: { requestId: string }, item?: ParticipantMessage, skills?: string[], reopenAfter?: number, oneOff?: true) => {
      const key = `${queueKey(hostId, paneId)}\u0000${text}`;
      const chosenSkills = skills ?? item?.skills ?? item?.hostOptions?.skills;
      try {
        const api = backend();
        if (!item?.hostWireText && attachedImages(text).length) {
          const state = api.roomState ? await api.roomState(paneId) : await api.call<RoomState>("room_state", { id: paneId });
          const configs = state.snapshot.participants;
          const models = new Map<string, ApiModel[]>();
          await Promise.all(configs.filter(p => to.includes(p.id)).map(async p => {
            if (p.backend.kind !== "open_ai_compatible") return;
            const list = await api.roomBotModels?.(paneId, p.id).catch(() => undefined);
            const account = apiAccountKey(hostId, p.backend);
            models.set(account, list ?? []);
            setApiOffered(all => ({ ...all, [account]: { ...all[account], models: list ?? [] } }));
          }));
          const check = imageInputNotice(to, configs, b => models.get(apiAccountKey(hostId, b))?.find(m => m.id === b.model));
          if (check?.blocked) throw new Error(check.text);
        }
        if (item?.hostMessageId) {
          item.hostWireText ??= text;
          const reply = await api.call<{ state: string; recipients?: string[] }>("room_hold_post", { id: paneId, participant: to[0], messageId: item.hostMessageId, text: item.hostWireText, ...item.hostOptions, ...(item.oneOff && { keepDefault: true }), ...(chosenSkills?.length ? { skills: chosenSkills } : {}) });
          queuedDrafts.current.delete(key);
          shareDrafts.delivered(key);
          return reply;
        }
        await postFromPhone(api, paneId, text, to, voice, sharedDelivery() && to.length > 1, chosenSkills, reopenAfter, oneOff);
      } catch (error) {
        if (item?.hostWireText && error instanceof Error && error.message === LOST) throw error;
        if (voice) { phoneVoice.failed(hostId,paneId,to[0],voice.requestId,error); throw error; }
        throw unsentDraft(text, to, error);
      }
      queuedDrafts.current.delete(key);
      shareDrafts.delivered(key);
      return { state: "running" };
    };
    // This thread's own bots and rule, never another machine's room that shares its id. Offscreen, the last
    // seen copy still knows the pending @tag its machine hasn't received; with none, the machine decides.
    const ownRoom = () => { const shown = roomRef.current; return shown?.id === paneId && shown.hostId === hostId ? shown : rostersRef.current.get(queueKey(hostId, paneId)); };
    const queue: ParticipantQueues = new ParticipantQueues(
      async (text) => {
        const own = ownRoom();
        const sticky = own ? queuedSticky(text, own.participants, own.policy, queue.items) : null;
        return sticky ?? backend().roomTargets(paneId, text);
      },
      async (text, to, kind, hops, voice, oneOff, _parts, skills, reopenAfter) => {
        // Retry asks the bot again on the chat as it is, posting nothing, as on the desktop.
        if (kind === "turn") { await backend().roomTurn(paneId, to, hops ?? null); return; }
        await postMessage(text, to, voice, undefined, skills, reopenAfter, oneOff);
      },
      (id) => backend().roomStop(paneId, id),
      (items) => setQueued((all) => ({ ...all, [queueKey(hostId, paneId)]: { items, paused: [...queue.paused], lost: queue.connectionPaused } })),
      (error, unsent) => {
        const failure = unsent ? unsentDraft(unsent.text, unsent.to, error) : error;
        reportSendFailure(threadKey({ id: paneId }, hostId), words(failure));
      },
      () => { const found = host(); return queues.current.get(queueKey(hostId, paneId)) === queue && found !== null && toLink(found.connection.get().status) === "online"; },
      false, // Phone restores the complete draft itself on dispatch failure.
      // Asked again when a queued message is actually sent, so a rule changed while it waited still applies.
      (text) => backend().roomTargets(paneId, text),
      null,
      {
        enabled: sharedDelivery,
        post: item => postMessage(item.text, item.to, undefined, item),
        shouldRetain: error => error instanceof Error && error.message === LOST,
        newCopyOnly: item => { const own = ownRoom(); return !!own && asksOnlyNewCopyOf(item.text, own.participants, item.to[0]); },
      },
    );
    queue.job = () => { const pane = jobPane(); return pane && jobThreadProps(jobsRef.current, pane).jobReopenAfter; };
    queue.attempts = () => { const pane = jobPane(); return (pane && jobThreadProps(jobsRef.current, pane).jobAttempt) ?? 0; };
    queue.interrupt = () => backend().roomStop(paneId, undefined, queue.attempts());
    for (const id of busyRef.current[queueKey(hostId, paneId)] ?? []) queue.started(id);
    queues.current.set(queueKey(hostId, paneId), queue);
    const shown = roomRef.current;
    if (shown?.id === paneId && shown.hostId === hostId) queue.syncHostHolds(shown.holds?.participants ?? {});
    return queue;
  }

  const sessionEdits = useRef(serialEdits());
  function saveSession(change: (current: AppSession) => AppSession | null | Promise<AppSession>) {
    return sessionEdits.current(async () => {
      if (!macHost) throw new Error(mac ? downLine(mac) : "Pair this phone with your Mac before saving a thread.");
      const fresh = await macHost.backend.sessionLoad();
      if (!fresh) throw new Error("The Mac has no saved threads.");
      const changed = await change(fresh);
      if (changed === null) return fresh;
      const next = { ...changed, savedBy: `${phoneSaveTag.current}:${++phoneSaveSeq.current}` };
      await macHost.backend.sessionSave(next);
      const updated = macLayout(next);
      sessionRef.current = updated;
      setSession(updated);
      cacheLayout(localStorage, SESSION_KEY, updated);
      return next;
    });
  }

  type ThreadPatch = Partial<Pick<Pane, "title" | "pinned" | "unread">> & { archived?: boolean };
  async function savePanePatch(pane: Pane, patch: ThreadPatch) {
    const hostId = sessionHost(pane);
    const row = findRoom(catalogRef.current, hostId, pane.id);
    const host = phoneHost(hostId);
    if (host?.machine.kind === "server" && row?.kind === "work") {
      if (patch.title !== undefined || patch.archived !== undefined) {
        await host.backend.call("chat_update_meta", { id: pane.id, title: patch.title, archived: patch.archived });
        const listed = await refreshChats(hostId);
        if (!listed?.some(item => item.id === pane.id && item.kind === "work")) {
          throw new Error(`Couldn’t refresh this thread on ${host.machine.name} after saving.`);
        }
      }
      if (!("pinned" in patch || "unread" in patch)) return;
      const key = machineThreadKey(hostId, pane.id);
      const all = readWorkFlags();
      const flags = all[key];
      const macOwnsPane = session?.macPaneKeys
        ? session.macPaneKeys.includes(key)
        : Boolean(session?.macPaneIds?.includes(pane.id)
          && session.panes.some(item => item.id === pane.id && item.workspaceId === pane.workspaceId && sessionHost(item) === hostId));
      if (flags || !macOwnsPane || !macOnline) {
        all[key] = {
          ...flags,
          ...("pinned" in patch && { pinned: !!patch.pinned }),
          ...("unread" in patch && { unread: !!patch.unread }),
        };
        localStorage.setItem(WORK_FLAGS_KEY, JSON.stringify(all));
        setWorkFlags(all);
        return;
      }
    }
    // A rename marks the host's title manual so a later auto-title never replaces it,
    // and so the Mac shows this name instead of the host's automatic one.
    if (patch.title !== undefined && row?.kind === "work" && host?.machine.kind !== "server"
      && host?.supports("chat_rooms") && linkOf(hostId)?.status === "online") {
      await host.backend.call("chat_update_meta", { id: pane.id, title: patch.title });
      await refreshChats(hostId).catch(() => {});
    }
    await saveSession(current => {
      // Two machines can each have a thread with this id: always match workspace and host too.
      const same = (item: Pane) => item.id === pane.id && item.workspaceId === pane.workspaceId && sessionHost(item) === hostId;
      if (!current.panes.some(same)) throw new Error("This thread is no longer in the saved thread list.");
      const { archived, ...fields } = patch;
      return { ...current, panes: current.panes.map(item => same(item)
        ? { ...item, ...fields, ...(archived !== undefined && { archived: archived || undefined, closed: true }) }
        : item) };
    });
  }

  function patchPane(pane: Pane, patch: ThreadPatch) {
    void savePanePatch(pane, patch).catch(error => setNotice(words(error)));
  }

  // ---- Agents: created and changed from the Agents tab, saved to the same list the Mac's Agents page reads.
  /** + New agent: the Mac says which bots it has, so the new agent can start from a tool that runs there. */
  function newAgent() {
    if (!agentOwner) return;
    setAgentSaveProblem("");
    setAgentTemplatesProblem("");
    setAgentTemplates(null);
    openAgentSheet(agentOwner, null);
  }

  function changeAgent(id: string) {
    if (!agentOwner) return;
    setAgentSaveProblem("");
    openAgentSheet(agentOwner, id);
  }

  function openAgentSheet(owner: LiveAgents, id: string | null) {
    agentOpening.current++;
    agentHeld.current = false;
    sheetProfiles.current = owner.profiles;
    sheetAgent.current = null;
    setAgentSheet({ id, owner });
  }

  async function editAgents(change: (profiles: ParticipantConfig[]) => ParticipantConfig[]) {
    if (!agentSheet) return;
    const opening = agentOpening.current;
    agentHeld.current = true;
    setAgentSaving(true);
    setAgentSaveProblem("");
    try {
      await sessionEdits.current(() => agentSheet.owner.save(change, `${phoneSaveTag.current}:${++phoneSaveSeq.current}`));
      setAgentSheet(current => current === agentSheet ? null : current);
    } catch (error) {
      if (opening === agentOpening.current) setAgentSaveProblem(words(error));
    } finally {
      setAgentSaving(false);
    }
  }

  function saveAgent(change: AgentSave) {
    return editAgents(profiles => {
      const next = saveAgentDraft(profiles, change);
      if (typeof next === "string") throw new Error(next);
      return next;
    });
  }

  function deleteAgent(id: string) {
    return editAgents(profiles => removeAgent(profiles, id));
  }

  const searchJump = useRef<{ machineId: string; target: MessageTarget } | null>(null);
  /** The cited reply to land on once its thread opens, from a sub-thread's ↰ or a source link. */
  const replyJump = useRef<{ hostId: string; room: string; messageRef: string } | null>(null);
  function openSearchHit(hit: MergedHit) {
    const { target, machineId } = hit;
    if (target.type !== "message" && target.type !== "room") return;
    const pane = pickOpenPane(panes, chatPlaces.panes, target.room, machineId, sessionHost);
    if (!pane) { setNotice("This thread is no longer available on this phone."); return; }
    setQuestionLink(null);
    searchJump.current = target.type === "message" ? { machineId, target } : null;
    setOpenHost(machineId);
    setOpenId(target.room);
    setTab("threads");
  }

  /** `hostId` names the machine when it is known: two machines can each have a thread with this id. */
  function openThread(id: string, hostId?: string) {
    setQuestionLink(null);
    // Kept only where the id alone is not enough: a thread that has not started can still move to another machine.
    setOpenHost(hostId && panes.some((item) => item.id === id && sessionHost(item) !== hostId) ? hostId : null);
    setOpenId(id);
    setTab("threads");
    setSheet(null);
    setMenu(null);
    setAsk(null);
    const pane = panes.find((item) => item.id === id && (!hostId || sessionHost(item) === hostId));
    if (pane?.unread) patchPane(pane, { unread: undefined });
  }

  function canStartOn(workspace: Workspace) {
    const target = hostOf(workspace);
    const needsLegacySave = target?.kind === "server" && !phoneHost(target.id)?.supports("chat_rooms");
    return newThreadGate(target ?? undefined, needsLegacySave && !macOnline);
  }

  function startIn(workspace: Workspace) {
    const gate = canStartOn(workspace);
    if (!gate.ok) { setNotice(gate.reason); return; }
    if (pending && isSending(pending.id)) { openThread(pending.id); return; }
    const action = pressNewThread(pending ? { workspaceId: pending.workspaceId, text: draftFor(pending.id).text, files: draftFor(pending.id).files.length } : null, workspace.id);
    if (action === "blocked" && pending) { setNotice("Send or clear the draft you already started."); openThread(pending.id); return; }
    const id = action === "move" && pending ? pending.id : (pending?.workspaceId === workspace.id ? pending.id : `draft-${Date.now().toString(36)}`);
    const same = pending?.id === id ? pending : null;
    setPending({ id, workspaceId: workspace.id, agents: same?.agents, tree: same?.workspaceId === workspace.id ? same.tree : undefined });
    if (!drafts[id]) setDraft(id, emptyDraft());
    setOpenHost(null);
    setOpenId(id);
    setTab("threads");
    setMenu(null);
    setNotice("");
    return id;
  }

  // The box is ready to type in, with the cursor after your words. The tap that picked the place opens the keyboard.
  const typeAfterShare = () => {
    const box = document.querySelector<HTMLTextAreaElement>(".ph-composer textarea, .apex-agent-all-input");
    box?.focus({ preventScroll: true });
    box?.setSelectionRange(box.value.length, box.value.length);
    if (box) box.scrollTop = box.scrollHeight;
  };
  const intoBox = (box: string, note: SharedNote, saved = "") => setDrafts((all) => {
    const now = all[box] ?? emptyDraft();
    // Words typed since a restart win over the ones saved before it.
    return { ...all, [box]: { ...now, text: joinNote(now.text.trim() ? now.text : saved, note.text), files: mergeSharedFiles(now.files, note.files) } };
  });
  const alfredText = (key: string) => assistantComposerDraftFor(key)?.fields.get("text") as string | undefined ?? alfredTextDraftFor(key).text;
  const applySharedToAlfred = (lane: NonNullable<typeof personal>, note: SharedNote, open: boolean) => {
    const key = lane.draftKey;
    if (!key) return;
    const items = assistantComposerDraftFor(key)?.fields.get("attachments") as { id: string }[] | undefined ?? [];
    const existingIds = new Set(items.map((item) => item.id));
    const freshFiles = note.files.filter((file) => !existingIds.has(file.id));
    const apply = () => {
      const nextText = joinNote(alfredText(key), note.text);
      // Saved before the share is marked as placed, so its words are never in neither.
      alfredTextDraftFor(key).change(nextText);
      alfredTextDraftFor(key).flush();
      // Files first: the box must not look empty in between. They stay on the phone until Send.
      if (freshFiles.length) {
        setAssistantComposerField(key, "attachments", [...items, ...freshFiles.map((file) => {
          const kept = new File([file.bytes as BlobPart], file.name, { type: file.type });
          return { id: file.id, name: file.name, file: kept, save: lane.saveAttachment, preview: isImage(file.name) ? URL.createObjectURL(kept) : undefined, busy: false, held: true };
        })]);
      }
      prefillAssistantComposer(key, nextText);
      if (open) {
        setPendingShares((list) => list.filter((item) => item !== note));
        setOpenId(null);
        openAlfred();
      }
    };
    if (open) flushSync(apply); else apply();
    if (open) typeAfterShare();
  };
  /** Puts a share that waited for its assistant back into that assistant's box. */
  const restoreToAlfred = (lane: NonNullable<typeof personal>, note: SharedNote, to: ShareDestination) => {
    const left = shareDrafts.restore(note, to, alfredText(to.key));
    if (left) applySharedToAlfred(lane, left.note, false); else discardShare(note);
  };
  function shareToThread(pane: AssistantVisiblePane) {
    if (!shared) return;
    const note = shared;
    const hostId = sessionHost(pane);
    const box = threadKey(pane, hostId);
    shareDrafts.place(note, { kind: "thread", key: box, hostId, paneId: pane.id });
    flushSync(() => {
      intoBox(box, note);
      setPendingShares((list) => list.filter((item) => item !== note));
      openThread(pane.id, hostId);
    });
    typeAfterShare();
  }
  function shareToNew(workspace: Workspace) {
    if (!shared) return;
    const note = shared;
    flushSync(() => {
      const id = startIn(workspace);
      if (id) {
        shareDrafts.place(note, { kind: "new", key: id, hostId: workspaceHost(workspace), workspaceId: workspace.id }, { workspaceId: workspace.id });
        intoBox(id, note);
        setShareProjectQuery(null);
        setPendingShares((list) => list.filter((item) => item !== note));
      }
    });
    typeAfterShare();
  }
  function shareToAlfred() {
    const lane = personal;
    if (!shared || !lane?.draftKey) return;
    const note = shared;
    shareDrafts.place(note, { kind: "alfred", key: lane.draftKey, ...(lane.routeHostId ? { hostId: lane.routeHostId } : {}) });
    applySharedToAlfred(lane, note, true);
    if (tooLongForAssistant(alfredText(lane.draftKey))) setNotice(`That's too long to send to ${alfredName}. Shorten it first.`);
  }

  /** Puts a share back where it was before the app closed. False when that place is gone. */
  const putShareBack = (note: SharedNote, to: ShareDestination): boolean => {
    if (to.hostId && !machines.some((machine) => machine.id === to.hostId)) return false;
    if (to.kind === "alfred") {
      if (personal?.draftKey === to.key && !personal.offline) restoreToAlfred(personal, note, to);
      else waitingAlfredShares.current.set(note.batchId!, { note, to });
      return true;
    }
    if (to.kind === "thread" && !panes.some((pane) => pane.id === to.paneId && sessionHost(pane) === to.hostId)) return false;
    if (to.kind === "new") {
      const start = shareDrafts.startOf(to.key) ?? (to.workspaceId ? { workspaceId: to.workspaceId } : undefined);
      const current = pendingRef.current;
      if (!start || !workspaces.some((item) => item.id === start.workspaceId) || (current && current.id !== to.key)) return false;
      if (!current) { pendingRef.current = { id: to.key, ...start }; setPending(pendingRef.current); }
    }
    const left = shareDrafts.restore(note, to, draftsRef.current[to.key]?.text ?? "");
    if (left) intoBox(to.key, left.note, left.saved); else discardShare(note);
    return true;
  };
  // Drain the iOS App Group share inbox on startup, foreground, unlock, and incoming share URLs.
  // Placed shares go back into their message boxes, so an app restart never loses an unsent share.
  syncShareInboxRef.current = async () => {
    const batches = await listShareBatches();
    void shareDrafts.clearDone();
    const freshPending: SharedNote[] = [];
    let tryAgain = false;
    const known = (id: string) => personalCollection.hasQueuedShare(id) || shareDrafts.isDone(id) || shownShareIds.current.has(id) || shareUndoRef.current?.batchId === id;
    for (const batch of batches) {
      if (known(batch.id) || loadingShareIds.current.has(batch.id)) continue;
      loadingShareIds.current.add(batch.id);
      const loaded = await loadSharedBatch(batch).finally(() => { loadingShareIds.current.delete(batch.id); });
      if (loaded === "empty") { void shareDrafts.finish([batch.id]); continue; }
      if (loaded === "later") {
        const tries = (shareReadTries.current.get(batch.id) ?? 0) + 1;
        shareReadTries.current.set(batch.id, tries);
        if (tries < 3) tryAgain = true;
        else if (tries === 3) setNotice("Something you shared couldn’t be opened yet. It’s still saved, and Deck will try again.");
        continue;
      }
      if (known(batch.id)) continue;
      shownShareIds.current.add(batch.id);
      const to = shareDrafts.destination(batch.id, batch.assigned);
      if (to && putShareBack(loaded, to)) continue;
      if (to) void shareDrafts.takeOut((_, id) => id === batch.id);
      freshPending.push(shareDrafts.remaining(loaded));
    }
    if (freshPending.length) {
      setPendingShares((list) => {
        const seen = new Set(list.map((item) => item.batchId).filter(Boolean));
        const added = freshPending.filter((item) => !item.batchId || !seen.has(item.batchId));
        return added.length ? [...list, ...added] : list;
      });
    }
    if (tryAgain) setTimeout(() => { void syncShareInboxRef.current(); }, 1500);
  };
  /** A thread, project or machine was removed: ask again where its unsent shares should go. */
  const reofferShares = (gone: (to: ShareDestination, id: string) => boolean) => {
    void shareDrafts.takeOut(gone).then((ids) => {
      if (!ids.length) return;
      for (const id of ids) { shownShareIds.current.delete(id); waitingAlfredShares.current.delete(id); }
      void syncShareInboxRef.current();
    });
  };
  useEffect(() => {
    if (!Capacitor.isNativePlatform()) return;
    let stop: (() => void) | null = null;
    let live = true;
    void syncShareInboxRef.current();
    void watchShareInbox(() => { void syncShareInboxRef.current(); }).then((unwatch) => {
      if (live) stop = unwatch; else unwatch();
    });
    return () => { live = false; stop?.(); };
  }, []);
  useEffect(() => {
    if (!personal?.draftKey || personal.offline || !waitingAlfredShares.current.size) return;
    for (const [id, { note, to }] of [...waitingAlfredShares.current]) {
      if (to.key !== personal.draftKey) continue;
      waitingAlfredShares.current.delete(id);
      restoreToAlfred(personal, note, to);
    }
  }, [personal]);
  useEffect(() => {
    const key = personal?.draftKey;
    const draft = key ? assistantComposerDraftFor(key) : null;
    if (!key || !draft) return;
    const changed = () => {
      if (draft.fields.get("sending") === true) {
        if (!heldAlfredShares.current.has(key)) heldAlfredShares.current.set(key, shareDrafts.hold(key));
        return;
      }
      shareDrafts.release(heldAlfredShares.current.get(key) ?? []);
      heldAlfredShares.current.delete(key);
      const attachments = draft.fields.get("attachments") as { id: string }[] | undefined ?? [];
      shareDrafts.boxChanged(key, alfredText(key), attachments.map((item) => item.id), false);
    };
    const fields = ["text", "attachments", "sending"] as const;
    for (const field of fields) {
      const set = draft.listeners.get(field) ?? new Set();
      draft.listeners.set(field, set);
      set.add(changed);
    }
    changed();
    return () => {
      for (const field of fields) draft.listeners.get(field)?.delete(changed);
    };
  }, [personal?.draftKey]);
  // What is left of a share follows its box: files taken out stay out, and an emptied box lets go of it.
  const checkShareBoxes = () => {
    for (const key of shareDrafts.threadBoxes()) {
      const box = draftsRef.current[key];
      shareDrafts.boxChanged(key, box?.text ?? "", box?.files.map((file) => file.id) ?? []);
    }
  };
  useEffect(checkShareBoxes, [drafts]);
  useEffect(() => {
    if (pending) shareDrafts.setStart(pending.id, { workspaceId: pending.workspaceId, agents: pending.agents, tree: pending.tree });
  }, [pending]);

  // Saved steps per finished reply: the index says which replies have them; a reply's own steps load when its line is opened.
  // Retry and Revert cut a thread back, so they forget the steps from there and look again.
  const [savedSteps, setSavedSteps] = useState<SavedStepsFor | null>(null);
  const loadedSteps = useRef(new Map<number, import("../types").ReplySteps>());
  const refreshSteps = useRef<() => void>(() => {});
  // The open thread as machine plus id: a steps load that comes back for another thread, even one with the same id, is dropped.
  const openPaneRef = useRef<string | null>(null);
  openPaneRef.current = openPane ? queueKey(openHostId, openPane.id) : null;
  useEffect(() => {
    if (!openPane || !openWorkspace) { if (!viewingPending) setRoom(null); return; }
    const host = phoneHost(openHostId);
    // The room on screen is this one only if it came from this machine too.
    const sameShown = roomRef.current?.id === openPane.id && roomRef.current.hostId === openHostId;
    const traceName = `"${openPane.title || "Untitled"}"`;
    // Anything else on screen goes at once, so its form and buttons can't act while this one loads.
    // In its place goes this thread's copy from the last visit, if the phone kept one: it shows at once,
    // without approvals, questions or working bots, and the machine's answer replaces it.
    const copyKey = queueKey(openHostId, openPane.id);
    const copy = sameShown ? undefined : threadCopies.current.get(copyKey);
    if (copy) {
      setRoom({ ...copy.value, approvals: [], asks: NO_ASKS, working: {}, stale: true });
      phoneTrace().add(`${traceName}: showing the copy from ${copyAge(Date.now() - copy.at)}`);
    } else if (roomRef.current && !sameShown) setRoom(null);
    const key = threadKey(openPane, openHostId);
    // Offline keeps what is already on screen under the banner; it reloads when the machine is back.
    // Bots that were mid-reply are cut off: their turn shows as interrupted, not still going.
    if (!host || toLink(host.connection.get().status) !== "online") {
      setThreadLoad(null);
      phoneTrace().add(`${traceName}: not loaded, machine ${host ? host.connection.get().status.kind : "missing"}; ${sameShown || copy ? "keeping what is on screen" : "showing nothing yet"}`);
      // A chat opened while its machine is off shows the copy this phone keeps, bots and all.
      const kept = isChatSpace(openPane.workspaceId) && !sameShown && !copy ? delivery.snapshot().chats[chatIdFor(openHostId, openPane.id)] : undefined;
      if (kept && kept.machine.id === openHostId && kept.room === openPane.id) {
        const snap = kept.snapshot;
        setRoom({ id: openPane.id, hostId: openHostId, messages: snap.transcript, approvals: [], participants: snap.participants.map(toPerson), formerParticipants: snap.formerParticipants, asks: NO_ASKS, plan: false, policy: snap.options.policy,
          working: {}, configs: snap.participants, fill: {}, plans: {}, credits: {}, used: snap.usage ?? {}, pins: snap.pins ?? [], compaction: snap.compaction ? { by: null, ...snap.compaction } : null, startedFrom: snap.subThreadSeed ?? null, stale: true });
        return;
      }
      const shown = roomRef.current;
      if (sameShown && shown && Object.keys(shown.working).length > 0) {
        const after = shown.messages[shown.messages.length - 1]?.seq ?? 0;
        setCuts((all) => ({ ...all, [key]: cutOff(all[key] ?? {}, shown.working, after) }));
      }
      setRoom((current) => current?.id !== openPane.id || current.hostId !== openHostId ? null : Object.keys(current.working).length === 0 ? current : { ...current, working: {} });
      return;
    }
    let live = true;
    let stop = () => {};
    // A load that fails is tried again after a wait, until it arrives or the thread closes. A slow one is
    // waited for: a dead link shows up as a dropped connection or on coming back to the app, not here.
    let tries = 0;
    let retryTimer: ReturnType<typeof setTimeout> | null = null;
    setThreadLoad({ key: copyKey, failed: null });
    const paneId = openPane.id;
    // A chat lives on its machine: it is read, never created here, and the phone keeps a copy for its outbox.
    const chatHost = isChatSpace(openPane.workspaceId) ? openHostId : null;
    // A fresh cache per thread, so a load still on its way for the last one lands in a map nobody reads.
    const stepsCache = new Map<number, import("../types").ReplySteps>();
    loadedSteps.current = stepsCache;
    const stepsHost = openHostId;
    const stepsLoader = createStepsIndexLoader(
      () => {
        const began = Date.now();
        return host.backend.roomSteps(paneId, null).then(
          (index) => { phoneTrace().add(`${traceName}: step list in ${Date.now() - began} ms`); return index; },
          (error) => { phoneTrace().add(`${traceName}: step list failed after ${Date.now() - began} ms: ${words(error)}`); throw error; },
        );
      },
      (index) => {
        if (!live) return;
        for (const seq of [...stepsCache.keys()]) if (!index?.replies[String(seq)]) stepsCache.delete(seq);
        setSavedSteps({ id: paneId, hostId: stepsHost, index });
      },
    );
    refreshSteps.current = () => { void stepsLoader.refresh(); };
    let loadQueue: ParticipantQueues | undefined;
    let unchanged: ReturnType<ParticipantQueues["activityGuard"]> | undefined;
    let holdsChanged = false;
    let applyBackground: ((state: RoomState) => void) | undefined;
    let approvalRead: ReturnType<ReturnType<typeof approvalTracker.watch>["beginRoomRead"]> | undefined;
    const applyState = (state: RoomState) => {
      if (!live) return;
      tries = 0;
      setThreadLoad(null);
      if (chatHost) {
        const row = findRoom(catalogRef.current, chatHost, paneId);
        try {
          delivery.cacheChat({ id: chatIdFor(chatHost, paneId), title: row?.title ?? "Chat", machine: { id: chatHost, name: host.machine.name }, room: paneId, profiles: row?.profiles ?? {}, snapshot: { ...state.snapshot, kind: "chat" } });
        } catch (error) { setNotice(words(error)); }
      }
      void stepsLoader.refresh();
      const at = queueKey(openHostId, openPane.id);
      approvalRead?.apply(state);
      setBusy((all) => ({ ...all, [at]: state.active }));
      applyBackground?.(state);
      const queue = queues.current.get(at);
      // A buffered pause change invalidates both the transfer decision and
      // the idle that could release a post. Replay will request fresh holds.
      const staleHolds = holdsChanged;
      if (queue && queue === loadQueue && !staleHolds) {
        queueSync(queue, state.active, unchanged, state.snapshot);
      } else if (!loadQueue && queue && needsFirstQueueRead(queue)) {
        // A first send can be waiting on cached activity. Finish applying this
        // snapshot before starting one that can safely reconcile the new queue.
        queueMicrotask(() => {
          if (live && queues.current.get(at) === queue && needsFirstQueueRead(queue)) void recovery.refresh();
        });
      }
      setCuts((all) => all[key] ? { ...all, [key]: resumeCut(all[key], state.active, state.snapshot.transcript, state.streams, state.progress) } : all);
      const working = workingFrom(state.active, Date.now(), state.progress, state.streams, state.activity);
      rejoinHeldAccess(accessHeld, `${openHostId}:${openPane.id}:`, state.snapshot, working);
      keepAccessHeld();
      // Recovery replays any newer roster events after this snapshot. Events
      // from a previous load must not override a later saved rename.
      const configs = state.snapshot.participants;
      setRoom((current) => ({
        id: openPane.id,
        hostId: openHostId,
        cardSession: state.live ? cardSession : undefined,
        assistantTaskId: state.assistantTaskId,
        holds: staleHolds ? undefined : state.snapshot.participantHolds,
        interrupted: staleHolds ? undefined : interruptedWorkReplies(state.snapshot),
        messages: state.snapshot.transcript,
        approvals: state.approvals,
        participants: configs.map(toPerson),
        formerParticipants: state.snapshot.formerParticipants,
        runId: state.runId,
        asks: restoreQuestions({}, openPane.id, state, Date.now())[openPane.id] ?? NO_ASKS,
        plan: Boolean(state.plan ?? state.snapshot.plan),
        policy: state.snapshot.options.policy,
        working,
        progress: restoreProgress(state.progress, state.active),
        configs,
        fill: {},
        // A reload doesn't carry the plans, so the last ones stay until the machine reports again.
        ...(current?.id === openPane.id && current.hostId === openHostId ? { plans: current.plans, credits: current.credits } : { plans: {}, credits: {} }),
        used: state.snapshot.usage ?? {},
        pins: state.snapshot.pins ?? [],
        compaction: state.snapshot.compaction ? { by: null, ...state.snapshot.compaction } : null,
        startedFrom: state.snapshot.subThreadSeed ?? null,
        cwd: state.cwd ?? null,
      }));
      // Connection log: how long the phone takes to draw the thread once it has it.
      const handed = Date.now();
      requestAnimationFrame(() => requestAnimationFrame(() => phoneTrace().add(`${traceName}: drawn ${Date.now() - handed} ms after loading`)));
    };
    const holdRefresh = createRoomTotalsRefresh({
      latestOnly: true,
      load: () => host.backend.call<RoomState>("room_state", { id: paneId }),
      apply: ({ snapshot, active }) => {
        if (recovery.pending()) return;
        const holds = snapshot.participantHolds;
        const queue = queues.current.get(copyKey);
        if (holdsChanged && queue && queue === loadQueue) queueSync(queue, active, unchanged, snapshot);
        else queue?.syncHostHolds(holds?.participants ?? {});
        holdsChanged = false;
        setRoom(current => current?.id === paneId && current.hostId === openHostId
          ? { ...current, holds, interrupted: interruptedWorkReplies(snapshot) } : current);
      },
      fail: error => setNotice(words(error)),
    });
    const applyEvent = (event: RoomEvent) => {
      if (!live) return;
      const id = openPane.id;
      if (event.type === "state_changed" && !chatHost && host.supports("participant_holds_v1")) { void holdRefresh.refresh(); return; }
      // The host saves a reply's steps just after it announces the reply, so look again when the bot or the thread goes idle.
      if (event.type === "participant_idle" || event.type === "idle") void stepsLoader.refresh();
      if (event.type === "participants_changed" || event.type === "participant_changed") {
        setRoom(current => current && current.id === id && current.hostId === openHostId
          ? withRoster(current, event.type === "participants_changed" ? event.participants
            : current.configs.map(config => config.id === event.participant.id ? event.participant : config))
          : current);
      }
      if (event.type === "message_added") {
        // A different message under a number already taken is a host bug,
        // never a replay: it is still dropped, but said in the console. The
        // holder counts messages not drawn yet, so two in one tick compare.
        const shown = roomRef.current;
        const kept = shown && shown.id === id && shown.hostId === openHostId ? messageHolders.holder(shown, event.message) : undefined;
        if (kept && messageCollision(kept, event.message)) logMessageCollision(`phone chat ${id}`)(event.message.seq, kept, event.message);
        setRoom((current) => current && current.id === id && !current.messages.some((message) => message.seq === event.message.seq) ? { ...current, messages: [...current.messages, event.message] } : current);
      }
      if (event.type === "approval_requested") setRoom((current) => current && current.id === id ? { ...current, approvals: [...current.approvals.filter((card) => card.request !== event.request), { id: event.id, request: event.request, action: event.action }] } : current);
      if (event.type === "approval_resolved") setRoom((current) => current && current.id === id ? { ...current, approvals: current.approvals.filter((card) => card.request !== event.request) } : current);
      if (event.type === "compacted") setRoom((current) => current && current.id === id ? { ...current, compaction: { by: event.id, summary: event.summary, upto: event.upto } } : current);
      if (event.type === "plan_changed") setRoom((current) => current && current.id === id ? { ...current, plan: event.on } : current);
      if (event.type === "context_usage") setRoom((current) => current && current.id === id ? { ...current, fill: { ...current.fill, [event.id]: { used: event.used_tokens, window: event.window_tokens, estimated: event.estimated } } } : current);
      if (event.type === "usage") setRoom((current) => {
        if (!current || current.id !== id) return current;
        return { ...current, used: { ...current.used, [event.id]: addTokenUsage(current.used[event.id], event) } };
      });
      if (event.type === "plan_usage") setRoom((current) => current && current.id === id ? {
        ...current,
        plans: { ...current.plans, [planKey(event.provider, event.model)]: mergePlan(current.plans[planKey(event.provider, event.model)], event.windows, event.partial) },
        credits: event.reset_credits ? { ...current.credits, [event.provider]: event.reset_credits } : current.credits,
      } : current);
      if (event.type === "journal_warning") setNotice(event.error);
      if (event.type === "failed") setNotice(`${roomAgentLabel(roomRef.current, event.id)} couldn't reply: ${event.error}`);
      if (followHeldAccess(accessHeld, `${openHostId}:${id}:`, event)) keepAccessHeld();
      setCuts((all) => { const now = all[key]; const next = now && applyCutEvent(now, event); return !now || next === now ? all : { ...all, [key]: next }; });
      setRoom((current) => {
        if (!current || current.id !== id) return current;
        const asks = applyQuestionEvent({ [id]: current.asks }, id, event, Date.now())[id] ?? NO_ASKS;
        const working = applyTurnEvent(current.working, event, Date.now());
        const progress = applyProgressEvent(current.progress ?? {}, event);
        return asks === current.asks && working === current.working && progress === current.progress ? current : { ...current, asks, working, progress };
      });
    };
    const recovery = createRoomRecovery<RoomState, RoomEvent>({
      load: async () => {
        // Connection log: how long the thread took and how big it was. One still on its way after 10 s says
        // "Still loading…" and keeps waiting for the same answer. Asking the machine whether it is there, or
        // asking for the thread again, would only queue behind the thread it is still sending.
        loadQueue = queues.current.get(copyKey);
        unchanged = loadQueue?.activityGuard();
        holdsChanged = false;
        const trace = phoneTrace();
        const began = Date.now();
        trace.add(`${traceName}: loading`);
        try {
          applyBackground = bgWatchers.current.get(host)?.beginRoomRead(paneId);
          approvalRead = approvalWatchers.current.get(host)?.beginRoomRead(paneId);
          const state = await whenSlow(chatHost || openPane.assistantTaskId
            ? (async () => ({ ...await (host.backend.roomState ? host.backend.roomState(paneId) : host.backend.call<RoomState>("room_state", { id: paneId })), live: true }))()
            : loadRoomState(host.backend, openPane.id, [], NEW_THREAD, openPath), SLOW_LOAD_MS, () => {
            if (!live) return;
            trace.add(`${traceName}: still loading after ${SLOW_LOAD_MS / 1000} s; waiting for it`);
            setThreadLoad({ key: copyKey, failed: null, slow: true });
          });
          trace.add(`${traceName}: loaded ${state.snapshot.transcript.length} messages (~${roughKb(state.snapshot.transcript)} KB of text) in ${Date.now() - began} ms${live ? "" : ", but this thread was already closed"}`);
          return state;
        } catch (error) {
          trace.add(`${traceName}: load failed after ${Date.now() - began} ms: ${words(error)}${live ? "" : ", but this thread was already closed"}`);
          throw error;
        }
      },
      apply: applyState,
      event: event => {
        // applyState also replaced the list row. Replay newer activity there
        // without repeating queue events heard by the machine listener.
        setBusy(all => {
          const before = all[copyKey] ?? [];
          const after = busyAfter(before, event);
          return before === after ? all : { ...all, [copyKey]: after };
        });
        applyEvent(event);
      },
      represented: representedRoomEvent,
      fail: (error) => {
        if (!live) return;
        approvalRead?.cancel();
        // A lost connection is put right by reconnecting, which loads the thread again: keep saying Loading.
        const lost = error instanceof Error && error.message === LOST;
        setThreadLoad({ key: copyKey, failed: lost ? null : words(error) });
        tries += 1;
        if (tries > 6) { phoneTrace().add(`${traceName}: stopped trying; Try again loads it`); return; }
        const wait = loadRetryDelay(tries);
        phoneTrace().add(`${traceName}: trying again in ${wait / 1000} s`);
        retryTimer = setTimeout(() => { retryTimer = null; if (live) void recovery.refresh(); }, wait);
      },
    });
    retryThreadLoad.current = () => {
      if (!live) return;
      if (retryTimer) clearTimeout(retryTimer);
      retryTimer = null;
      tries = 0;
      setThreadLoad({ key: copyKey, failed: null });
      void recovery.refresh();
    };
    // Install the listener first. Events received before or during the snapshot are
    // buffered and replayed only when the snapshot does not already represent them.
    host.backend.onRoomEvent((id, event) => {
      if (!live || id !== openPane.id) return;
      if (!recovery.capture(event)) applyEvent(event);
      else if (event.type === "state_changed" && !chatHost && host.supports("participant_holds_v1")) holdsChanged = true;
    }).then((unlisten) => {
      if (!live) { unlisten(); return; }
      stop = unlisten;
      void recovery.refresh();
    }).catch((error) => { if (live) setNotice(words(error)); });
    return () => { live = false; approvalRead?.cancel(); if (retryTimer) clearTimeout(retryTimer); holdRefresh.dispose(); recovery.dispose(); stop(); refreshSteps.current = () => {}; retryThreadLoad.current = () => {}; };
    // Reloading follows the open thread and that machine's connection, not every keystroke.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openPane?.id, openPane?.assistantTaskId, openWorkspace?.id, openLink?.status, openHostId, openPath, cardSession]);

  // The thread itself doesn't carry its agents' plans, so ask for them: once it has loaded, on coming
  // back to the app, and every so often while it is on screen. The answers arrive as plan_usage events.
  const plansFor = room && !room.stale && openPane?.id === room.id && room.hostId === openHostId ? room.id : null;
  const plansBusy = Object.keys(room?.working ?? {}).length > 0;
  useEffect(() => {
    if (!plansFor || openLink?.status !== "online") return;
    const refresh = () => { if (!document.hidden) void phoneHost(openHostId)?.backend.roomRefreshPlans(plansFor).catch(() => {}); };
    refresh();
    const timer = setInterval(refresh, planRefreshEvery(plansBusy));
    document.addEventListener("visibilitychange", refresh);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", refresh); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [plansFor, plansBusy, openHostId, openLink?.status]);

  // Who the message as typed goes to: its @names, or the bots named last when it has none.
  // Asked again as the draft changes and after each message, since a send can change it.
  const [answerers, setAnswerers] = useState<{ paneId: string; hostId: string; typed: string; ids: string[]; error?: string } | null>(null);
  const quotedNow = openKey ? quotes[openKey] ?? [] : [];
  const typed = openKey ? (quotedNow.length ? outgoingText(draftFor(openKey).text, quotedNow, room?.participants ?? []) : draftFor(openKey).text) : "";
  useEffect(() => {
    if (!room || !openWorkspace) return;
    const host = phoneHost(openHostId);
    if (!host || toLink(host.connection.get().status) !== "online") return;
    // An untagged message behind a queued tag goes where that tag goes, before the thread has heard it.
    const sticky = queuedSticky(typed, room.participants, room.policy, queued[queueKey(room.hostId, room.id)]?.items ?? []);
    if (sticky) { setAnswerers({ paneId: room.id, hostId: room.hostId, typed, ids: sticky }); return; }
    let live = true;
    // A short wait so typing doesn't ask the machine on every key; a slower answer for older text is ignored.
    const ask = window.setTimeout(() => {
      host.backend.roomTargets(room.id, typed).then((ids) => { if (live) setAnswerers({ paneId: room.id, hostId: room.hostId, typed, ids }); }).catch(() => {
        if (live) setAnswerers({ paneId: room.id, hostId: room.hostId, typed, ids: [], error: "Couldn’t check who will receive this image. Edit the draft to retry." });
      });
    }, typed ? 150 : 0);
    return () => { live = false; window.clearTimeout(ask); };
    // The roster key re-asks when an agent joins or leaves, even mid-turn.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [room?.id, room?.hostId, room?.messages.length, room?.participants.map((p) => p.id).join(","), openLink?.status, openHostId, typed, queued[room ? queueKey(room.hostId, room.id) : ""]?.items]);

  // A bot's details belong to the thread they were opened in.
  useEffect(() => { setBotPanel(null); setSteerAsk(null); setGoingBack(null); }, [openId, openHostId]);
  // Steer now stops asking once its message has gone, been steered, or been taken back.
  const queuedIds = (openId ? queued[queueKey(openHostId, openId)]?.items ?? [] : []).map((item) => item.id).join(",");
  useEffect(() => { setSteerAsk((asking) => asking !== null && queuedIds.split(",").includes(String(asking)) ? asking : null); }, [queuedIds]);

  // Follow the newest message and a reply as it streams in, unless the person scrolled up to read.
  // Whether they had is remembered per thread: an open thread you swiped away from while reading an
  // older reply comes back to that reply, where one you left at the end comes back to the end.
  const stuckRef = useRef(true);
  const stuckByKey = useRef(new Map<string, boolean>());
  // Where you were reading each thread lives here with stuckByKey, not in the thread screen: Back to
  // Threads closes that screen, and a thread you left mid-reply must not come back at its top.
  const readingPlaces = useRef(new Map<string, ReadingPlace>());
  const stick = (near: boolean) => { stuckRef.current = near; if (openKey) stuckByKey.current.set(openKey, near); };
  const shownRef = useRef<string | null>(null);
  const streamed = room ? Object.values(room.working).reduce((sum, turn) => sum + turn.text.length + turn.steps.length + turn.work.steps.length + turn.work.todo.length + 1, 0) : 0;
  const shownKey = openKey ?? openId;
  useEffect(() => {
    if (shownRef.current !== shownKey) stuckRef.current = stuckByKey.current.get(shownKey ?? "") ?? true;
    shownRef.current = shownKey;
    if (stuckRef.current) endRef.current?.scrollIntoView({ block: "end" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [room?.messages.length, room?.approvals.length, shownKey, streamed]);

  async function send() {
    const id = openId;
    if (openChat) { sendChat(openChat); return; }
    if (!id || !openWorkspace || !openLink) return;
    const box = openKey ?? id;
    if (isSending(box)) return;
    if (readingRef.current.some(key => readingBox(key) === box)) { setNotice("Wait for the file to finish attaching."); return; }
    // This thread's box, quotes and TL;DR, under its machine and id: a pending draft has neither yet.
    const draft = draftFor(box);
    if (imageNotice?.blocked) { setNotice(imageNotice.text); return; }
    const gate = threadSend(links, openLink.id, draft.text, draft.files.length);
    if (!gate.enabled) { if (gate.reason) setNotice(gate.reason); return; }
    const host = phoneHost(openLink.id);
    if (!host) return;
    // Files upload before the message goes. Whether it may reopen this job is settled now, so that
    // stopping the job meanwhile still holds.
    const reopenAfter = openPane?.assistantTaskId ? queueFor(openPane.id, host.machine.id).written() ?? null : undefined;
    const lock = beginSend(box);
    if (!lock) return;
    const visible = () => activeBox.current === box || activeBox.current === movedRef.current[box];
    const notify = (message: string) => { if (visible()) setNotice(message); };
    stick(true);
    // The shares in the box now go with this message. One that lands while it is sending waits for the next.
    const sentShares = shareDrafts.hold(box);
    let sharesQueued = false;
    try {
      const serverCatalog = host.machine.kind === "server" && host.supports("chat_rooms");
      const connection = host.connection.get().status;
      const daemonId = connection.kind === "connected" ? connection.hostId : undefined;
      let pane = openPane;
      const loaded = room && pane && room.id === pane.id && room.hostId === host.machine.id ? room : null;
      let participants = loaded ? loaded.participants : [];
      let transcriptLength = loaded ? loaded.messages.length : 0;
      if (viewingPending && pending) {
        const admission = canStartOn(openWorkspace);
        if (!admission.ok) { setNotice(admission.reason); return; }
        if (!pendingAgents.length) { setNotice("Choose an agent before sending this thread's first message."); setMenu({ kind: "draft-bots" }); return; }
        const previous = pendingRoomIds.current[pending.id];
        const fresh = (): Pane => ({ id: `pane-${crypto.randomUUID()}`, workspaceId: pending.workspaceId, kind: "chat" as const, title: "New thread" });
        let made: Pane = previous?.workspaceId === pending.workspaceId ? previous : fresh();
        pendingRoomIds.current[pending.id] = made;
        // Open the room before saving or showing it, so a second open keeps the chosen agents.
        const useHostProfiles = profileHostId && host.supports("work_profile_ids_v1");
        if (profileHostId && !useHostProfiles && pendingAgents.some(agent => agent.backend.kind === "open_ai_compatible")) {
          throw new Error("Update the VPS helper to start a Work thread with a saved API agent. Your draft is still here.");
        }
        const newThread = await machineNewThread(host.backend);
        const open = async (id: string) => useHostProfiles
          ? await host.backend.call<RoomSnapshot>("room_create", {
              id, participants: { profiles: pendingAgents.map(agent => agent.id) }, options: newThread, cwd: openWorkspace.path,
            })
          : (await loadRoomState(host.backend, id, pendingAgents, newThread, openWorkspace.path)).snapshot;
        let snapshot: RoomSnapshot;
        try { snapshot = await open(made.id); }
        catch (error) {
          // An earlier Send's empty thread was removed, but the answer never got here: start again under a new id.
          if (made !== previous || !roomDeletedForGood(error)) throw error;
          pendingRoomIds.current[pending.id] = made = fresh();
          snapshot = await open(made.id);
        }
        // Opened in its project, then mounted, as the Worktrees pane does: opened straight in the worktree, its
        // machine would list that folder as another project.
        if (pending.tree || made.mount) {
          const tree = pending.tree;
          // Kept before asking. If the answer is lost, the next Send still puts the thread where it is wanted.
          pendingRoomIds.current[pending.id] = made = { ...made, mount: tree ?? made.mount };
          try {
            const cwd = await mountWorktree(host.backend, made.id, tree ?? openWorkspace.path, newThread);
            pendingRoomIds.current[pending.id] = made = { ...made, mount: tree ? cwd : undefined };
          } catch (error) {
            // Nothing was said in it, so the empty thread doesn't stay in the list.
            await host.backend.roomDelete(made.id).then(() => { delete pendingRoomIds.current[pending.id]; }, () => {});
            void worktreeState.load();
            throw new Error(`Couldn’t start in ${tree ? folderName(tree) : openWorkspace.name}: ${words(error).replace(/\.?$/, ".")} Your draft is still here.`);
          }
        }
        // The room can become visible during the catalog refresh, before the draft moves.
        const madeBox = threadKey(made, host.machine.id);
        if (!lock.reserve(madeBox)) return;
        await setPlanBeforeContinuation(
          made.id,
          pendingDraftPlans[pending.id] ?? false,
          (roomId, enabled) => host.backend.roomSetPlan(roomId, enabled),
          async () => {
            if (serverCatalog) {
              await host.backend.call("chat_update_meta", { id: made.id, title: threadTitleFromMessage(draft.text) });
              const rows = await refreshChats(host.machine.id);
              if (!rows?.some(row => row.id === made.id && row.kind === "work")) {
                throw new Error(`Couldn’t confirm the thread on ${host.machine.name}. Your draft is still here.`);
              }
            } else {
              await saveSession(current => current.panes.some(item => item.id === made.id) ? current : { ...current, panes: [...current.panes, made] });
            }
          },
        );
        pane = made;
        participants = snapshot.participants.map(toPerson);
        transcriptLength = snapshot.transcript.length;
        // The new thread's box names its machine, as every Work thread's does. Files picked while this
        // was still a draft go there, which is where the box now reads them from.
        movedRef.current[pending.id] = madeBox;
        shareDrafts.move(pending.id, { kind: "thread", key: madeBox, hostId: host.machine.id, paneId: made.id });
        setDrafts((all) => { const next = { ...all, [madeBox]: all[pending.id] ?? draft }; delete next[pending.id]; return next; });
        if (tldrOf(pending.id)) { setTldr(madeBox, true); setTldr(pending.id, false); }
        setPending(current => current?.id === pending.id ? null : current);
        delete pendingRoomIds.current[pending.id];
        setPendingDraftPlans((all) => { const next = { ...all }; delete next[pending.id]; return next; });
        if (activeBox.current === pending.id) {
          setOpenHost(null);
          setOpenId(made.id);
        }
      } else if (pane && !loaded) {
        const state = await loadRoomState(host.backend, pane.id, [], NEW_THREAD, openPath);
        participants = state.snapshot.participants.map(toPerson);
        transcriptLength = state.snapshot.transcript.length;
      }
      if (!pane) return;
      const sentPane = pane;
      // The box key for the thread that actually gets this, which is a new thread when the draft started one.
      const sentBox = threadKey(sentPane, host.machine.id);
      if (participants.length === 0) { notify("This thread has no agents yet, so nothing would answer. Add one from Agents in the thread’s ⋯ menu."); return; }
      const parsed=parseComposer(draft.text.trim());
      if ('command' in parsed) {
        const command=parsed.command;
        if(command.name==='goal'||command.name==='loop') {
          const workers=await host.backend.roomTargets(sentPane.id,'arg' in command?command.arg:'');
          const result=await runnerCommand(host.backend,sentPane.id,command.name,command.arg,workers,defaultLimitsForKind(command.name),runnerConfig);
          if (visible()) {
            setRunner(result.snapshot ?? null);
            if (result.confirmEnd) runnerClear.current = result.snapshot?.id ?? (runner?.roomId === sentPane.id ? runner.id : null);
            if (result.confirmEnd || result.show) setRunnerSheet(true);
            if (result.message) setNotice(result.message);
            setRunnerMode(null);
          }
          if(result.started)nameFromRun(sentPane,result.started);
          clearCommand(sentBox,draft.text);return;
        }
        await runCommand(command, host, sentPane, notify, () => clearCommand(sentBox, draft.text));
        return;
      }
      const paths: string[] = [];
      for (const file of draft.files) paths.push(await host.backend.saveAttachment(sentPane.id, file.name, file.bytes));
      // Quotes go under the text, led by the bot they're handed to, as on the desktop.
      const sentQuotes = quotes[sentBox] ?? [];
      // TL;DR asks every bot for a short answer; the line rides on the message but never shows in the chat.
      const body = withTldr(withAttachments(outgoingText(postable(draft.text), sentQuotes, participants), paths), tldrOf(sentBox));
      // The room picks who answers, as on the desktop: whoever is @named, or whoever was named last.
      // A bot still working gets it once it finishes; until then it waits on the phone as "Queued".
      // This resolves once the machine has it, or once it is queued; until then the box keeps it.
      const sentSkills = [...(draft.skills ?? [])];
      // Plain words can steer this thread's goal or loop, as on the desktop: "pause", "every 30 minutes".
      const talk = runner?.roomId === sentPane.id && !draft.files.length && !sentQuotes.length && !sentSkills.length
        ? runnerTalk(host.backend, sentPane.id, runner, draft.text, { people: participants, last: loaded?.messages.at(-1), busy: Object.keys(loaded?.working ?? {}).length > 0 }) : null;
      let outcome = talk?.first ? await talk.act() : null;
      const key = `${queueKey(host.machine.id, sentPane.id)}\u0000${body}`;
      const entry: QueuedDraft = { draft, quotes: sentQuotes, inBox: true, imageWarning: imageNotice?.text };
      // One with the same words can still be waiting for an agent. It keeps its draft and shares whatever happens to this one.
      const earlier = queuedDrafts.current.get(key);
      const forget = () => { if (queuedDrafts.current.get(key) !== entry) return; if (earlier) queuedDrafts.current.set(key, earlier); else queuedDrafts.current.delete(key); };
      queuedDrafts.current.set(key, entry);
      shareDrafts.queue(key, sentShares);
      sharesQueued = true;
      try {
        if (talk?.to) await postTalk(host, sentPane.id, body, talk.to, () => { forget(); shareDrafts.delivered(key, sentShares); });
        else await queueFor(sentPane.id, host.machine.id).send(body, "message", sentSkills.length ? { routing: body, parts: { typed: draft.text, paths, tldr: tldrOf(sentBox) }, servers: [], skills: sentSkills } : undefined, reopenAfter);
      }
      catch (error) { forget(); shareDrafts.returned(key, false, sentShares); throw error; }
      finally { entry.inBox = false; }
      // Refused: it never left the box, and the notice says so.
      if (entry.failed) { forget(); shareDrafts.returned(key, false, sentShares); return; }
      // Clear only what was sent; anything typed, attached or quoted while it was sending stays.
      setDrafts((all) => {
        const now = all[sentBox] ?? emptyDraft();
        return { ...all, [sentBox]: { text: now.text === draft.text ? "" : now.text, files: now.files.filter((file) => !draft.files.includes(file)), skills: (now.skills ?? []).filter((skillId) => !sentSkills.includes(skillId)) } };
      });
      if (sentQuotes.length) setQuotes((all) => ({ ...all, [sentBox]: (all[sentBox] ?? []).filter((quote) => !sentQuotes.includes(quote)) }));
      notify("");
      if (talk) { outcome ??= await talk.act(); if (visible()) showOutcome(outcome); }
      if (serverCatalog && (viewingPending || !macOnline)) {
        setSeen(all => ({ ...all, [sentBox]: Date.now() }));
        return;
      }
      // One save for the title and Recents, so the two can't overwrite each other.
      const title = !talk && (transcriptLength === 0 || sentPane.title === "New thread") ? threadTitleFromMessage(draft.text) : "New thread";
      await saveSession(current => recordThreadSend(current, {
        hostId: host.machine.id, daemonId, roomId: sentPane.id, title, at: Date.now(),
      })).catch(() => {});
    } catch (error) {
      reportSendFailure(box, words(error));
    } finally {
      lock.release();
      if (!sharesQueued) shareDrafts.release(sentShares);
      checkShareBoxes();
    }
  }

  /**
   * Post words meant for a goal or loop, leaving who your next message goes to as it was. An
   * instruction asks nobody to answer, because the run reads it on its next turn. A machine too old
   * for that treats it like any other message.
   */
  const postTalk = async (host: NonNullable<ReturnType<typeof phoneHost>>, paneId: string, text: string, to: string[], direct?: () => void): Promise<number | void> => {
    const queue = queueFor(paneId, host.machine.id);
    const can = await host.backend.postCapabilities?.().catch(() => null);
    if (!can?.keep_default_v1) return queue.send(text);
    // With no agent to wait for it never joins the queue, which reports what was delivered, so `direct` does.
    return to.length ? queue.sendOnce(text, to) : host.backend.roomPostTo(paneId, text, [], undefined, undefined, true).then(direct);
  };

  /** Answer a goal's or loop's question with a button: it is said in the thread, then done. */
  async function answerRunner(answer: RunnerAnswer) {
    const host = openLink && phoneHost(openLink.id);
    if (!host || !openPane || runner?.roomId !== openPane.id || !openKey) return;
    if (openLink.status !== "online") { setNotice(downLine(openLink)); return; }
    const { to, act } = runnerAnswerTalk(host.backend, openPane.id, runner, answer, room?.id === openPane.id ? room.participants : []);
    const lock = beginSend(openKey);
    if (!lock) return;
    stick(true);
    try {
      const queue = queueFor(openPane.id, host.machine.id);
      const posted = await (to ? postTalk(host, openPane.id, answer.text, to) : queue.send(answer.text));
      // One the machine refused has its own notice, and nothing happens to the run.
      if (posted === undefined || !["failed", "removed"].includes(queue.status(posted))) {
        const outcome = await act();
        if (activeBox.current === openKey) showOutcome(outcome);
      }
    } catch (error) {
      reportSendFailure(openKey, words(error));
    } finally {
      lock.release();
    }
  }

  /** Answer the question on the form, or skip it with `null`. */
  async function answer(request: string, answers: string[][] | null, from: ShownThread) {
    if (!openPane || !openLink || !stillShown(from)) return;
    const host = phoneHost(openLink.id);
    if (!host || openLink.status !== "online") { setNotice(downLine(openLink)); return; }
    try { await host.backend.roomAnswer(openPane.id, request, answers); }
    catch (error) { setNotice(words(error)); }
  }

  function workerProblem(pane: AssistantVisiblePane, shown?: Room) {
    const host = phoneHost(sessionHost(pane));
    const live = host?.connection.get().status.kind === "connected";
    const reason = workerControlBlock(live, !!host?.supports(WORKER_THREADS), host?.tier === "full");
    if (reason) return reason;
    if (shown && (shown.stale || !cardSession || shown.cardSession !== cardSession || shown.hostId !== host?.machine.id ||
      shown.id !== pane.id || shown.assistantTaskId !== pane.assistantTaskId)) return "Wait for this thread to reconnect.";
  }

  /** Whether the thread a button was drawn for is still the one open and on screen. */
  function stillShown(from: ShownThread) {
    const shown = roomRef.current;
    return openPane?.id === from.id && openHostId === from.hostId && shown?.id === from.id && shown.hostId === from.hostId;
  }

  /** Send a next step to the bot that suggested it, in the thread the step was shown in, and only there. */
  async function sendStep(step: NextStep, by: string, from: ShownThread) {
    if (!openPane || !openLink) return;
    if (!stillShown(from)) { setNotice("That suggestion was for another thread."); return; }
    if (openChat) {
      const queued = enqueueChat(openChat, step.prompt, [by]);
      if (!queued) return;
      setRoom((current) => current ? { ...current, asks: { ...current.asks, offer: null } } : current);
      stick(true);
      delivery.send(queued.chatId, queued.messageId).catch((error) => setNotice(words(error)));
      return;
    }
    const host = phoneHost(openLink.id);
    if (!host || openLink.status !== "online") return;
    setRoom((current) => current ? { ...current, asks: { ...current.asks, offer: null } } : current);
    // Queued behind that bot's reply if it is still working, as on the desktop.
    try { await queueFor(openPane.id, openLink.id).sendTo(step.prompt, [by]); }
    catch (error) { setNotice(words(error)); }
  }

  /** Stop one bot's turn; the machine then sends its ending like any other. What was queued for it waits for Resume. */
  async function stopBot(id?: string) {
    if (!openPane || !openLink) return;
    const host = phoneHost(openLink.id);
    if (!host || openLink.status !== "online") { setNotice(downLine(openLink)); return; }
    if (openPane.assistantTaskId || openRoom?.assistantTaskId) {
      const blocked = openRoom && workerProblem(openPane, openRoom);
      if (blocked || !openRoom || (id && !openRoom.working[id])) { setNotice(blocked || "This reply is no longer active."); return; }
      const queue = queueFor(openPane.id, openLink.id);
      if (id) await queue.haltParticipant(id, true);
      else await queue.halt();
      return;
    }
    if (!id) return;
    // A chat has no Work queue: its waiting messages are in the outbox, so only the turn stops.
    if (openChat) { await host.backend.roomStop(openPane.id, id).catch((error) => setNotice(words(error))); return; }
    if (!openPane.assistantTaskId && host.supports("participant_holds_v1")) {
      try { await host.backend.call("room_hold_pause", { id: openPane.id, participant: id }); }
      catch (error) { setNotice(words(error)); }
    } else await queueFor(openPane.id, openLink.id).halt(id);
  }

  async function stopBackground(id: string) {
    if (!openPane || !openLink) return;
    const host = phoneHost(openLink.id);
    if (!host || openLink.status !== "online") { setNotice(downLine(openLink)); return; }
    await host.backend.roomStop(openPane.id, id).catch((error) => setNotice(words(error)));
  }

  function rosterState(at: Room, chat: ChatEntry | null) {
    const host = phoneHost(at.hostId), pane = openPane;
    const current = openRoom ?? at;
    const worker = !!pane?.assistantTaskId || !!at.assistantTaskId;
    const stale = !pane || !openRoom || current.stale || current.id !== at.id || current.hostId !== at.hostId ||
      current.cardSession !== at.cardSession || current.assistantTaskId !== at.assistantTaskId ||
      !!openChat !== !!chat || (chat && (chat.id !== at.id || chat.hostId !== at.hostId));
    const blocked = stale ? "Reopen this thread before changing its agents."
      : !host || toLink(host.connection.get().status) !== "online" ? "This thread's machine isn't connected. Nothing changed."
      : worker ? workerProblem(pane, current) ?? workerMemberBlock(pane)
      : chat && !rightsOf(at.hostId).post ? rightsOf(at.hostId).postWhy
      : undefined;
    const original = (id: string) => !!pane && originalAgent(pane, id);
    const copyOf = (config: ParticipantConfig) => original(config.id) ? null : copyIn(current.configs, config.id);
    const working = (id: string) => !!current.working[id] || (busy[queueKey(at.hostId, at.id)] ?? []).includes(id);
    const waiting = current.approvals.length > 0 || current.asks.questions.length > 0 || current.configs.some(config => working(config.id));
    const reasonFor = (config: ParticipantConfig, member: boolean) => blocked
      ?? (member !== current.configs.some(c => c.id === config.id) ? "The agents in this thread changed. Open the list again." : undefined)
      ?? (chat && member && current.configs.length < 2 ? "A chat needs at least one agent." : undefined)
      ?? (worker && pane ? member ? workerMemberBlock(pane, config.id, waiting) : teammateBlock(pane, config) : undefined)
      ?? botChangeGate(!!host, member && !copyOf(config) && working(config.id), !!botChange?.pending);
    return { host, pane, worker, blocked, original, copyOf, working, reasonFor };
  }

  /** Add or remove one agent on the thread's machine, then in the open thread. A copy is dismissed, which also stops it. */
  async function changeRoster(at: Room, chat: ChatEntry | null, config: ParticipantConfig, remove: boolean) {
    const { host, pane, original, copyOf, reasonFor } = rosterState(at, chat);
    const reason = reasonFor(config, remove);
    if (!host || !pane || reason) throw new Error(reason || "Reopen this thread before changing its agents.");
    const assigned = original(config.id);
    if (remove && assigned && !confirmOriginalRemoval(config.display_name)) return false;
    const dismiss = remove && copyOf(config) !== null;
    if (dismiss) await host.backend.call("room_dismiss_agent_copy", { id: at.id, participant: config.id });
    else if (chat && remove) await host.backend.call("chat_remove_participant", { id: at.id, participant: config.id });
    else if (chat) {
      const model = "model" in config.backend ? config.backend.model : null;
      await host.backend.call("chat_add_participant", { id: at.id, participant: { profile: chat.profiles[config.id] ?? config.id, id: config.id, display_name: config.display_name, model, effort: config.effort, speed: config.speed ?? null } });
    } else if (remove) await host.backend.roomRemoveParticipant(at.id, config.id);
    else {
      config = teammate(pane, config);
      await host.backend.roomAddParticipant(at.id, config);
    }
    setRoom((current) => current && current.id === at.id && current.hostId === at.hostId &&
      current.cardSession === at.cardSession && current.assistantTaskId === at.assistantTaskId
      ? withRoster(current, remove ? current.configs.filter(item => item.id !== config.id)
        : current.configs.some(item => item.id === config.id) ? current.configs : [...current.configs, config])
      : current);
    if (chat) await refreshChats(at.hostId).catch(() => {});
    return remove && !assigned && !dismiss;
  }

  /** Kick from the agent's card: out at once, with Undo instead of a confirm box, like the desktop's ×. */
  async function kickAgent(at: Room, chat: ChatEntry | null, config: ParticipantConfig) {
    if (botChangeLock.current) return;
    const session = kickSession.current;
    botChangeLock.current = true;
    setBotPanel(null);
    try {
      if (!await changeRoster(at, chat, config, true) || session !== kickSession.current) return;
      clearKickTimer();
      setKickUndo({ room: at, chat, config });
      kickUndoTimer.current = setTimeout(() => {
        kickUndoTimer.current = null;
        setKickUndo(null);
      }, UNDO_MS);
    } catch (error) {
      if (session === kickSession.current) setNotice(`Could not kick ${config.display_name}: ${words(error)}`);
    } finally { botChangeLock.current = false; }
  }

  async function undoKick() {
    const kicked = kickUndo;
    if (!kicked || botChangeLock.current || kickUndoTimer.current === null) return;
    const session = kickSession.current;
    botChangeLock.current = true;
    setKickUndo({ ...kicked, pending: true, error: undefined });
    try {
      await changeRoster(kicked.room, kicked.chat, kicked.config, false);
      if (session !== kickSession.current) return;
      clearKickTimer();
      setKickUndo(null);
    } catch (error) {
      if (session !== kickSession.current) return;
      const reason = `Could not bring ${kicked.config.display_name} back: ${words(error)}`;
      if (kickUndoTimer.current === null) setNotice(reason);
      else setKickUndo({ ...kicked, pending: false, error: reason });
    } finally { botChangeLock.current = false; }
  }

  /** Send a queued message now: its bots stop mid-turn, and it goes as soon as they have. */
  function steerNow(paneId: string, item: number) {
    setSteerAsk(null);
    const queue = queues.current.get(queueKey(openHostId, paneId));
    if (queue) queue.steerQueued(item).catch((error) => setNotice(words(error)));
  }

  /** Take a queued message out of the queue and back into the box to change it. */
  function unqueue(paneId: string, item: number) {
    const queue = queues.current.get(queueKey(openHostId, paneId));
    const found = queue?.items.find((entry) => entry.id === item);
    if (!queue || !found) return;
    queue.remove(item);
    takeBack(openHostId, paneId, found.text);
  }

  /** Ask the thread's machine which models a bot's tool offers, once per machine and tool. */
  useEffect(() => {
    if (!botSheet || viewingPending || !room || !openLink || openLink.status !== "online" || !roomFits(room, openPane?.id ?? null, openHostId)) return;
    const backend = room.configs.find((config) => config.id === botSheet)?.backend;
    const host = phoneHost(openLink.id)?.backend;
    let live = true;
    if (backend?.kind === "open_ai_compatible") {
      // Asked through the bot, so the machine uses the bot's own address and key. The balance is read on each open.
      const key = apiAccountKey(openLink.id, backend);
      const keep = (patch: { models?: ApiModel[]; balance?: number | null }) => { if (live) setApiOffered((all) => ({ ...all, [key]: { ...all[key], ...patch } })); };
      if (!apiOffered[key]?.models) host?.roomBotModels?.(room.id, botSheet).then((models) => keep({ models })).catch(() => {});
      host?.roomBotBalance?.(room.id, botSheet).then((balance) => keep({ balance })).catch(() => {});
      return () => { live = false; };
    }
    if (backend?.kind !== "agent") return;
    const key = `${openLink.id}:${backend.tool}`;
    if (offered[key]) return;
    host?.agentModels(backend.tool).then((list) => { if (live) setOffered((all) => ({ ...all, [key]: list })); }).catch(() => {});
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [botSheet, viewingPending, room?.id, room?.hostId, openPane?.id, openHostId, openLink?.id, openLink?.status]);

  /**
   * Change a bot's model or reasoning from the phone. Each write reads the bot as its machine has it now
   * and lays only the phone's changes over it, so a change made on the Mac in the meantime isn't undone.
   */
  function saveTurn(paneId: string, hostId: string, botId: string) {
    const key = `${hostId}:${paneId}:${botId}`;
    let save = turnSaves.current.get(key);
    if (!save) {
      const machine = () => {
        const host = phoneHost(hostId);
        const link = linkOf(hostId);
        if (!host || !link || link.status !== "online") throw new Error(link ? `${downLine(link)}. Nothing changed.` : "That machine isn't paired with this phone.");
        return host.backend;
      };
      const read = async (backend: ReturnType<typeof machine>) => (await backend.roomCreate(paneId, [], { policy: "mention", max_bot_hops: 0, status_emojis: false }, "")).participants.find((config) => config.id === botId);
      save = turnSaver({
        read: async () => {
          const saved = await read(machine());
          if (!saved) throw new Error("This agent is no longer in the thread.");
          return saved;
        },
        write: async (next, base, folder) => {
          const backend = machine();
          if (await backend.roomUpdateParticipant(paneId, next, base, folder)) return;
          // An older machine doesn't say what it saved, so ask. The save itself went through, so this may fail.
          const actual = (await read(backend).catch(() => undefined)) ?? next;
          setRoom(current => current && current.id === paneId && current.hostId === hostId
            ? withRoster(current, current.configs.map(config => config.id === botId ? actual : config)) : current);
        },
      });
      turnSaves.current.set(key, save);
    }
    return save;
  }

  /** Open a sheet over the thread. Tools are asked for each time, from the thread's machine. */
  function openSheet(next: SheetKind) {
    setSheet(next);
    setQuery("");
    if (next !== "tools" || !openLink) return;
    setTools(null);
    setToolQuery("");
    setToolTab("skills");
    const host = phoneHost(openLink.id);
    if (!openPane || !host || openLink.status !== "online") { setTools([]); return; }
    Promise.all((room?.participants ?? []).map((participant) => host.backend.listToolServers(openPane.id, participant.id).catch(() => [] as ToolServer[])))
      .then((lists) => setTools(lists.flat().filter((tool, index, all) => all.findIndex((other) => other.token === tool.token) === index)))
      .catch(() => setTools([]));
  }

  function openComposer() {
    composerDestination.current = { id: openId, workspaceId: openWorkspace?.id ?? null };
    (document.activeElement as HTMLElement | null)?.blur?.();
    setComposerOpen(true);
  }

  useEffect(() => {
    const destination = composerDestination.current;
    if (composerOpen && destination && (destination.id !== openId || destination.workspaceId !== (openWorkspace?.id ?? null))) setComposerOpen(false);
  }, [composerOpen, openId, openWorkspace?.id]);

  function startPicker() {
    // This runs from the picker button, before the native picker can suspend the page. The picked
    // files belong to the open thread's box, which names its machine.
    pickerDraft.current = openKey ?? openId;
  }

  async function readAttachments(capturedId: string | null, selected: File[] | (() => Promise<File[]>)) {
    if (!capturedId) return;
    const updateReads = (next: string[]) => {
      readingRef.current = next;
      setReading(next);
    };
    await readCapturedFiles({
      capturedId, moved: movedRef.current, files: selected,
      makeAttachment: async (file) => ({ id: crypto.randomUUID(), name: file.name, type: file.type, bytes: new Uint8Array(await file.arrayBuffer()) }),
      onStart: () => updateReads([...readingRef.current, capturedId]),
      onAdd: (target, added) => setDrafts((all) => { const now = all[target] ?? emptyDraft(); return { ...all, [target]: { ...now, files: [...now.files, ...added] } }; }),
      onError: (error) => { reportSendFailure(capturedId, words(error)); },
      onFinish: () => {
        const next = [...readingRef.current];
        next.splice(next.indexOf(capturedId), 1);
        updateReads(next);
      },
    });
  }

  /** A /command typed in a Work thread, other than /goal and /loop. The rules are the Mac's (commandRules.ts); this runs them on the phone. */
  async function runCommand(command: SlashCommand, host: PhoneHost, pane: Pane, notify: (message: string) => void, clearBox: () => void) {
    const failed = (message: string) => reportSendFailure(threadKey(pane, host.machine.id), message);
    const refused = commandRefusal(command, { talkOnly: false, readOnly: false });
    if (refused) { notify(refused.text); return; }
    const shown = room && room.id === pane.id && room.hostId === host.machine.id ? room : null;
    const busy = !!shown && Object.keys(shown.working).length > 0;
    switch (command.name) {
      case "goal": case "loop": return;
      case "clear":
        if (busy) { notify(CLEAR_BUSY); return; }
        await host.backend.roomClear(pane.id);
        clearBox();
        setRoom((current) => current && current.id === pane.id && current.hostId === host.machine.id ? { ...current, messages: [], formerParticipants: [], pins: [], asks: NO_ASKS, compaction: null } : current);
        notify(CLEARED);
        return;
      case "compact": case "curate": case "curate_undo": {
        if (busy) { notify("Wait for the agents to finish before changing what they see."); return; }
        const typed = command.name === "compact" ? "/compact" : command.name === "curate" ? "/curate" : "/curate undo";
        clearBox();
        notify(command.name === "compact" ? "Compacting: an agent is summing up the chat…" : command.name === "curate" ? "Curating: an agent is picking old messages to hide…" : "Bringing hidden messages back…");
        try {
          if (command.name === "compact") { await host.backend.roomCompact(pane.id); notify("Compacted. The agents now see a summary; you still see every message."); }
          else if (command.name === "curate") {
            const reply = await host.backend.roomCurate(pane.id);
            const name = roomAgentLabel(shown, reply.by);
            notify(curateNotice({ ...reply, by: name })?.text ?? "Done. Old messages are hidden from the agents.");
          } else notify(undoNotice(await host.backend.roomCurateUndo(pane.id)).text);
        } catch (error) { failed(failedNotice(typed, error)); }
        return;
      }
      case "fork": {
        const last = shown?.messages.at(-1);
        if (!last) { notify("Nothing to fork yet."); return; }
        clearBox();
        await forkFrom(pane, last.seq, command.title || undefined);
        return;
      }
      case "export": {
        const at = new Date();
        const thread: ThreadExport = { title: pane.title, participants: shown?.configs ?? [], formerParticipants: shown?.formerParticipants, transcript: shown?.messages ?? [], pins: shown?.pins ?? [], compaction: shown?.compaction ? { summary: shown.compaction.summary, upto: shown.compaction.upto } : null };
        const json = command.format === "json";
        const shared = await shareThreadFile({ name: exportFileName(pane.title, command.format, at), text: json ? exportJson(thread, at) : exportMarkdown(thread, at), type: json ? "application/json" : "text/markdown" }, pane.title);
        if (shared) clearBox();
        return;
      }
      case "diff":
        notify("Changes open on your Mac for now. The phone gets its own changes view in a later update.");
        return;
      case "plan":
        clearBox();
        await changeComposerPlan(!(shown?.plan ?? false));
        return;
      case "image": {
        const label = imageLabel(command.provider);
        clearBox();
        notify(`Making a picture with ${label}…`);
        try {
          const path = await host.backend.generateImage(pane.id, command.provider, command.prompt);
          await host.backend.roomPostTo(pane.id, withAttachments(imageMessage(label, command.prompt), [path]), []);
          notify("");
        } catch (error) { failed(`Could not make the picture: ${words(error)}`); }
        return;
      }
      case "unknown":
        notify(unknownCommand(command.typed));
        return;
    }
  }

  async function stopPlanning() {
    if (!openPane || !openLink) return;
    try { await phoneHost(openLink.id)?.backend.roomSetPlan(openPane.id, false); }
    catch (error) { setNotice(words(error)); }
  }

  async function changeComposerPlan(on: boolean) {
    if(on&&runnerMode){setRunnerMode(null);setNotice("Goal/Loop start mode cleared; Plan selected.");}
    if (pending && openId === pending.id) {
      if (isSending(pending.id)) return;
      setPendingDraftPlans((all) => ({ ...all, [pending.id]: on }));
      return;
    }
    if (!openPane || !openLink) return;
    if (composerPlanLock.current) return;
    const roomId = openPane.id;
    const host = phoneHost(openLink.id);
    if (!host || openLink.status !== "online") return;
    composerPlanLock.current = true;
    setComposerPlan({ roomId, pending: true, error: null });
    try {
      await setPlanBeforeContinuation(roomId, on, (targetRoomId, enabled) => host.backend.roomSetPlan(targetRoomId, enabled), async () => {
        setComposerPlan({ roomId, pending: false, error: null });
      });
    } catch (error) {
      setComposerPlan({ roomId, pending: false, error: words(error) });
    } finally {
      composerPlanLock.current = false;
    }
  }

  /** Rejects when the answer did not reach the machine, so the card stays open to try again. */
  async function decide(request: string, approve: boolean, always: boolean) {
    if (!openPane || !openLink) throw new Error("This thread is no longer open.");
    const host = phoneHost(openLink.id);
    if (!host || openLink.status !== "online") throw new Error(downLine(openLink));
    await host.backend.roomDecide(openPane.id, request, approve, always);
    approvalWatchers.current.get(host)?.answered(openPane.id, request);
    setRoom((current) => current ? { ...current, approvals: current.approvals.filter((card) => card.request !== request) } : current);
  }

  function choose(pane: Pane, target: Workspace) {
    const targetLink = hostOf(target);
    if (!targetLink || targetLink.status !== "online") {
      setNotice(targetLink ? downLine(targetLink) : "That machine isn't paired with this phone.");
      return;
    }
    const started = (room?.id === pane.id ? room.messages.length : 0) > (pane.fork?.at ?? 0) || Boolean(pane.activeAt);
    const outcome = chooseOutcome(pane.workspaceId, target.id, started);
    if (outcome === "same") { setSheet(null); return; }
    if (outcome === "ask") { setAsk({ paneId: pane.id, workspaceId: target.id }); setSheet(null); return; }
    void moveDraft(pane, target);
  }

  async function moveDraft(pane: Pane, target: Workspace) {
    const source = workspaces.find((workspace) => workspace.id === pane.workspaceId);
    const from = source ? phoneHost(workspaceHost(source)) : null;
    const to = phoneHost(workspaceHost(target));
    if (!source || !from || !to) { setNotice("That machine isn't paired with this phone."); return; }
    // The thread list lives on the Mac. Moving first would delete the old copy and then have nowhere to record the new one.
    if (!mac || mac.status !== "online") { setNotice(mac ? downLine(mac) : "Pair this phone with your Mac before saving a thread."); return; }
    if (toLink(from.connection.get().status) !== "online" || toLink(to.connection.get().status) !== "online") {
      const down = toLink(to.connection.get().status) !== "online" ? to.machine : from.machine;
      setNotice(downWords(down.id, down.name));
      return;
    }
    try {
      const snapshot = (await loadRoomState(from.backend, pane.id, [], NEW_THREAD, source.path)).snapshot;
      await placeThread({ from: from.backend, to: to.backend, id: pane.id, snapshot, cwd: target.path, sameHost: workspaceHost(source) === workspaceHost(target), hostName: to.machine.name });
      await saveSession((current) => ({ ...current, panes: current.panes.map((item) => item.id === pane.id ? { ...item, workspaceId: target.id } : item) }));
      setSheet(null);
      setNotice("");
    } catch (error) {
      if (error instanceof MoveRefused) setAsk({ paneId: pane.id, workspaceId: target.id });
      else setNotice(words(error));
    }
  }

  async function forkTo(source: Pane, target: Workspace) {
    const fromWorkspace = workspaces.find((workspace) => workspace.id === source.workspaceId);
    const from = fromWorkspace ? phoneHost(workspaceHost(fromWorkspace)) : null;
    const to = phoneHost(workspaceHost(target));
    if (!fromWorkspace || !from || !to) { setNotice("That machine isn't paired with this phone."); return; }
    if (!mac || mac.status !== "online") { setNotice(mac ? downLine(mac) : "Pair this phone with your Mac before saving a thread."); return; }
    if (toLink(from.connection.get().status) !== "online") { setNotice(downWords(from.machine.id, from.machine.name)); return; }
    if (toLink(to.connection.get().status) !== "online") { setNotice(downWords(to.machine.id, to.machine.name)); return; }
    if (forking.current) return;
    forking.current = true;
    try {
      const state = await loadRoomState(from.backend, source.id, [], NEW_THREAD, fromWorkspace.path);
      const id = `pane-${Date.now().toString(36)}`;
      await to.backend.roomImport(id, state.snapshot, target.path);
      const crossed = workspaceHost(fromWorkspace) !== workspaceHost(target) && historyHasAttachments(state.snapshot.transcript);
      const fork = { from: source.id, title: source.title, host: from.machine.name, at: state.snapshot.transcript.length, ...(crossed ? { crossed: true as const } : {}) };
      try {
        await saveSession((current) => ({ ...current, panes: [...current.panes, { id, workspaceId: target.id, kind: "chat", title: `${source.title} (fork)`, fork }] }));
      } catch (error) {
        await to.backend.roomDelete(id).catch(() => {});
        throw error;
      }
      if (state.approvals.length > 0) setApprovalStays((all) => ({ ...all, [id]: true }));
      setAsk(null);
      openThread(id);
    } catch (error) {
      setNotice(words(error));
    } finally {
      forking.current = false;
    }
  }

  /** Bring an archived thread back to its project, then open it here, as the Mac's Archived list does. */
  async function restoreArchived(pane: Pane) {
    try {
      await savePanePatch(pane, { archived: false });
      openThread(pane.id);
    } catch (error) {
      setNotice(words(error));
    }
  }

  /**
   * Delete a thread here and on its machine. The Mac asks first and keeps it for an
   * undo window; the phone has none, so it says so and asks before this runs.
   * The list is saved first: a machine that then keeps its copy leaves a file on
   * disk, where the other order would leave a row that opens nothing.
   */
  async function deleteThread(pane: Pane, preview?: SubThreadDeletePreview) {
    const workspace = workspaces.find((item) => item.id === pane.workspaceId) ?? null;
    const hostId = workspace ? workspaceHost(workspace) : "local";
    const host = phoneHost(hostId);
    if (!host) { setNotice("This thread's machine isn't paired with this phone."); return; }
    setMenu(null);
    // Anything mid-reply is cut off, and its waiting messages go with it.
    await host.backend.roomClose(pane.id).catch(() => {});
    const queue = queues.current.get(queueKey(hostId, pane.id));
    if (queue) {
      queues.current.delete(queueKey(hostId, pane.id));
      queue.availabilityChanged();
      for (const item of [...queue.items]) queue.remove(item.id);
    }
    for (const key of queuedDrafts.current.keys()) if (key.startsWith(`${queueKey(hostId, pane.id)}\u0000`)) queuedDrafts.current.delete(key);
    try {
      await saveSession((current) => {
        let next = removeThreadFrom(current, pane.id);
        for (const cid of preview?.memberIds ?? []) next = removeThreadFrom(next, cid);
        return next;
      });
    } catch (error) {
      setNotice(`Couldn't take “${pane.title}” off the list, so nothing was deleted: ${words(error)}`);
      return;
    }
    if (openId === pane.id || (preview?.memberIds ?? []).includes(openId ?? "")) setOpenId(null);
    reofferShares((to) => to.kind === "thread" && to.hostId === hostId && [pane.id, ...preview?.memberIds ?? []].includes(to.paneId ?? ""));
    // A deleted thread must leave the open set too, or a swipe would land on a page that opens nothing.
    setOpenThreads((list) => {
      let next = withoutOpenThread(list, threadKey({ id: pane.id, hostId }, hostId));
      for (const cid of preview?.memberIds ?? []) next = withoutOpenThread(next, threadKey({ id: cid, hostId }, hostId));
      return next;
    });
    try {
      await host.backend.roomDelete(pane.id, preview?.token);
    } catch (error) {
      setNotice(`“${pane.title}” left the list, but ${host.machine.name} kept its copy: ${words(error)}`);
    }
  }

  /** Take a project and its threads out of the list on the Mac. Its folder on disk is never touched, and Undo brings the threads back for a few seconds. */
  async function removeProject(id: string) {
    setMenu(null);
    const made: { undo: RemovedProject | null } = { undo: null };
    try {
      await saveSession(async (current) => {
        const workspace = current.workspaces.find((item) => item.id === id);
        if (!workspace) return current;
        const hostId = workspaceHost(workspace);
        const host = phoneHost(hostId);
        if (!host || toLink(host.connection.get().status) !== "online") throw new Error("Connect the project's machine before removing it.");
        await changeProject(host.backend,workspace,'remove');
        await stopProjectPanes(current.panes.filter((pane) => pane.workspaceId === id), host.backend, (paneId) => {
          const queue = queues.current.get(queueKey(hostId, paneId));
          if (queue) {
            queues.current.delete(queueKey(hostId, paneId));
            queue.availabilityChanged();
            for (const item of [...queue.items]) queue.remove(item.id);
          }
          for (const key of queuedDrafts.current.keys()) if (key.startsWith(`${queueKey(hostId, paneId)}\u0000`)) queuedDrafts.current.delete(key);
        });
        const removed = removeProjectFrom(current, id);
        made.undo = removed.undo;
        return removed.next;
      });
    } catch (error) {
      setNotice(words(error));
      return;
    }
    if (!made.undo) return;
    const { undo } = made;
    if (openWorkspace?.id === id) setOpenId(null);
    if (pending?.workspaceId === id) {
      setPending(null);
      setDrafts((all) => { const next = { ...all }; delete next[pending.id]; return next; });
    }
    const removedPanes = panes.filter((pane) => pane.workspaceId === id).map((pane) => pane.id);
    reofferShares((to) => to.kind === "new" ? to.workspaceId === id || to.key === (pending?.workspaceId === id ? pending.id : "") : to.kind === "thread" && removedPanes.includes(to.paneId ?? ""));
    setProjectUndo({ undo, name: undo.workspace.name });
    if (projectUndoTimer.current) clearTimeout(projectUndoTimer.current);
    projectUndoTimer.current = setTimeout(() => setProjectUndo(null), UNDO_MS);
  }

  /** Put a removed project and its threads back, for Undo. */
  async function undoRemoveProject() {
    const removed = projectUndo;
    if (!removed) return;
    if (projectUndoTimer.current) clearTimeout(projectUndoTimer.current);
    try {
      const workspace = removed.undo.workspace;
      const host = phoneHost(workspaceHost(workspace));
      if (!host) throw new Error('Reconnect the project machine before restoring it.');
      await changeProject(host.backend,workspace,'add');
      await saveSession((current) => restoreProjectTo(current, removed.undo));
      setProjectUndo((current) => current === removed ? null : current);
    } catch (error) {
      setNotice(words(error));
    }
  }

  /** A one-level sub-thread under the given thread, on the same machine and project. A thread in the
   *  saved list is saved like a new thread: the host catalog on a server, the Mac's saved thread list
   *  otherwise. A chat, or a Work thread made from one, lives only in its machine's list. A quote waits
   *  in the new thread's box; nothing is sent. */
  async function subThreadFrom(parent: AssistantVisiblePane, request: SubThreadRequest = {}) {
    if (subThreadBusy.current) return;
    const hId = sessionHost(parent);
    const saved = panes.some((item) => item.id === parent.id && sessionHost(item) === hId);
    if (parent.parentId || findRoom(chatView, hId, parent.id)?.parentId) return;
    const host = hId ? phoneHost(hId) : null;
    if (!host || toLink(host.connection.get().status) !== "online") { setNotice("Connect to this machine first."); return; }
    if (host.backend.supports?.(SUB_THREADS_CAPABILITY) !== true) { setNotice("This machine doesn't support sub-threads yet."); return; }
    const rights = saved ? null : rightsOf(hId);
    if (rights && !rights.post) { setNotice(rights.postWhy); return; }
    const serverCatalog = !saved || (host.machine.kind === "server" && host.supports("chat_rooms"));
    if (!serverCatalog && (!mac || mac.status !== "online")) { setNotice(mac ? downLine(mac) : "Pair this phone with your Mac before saving a thread."); return; }
    const id = crypto.randomUUID();
    subThreadBusy.current = true;
    try {
      // The anchor is both numbers or neither.
      await host.backend.call("sub_thread_create", { parentId: parent.id, id, ...(request.anchor ? { fromSeq: request.anchor.fromSeq, fromOriginSeq: request.anchor.fromOriginSeq } : {}) });
      noteStartedHere(startedHere.current, hId, id, request.anchor);
      let childHost = hId;
      if (!serverCatalog) {
        const child: Pane = { id, workspaceId: parent.workspaceId, kind: "chat", title: "New sub-thread", parentId: parent.id, activeAt: Date.now(), ...(parent.mount ? { mount: parent.mount } : {}) };
        childHost = sessionHost(child);
        try {
          await saveSession((current) => current.panes.some((item) => item.id === id) ? current : { ...current, panes: [...current.panes, child] });
        } catch (error) {
          await host.backend.roomDelete(id).catch(() => {});
          throw error;
        }
      }
      const listed = await refreshChats(hId).catch(() => null);
      // The key `openKey` will be for the child once it is open.
      if (request.quote) addSubThreadQuote(threadKey({ id }, childHost), request.quote);
      setFolded((all) => ({ ...all, [`sub:${subThreadKey(hId, parent.id)}`]: false }));
      if (saved) openThread(id);
      else if (listed?.some((row) => row.id === id)) openChatRow({ hostId: hId, id });
      else setNotice("The sub-thread was created, but this phone couldn't load it yet. Open it from Threads.");
    } catch (error) {
      setNotice(`Could not create sub-thread: ${words(error)}`);
    } finally {
      subThreadBusy.current = false;
    }
  }

  function addSubThreadQuote(key: string, quote: ReplyQuote) {
    setQuotes((all) => ({ ...all, [key]: withQuote(all[key] ?? [], quote) }));
  }

  /** The icon under a reply (no `part`) starts a sub-thread from it. Add to sub-thread quotes the `part`
   *  into a new one, or asks which when the thread already has some. */
  function subThreadFromMessage(parent: AssistantVisiblePane, message: Message, part?: string) {
    if (stillUpdating()) return;
    const hostId = sessionHost(parent);
    const anchor = phoneHost(hostId)?.backend.supports?.(SUB_THREADS_ANCHOR_CAPABILITY) === true ? subThreadAnchor(message) : undefined;
    if (part === undefined) {
      if (anchor) void subThreadFrom(parent, { anchor });
      return;
    }
    const quote = partQuote(message, part, nameIn);
    const targets = subThreadTargets(threadRows(hostId), hostId, parent.id);
    if (!targets.length) { void subThreadFrom(parent, { anchor, quote }); return; }
    setSubThreadPick({ key: threadKey(parent, hostId), parent, hostId, anchor, quote, targets });
  }

  /** One machine's threads for finding a parent or sub-threads: the saved list, with what the machine says
   *  of each, then the rows only the machine lists. */
  function threadRows(hostId: string): SubThreadRow[] {
    const listed = new Map((chatView.hosts[hostId]?.rooms ?? []).filter((row) => !row.movedTo).map((row) => [row.id, row]));
    const saved = panes.filter((pane) => sessionHost(pane) === hostId).map((pane): SubThreadRow => {
      const row = listed.get(pane.id);
      listed.delete(pane.id);
      return { ...pane, hostId, parentId: pane.parentId ?? row?.parentId, trashedAt: row?.trashedAt, ...startedAtPlace(row, startedHere.current, hostId, pane.id) };
    });
    return [...saved, ...listed.values()];
  }

  /** Add the quote to an existing sub-thread's box, leaving what was typed there, and open it. */
  function addToSubThread(hostId: string, id: string, quote: ReplyQuote) {
    setSubThreadPick(null);
    addSubThreadQuote(threadKey({ id }, hostId), quote);
    if (panes.some((pane) => pane.id === id && sessionHost(pane) === hostId)) openThread(id, hostId);
    else openChatRow({ hostId, id });
  }

  /** Open the open thread's parent or one of its sub-threads: a ↰ or ↳ link, or a source under a reply. */
  function openLinkedThread(target: ParsedThreadCitationLink) {
    const host = openHostId || "local";
    const sourceId = openPane?.id ?? openChat?.id ?? "";
    if (!canNavigateThreadCitation(host, sourceId, target.roomId, threadRows(host))) {
      setNotice("Source unavailable.");
      return;
    }
    // A thread this phone has no screen for, as an archived one only its machine lists, must not close this one.
    if (!pickOpenPane(panes, chatPlaces.panes, target.roomId, host, sessionHost)) {
      setNotice(findRoom(chatView, host, target.roomId)?.archived ? "That thread is archived. Unarchive it to open it." : "Source unavailable.");
      return;
    }
    replyJump.current = target.messageRef ? { hostId: host, room: target.roomId, messageRef: target.messageRef } : null;
    if (panes.some((pane) => pane.id === target.roomId && sessionHost(pane) === host)) openThread(target.roomId, host);
    else openChatRow({ hostId: host, id: target.roomId });
    // Two machines can each have a thread with this id: open the one on this machine.
    setOpenHost(host);
  }

  /** Fork from one message on the same machine and project: the new thread keeps the history up to and including it. */
  async function forkFrom(source: Pane, seq: number, title?: string) {
    const fromWorkspace = workspaces.find((workspace) => workspace.id === source.workspaceId);
    const host = fromWorkspace ? phoneHost(workspaceHost(fromWorkspace)) : null;
    if (!fromWorkspace || !host) { setNotice("That machine isn't paired with this phone."); return; }
    if (!mac || mac.status !== "online") { setNotice(mac ? downLine(mac) : "Pair this phone with your Mac before saving a thread."); return; }
    if (toLink(host.connection.get().status) !== "online") { setNotice(downWords(host.machine.id, host.machine.name)); return; }
    try {
      const id = `pane-${Date.now().toString(36)}`;
      const upto = forkUpto(seq);
      await host.backend.roomFork(source.id, id, upto);
      try {
        await saveSession((current) => ({ ...current, panes: [...current.panes, { ...forkedPane(source, id, seq, host.machine.name), ...(title ? { title } : {}) }] }));
      } catch (error) {
        await host.backend.roomDelete(id).catch(() => {});
        throw error;
      }
      if (activeBox.current === openKey) openThread(id);
    } catch (error) {
      reportSendFailure(threadKey(source, host.machine.id), words(error));
    }
  }

  /** The open thread's machine when it can take a change from this phone; otherwise says why and gives null. */
  function changeHost(_what: string): PhoneHost | null {
    const host = openLink ? phoneHost(openLink.id) : null;
    if (!host || !openLink) { setNotice("This thread's machine isn't paired with this phone."); return null; }
    if (openLink.status !== "online") { setNotice(downLine(openLink)); return null; }
    return host;
  }

  /** Put a message on the clipboard; false when the phone couldn't. */
  async function copyMessage(text: string) {
    const ok = await copyText(text);
    if (!ok) setNotice("The phone couldn't copy that message.");
    return ok;
  }

  const nameIn = (id: string) => roomAgentLabel(roomRef.current, id);

  /** Quote a message in the box, or the `part` of it picked for Add to chat. A TL;DR instruction rides on a sent message but never shows, so the quote leaves it out.
   *  `key` is the open thread's box (`openKey`), which names a chat's machine as well as its id. */
  function quoteMessage(key: string, message: Message, part?: string) {
    const next = part === undefined ? quoteFor({ ...message, text: splitTldr(message.text).text }, nameIn) : partQuote(message, part, nameIn);
    setQuotes((all) => ({ ...all, [key]: withQuote(all[key] ?? [], next) }));
  }

  /** More details: ask the bot that wrote a picked part to explain it, as on the desktop. It never sat in the box,
   *  but one that can't be sent, or is taken back from the queue, goes into it with its quote. */
  function explainPart(paneId: string, message: Message, part: string) {
    const shown = roomRef.current;
    if (!shown || shown.id !== paneId || shown.participants.length === 0 || !openLink) return;
    const quote = partQuote(message, part, nameIn);
    const body = moreDetailsText(quote, shown.participants);
    // A chat's message goes through its outbox to the machine it lives on now, never through a Work
    // queue, so it waits on the phone like any other while that machine is away.
    if (openChat) {
      if (openChat.id !== paneId || shown.hostId !== openChat.hostId) return;
      const queued = enqueueChat(openChat, body, []);
      if (!queued) return;
      stick(true);
      delivery.send(queued.chatId, queued.messageId).catch((error) => setNotice(words(error)));
      return;
    }
    if (openLink.status !== "online") { setNotice(downLine(openLink)); return; }
    const key = `${queueKey(openLink.id, paneId)}\u0000${body}`;
    queuedDrafts.current.set(key, { draft: { text: MORE_DETAILS, files: [] }, quotes: [quote], inBox: false });
    stick(true);
    queueFor(paneId, openLink.id).send(body).catch((error) => { queuedDrafts.current.delete(key); setNotice(words(error)); });
  }

  /** Pin a message for every model, or unpin it. */
  function togglePin(paneId: string, message: Message) {
    const shown = roomRef.current;
    if (!shown || shown.id !== paneId) return;
    changePin(paneId, messagePinChange(shown.pins, message.seq, splitTldr(message.text).text));
  }

  function changePin(paneId: string, change: PinChange) {
    if (pinActions.isPending()) return;
    const host = changeHost(change.kind === "pin" ? "Pinning" : "Unpinning");
    if (!host) return;
    const hostId = openHostId;
    void pinActions.apply(host.backend, paneId, change, pins => {
      setRoom(current => current?.id === paneId && screenRef.current.hostId === hostId
        ? { ...current, pins } : current);
    }).catch(error => setNotice(`Could not ${change.kind}: ${words(error)}`));
  }

  /** Retry on a bot's reply, Revert on your message: delete from there and put this thread's files back. Asks first, as on the desktop. */
  async function goBack(paneId: string, message: Message) {
    const shown = roomRef.current;
    if (!shown || shown.id !== paneId) return;
    const kind: GoBack = message.speaker.kind === "bot" ? "retry" : "revert";
    if (Object.keys(shown.working).length > 0) { setNotice("Stop the agents first."); return; }
    const bot = retryBot(message);
    if (kind === "retry" && !shown.participants.some((p) => p.id === bot)) { setNotice(`${bot ? roomAgentLabel(shown, bot) : "That agent"} isn't in this thread any more, so it can't answer again.`); return; }
    const host = changeHost(kind === "retry" ? "Retry" : "Revert");
    if (!host) return;
    try {
      const plan = await planHistoryChange(host.backend, paneId, message);
      if (!showingHistoryOrigin(host.machine.id, paneId)) return;
      const { ask, scope, ticked } = historyConfirmation(kind, plan);
      const going: GoingBack = { hostId: host.machine.id, paneId, kind, message, plan, scope, ticked };
      if (ask) setGoingBack(going);
      else await runGoBack(going);
    } catch (error) {
      setNotice(`Could not ${kind}: ${words(error)}`);
    }
  }

  function showingHistoryOrigin(hostId: string, paneId: string) {
    const screen = screenRef.current;
    return screen.shown && screen.hostId === hostId && screen.roomId === paneId;
  }

  async function runGoBack(going: GoingBack) {
    setGoingBack(null);
    const { hostId, paneId, kind, message, plan, scope, ticked } = going;
    if (!showingHistoryOrigin(hostId, paneId)) return;
    const host = changeHost(kind === "retry" ? "Retry" : "Revert");
    if (host?.machine.id !== hostId) return;
    try {
      const { failed, request, bot } = await applyHistoryChange(host.backend, paneId, message, kind, scope, plan, ticked);
      if (request.chat) {
        setSavedSteps((saved) => saved && saved.id === paneId && saved.hostId === host.machine.id ? { ...saved, index: dropStepsFrom(saved.index, loadedSteps.current, message.seq) } : saved);
        refreshSteps.current();
        setRoom((current) => current && current.id === paneId && current.hostId === hostId ? { ...cutBack(current, message.seq), progress: {} } : current);
        // A reply that was cut off mid-way goes with the rest.
        setCuts((all) => { if (!all[paneId]) return all; const next = { ...all }; delete next[paneId]; return next; });
      }
      const line = failedLine(failed) ?? putBackLine(request.files);
      if (line) setNotice(line);
      // Your message goes back in the box, unsent.
      if (kind === "revert" && request.chat) {
        // The box is kept under the thread's machine and id, like every other thread's.
        const box = threadKey({ id: paneId }, host.machine.id);
        setDrafts((all) => ({ ...all, [box]: { ...(all[box] ?? emptyDraft()), text: splitTldr(message.text).text } }));
      }
      if (kind === "retry" && bot) { stick(true); queueFor(paneId, host.machine.id).turn([bot], null); }
    } catch (error) {
      setNotice(`Could not ${kind}: ${words(error)}`);
    }
  }

  function answerGoBack(always: boolean) {
    if (!goingBack || !showingHistoryOrigin(goingBack.hostId, goingBack.paneId)) return;
    if (always) saveGoBackAlways(goingBack.kind, true);
    void runGoBack(goingBack);
  }

  async function useFolder(path: string) {
    if (!browse || savingFolder.current) return;
    savingFolder.current = true;
    try { await saveFolder(browse, path); } finally { savingFolder.current = false; }
  }

  async function saveFolder(browsing: Browse, path: string) {
    const host = phoneHost(browsing.hostId);
    if (!host) throw new Error('Reconnect the project machine before adding a folder.');
    const confirmed = await changeProject(host.backend,{id:'',path,name:browsing.projectName ?? folderName(path)},'add',browsing.projectName ?? undefined);
    path = confirmed.path;
    const nameOf = () => confirmed.name;
    const next = await saveSession((current) => ({ ...current, workspaces: addFolders(current.workspaces, [path], () => `ws-${Date.now().toString(36)}`, nameOf, browsing.hostId, browsing.family).list }));
    setBrowse(null);
    const workspace = next.workspaces.find((item) => item.path === path && workspaceHost(item) === browsing.hostId);
    if (!workspace) { setNotice("That folder was saved, but it isn't in your projects yet. Try again."); return; }
    const pane = browsing.pane;
    if (pane && workspace && browsing.then === "fork") await forkTo(pane, workspace);
    else if (pane && workspace) choose(pane, workspace);
    else if (workspace && browsing.then === "start") startIn(workspace);
    else if (workspace) pointDraft(workspace);
  }

  /** An unsent draft has no room yet, so pointing it elsewhere only changes where it will be saved. */
  function pointDraft(target: Workspace) {
    if (!pending || isSending(pending.id)) return;
    const gate = canStartOn(target);
    if (!gate.ok) { setNotice(gate.reason); return; }
    // A worktree belongs to one project on one machine, so another starts in its own folder.
    if (pending.workspaceId !== target.id) setPending({ ...pending, workspaceId: target.id, tree: undefined });
    setSheet(null);
    setNotice("");
  }

  function pickWhere(target: Workspace) {
    if (openPane) choose(openPane, target);
    else pointDraft(target);
  }

  /** Show a folder in the open folder sheet, home when `path` is null. The sheet covers the notice line, so it says itself what went wrong. */
  async function lookIn(hostId: string, path: string | null) {
    const asked = ++browseAsk.current;
    const show = (change: Partial<Browse>) => { if (asked === browseAsk.current) setBrowse((current) => current && current.hostId === hostId ? { ...current, ...change } : current); };
    const host = phoneHost(hostId);
    if (!host) { show({ error: "That machine isn't paired with this phone." }); return; }
    try {
      const listing = plainListing(await host.backend.listFolder(path));
      show({ listing, path: listing.path, error: "" });
    } catch (error) {
      show({ error: words(error) });
    }
  }

  /** Make a folder where the sheet is, and open it there unless you have gone somewhere else meanwhile. */
  async function makeFolder(at: Browse, name: string) {
    const host = phoneHost(at.hostId);
    if (!name || !host || createFolderBusy) return;
    const asked = ++browseAsk.current;
    const here = () => asked === browseAsk.current;
    const show = (change: Partial<Browse>) => { if (here()) setBrowse((current) => current && current.hostId === at.hostId ? { ...current, ...change } : current); };
    setCreateFolderBusy(true);
    try {
      const listing = plainListing(await host.backend.createFolder(at.listing?.path ?? null, name));
      show({ listing, path: listing.path, error: "" });
      if (here()) { setCreatingFolder(false); setNewFolderName(""); }
    } catch (error) {
      if (createFolderUnsupported(error)) {
        setCreateFolderUnsupportedHost(at.hostId);
        if (here()) setCreatingFolder(false);
        show({ error: `Update apex-daemon on ${linkOf(at.hostId)?.name ?? at.hostId} to create folders.` });
      } else show({ error: words(error) });
    } finally {
      setCreateFolderBusy(false);
    }
  }

  async function openBrowse(hostId: string, project: Workspace | null, pane: Pane | null, then?: Browse["then"]) {
    const host = phoneHost(hostId);
    if (!host) { setNotice("That machine isn't paired with this phone."); return; }
    if (toLink(host.connection.get().status) !== "online") { setNotice(downWords(hostId, host.machine.name)); return; }
    const macHasCopy = project ? workspaces.some((workspace) => !workspace.hidden && workspace.path && workspaceHost(workspace) === "local" && workspaceFamily(workspace) === workspaceFamily(project)) : false;
    setCreatingFolder(false); setNewFolderName(""); setCreateFolderBusy(false);
    setBrowse({ hostId, path: null, listing: null, error: "", projectName: project?.name ?? null, family: project ? workspaceFamily(project) : undefined, macCopy: macHasCopy && hostId !== "local", pane, then });
    await lookIn(hostId, null);
  }

  function copyPath(path: string) {
    const text = folderCopyText(path);
    if (!text) { setNotice("This project has no folder."); return; }
    void copyText(text).then((ok) => setNotice(ok ? `Copied ${text}` : "The phone couldn't copy that path."));
  }

  const draft = openKey ? draftFor(openKey) : emptyDraft();
  // ---- Swiping between open threads ----------------------------------------------------------
  // The Code tab swipes between terminals; a thread swipes the same way. What a swipe moves through
  // here is this phone's own open set (openThreads.ts) — the threads you opened, in the order you
  // opened them — not every thread in the Threads list, which on a phone would mean passing threads
  // you never asked for. The set is saved, so closing the app doesn't close them.
  const swipeKeyOf = (pane: AssistantVisiblePane) => threadKey(pane, sessionHost(pane));
  /** What a peek shows of a thread not on screen: its name, where it lives, and what it is doing. */
  const swipeRow = (pane: AssistantVisiblePane): SwipeRow => {
    const hostId = sessionHost(pane);
    const at = queueKey(hostId, pane.id);
    const active = busy[at] ?? [];
    const state = threadState({
      down: machineNote(linkOf(hostId) ?? null).down,
      waiting: (waiting[at]?.length ?? 0) > 0,
      working: active.map((id) => workingName(id, hostId, pane.id)),
      watching: (watchingBots[at] ?? []).filter((id) => !active.includes(id)).map((id) => workingName(id, hostId, pane.id)),
      unread: Boolean((pane as Pane).unread),
    });
    return {
      id: pane.id, hostId, title: (pane as Pane).title || "Thread",
      where: [workspaces.find((item) => item.id === (pane as Pane).workspaceId)?.name, linkOf(hostId)?.name].filter(Boolean).join(" · "),
      words: state.words,
    };
  };
  const swipeRows = useMemo(() => {
    const rows = new Map<string, SwipeRow>();
    for (const pane of [...sections.pinned, ...sections.projects.flatMap((block) => block.panes), ...chatPlaces.panes]) {
      if (pane.kind !== "chat" || pane.archived) continue;
      const key = swipeKeyOf(pane);
      if (!rows.has(key)) rows.set(key, swipeRow(pane));
    }
    return rows;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sections, chatPlaces, workspaces, links, waiting, busy, watchingBots, session]);
  // Open threads in opening order, minus any whose list this phone hasn't loaded yet: there is no
  // title or machine to show for those, so they wait rather than being swiped onto.
  const swipeKeys = useMemo(() => openStrip(openThreads, (key) => swipeRows.has(key)), [openThreads, swipeRows]);
  const openPaneKey = openPane ? threadKey(openPane, openHostId) : null;
  /** Show the thread a key names, from the Mac's saved list or from a machine's own chat list. */
  const showThreadKey = (key: OpenKey) => {
    const parts = openKeyParts(key);
    if (!parts) return;
    const saved = panes.find((pane) => pane.id === parts.id && (sessionHost(pane) || "local") === parts.hostId);
    if (saved) { openThread(saved.id, sessionHost(saved)); return; }
    // A chat, or a Work thread made from one, belongs to its machine, not to the Mac's saved session.
    setOpenHost(parts.hostId);
    setOpenId(parts.id);
    setTab("threads");
    setSheet(null);
    setMenu(null);
    setAsk(null);
  };
  /**
   * Close the thread on screen: out of the open set, its neighbour shown, and the conversation left
   * where it was in the Threads list. Closing the last one goes back to the list. Delete is the one
   * that removes it; this one only closes the window.
   */
  const closeThread = (key: OpenKey) => {
    setMenu(null);
    setChatSheet(null);
    setOpenThreads((list) => withoutOpenThread(list, key));
    if (openKey !== key) return;
    const next = afterClose(swipeKeys, key);
    if (next) showThreadKey(next);
    else setOpenId(null);
  };
  // Opening a thread puts it in the open set — from the list, a chat, a task, a notification or a
  // swipe. Opening one that is already open focuses it and leaves its place alone, so the threads
  // beside it don't move. An unsent draft has no room yet, so it stays out until it is sent.
  useEffect(() => { if (openPaneKey) setOpenThreads((list) => withOpenThread(list, openPaneKey)); }, [openPaneKey]);
  // Housekeeping, whenever a thread list refreshes: a thread deleted, archived or whose project went
  // leaves the set. A machine this phone hasn't loaded yet, or that is away, keeps its threads,
  // because they come back — only a thread we can see is gone is dropped.
  useEffect(() => {
    const alive = (key: OpenKey): boolean | null => {
      const parts = openKeyParts(key);
      if (!parts) return false;
      const saved = panes.find((pane) => pane.id === parts.id && (sessionHost(pane) || "local") === parts.hostId);
      if (saved) return !saved.archived;
      // The Mac's saved list hasn't loaded yet, so its threads — and which of them are archived — aren't
      // known this time round. Keeping them is right: the next refresh after the list lands decides.
      if (session === null) return null;
      if (!chatView.hosts[parts.hostId]) return null;
      const row = findRoom(chatView, parts.hostId, parts.id);
      return row ? !row.archived && !row.trashedAt && !row.movedTo : false;
    };
    setOpenThreads((list) => { const next = pruneOpenThreads(list, alive); return next.length === list.length ? list : next; });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [panes, chatView, session]);
  const swipePeek = (to: "next" | "previous") => {
    const key = neighbour(swipeKeys, openKey ?? null, to);
    return (key && swipeRows.get(key)) || null;
  };
  /** A swipe, or the end where nothing happens: the open thread on that side, if there is one. */
  const swipeTo = (to: "next" | "previous") => {
    const key = neighbour(swipeKeys, openKey ?? null, to);
    if (key) showThreadKey(key);
  };
  // The open thread's queued messages, and whether Send would queue: everyone it goes to is mid-reply.
  // The room on screen is the open thread's only when it came from that thread's machine too. Everything
  // drawn from it (messages, working bots, the question form and its Next buttons) reads this, so a room
  // still showing while another machine's thread loads can never be acted on as the new one — and a fast
  // swipe can never show one thread's messages under another thread's title.
  const openRoom = roomFits(room, openPane?.id ?? null, openHostId) ? room : null;
  // Say it, and it is offered as a goal or loop, as on the desktop. Picking one from the + menu still works.
  const runnerDraft = draftFor(openKey ?? openId ?? "");
  const runnerOffer = useRunnerOffer(openKey, runnerDraft.text, !runnerMode && !runnerUnfinished && !viewingPending
    && !!openPane && !isChatSpace(openPane.workspaceId) && !!openRoom?.participants.length && !openRoom.plan && openLink?.status === "online"
    && !runnerDraft.files.length && !runnerDraft.skills?.length && !quotes[openKey ?? ""]?.length && !runnerDraft.text.trimStart().startsWith("/")
    && runnerBackend?.supports?.("room_runner_v1") === true);
  const runnerStart: RunnerOffer | null = runnerMode && !runnerUnfinished ? { kind: runnerMode, objective: runnerDraft.text, interval: runnerInterval } : runnerOffer.offer;
  const searchHighlightTimer = useRef<number | null>(null);
  const searchHighlightNode = useRef<HTMLElement | null>(null);
  useEffect(() => () => {
    if (searchHighlightTimer.current !== null) window.clearTimeout(searchHighlightTimer.current);
    searchHighlightNode.current?.classList.remove("search-found");
  }, []);
  /** Bring a message to the middle of the open thread and outline it for a moment. */
  const landOn = (element: HTMLElement) => {
    stick(false);
    element.scrollIntoView({ block: "center" });
    if (searchHighlightTimer.current !== null) window.clearTimeout(searchHighlightTimer.current);
    searchHighlightNode.current?.classList.remove("search-found");
    const mark = element.querySelector<HTMLElement>(":scope > .ph-msg") ?? element;
    mark.classList.remove("search-found");
    void mark.offsetWidth;
    mark.classList.add("search-found");
    searchHighlightNode.current = mark;
    searchHighlightTimer.current = window.setTimeout(() => {
      mark.classList.remove("search-found");
      if (searchHighlightNode.current === mark) searchHighlightNode.current = null;
      searchHighlightTimer.current = null;
    }, 2400);
  };
  useEffect(() => {
    const jump = searchJump.current;
    if (!jump) return;
    if (tab !== "threads" || openId !== jump.target.room || openHost !== jump.machineId) {
      searchJump.current = null;
      return;
    }
    if (!openRoom || openRoom.stale) return;
    searchJump.current = null;
    const names = threadNames(openRoom);
    const match = resolveMessage(openRoom.messages, jump.target, names);
    const element = "seq" in match ? document.querySelector<HTMLElement>(`.ph-said[data-seq="${match.seq}"]`) : null;
    if (element) landOn(element);
    else setNotice("The original message is no longer available at this location.");
  }, [tab, openId, openHost, openRoom]);
  // A sub-thread's ↰ or a linked-thread citation lands on the cited reply once it has loaded. If a
  // sub-thread's reply was reverted away the parent just opens; a missing citation says so.
  useEffect(() => {
    const jump = replyJump.current;
    if (!jump) return;
    if (tab !== "threads" || openId !== jump.room || openHostId !== jump.hostId) { replyJump.current = null; return; }
    if (!openRoom) return;
    const { seq, isOrigin } = resolveThreadCitationSeq(openRoom.messages, jump.messageRef);
    // The fresh copy is on its way. With the machine out of reach there is none, so the kept copy decides.
    if (openRoom.stale && (openLink?.status !== "offline" || seq === null)) return;
    replyJump.current = null;
    const element = seq !== null ? document.querySelector<HTMLElement>(`.ph-said[data-seq="${seq}"]`) : null;
    if (element) landOn(element);
    else if (!isOrigin) setNotice("Source unavailable.");
  }, [tab, openId, openHostId, openRoom, openLink?.status]);
  const openParentId = openPane && !openPane.assistantTaskId ? openPane.parentId ?? openChat?.parentId ?? openWork?.parentId ?? findRoom(chatView, openHostId, openPane.id)?.parentId : undefined;
  // The links between the open thread and its parent or sub-threads. They stay while the machine is away.
  const openLinks = useMemo(() => {
    if (!openPane || openPane.assistantTaskId || viewingPending) return null;
    const rows = threadRows(openHostId);
    return { subThreads: subThreadTargets(rows, openHostId, openPane.id), parent: parentThread(rows, openHostId, openPane.id, openParentId) };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [panes, workspaces, chatView, openPane?.id, openHostId, openParentId, viewingPending]);
  /** Pin, Retry, Revert and Fork wait for the fresh thread: the copy on screen may be behind the machine. */
  const stillUpdating = () => {
    if (!roomRef.current?.stale) return false;
    setNotice("This thread is still updating. Try again in a moment.");
    return true;
  };
  // The Worktrees pane, opened from the thread's ⋯ menu: read when the thread opens and when a reply
  // finishes, for the amber dot on ⋯; the folder in use comes from the thread already loaded.
  const [worktreesOpen, setWorktreesOpen] = useState(false);
  useEffect(() => { setWorktreesOpen(false); }, [openId, openHostId]);
  useEffect(() => { setSubThreadPick(null); }, [openKey, tab]);
  // Sub-threads of the open thread. A task's thread belongs to its assistant, so it gets none.
  const subThreadBackend = openPane && !openPane.assistantTaskId ? phoneHost(openHostId)?.backend : undefined;
  const canSubThread = subThreadBackend?.supports?.(SUB_THREADS_CAPABILITY) === true && (!(openChat || openWork) || rightsOf(openHostId).post);
  const subThreadBlocked = openPane && (openPane.parentId || openChat?.parentId || openWork?.parentId || findRoom(chatView, openHostId, openPane.id)?.parentId) ? ONE_LEVEL_MAX : undefined;
  const suggestionHost = phoneHost(openHostId);
  const supportsSuggestions = suggestionHost?.supports("reply_suggestions_v1");
  const gitHost = openPane && !openChat && !viewingPending && !openPane.assistantTaskId && openPath ? phoneHost(openHostId) : null;
  const worktreeHost = openPane && !openChat && !openWork && !viewingPending && !openPane.assistantTaskId && openWorkspace?.path ? phoneHost(openHostId) : null;
  const worktreesShown = Boolean(worktreeHost);
  // A new thread reads the same list, to offer where it starts.
  const treesHost = worktreeHost ?? (viewingPending && openWorkspace?.path ? phoneHost(openHostId) : null);
  const worktreeState = useWorktrees(treesHost?.backend ?? null, openWorkspace?.path ?? "", openPane?.id ?? pending?.id ?? "", treesHost !== null && openLink?.status === "online",
    Object.keys(openRoom?.working ?? {}).length > 0, viewingPending ? pending?.tree : openRoom?.cwd);
  const worktrees = worktreeState.listing?.items ?? [];
  /** The pane's own switch moves the thread on screen too, so an Access change right after it names the new folder. */
  const threadTrees: WorktreesState = { ...worktreeState, mountedTo: (cwd) => {
    worktreeState.mountedTo(cwd);
    const paneId = openPane?.id, hostId = openHostId;
    setRoom((current) => current && current.id === paneId && current.hostId === hostId ? { ...current, cwd } : current);
  } };
  const draftTrees = viewingPending ? draftWorktrees(worktrees, openWorkspace?.path ?? "", pending?.tree) : null;
  /** The worktree an existing thread works in. Null in the project's own folder. */
  const threadTree = worktreeHost && !samePath(worktreeState.mounted, openWorkspace?.path ?? "") ? worktrees.find((item) => samePath(item.path, worktreeState.mounted)) ?? null : null;
  const openQueue = openPane ? queued[queueKey(openHostId, openPane.id)] : undefined;
  const queuedRows = openQueue && openLink ? queuedViews(openQueue.items, Object.keys(openRoom?.working ?? {}), openQueue.paused, openQueue.lost,
    (pid) => roomAgentLabel(openRoom, pid), openLink.name) : [];
  const nextTo = openRoom && answerers?.paneId === openRoom.id ? answerers.ids : [];
  const queueing = nextTo.length > 0 && nextTo.every((pid) => pid in (openRoom?.working ?? {}));
  const imageRoster = viewingPending ? pendingAgents : openRoom?.configs ?? [];
  const hasImageDraft = !openChat && draft.files.some(file => isImage(file.name));
  const imageModelRequests = JSON.stringify(hasImageDraft ? imageRoster.flatMap(config =>
    config.backend.kind === "open_ai_compatible" ? [[config.id, apiAccountKey(openHostId, config.backend)]] : []) : []);
  useEffect(() => {
    let live = true;
    const api = phoneHost(openHostId)?.backend;
    for (const [id, key] of JSON.parse(imageModelRequests) as string[][]) {
      const list = openRoom ? api?.roomBotModels?.(openRoom.id, id) : api?.agentBotModels?.(id);
      (list ?? Promise.resolve([])).catch(() => []).then(models => {
        if (live) setApiOffered(all => ({ ...all, [key]: { ...all[key], models } }));
      }).catch(() => {});
    }
    return () => { live = false; };
  }, [openHostId, openRoom?.id, imageModelRequests]);
  const named = mentionTarget(draft.text, imageRoster);
  const listedModel = (b: Extract<ParticipantConfig["backend"], { kind: "open_ai_compatible" }>) =>
    apiOffered[apiAccountKey(openHostId, b)]?.models?.find(m => m.id === b.model);
  const unnamed = imageRoster.filter(p => p.backend.kind !== "open_ai_compatible" || !mediaKind(listedModel(p.backend)));
  const pendingTargets = named === "everyone" ? unnamed.map(p => p.id) : named.length ? named : unnamed.slice(0, 1).map(p => p.id);
  const imageRouteReady = viewingPending || (openRoom && answerers?.paneId === openRoom.id && answerers.hostId === openHostId && answerers.typed === typed);
  const imageNotice = !hasImageDraft ? null : !imageRouteReady ? checkingImages
    : !viewingPending && answerers?.error ? { blocked: true, text: answerers.error }
    : imageInputNotice(viewingPending ? pendingTargets : nextTo, imageRoster, b =>
      apiOffered[apiAccountKey(openHostId, b)]?.models ? listedModel(b) : null);
  const sendGate = botSendGate(openLink ? threadSend(links, openLink.id, draft.text, draft.files.length) : { enabled: false, reason: "This thread's machine isn't paired with this phone." }, viewingPending ? pendingAgents.length : room?.participants.length ?? 0);
  const tints = hostTints(machines.filter((machine) => machine.kind === "server").map((machine) => machine.id));
  const machineIcon = (hostId: string, size = 16) => hostId === "local"
    ? <span className="ph-host-icon" title={linkOf(hostId)?.name}><Laptop size={size} /></span>
    : <span className="ph-host-icon" style={{ color: tints.get(hostId) ?? "var(--brand-cyan)" }} title={linkOf(hostId)?.name}><Globe size={size} /></span>;
  /** One row per machine for a project that isn't saved yet: pick its folder there, and `onPick`'s action follows. */
  const newProjectRows = (detail: string, onPick: (hostId: string) => void) => <>
    <p className="ph-label ph-new-project-label">New project</p>
    {links.map((link) => (
      <button key={link.id} type="button" className="ph-srow" disabled={link.status !== "online"} onClick={() => onPick(link.id)}>
        <span className="ph-srow-icon"><Plus size={18} /></span>
        <span className="ph-grow">
          <strong>Choose a folder on {link.name}</strong>
          <small>{link.status === "online" ? detail : downLine(link)}</small>
        </span>
        {machineIcon(link.id)}
      </button>
    ))}
  </>;
  const started = Boolean(openPane && (openPane.assistantTaskId || (room && room.id === openPane.id ? room.messages.length : 0) > (openPane.fork?.at ?? 0) || openPane.activeAt));
  const inChat = tab === "threads" && openId !== null && (openPane !== null || viewingPending) && openWorkspace !== null && openLink !== null;
  const fromAlfred = backReturnsToAlfred(threadFromAlfred.current, openId, openHost, openPane?.id);
  const showAlfredConversation = tab === "alfred" && Boolean(personal?.assistant || personal?.problem);
  const projectChanges = usePhoneProjectChanges({
    active: showAlfredConversation && !alfredEditor && !personal?.offline && !phoneActionsOpen && !questionLink,
    record:personal?.assistant, hosts:() => hostsRef.current, rows: taskRows, registry:visibleAssistantRegistry,
  });
  const replyingToWorker = tab === "alfred" && !!questionLink && !questionLink.choice;
  useBackLayer(() => setQuestionLink(null), replyingToWorker && !alfredEditor);
  const covered = phoneActionsOpen || shared !== null || chatSheet !== null || composerOpen || sheet !== null || menu !== null || ask !== null || browse !== null || botSheet !== null || pairing !== null || assistantWorkspaceId !== null || agentSheet !== null || worktreesOpen || subThreadPick !== null;
  useEffect(() => {
    if (!phoneLaunch) return;
    if (covered || alfredEditor || replyingToWorker) {
      if (phoneLaunch !== "blocked") setPhoneLaunch(phoneLaunch === "actions" && phoneActionsOpen ? null : "blocked");
      return;
    }
    if (phoneLaunch === "blocked") {
      if (notice) return;
      setPhoneLaunch(null);
      setNotice("Another screen was open, so Deck didn’t switch views. Try the shortcut or widget again.");
      return;
    }
    setPhoneLaunch(null);
    openAlfred();
    if (phoneLaunch === "actions") setPhoneActionsOpen(true);
  }, [phoneLaunch, covered, alfredEditor, replyingToWorker, phoneActionsOpen, notice, setNotice, openAlfred]);
  useBackLayer(() => setRunnerDiff(null), runnerDiff !== null);
  useBackLayer(() => setAssistantWorkspaceId(null), Boolean(assistantWorkspace && assistantWorkspaceHost));
  const backHandlerRef = useRef<() => void>(() => {});
  backHandlerRef.current = () => {
    const action = resolveBackAction({
      keyboardOpen: typeof document !== "undefined" && document.documentElement.hasAttribute("data-keyboard"),
      layerOpen: backLayers.open,
      inChat,
      tab,
      terminalViewing,
      financePage,
    });
    switch (action) {
      case "dismiss-keyboard":
        (document.activeElement as HTMLElement | null)?.blur?.();
        return;
      case "close-layer": backLayers.closeTop(); return;
      case "close-chat": {
        const returnToAlfred = fromAlfred;
        setOpenId(null);
        setSheet(null);
        setQuestionLink(null);
        threadFromAlfred.current = null;
        if (returnToAlfred) {
          setTab("alfred");
        }
        return;
      }
      case "tab-computer": setTab("computer"); return;
      case "tab-machine-or-machines": setTab(selectedMachine ? "machine" : "machines"); return;
      case "tab-machines": setTab("machines"); return;
      case "tab-settings": setTab("settings"); return;
      case "tab-settings-return": setTab(settingsReturn.current); return;
      case "tab-machines-return": setOpenId(null); setSheet(null); setTab(machinesReturn.current); return;
      case "terminal-home": setTerminalHomeSignal((n) => n + 1); return;
      case "finance-home": setFinancePage("home"); return;
      case "tab-more": setTab("more"); return;
      case "minimize": void App.minimizeApp().catch(() => {}); return;
    }
  };
  useEffect(() => {
    if (!Capacitor.isNativePlatform() || Capacitor.getPlatform() !== "android") return;
    const handle = App.addListener("backButton", () => backHandlerRef.current());
    return () => { void handle.then((listener) => listener.remove()).catch(() => {}); };
  }, []);
  const cardHostId = openRoom && cardHost && cardConnection?.status.kind === "connected"
    && !openChat?.movedTo && !openChat?.promotedTo && !openChat?.trashedAt && !openChat?.archived
    ? JSON.stringify([isPaired(cardHost.machine) ? cardHost.machine.hostEndpointId : cardHost.machine.id, cardConnection.status.hostId]) : undefined;
  // Settings and Machines sit above a tab, so the tab they were opened from stays lit.
  const inMachinesFlow = tab === "machines" || tab === "machine" || tab === "computer" || tab === "app-permissions";
  const shownTab = inMachinesFlow ? machinesReturn.current : tab;
  const litTab = shownTab === "settings" || shownTab === "appearance" || shownTab === "log" ? settingsReturn.current : shownTab;
  // Agents, Code, Library, Code Review, Usage and Finance open from More, so More stays lit on them.
  const inMore = litTab === "more" || litTab === "agents" || litTab === "code" || litTab === "library" || litTab === "review" || litTab === "usage" || litTab === "finance";
  const moreAttention = terminalNeedsAnswer || reviewAttention;
  const selectedMachine = selectedMachineId ? machines.find((item) => item.id === selectedMachineId) ?? null : null;
  const selectedHost = selectedMachine ? phoneHost(selectedMachine.id) : null;
  const selectedLink = selectedMachine ? linkOf(selectedMachine.id) : null;
  const selectedOnline = selectedLink?.status === "online";
  const ucu = usePhoneComputerStatus(tab === "machine" || tab === "computer" || tab === "app-permissions" ? selectedHost : null, selectedOnline);
  useEffect(() => {
    if ((tab === "machine" || tab === "computer" || tab === "app-permissions") && !selectedMachine) setTab("machines");
  }, [tab, selectedMachine]);
  const menuPane = menu && (menu.kind === "thread" || menu.kind === "rename" || menu.kind === "bots" || menu.kind === "artifacts" || menu.kind === "delete" || menu.kind === "fork") ? panes.find((pane) => pane.id === menu.id && (!menu.hostId || sessionHost(pane) === menu.hostId)) ?? null : null;
  // A Bots sheet that can't show (thread closed or its room not loaded) must not leave the screen covered.
  const botsStale = menu?.kind === "bots" && !(menuPane && openRoom && openRoom.id === menuPane.id && openRoom.hostId === sessionHost(menuPane));
  useEffect(() => { if (botsStale) setMenu(null); }, [botsStale]);
  // Same for a thread menu whose thread isn't in the Mac's saved list: it would cover the screen with no sheet.
  const menuLost = (menu?.kind === "thread" || menu?.kind === "rename" || menu?.kind === "artifacts" || menu?.kind === "delete" || menu?.kind === "fork") && !menuPane;
  useEffect(() => { if (menuLost) setMenu(null); }, [menuLost]);
  const workerTrash = trashRows(catalog).filter(row => row.assistantTaskId);
  const [trashBusy, setTrashBusy] = useState(false);
  async function changeWorkerTrash(row: ChatEntry, trashed: boolean) {
    const host = phoneHost(row.hostId);
    if (!host || trashBusy) return;
    const current = findRoom(catalogRef.current, row.hostId, row.id);
    if (!row.assistantTaskId || row.assistantTaskId !== current?.assistantTaskId || !!current.trashedAt === trashed ||
        !host.supports(WORKER_THREADS) || host.tier !== "full") return setNotice("Refresh this thread on the project machine.");
    setTrashBusy(true);
    try {
      const updated = await setThreadTrashed(host.backend, current, trashed, host.connection.get().status.kind === "connected");
      if (!hostsRef.current.includes(host)) return;
      setCatalog(list => withRoom(list, row.hostId, host.machine.name, updated));
      if (trashed && openPaneRef.current === queueKey(row.hostId, row.id)) setOpenId(null);
      setMenu(null);
      setNotice(trashed ? "Moved to Trash. Restore it from Threads." : "Restored to the project.");
      void refreshChats(row.hostId).catch(() => {});
    } catch (error) { setNotice(words(error)); }
    finally { setTrashBusy(false); }
  }
  const menuProject = menu?.kind === "project" ? workspaces.find((workspace) => workspace.id === menu.id) ?? null : null;
  const askTarget = ask ? workspaces.find((workspace) => workspace.id === ask.workspaceId) ?? null : null;

  const callSlot = usePhoneCallSlot({ voice: phoneVoice, hostId: openHostId, roomId: openPane?.id ?? "" });
  const callWho: PhoneVoiceWho = (id) => (openRoom ? openRoom.participants : []).find((p) => p.id === id)?.look;
  const alfredCallSlot = usePhoneCallSlot({ voice: phoneVoice, hostId: alfredHostRoute ?? "", roomId: alfredRoomId });
  const alfredCallWho: PhoneVoiceWho = (id) => id === personalRef?.assistantId
    ? { seed: alfredLook?.seed ?? alfredFallback.seed, color: alfredLook?.color ?? alfredFallback.color, avatar: alfredAvatar }
    : undefined;
  const alfredCall = alfredHost && alfredHostRoute && personalRef &&
    (alfredCallSlot.live || (alfredBackend && personal?.sendRequest && personal.cancelReply && phoneVoice.canCall(alfredHostRoute)));
  const voiceState = phoneVoice.controller.getState();
  const activeCall = !["off", "error", "setup"].includes(voiceState.status) ? voiceState.scope : undefined;
  const activeAssistantCall = activeCall?.roomId.startsWith("assistant:") ? activeCall : undefined;

  // ---- What the chat screens show ----------------------------------------------------------------
  const chatState = delivery.snapshot();
  const outboxOf = (row: ChatEntry) => chatState.chats[chatIdFor(row.hostId, row.id)]?.outbox ?? [];
  const listedChats = chatRows(chatView, chatsArchived);
  const showChats = listedChats.rows.length > 0 || listedChats.archivedCount > 0 || chatMachines.some((item) => item.chats);
  const chatList = showChats ? <ChatRows rows={listedChats.rows} archivedCount={listedChats.archivedCount} showArchived={chatsArchived} folded={chatsFolded} now={Date.now()}
    machines={chatMachines} machineIcon={machineIcon}
    waiting={(row) => outboxOf(row).filter((item) => item.state !== "delivered").length} working={(row) => busy[queueKey(row.hostId, row.id)]?.length ?? 0}
    onFold={() => setChatsFolded((now) => !now)} onOpen={openChatRow} onMenu={(row) => { setOpenId(null); setChatSheet({ kind: "menu", hostId: row.hostId, id: row.id }); }}
    onArchived={() => setChatsArchived((now) => !now)} /> : null;
  const fromChats = Object.entries(chatView.hosts).map(([hostId, host]) => ({
    hostId, name: linkOf(hostId)?.name ?? host.name,
    rows: promotedWork(chatView, hostId)
      .filter(row => !row.assistantTaskId && !panes.some(pane => pane.id === row.id && sessionHost(pane) === hostId))
      .map((row) => (
      <WithPull key={row.id} pull={threadPulls ? row.pr : undefined}><button type="button" className="ph-tl-thread" onClick={() => openChatRow(row)}
        onContextMenu={(event) => { event.preventDefault(); setChatSheet({ kind: "work-menu", hostId: row.hostId, id: row.id }); }}>
        <span className="ph-tl-l1"><span className="ph-tl-name">{row.title}</span><span className="ph-tl-age">{row.updatedAt ? ageWords(Date.now() - row.updatedAt) : "New"}</span></span>
        {threadPulls && row.pr && <PullMark pull={row.pr} />}
        <span className="ph-tl-l2"><span className="ph-tl-where">{row.promotedFrom ? "From a chat · " : "Work · "}{row.folderName ?? row.cwd}</span></span>
      </button></WithPull>
    )),
  })).filter((item) => item.rows.length > 0);
  /** The chat a sheet acts on: the one it was opened for from the list, else the open chat. */
  const sheetChat = chatSheet?.hostId && chatSheet.id ? findRoom(chatView, chatSheet.hostId, chatSheet.id) : openChat;
  const sheetRights = sheetChat ? rightsOf(sheetChat.hostId) : null;
  /** The room on screen, when it is this chat on this machine. */
  const roomFor = (row: Pick<ChatEntry, "hostId" | "id">) => room && room.id === row.id && room.hostId === row.hostId ? room : null;
  const chatBots = (row: ChatEntry): ParticipantConfig[] => roomFor(row) ? roomFor(row)!.configs
    : row.bots.map((bot) => ({ id: bot.id, display_name: bot.name, backend: { kind: "scripted", lines: [] }, persona: "", access: "read", effort: null }));
  const openChatId = openChat ? chatIdFor(openChat.hostId, openChat.id) : null;
  const [anywayAsk, setAnywayAsk] = useState<string | null>(null);
  const chatOnline = openChat ? linkOf(openChat.hostId)?.status === "online" : false;
  const openRights = openChat ? rightsOf(openChat.hostId) : null;
  const chatGate = (() => {
    if (!openChat) return { enabled: false, reason: "" };
    if (!linkOf(openChat.hostId)) return { enabled: false, reason: "This chat's machine isn't paired with this phone." };
    // Offline, a message waits on the phone unless the phone already knows the machine would refuse it;
    // a connected machine that can't take it says why now.
    if (chatOnline && openRights && !openRights.post) return { enabled: false, reason: openRights.postWhy };
    if (!chatOnline && openRights && !openRights.queue) return { enabled: false, reason: openRights.queueWhy };
    if ((roomFor(openChat)?.participants.length ?? openChat.bots.length) === 0) return { enabled: false, reason: "This chat has no agents yet. Add one from Agents in the ⋯ menu." };
    return { enabled: draft.text.trim().length > 0, reason: "" };
  })();
  const backupMachine = openChat && !chatOnline ? chatMachines.find((item) => item.id !== openChat.hostId && item.chats && item.status === "online") ?? null : null;
  const chatExtras: ChatThreadExtras | undefined = openChat && openChatId ? {
    banner: <>
      {openChat.promotedTo && (
        <div className="ph-banner" role="status">
          <strong>Continued as a Work thread</strong>
          <p>Same agents, now with a folder. This chat stays as it was.</p>
          <div className="ph-banner-actions"><button type="button" onClick={() => openChatRow({ hostId: openChat.hostId, id: openChat.promotedTo! })}>Open Work thread</button></div>
        </div>
      )}
      {!chatOnline && openLink && (() => {
        const waiting = (chatState.chats[openChatId]?.outbox ?? []).filter((item) => item.state === "unsent").length;
        return (
          <div className={`ph-banner warn${openLink.problem ? " bad" : ""}`} role="status">
            <strong>{openLink.problem ? `${openLink.name} can't connect` : `${openLink.name} is reconnecting`}</strong>
            {openLink.problem && <p>{openLink.problem}</p>}
            <p>{waiting ? `${waiting} ${waiting === 1 ? "message" : "messages"} waiting on this phone. They send by themselves when it's back.` : "You can keep typing. Messages wait on this phone and send when it's back."}</p>
            <div className="ph-banner-actions">
              {!openLink.problem && <button type="button" onClick={() => phoneHost(openLink.id)?.connection.retryNow()}>Retry now</button>}
              {backupMachine && <button type="button" onClick={() => { moveChat(openChat, backupMachine.id).catch((error) => setNotice(words(error))); }}>Send with {backupMachine.name} instead</button>}
            </div>
          </div>
        );
      })()}
    </>,
    outbox: chatOutboxRows(chatState.chats[openChatId], {
      hostId: openChat.hostId, room: openChat.id, online: chatOnline, confirming: anywayAsk, sendWhy: openRights?.postWhy ?? "",
      shown: new Set(roomFor(openChat)?.messages.flatMap((message) => message.clientMessageId ? [message.clientMessageId] : []) ?? []),
    }),
    onRetry: (id) => { delivery.retry(openChatId, id).catch((error) => setNotice(words(error))); },
    onTakeBack: (id) => {
      const key = openKey;
      if (!key) return;
      let taken: { text: string; skills: string[] };
      try { taken = delivery.takeBack(openChatId, id); } catch (error) { setNotice(words(error)); return; }
      setDrafts((all) => ({ ...all, [key]: giveBack(all[key] ?? emptyDraft(), { text: splitTldr(taken.text).text, files: [], ...(taken.skills.length ? { skills: taken.skills } : {}) }) }));
    },
    onSendAnyway: (id) => {
      if (anywayAsk !== id) { setAnywayAsk(id); return; }
      setAnywayAsk(null);
      delivery.sendAnyway(openChatId, id, { acknowledgeDuplicateRisk: true }).catch((error) => setNotice(words(error)));
    },
  } : undefined;
  /** Every message a chat sends, typed or not, goes through the phone's outbox to the machine the chat
   *  lives on now. Null when it can't be sent, with the reason shown. */
  function enqueueChat(row: ChatEntry, body: string, targets: string[], skills: string[] = []): { chatId: string; messageId: string } | null {
    // Everything except an empty box stops a send; the box is checked by Send itself.
    if (chatGate.reason) { setNotice(chatGate.reason); return null; }
    const route = chatRoute(delivery.snapshot(), row.hostId, row.id);
    // The screen follows a move on the next render; until then nothing is sent from the old one.
    if (route.moved) { setNotice(`This chat moved to ${chatMachine(route.hostId).name}. Send again there.`); return null; }
    const chatId = route.chatId;
    if (!delivery.snapshot().chats[chatId]) { setNotice(`Open this chat once while ${chatMachine(row.hostId).name} is connected, then send.`); return null; }
    if (promoteHolds(readPromoteTickets(localStorage), row.hostId, row.id, row.promotedTo)) { setNotice(row.promotedTo ? "This chat moved to a Work thread. Carry on there." : "This chat is moving to a Work thread. Finish the move or start over, then send."); return null; }
    try { return { chatId, messageId: delivery.enqueue(chatId, body, targets, skills) }; } catch (error) { setNotice(words(error)); return null; }
  }
  /** Send from a chat: the message goes into the phone's outbox first, so the box can clear and nothing is lost. */
  function sendChat(row: ChatEntry) {
    const id = openKey;
    if (!id || !chatGate.enabled) { if (chatGate.reason) setNotice(chatGate.reason); return; }
    const sent = draftFor(id);
    // Chats on the phone run no /commands yet; one must not reach the bots as a message.
    const parsed = parseComposer(sent.text.trim());
    if ("command" in parsed) { setNotice(chatCommandRefusal(parsed.command)); return; }
    const sentQuotes = quotes[id] ?? [];
    const sentSkills = [...(sent.skills ?? [])];
    const body = withTldr(outgoingText(postable(sent.text), sentQuotes, roomFor(row)?.participants ?? []), tldrOf(id));
    const queued = enqueueChat(row, body, [], sentSkills);
    if (!queued) return;
    const { chatId, messageId } = queued;
    stick(true);
    setDrafts((all) => ({ ...all, [id]: { text: (all[id]?.text ?? "") === sent.text ? "" : all[id]?.text ?? "", files: [], skills: (all[id]?.skills ?? []).filter((skillId) => !sentSkills.includes(skillId)) } }));
    if (sentQuotes.length) setQuotes((all) => ({ ...all, [id]: (all[id] ?? []).filter((quote) => !sentQuotes.includes(quote)) }));
    setNotice("");
    // Optimistically preview a local title while the host commits the instant
    // title and upgrades it to an AI short title via thread-catalog-changed.
    if (row.title === "New chat" && !row.titleExplicit) {
      const preview = chatTitle(sent.text);
      if (preview !== "New chat") {
        setCatalog((current) => withRoom(current, row.hostId, chatMachine(row.hostId).name, { ...row, title: preview }));
      }
    }
    delivery.send(chatId, messageId).catch((error) => setNotice(words(error)));
  }
  // Keep notices and Undo in the header area, above the content on every tab.
  const feedback = (
    <>
      {shareUndo && !shared && (
        <div className="ph-feedback ph-undo" role="status">
          <span>Shared note removed.</span>
          <button type="button" onClick={undoDropShared}>Undo</button>
        </div>
      )}
      {projectUndo && (
        <div className="ph-feedback ph-undo" role="status">
          <span>{projectUndo.name} removed.</span>
          <button type="button" onClick={() => undoRemoveProject()}>Undo</button>
        </div>
      )}
      {kickUndo && kickUndo.room.id === openPane?.id && kickUndo.room.hostId === openHostId && (
        <div className="ph-feedback ph-undo" role="status">
          <span>{kickUndo.error ?? `${kickUndo.config.display_name} was kicked.`}</span>
          <button type="button" disabled={kickUndo.pending} onClick={() => void undoKick()}>Undo</button>
        </div>
      )}
      {notice && (
        <div className="ph-feedback">
          <span role="status">{notice}</span>
          <button type="button" className="ph-icon" aria-label="Dismiss" onClick={() => setNotice("")}><X size={16} /></button>
        </div>
      )}
    </>
  );
  return <ReasoningIconContext.Provider value={reasoningIcon}>
    <div className="ph-app" data-rev={tick} data-chip-style={chipStyle}>
      <div className="phone-frame">
        {!inChat && !showAlfredConversation && tab !== "review" && (
          <header className="ph-head" inert={covered}>
            {tab === "app-permissions"
              ? <BackButton label="Unified Computer Use" onClick={() => setTab("computer")} />
              : tab === "computer"
              ? <BackButton label={selectedMachine?.name ?? "Machines"} onClick={() => setTab(selectedMachine ? "machine" : "machines")} />
              : tab === "machine"
              ? <BackButton label="Machines" onClick={() => setTab("machines")} />
              : tab === "appearance" || tab === "log"
              ? <BackButton label="Settings" onClick={() => setTab("settings")} />
              : tab === "settings"
              ? <BackButton label={tabName(settingsReturn.current)} onClick={() => setTab(settingsReturn.current)} />
              : tab === "machines"
              ? <BackButton label={tabName(machinesReturn.current)} onClick={() => { setOpenId(null); setSheet(null); setTab(machinesReturn.current); }} />
              : tab === "code" && terminalViewing
              ? <BackButton label="Code" onClick={() => setTerminalHomeSignal((n) => n + 1)} />
              : tab === "finance" && financePage !== "home"
              ? <><BackButton label="Finance" onClick={() => setFinancePage("home")} /><h1 className="ph-head-title">{financePage === "net-worth" ? "Net worth" : "Spending"}</h1></>
              : tab === "agents" || tab === "library" || tab === "code" || tab === "usage" || tab === "finance"
              ? <><BackButton label="More" onClick={() => setTab("more")} /><h1 className="ph-head-title">{tabName(tab)}</h1></>
              : <h1 className="ph-large"><img className="ph-mark" src="/branding/mark.svg" alt="" width="26" height="26" />{tabName(tab)}</h1>}
            <span className="ph-head-actions">
              {tab === "finance" && <button type="button" className="ph-icon ph-fin-toggle" aria-pressed={showFinanceBalances} aria-label={showFinanceBalances ? "Hide balances" : "Show balances"} onClick={toggleFinanceBalances}>{showFinanceBalances ? <Eye size={20} /> : <EyeOff size={20} />}</button>}
              {tab === "threads" && <button type="button" className="ph-icon" aria-label="New chat or thread" onClick={() => { setQuery(""); setChatSheet({ kind: "new" }); }}><Plus size={22} /></button>}
              {/* Machines is part of Settings, so it has no way back into Settings of its own. */}
              {tab !== "settings" && tab !== "appearance" && tab !== "log" && !inMachinesFlow && <button type="button" className="ph-icon" aria-label="Settings" onClick={() => { settingsReturn.current = tab; setTab("settings"); setOpenId(null); }}><Settings size={20} /></button>}
            </span>
          </header>
        )}
        {!inChat && feedback}
        {tab === "alfred" ? (
          <main className="ph-alfred" inert={covered}>
            {questionLink && !linkedWorkerHost && <div className="ph-question-route" role="status">
              Connecting to the worker thread… <button type="button" onClick={() => setQuestionLink(null)}>Dismiss</button>
            </div>}
            {sharedUnavailable ? <UnavailableAlfred collection={personalCollection} phone hasSharedItems={key => shareDrafts.hasDraftFor(key)}
              onOpen={ref => { personalCollection.select(ref); openAlfred(); }} onClose={() => setTab("agents")} />
            : showAlfredConversation ? <ApexAgentAll localExchange={projectChanges.exchange}
              thinkingIndicator={thinkingIndicator}
              onAlfredThread={openAlfredThread} onAlfredSettings={openAlfredEditor}
              phoneReply={replyingToWorker && questionLink && linkedWorkerHost && !alfredEditor ? <AlfredWorkerReply
                key={JSON.stringify([linkedWorkerHost.machine.id, linkedWorkerHost.connection.get().revision, linkedWorkerHost.connection.get().seenAt, questionLink])}
                host={linkedWorkerHost} target={questionLink} onClose={message => {
                  if (notificationTarget.current !== questionLink) return;
                  setQuestionLink(null);
                  if (message) setNotice(message);
                }} /> : null}
              phone phoneTab phoneCovered={covered || replyingToWorker} phoneVoiceBusy={Boolean(activeCall)} key={personal?.draftKey ?? 'legacy'} draftKey={personal?.draftKey} assistantAvatar={alfredAvatar}
              alfredAvatarActions={{
                onPhoneActions: hasPhoneActions() ? () => setPhoneActionsOpen(true) : undefined,
                modern: !!personal?.home,
                computers: alfredComputers({
                  paired: links.map(link => {
                    const host = phoneHost(link.id);
                    const status = host?.connection.get().status;
                    return {
                      id: link.id,
                      name: link.name,
                      status: link.status,
                      connectedHostId: status?.kind === "connected" ? status.hostId : undefined,
                      knownHostId: (host ? knownHostIds.current.get(host) : undefined) ?? macHostIds[link.id],
                    };
                  }),
                  homeRouteId: alfredHostRoute || undefined,
                  assistantHostId: personal?.assistant?.hostId,
                  assistantHostName: personal?.hostName,
                  assistantOffline: personal?.offline,
                  linkedMachines: personal?.assistant?.machines,
                }),
                homeRouteId: alfredHostRoute || undefined,
                showHostName: links.length > 1,
                startsOnAlfred,
                onToggleStartScreen: toggleAlfredStartScreen,
                onEdit: openAlfredEditor,
              }}
              phoneAssistantBackend={alfredBackend}
              phoneCall={alfredCall && alfredHost && alfredHostRoute ? {
                ...alfredCallSlot,
                onVisibility: setAlfredCallVisible,
                onReturn: alfredCallReturn && alfredCallReturn === personal?.draftKey ? () => setAlfredCallReturn(null) : undefined,
                render: (button, disabled, header, banner) => <VoiceCall voice={phoneVoice} hostId={alfredHostRoute} roomId={alfredRoomId} who={alfredCallWho}
                  machine={alfredHost.machine.name} link={alfredHost.voice} canSetUp disabled={disabled} Sheet={Sheet} button={button} header={header} banner={banner} inHeaderBanner/>,
              } : undefined}
              workspaces={workspaces} delegatedTasks={handoffTasks} decisionBackendForTask={task => { const row = delegatedDecisionRow(taskRows, task, personalRef); return row && phoneHost(row.routeHostId)?.supports("phone_thread_git_v1") ? phoneTaskBackend(row, taskHosts) : null; }}
              offlineWorkspaceIds={assistantProjects.filter(project => project.link?.status !== 'online' || !project.allowed || !!assistantRegistryErrors[project.workspace.id]).map(project => project.workspace.id)}
              monitors={[]} personal={personal}
              onSubmitPersonalDraft={!personal ? undefined : async (text, design) => {
                if (projectChanges.exchange && isWorkAnswer(text) && personal.workQuestion)
                  throw new Error("Ask what needs approval before answering. Viewing changes does not approve them.");
                projectChanges.clear();
                const key = personal.draftKey;
                const sent = key ? heldAlfredShares.current.get(key) : undefined;
                if (personal.queueMessage) await personal.queueMessage(text, design, sent);
                else {
                  await personal.send(text, design);
                  if (sent?.length) void shareDrafts.finish(sent);
                }
                if (key && sent && heldAlfredShares.current.get(key) === sent) heldAlfredShares.current.delete(key);
              }}
              serverStatusByLane={{ personal: 'Use Connections for integrations; direct tool commands are unavailable here.' }}
              onReply={async () => {}} onMutate={async () => {}}
              onReact={(laneId, messageId, emoji, enabled) => laneId === 'personal' && personal ? personal.react(messageId, emoji, enabled) : Promise.reject(new Error('That assistant lane is unavailable.'))}
              saveAttachment={async (laneId, name, bytes) => {
                if (laneId !== 'personal' || !personal?.assistant || personal.offline) throw new Error('The personal assistant host is unavailable.');
                return personal.saveAttachment(name, bytes);
              }}
              pickFolderUnavailableReason="Folder selection is unavailable on this phone."
              onSetUp={() => {}} onClose={() => setTab(alfredReturn.current)}
            /> : <div className="ph-empty">
              {machines.length === 0 ? <>
                <p>Pair a machine to open Alfred.</p>
                <button type="button" className="primary" onClick={() => { machinesReturn.current = "alfred"; setTab("machines"); }}>Pair a machine</button>
              </> : setupHomes.length > 0 ? <>
                <p>Create an assistant on a paired machine.</p>
                {chooseAlfredHome && setupHomes.length > 1 ? <div className="ph-list" aria-label="Choose a machine">
                  {setupHomes.map(home => <button type="button" className="ph-srow" key={home.routeId}
                    onClick={() => { setChooseAlfredHome(false); setAlfredEditor(home); }}>{home.name}</button>)}
                </div> : <button type="button" className="primary" onClick={() => {
                  if (setupHomes.length === 1) setAlfredEditor(setupHomes[0]);
                  else setChooseAlfredHome(true);
                }}>Set up Alfred</button>}
              </> : links.some(link => link.status === "connecting") || personalCollection.hosts.length === 0 ? (
                <p role="status">Looking for your assistants…</p>
              ) : <>
                <p>Set up an assistant in Agents or check its connection.</p>
                <button type="button" className="primary" onClick={() => setTab("agents")}>Open Agents</button>
              </>}
            </div>}
            {!covered && !alfredEditor && personalCollection.unavailableQueues?.length > 0 &&
              <PhoneOfflineQueue key={JSON.stringify(personalCollection.unavailableQueues.map(queue => queue.ref))}
                queues={personalCollection.unavailableQueues} />}
          </main>
        ) : inChat && openWorkspace && openLink ? (
          <MediaPinContext.Provider value={openPane && !openChat ? pinFor(openHostId, openPane.id) : null}>
          <ThreadView
            call={!openChat && openPane && phoneVoice.canCall(openHostId) && phoneHost(openHostId) ? (button: boolean) => <VoiceCall voice={phoneVoice} hostId={openHostId} roomId={openPane.id} who={callWho} button={button} addressed={answerers?.paneId===openPane.id?answerers.ids:null} machine={openLink.name} link={phoneHost(openHostId)!.voice} canSetUp={true} disabled={openLink.status!=='online'} Sheet={Sheet} /> : undefined}
            suggestionHost={supportsSuggestions && !viewingPending ? suggestionHost : null}
            feedback={!worktreesOpen && feedback}
            onDecisionResult={setNotice}
            gitActions={!supportsSuggestions && gitHost && openPane && openLink.status === "online" && gitHost.supports("phone_thread_git_v1") &&
              <PhoneThreadGit key={queueKey(openHostId, openPane.id)} cacheKey={queueKey(openHostId, openPane.id)} backend={gitHost.backend} room={openPane.id} onReceipt={seq => { const key = queueKey(openHostId, openPane.id); setGitReceipt(old => old?.key === key && old.seq === seq ? old : seq === null ? null : {key, seq}); }} />}
            gitReceiptSeq={openPane && gitReceipt?.key === queueKey(openHostId, openPane.id) ? gitReceipt.seq : null}
            callSlot={callSlot}
            title={openPane?.title ?? "New thread"}
            draftThread={viewingPending}
            emptyWorkerThread={!!openRoom?.assistantTaskId && openRoom.participants.length === 0}
            project={openChat ? "Chat" : openWorkspace.name}
            machine={openLink.name}
            path={openPath}
            worktree={threadTree && worktreeName(threadTree)}
            startIn={draftTrees?.label ?? null}
            kind={openLink.kind}
            link={openLink}
            cardHostId={cardHostId}
            cardSessionFresh={Boolean(cardSession && openRoom?.cardSession === cardSession && !openRoom.stale)}
            cardEpoch={cardSession ?? ""}
            hostIcon={machineIcon(openLink.id, 15)}
            started={started}
            messages={openRoom ? openRoom.messages : []}
            loaded={openRoom !== null}
            load={!viewingPending && openPane && threadLoad?.key === queueKey(openHostId, openPane.id) ? threadLoad : null}
            stale={openRoom?.stale === true}
            onRetryLoad={() => retryThreadLoad.current()}
            compaction={openRoom ? openRoom.compaction : null}
            approvals={openRoom ? openRoom.approvals : []}
            participants={viewingPending ? pendingAgents.map(toPerson) : openRoom ? openRoom.participants : []}
            formerParticipants={viewingPending ? undefined : openRoom?.formerParticipants}
            mentionPeople={!viewingPending && !openChat && openRoom ? copiesUnderOriginals(openRoom.participants) : undefined}
            toIds={openRoom && answerers?.paneId === openRoom.id ? answerers.ids : null}
            crewShut={viewingPending ? false : crewShut}
            chipStyle={chipStyle}
            replyNames={replyNames}
            modelName={(id, model) => {
              const config = openRoom?.configs.find((item) => item.id === id);
              const backend = config?.backend;
              const groups = !config || !openLink ? [] : botGroups(config, backend?.kind === "agent" ? offered[`${openLink.id}:${backend.tool}`] ?? [] : [], backend?.kind === "open_ai_compatible" ? apiOffered[apiAccountKey(openLink.id, backend)]?.models ?? [] : []);
              return modelWords(model === undefined ? modelSetting(config) : model, groups);
            }}
            workingPhrases={openPane ? findRoom(catalog, openHostId, openPane.id)?.workingPhrases : undefined}
            thinkingIndicator={thinkingIndicator}
            onCrew={foldCrew}
            onBots={() => { if (viewingPending) setMenu({ kind: "draft-bots" }); else if (openPane) { setBotChange(null); setMenu({ kind: "bots", id: openPane.id, hostId: openHostId }); } }}
            swipe={{ next: swipePeek("next"), previous: swipePeek("previous"), place: stripPlace(swipeKeys, openKey ?? null) }}
            onSwipe={swipeTo}
            botOpen={botSheet}
            onBot={(id, pull) => {
              setBotPanel((current) => pull ? { id, pull } : current?.id === id && current.pull?.preview ? null : current);
            }}
            meters={openRoom ? Object.fromEntries(openRoom.configs.map((config) => {
              const provider = planProvider(config);
              return [config.id, pillMeter(provider, openRoom.fill[config.id], planOf(openRoom.plans, provider, planModel(config)), new Date())];
            })) : {}}
            to={openRoom && answerers?.paneId === openRoom.id
              ? recipientName({ targets: answerers.ids, roster: openRoom.participants.map((p) => ({ id: p.id, name: p.display_name })), policy: openRoom.policy })
              : null}
            working={openRoom ? openRoom.working : {}}
            progress={openRoom?.progress ?? {}}
            paneId={openPane?.id ?? ""}
            stepsIndex={openPane && savedSteps?.id === openPane.id && savedSteps.hostId === openHostId ? savedSteps.index : null}
            loadedSteps={loadedSteps.current}
            loadSteps={async (seq) => {
              const host = phoneHost(openHostId);
              if (!host || !openPane) return null;
              const fromPane = openPane.id;
              const from = queueKey(openHostId, fromPane);
              const cache = loadedSteps.current;
              const reply = readReplySteps(await host.backend.roomSteps(fromPane, seq));
              // Another thread opened while this was loading, maybe one with the same id on another machine: drop it.
              if (openPaneRef.current !== from || loadedSteps.current !== cache) return null;
              rememberSteps(cache, openPaneRef.current, from, seq, reply);
              return reply;
            }}
            cut={(openKey && cuts[openKey]) || NO_CUTS}
            backgroundCommands={openKey ? bgCommands[openKey] ?? [] : []}
            backgroundHostOffset={bgHostOffset[openHostId] ?? 0}
            onStop={(id) => { void stopBot(id); }}
            onStopBackground={(id) => { void stopBackground(id); }}
            holds={openRoom?.holds}
            interrupted={openRoom?.interrupted}
            onRetryInterrupted={async message => {
              const receipt = openRoom?.interrupted?.[message.seq];
              if (!receipt || !openPane || openRoom?.stale || openLink.status !== "online") throw new Error("Reconnect to retry this reply.");
              const queue = queueFor(openPane.id, openLink.id);
              const id = await queue.sendTo(message.text, [receipt.participant], undefined, {
                keepDefault: receipt.keepDefault,
                interactiveAnswers: receipt.interactiveAnswers,
                ...(message.skills?.length ? { skills: message.skills } : {}),
              });
              if (queue.status(id) === "removed") throw new Error("The message could not be sent. Check the thread notice before retrying.");
            }}
            onHoldAction={async (participant, pauseId, action) => {
              const host = phoneHost(openHostId);
              if (!openPane || !host || !openRoom || openRoom.stale || openLink.status !== "online") throw new Error("Reconnect to change this pause.");
              const args = { id: openPane.id, participant, pauseId };
              if (action.kind === "resume") await host.backend.call("room_hold_resume", args);
              if (action.kind === "edit") await host.backend.call("room_hold_edit", { ...args, messageId: action.messageId, text: action.text });
              if (action.kind === "remove") await host.backend.call("room_hold_remove", { ...args, messageId: action.messageId });
            }}
            queued={queuedRows}
            queueing={queueing}
            composerHint={openPane ? jobThreadProps(visibleAssistantRegistry, openPane).composerHint : null}
            steerAsk={steerAsk}
            onSteerAsk={setSteerAsk}
            onSteer={(item) => openPane && steerNow(openPane.id, item)}
            onRetryQueued={item => openPane && queues.current.get(queueKey(openHostId, openPane.id))?.retry(item)}
            onUnqueue={(item) => openPane && unqueue(openPane.id, item)}
            onRemoveQueued={(item) => openPane && queues.current.get(queueKey(openHostId, openPane.id))?.remove(item)}
            onResume={() => openPane && queues.current.get(queueKey(openHostId, openPane.id))?.resume()}
            draft={draft}
            imageNotice={imageNotice?.text}
            gate={openChat ? chatGate : imageNotice?.blocked ? { enabled: false, reason: imageNotice.text } : sendGate}
            sending={sending}
            attaching={reading.some(key => readingBox(key) === openKey)}
            fork={openPane?.fork}
            approvalStays={openPane ? Boolean(approvalStays[openPane.id]) : false}
            other={links.find((link) => link.kind === "server" && link.status === "online" && link.id !== openLink.id) ?? null}
            endRef={endRef}
            onScrolled={(near) => stick(near)}
            places={readingPlaces.current}
            onResized={(chat) => { if (stuckRef.current) chat.scrollTop = chat.scrollHeight; }}
            covered={covered}
            worktreesNeedYou={worktreesShown && copyNeedsYou(worktreeState.listing)}
            backLabel={fromAlfred ? `Back to ${alfredName}` : undefined}
            onBack={() => {
              setOpenId(null);
              setSheet(null);
              setQuestionLink(null);
              threadFromAlfred.current = null;
              if (fromAlfred) {
                setTab("alfred");
              }
            }}
            onMenu={() => { if (openChat) setChatSheet({ kind: "menu" }); else if (openWork) setChatSheet({ kind: "work-menu", hostId: openWork.hostId, id: openWork.id }); else if (openPane) setMenu({ kind: "thread", id: openPane.id, hostId: openHostId }); }}
            pins={openRoom ? openRoom.pins : []}
            pinning={pinning}
            onUnpin={(index) => { if (openPane) changePin(openPane.id, { kind: "unpin", index }); }}
            quotes={openKey ? quotes[openKey] ?? [] : []}
            onQuotes={(next) => { if (openKey) setQuotes((all) => ({ ...all, [openKey]: next })); }}
            actions={viewingPending || !openPane ? undefined : {
              onQuote: (message, part) => { if (openKey) quoteMessage(openKey, message, part); },
              onExplain: (message, part) => explainPart(openPane.id, message, part),
              onCopy: copyMessage,
              onPin: (message) => { if (!stillUpdating()) togglePin(openPane.id, message); },
              onGoBack: (message) => { if (stillUpdating()) return; if (openChat) setNotice("Retry and Revert aren't in chats yet."); else void goBack(openPane.id, message); },
              // A task's thread belongs to its assistant, so it has no Fork; a chat has no folder to fork into.
              onFork: openPane.assistantTaskId || openChat ? undefined : (seq) => {
                if (stillUpdating()) return;
                void forkFrom(openPane, seq);
              },
              onSubThread: canSubThread ? (message, part) => subThreadFromMessage(openPane, message, part) : undefined,
              subThreadAnchors: subThreadBackend?.supports?.(SUB_THREADS_ANCHOR_CAPABILITY) === true,
              subThreadBlocked,
            }}
            goingBack={goingBack}
            onGoingBack={setGoingBack}
            onAnswerGoBack={answerGoBack}
            onDraft={(text) => openKey && setDrafts((all) => { const now = all[openKey] ?? emptyDraft(); return { ...all, [openKey]: { ...now, text } }; })}
            onRemoveFile={(id) => openKey && setDrafts((all) => { const now = all[openKey] ?? emptyDraft(); return { ...all, [openKey]: { ...now, files: now.files.filter((file) => file.id !== id) } }; })}
            mySkills={mySkills}
            onRemoveSkill={(skillId) => openKey && setDrafts((all) => { const now = all[openKey] ?? emptyDraft(); return { ...all, [openKey]: { ...now, skills: (now.skills ?? []).filter((item) => item !== skillId) } }; })}
            onSend={() => { void send(); }}
            onDecide={decide}
            pictures={{
              blocked: pictureBlock({ online: openLink.status === "online", machine: openLink.name }),
              read: readPictureFor(openHostId, openPane?.id ?? ""),
              readMedia: readMediaFor(openHostId, openPane?.id ?? ""),
            }}
            // Questions wait above the composer; next steps follow the reply that offered them, as on the Mac.
            steps={(() => {
              const view = formView(openRoom?.asks, 3);
              return view.kind === "steps" && openRoom ? { offer: view.offer, onStep: (step: NextStep, by: string) => { void sendStep(step, by, { id: openRoom.id, hostId: openRoom.hostId }); } } : null;
            })()}
            form={<QuestionForm phone view={questionOnly(formView(openRoom?.asks))} nameOf={(pid) => roomAgentLabel(openRoom, pid)}
              highlighted={-1} collapsed={false} notice={null} onHighlight={() => {}} onExpand={() => {}}
              onAnswer={(request, answers) => { if (openRoom) void answer(request, answers, { id: openRoom.id, hostId: openRoom.hostId }); }}
              onStep={(step, by) => { if (openRoom) void sendStep(step, by, { id: openRoom.id, hostId: openRoom.hostId }); }}
              onDismiss={() => setRoom((current) => current ? { ...current, asks: { ...current.asks, offer: null } } : current)} />}
            plan={room?.plan ?? false}
            tldr={tldrOf(openKey)}
            onTldr={() => openKey && setTldr(openKey, !tldrOf(openKey))}
            onStopPlanning={() => { void stopPlanning(); }}
            runner={runner} runnerHostOffset={runnerHostOffset} onRunnerAction={onRunnerAction} onRunnerAnswer={(answer) => { void answerRunner(answer); }} onRunnerReview={reviewRunnerChanges}
            runnerSheetOpen={runnerSheet} onRunnerSheet={setRunnerSheetOpen} onRunnerInterval={updateRunnerInterval}
            runnerSetup={runnerStart&&<RunnerStartBar kind={runnerStart.kind} objective={runnerStart.objective} intervalSeconds={runnerStart.interval} onInterval={runnerMode?setRunnerInterval:runnerOffer.reschedule} onCancel={()=>{if(runnerMode)setRunnerMode(null);else runnerOffer.turnDown();}} onStart={()=>startRunner(runnerStart)}/>}

            onRetry={() => phoneHost(openLink.id)?.connection.retryNow()}
            onOpenOther={(hostId) => {
              const pane = panes.find((item) => {
                const workspace = workspaces.find((candidate) => candidate.id === item.workspaceId);
                return item.kind === "chat" && !item.archived && workspace !== undefined && workspaceHost(workspace) === hostId;
              });
              if (pane) openThread(pane.id, hostId);
              else setNotice("That machine has no thread to open.");
            }}
            onSheet={openChat ? (kind) => { if (kind === "where") setChatSheet({ kind: "where" }); } : openSheet}
            onOpenComposer={openComposer}
            onPasteFiles={(files) => readAttachments(openKey ?? openId, files)}
            onOpenLink={(target) => {
              if (isThreadCitationUrl(target)) {
                const parsed = parseThreadCitationLink(target);
                if (parsed) openLinkedThread(parsed);
                else setNotice("Source unavailable.");
                return;
              }
              if (/^https?:/i.test(target)) window.open(target, "_blank", "noopener");
            }}
            startedFrom={openRoom?.startedFrom}
            parentThread={openLinks?.parent}
            subThreads={openLinks?.subThreads}
            onOpenThread={openLinkedThread}
            chat={chatExtras}
          />
          </MediaPinContext.Provider>
        ) : tab === "threads" ? (
          <ThreadList
            chats={chatList}
            fromChats={fromChats}
            sections={sections}
            workspaces={workspaces}
            links={links}
            folded={folded}
            draft={pending && draftVisible(draftFor(pending.id).text, draftFor(pending.id).files.length) ? { ...pending, text: draftFor(pending.id).text } : null}
            waiting={waiting}
            busy={busy}
            watching={watchingBots}
            nameOf={workingName}
            loaded={session !== null}
            showPulls={threadPulls}
            covered={covered}
            now={Date.now()}
            machineIcon={machineIcon}
            onToggle={(key) => setFolded((all) => ({ ...all, [key]: !foldChoice(all, key, key.startsWith("project:") && Boolean(workspaces.find((workspace) => `project:${workspace.id}` === key)?.collapsed)) }))}
            onOpen={openThread}
            onNew={startIn}
            onPick={() => { setQuery(""); setMenu({ kind: "new" }); }}
            onThreadMenu={({ id, workspaceId }) => {
              const pane = panes.find((item) => item.id === id && item.workspaceId === workspaceId);
              if (pane) setMenu({ kind: "thread", id, hostId: sessionHost(pane) });
            }}
            onProjectMenu={(id) => setMenu({ kind: "project", id })}
            onMachines={() => { machinesReturn.current = "threads"; setTab("machines"); }}
            onRetry={(id) => phoneHost(id)?.connection.retryNow()}
            archived={sections.archived.length}
            onArchived={() => setMenu({ kind: "archived" })}
            trash={workerTrash.length > 0 && <button type="button" className="ph-tl-archived" onClick={() => setMenu({ kind: "trash" })}>Trash ({workerTrash.length})</button>}
          />
        ) : tab === "more" ? (
          <PhoneMore voiceBusy={Boolean(activeCall)} hosts={hosts} workspaces={workspaces} agentCount={agentOwner?.profiles.length} onOpenSearchHit={openSearchHit} covered={covered} terminalNeedsAnswer={terminalNeedsAnswer}
            onOpen={(item) => { setTab(item); setOpenId(null); }}
            onCodeHold={() => { setTab("code"); setOpenId(null); setTerminalSwitcherOpen(true); }} />
        ) : tab === "review" ? (
          <PhoneCodeReview hosts={hosts.filter(host => linkOf(host.machine.id)?.status === "online")} workspaces={workspaces} covered={covered}
            onClose={() => setTab("more")} onOpenRoom={(hostId, roomId) => {
              setOpenHost(hostId);
              setOpenId(roomId);
              setTab("threads");
              void refreshChats(hostId).catch(error => setNotice(words(error)));
            }} />
        ) : tab === "usage" ? (
          <PhoneUsage hosts={hosts} links={links} covered={covered} />
        ) : tab === "finance" ? (
          <PhoneFinance hosts={hosts} links={links} covered={covered} showBalances={showFinanceBalances} page={financePage} onPageChange={setFinancePage}
            onAskAgent={(hostId, prompt) => { void askAgentFromFinance(hostId, prompt).catch((error) => setNotice(words(error))); }} />
        ) : tab === "settings" ? (
          <main className="ph-content" inert={covered}>
            <h2>Settings</h2>
            <p className="ph-intro">Preferences for this phone.</p>
            <div className="ph-list">
              <button type="button" className="ph-srow ph-preference" onClick={() => setTab("appearance")}><span className="ph-grow"><strong>Appearance</strong><small>{appearance.current.name} · Themes, glass and colors</small></span><ChevronRight size={15} /></button>
              <button type="button" className="ph-srow ph-preference" onClick={() => { machinesReturn.current = "settings"; setTab("machines"); }}><span className="ph-grow"><strong>Machines</strong><small>Connections, paired devices and machine settings</small></span><ChevronRight size={15} /></button>
              {links.map(link => {
                const host = phoneHost(link.id);
                return link.status === "online" && host?.supports("reply_suggestions_v1") &&
                  <div className="ph-srow ph-preference ph-suggestion-setting" key={link.id}>
                    <ReplySuggestionsSetting backend={host.backend} hostName={link.name} />
                  </div>;
              })}
              {links.map(link => {
                const host = phoneHost(link.id);
                return link.status === "online" && host?.supports("telemetry_layer_v1") &&
                  <div className="ph-srow ph-preference ph-suggestion-setting ph-telemetry-setting" key={`telemetry-${link.id}`}>
                    <TelemetryLayerSetting backend={host.backend} hostName={link.name} />
                  </div>;
              })}
              {links.map(link => {
                const host = phoneHost(link.id);
                return link.status === "online" && host?.supports("auto_compact_v1") &&
                  <div className="ph-srow ph-preference ph-suggestion-setting ph-auto-compact-setting" key={`auto-compact-${link.id}`}>
                    <AutoCompactSetting backend={host.backend} hostName={link.name} />
                  </div>;
              })}
              <div className="ph-srow ph-preference ph-lock-row">
                <span className="ph-grow">
                  <strong>Pull requests under thread titles</strong>
                  <small>{threadPulls ? "Tap the number to open it on GitHub." : "Hidden on this phone."}</small>
                  {threadPullsSaveError && <small className="ph-lock-problem" role="alert">This is active, but couldn't be saved on this phone. Storage may be full or unavailable.</small>}
                </span>
                <button type="button" role="switch" aria-checked={threadPulls} aria-label="Pull requests under thread titles"
                  className={`ph-composer-switch${threadPulls ? " on" : ""}`} onClick={() => changeThreadPulls(!threadPulls)}>
                  <span />
                </button>
              </div>
              <LockRow />
              <button type="button" className="ph-srow ph-preference" onClick={() => setTab("log")}><span className="ph-grow"><strong>Connection log</strong><small>Leaving and coming back, and thread load times</small></span><ChevronRight size={15} /></button>
            </div>
            {(() => {
              const gitLinks = links.filter((link) => {
                const host = phoneHost(link.id);
                return link.status === "online" && Boolean(host?.supports("git_settings_v1"));
              });
              if (gitLinks.length === 0) return null;
              return (
                <section aria-labelledby="ph-settings-git">
                  <div className="ph-section" id="ph-settings-git">Git</div>
                  <div className="ph-list">
                    {gitLinks.map((link) => {
                      const host = phoneHost(link.id)!;
                      return (
                        <div className="ph-srow ph-preference ph-suggestion-setting ph-git-setting" key={`git-${link.id}`}>
                          <AgentsOpenPullRequestsSetting backend={host.backend} hostName={link.name} />
                        </div>
                      );
                    })}
                  </div>
                </section>
              );
            })()}
            {(() => {
              const devLine = formatDevServerLine(import.meta.env.DEV, typeof window !== "undefined" ? window.location.href : undefined);
              return (
                <p className="ph-foot">
                  {formatAppBuildLine(__APP_VERSION__, __APP_BUILD__)}
                  {devLine && <><br />{devLine}</>}
                </p>
              );
            })()}
          </main>
        ) : tab === "machine" && selectedMachine ? (
          <MachinePage
            machine={selectedMachine}
            host={selectedHost}
            link={selectedLink}
            route={isPaired(selectedMachine) && selectedOnline ? routes[selectedMachine.id] ?? null : null}
            icon={machineIcon(selectedMachine.id, 18)}
            missing={[...new Set(workspaces.map((workspace) => workspaceHost(workspace)))].filter((id) => !machines.some((machine) => machine.id === id))}
            covered={covered}
            ucuStatus={ucu.status}
            ucuStatusError={ucu.statusError}
            onOpenComputerUse={() => setTab("computer")}
            onOpenSkills={() => openSkills(selectedMachine.id)}
            onEdit={(id, next) => {
              setMachines(editMachine(machines, id, next));
              moveAlfredDraftMachine(id, next.id);
              if (selectedMachineId === id) setSelectedMachineId(next.id);
              setNotice(`Saved ${next.name.trim()}. Reconnecting…`);
            }}
            onUnpair={(id) => {
              const gone = machines.find((machine) => machine.id === id);
              const reachedAs = phoneHost(id)?.connection.get().status;
              const owners = discardAlfredTextDraftsForMachine(id, reachedAs?.kind === "connected" ? reachedAs.hostId : undefined);
              if (!personalCollection.forgetRoute(id, owners)) setNotice("Some Alfred messages couldn’t be removed from this phone. Check storage before pairing this machine again.");
              if (pairedRoute === id) setPairedEndpoint(null);
              if (gone && isPaired(gone) && gone.setup) {
                if (gone.setup.kept) void ssh?.forget(signInId(gone.setup)).catch(() => {});
                try {
                  const { [`${gone.setup.host}:${gone.setup.port}`]: _, ...rest } = readServerKeys();
                  localStorage.setItem(SERVER_KEYS, JSON.stringify(rest));
                } catch { /* the old key stays until storage works */ }
              }
              setMachines((list) => removeMachine(list, id));
              reofferShares((to) => to.hostId === id);
              setSelectedMachineId(null);
              setTab("machines");
            }}
            onRetry={(id) => phoneHost(id)?.connection.retryNow()}
            onRepair={ssh && sshRuns ? async (machine) => {
              const setup = machine.setup!;
              const saved = await ssh.saved(signInId(setup));
              sshRuns.clear();
              sshRuns.start({ label: machine.name, host: setup.host, port: setup.port, user: setup.user, keep: true, ...(setup.channel ? { channel: setup.channel } : {}), ...saved });
              setRepairSshOpen((n) => n + 1);
              setTab("machines");
            } : undefined}
            onForgetSignIn={(machine) => {
              void ssh?.forget(signInId(machine.setup!)).catch(() => {});
              setMachines((list) => list.map((item) => (item.id === machine.id && isPaired(item) && item.setup ? { ...item, setup: { ...item.setup, kept: false } } : item)));
            }}
            onError={setNotice}
          />
        ) : tab === "computer" && selectedMachine ? (
          <PhoneComputerUseScreen
            machineName={selectedMachine.name}
            icon={machineIcon(selectedMachine.id, 18)}
            host={selectedHost}
            online={selectedOnline}
            status={ucu.status}
            statusError={ucu.statusError}
            onStatus={ucu.setStatus}
            onRefresh={ucu.refresh}
            onOpenAppPermissions={() => setTab("app-permissions")}
            covered={covered}
          />
        ) : tab === "app-permissions" && selectedMachine ? (
          <PhoneAppPermissionsScreen
            machineName={selectedMachine.name}
            icon={machineIcon(selectedMachine.id, 18)}
            host={selectedHost}
            online={selectedOnline}
            status={ucu.status}
            statusError={ucu.statusError}
            onStatus={ucu.setStatus}
            onRefresh={ucu.refresh}
            covered={covered}
            Sheet={Sheet}
          />
        ) : tab === "log" ? (
          <ConnectionLog covered={covered} />
        ) : tab === "appearance" ? (
          <main className="ph-content ph-appearance" inert={covered}>
            <h2>Appearance</h2>
            <p className="ph-intro">Saved on this phone. Your Mac keeps its own appearance.</p>
            {appearanceSaveError && <p className="ph-banner" role="alert">This appearance is active, but couldn't be saved on this phone. Storage may be full or unavailable.</p>}
            <AppearanceSettings value={appearance} onChange={changeAppearance} textTransfer />
            <section className="appearance-section ph-chip-preview" aria-labelledby="phone-chip-heading">
              <h3 id="phone-chip-heading">Agent chip style</h3>
              <p>Choose how agents look in the thread bar. Saved on this phone.</p>
              {chipSaveError && <p className="ph-banner" role="alert">This chip style is active, but couldn't be saved on this phone. Storage may be full or unavailable.</p>}
              <ChipStylePicker value={chipStyle} onChange={changeChipStyle} />
            </section>
            <section className="appearance-section" aria-labelledby="phone-reasoning-heading">
              <h3 id="phone-reasoning-heading">Reasoning icon</h3>
              {iconSaveError && <p className="ph-banner" role="alert">This icon is active, but couldn't be saved on this phone.</p>}
              <ReasoningIconPicker value={reasoningIcon} onChange={changeReasoningIcon} />
            </section>
            <section className="appearance-section" aria-labelledby="phone-reply-names-heading">
              <h3 id="phone-reply-names-heading">Name on replies</h3>
              <p>What shows above each reply in a conversation. Older replies show only the agent's name.</p>
              {replyNamesSaveError && <p className="ph-banner" role="alert">This choice is active, but couldn't be saved on this phone. Storage may be full or unavailable.</p>}
              <div className="ph-segment" role="radiogroup" aria-label="Name on replies">
                {REPLY_NAME_CHOICES.map((choice) => <button key={choice.value} type="button" role="radio" aria-checked={replyNames === choice.value} onClick={() => changeReplyNames(choice.value)}>{choice.label}</button>)}
              </div>
            </section>
            <div className="appearance-settings">
              {thinkingSaveError && <p className="ph-banner" role="alert">This indicator is active, but couldn't be saved on this phone. Storage may be full or unavailable.</p>}
              <ThinkingIndicatorControls value={thinkingIndicator} onChange={changeThinkingIndicator} />
            </div>
          </main>
        ) : tab === "machines" ? (
          <Machines
            machines={machines}
            links={links}
            routes={routes}
            covered={covered}
            pairing={plugin !== null}
            setup={sshRuns}
            openSshSignal={repairSshOpen}
            scan={scanner ? scanner.scan : null}
            incoming={incomingLink}
            onIncomingHandled={() => setIncomingLink(null)}
            onIncomingFailed={() => endLink("failed")}
            onPair={(request) => setPairing({ ...request, attempt: ++attemptSeq.current })}
            reserve={(link) => reserveLocal(gateRef.current!, link)}
            adopt={(link) => takeScan(gateRef.current!, link)}
            giveBack={(link) => gateRef.current!.release(link, "failed")}
            machineIcon={machineIcon}
            missing={[...new Set(workspaces.map((workspace) => workspaceHost(workspace)))].filter((id) => !machines.some((machine) => machine.id === id))}
            onSelect={(id) => { setAgentMachine(id); setSelectedMachineId(id); setTab("machine"); }}
            onAdd={(machine) => { setMachines((list) => addMachine(list, machine)); setNotice(`Pairing ${machine.name.trim()}…`); }}
            onRetry={(id) => phoneHost(id)?.connection.retryNow()}
            onError={setNotice}
          />
        ) : (
          <SideTab tab={tab} link={tab === "agents" ? agentLink : codeLink} codeMachineId={codeLink?.id ?? null} onCodeMachine={setCodeMachine} hosts={hosts} terminalCwd={terminalCwd} agents={detected && detected.owner === agentOwner ? detected.tools : []} covered={covered} assistantProjects={assistantProjects} assistantRegistryErrors={assistantRegistryErrors} terminalSwitcherOpen={terminalSwitcherOpen} onTerminalSwitcherOpened={() => setTerminalSwitcherOpen(false)} terminalResumeSignal={terminalResumeSignal} onTerminalWaiting={setTerminalNeedsAnswer}
            terminalHomeSignal={terminalHomeSignal} onTerminalViewing={setTerminalViewing}
            assistantRoster={<PhoneAssistantRoster collection={personalCollection} hosts={hosts} onOpen={openAlfred} onThread={openAlfredThread} />}
            library={<PhoneLibrary machines={libraryMachines} threads={panes} workspaces={workspaces} onOpenThread={openThread} />}
            bots={agentProfiles.map((profile) => ({ ...toPerson(profile), tool: toolWords(profile), ...botDoing(profile.id) }))}
            canEditAgents={!!agentOwner?.ready}
            onNewAgent={newAgent}
            onEditAgent={changeAgent}
            onAssistant={(workspaceId) => {
              const workspace = workspaces.find((item) => item.id === workspaceId);
              if (!workspace) return;
              const projectHost = phoneHost(workspaceHost(workspace));
              if (!projectHost) { setNotice(`Pair ${workspaceHost(workspace)} with this phone to open its project assistant.`); return; }
              setAssistantWorkspaceId(workspace.id);
            }}
            agentStatus={agentOwner?.problem || (!agentOwner?.ready ? "Loading agents…" : "")}
            onMachine={setAgentMachine} />
        )}
        {phoneActionsOpen && <Sheet title="iPhone actions" onClose={() => setPhoneActionsOpen(false)}>
          <PhoneActions owner={personalRef ? assistantIdentityKey(personalRef) : ""}
            messages={retainedConversationMessages(personal?.assistant, 0, handoffTasks, personal?.taskControls, personal ?? undefined)}
            close={() => setPhoneActionsOpen(false)}/>
        </Sheet>}
        {tab === "alfred" && alfredEditor && <PhoneAssistantEditor target={alfredEditor} collection={personalCollection} hosts={hosts}
          onThread={id => openAlfredThread(id, alfredEditor)}
          onOpen={ref => { personalCollection.select(ref); openAlfred(); }} onClose={() => setAlfredEditor(null)} />}
        <PhoneCallBar who={activeAssistantCall ? (id) => {
          const lane = personalVoiceRoute.current(activeAssistantCall.hostId, activeAssistantCall.roomId);
          if (lane?.assistant?.id !== id) return undefined;
          const look = lane.assistant.look;
          const fallback = legacyAppearance(id);
          return {
            seed: look?.seed ?? fallback.seed, color: look?.color ?? fallback.color,
            avatar: look?.kind === "image" ? <AssistantWorkspaceAvatar lane={lane} backend={phoneHost(activeAssistantCall.hostId)?.backend} /> : undefined,
          };
        } : callWho} last={inChat}
          hidden={activeAssistantCall
            ? tab === "alfred" && alfredCallVisible && alfredCallSlot.live
            : inChat && activeCall?.hostId === openHostId && activeCall.roomId === openPane?.id}
          voice={phoneVoice} onOpen={(host, room) => {
            if (room.startsWith("assistant:")) {
              const ref = personalVoiceRoute.current(host, room)?.ref;
              if (!ref) return;
              personalCollection.select(ref);
              setAlfredCallReturn(assistantIdentityKey(ref));
              openAlfred();
              return;
            }
            setTab("threads"); setOpenHost(host); setOpenId(room);
          }} />
        <ReviewAttentionWatch hosts={hosts.filter(host => linkOf(host.machine.id)?.status === "online")} workspaces={workspaces} onAttention={setReviewAttention} />
        {!inChat && tab !== "review" && <nav className="ph-tabs" aria-label="Sections" inert={covered}>
          {([["alfred", "Alfred"], ["threads", "Threads"], ["more", "More"]] as const).map(([item, label]) => {
            const selected = item === "more" ? inMore : litTab === item;
            const attention = item === "more" && moreAttention;
            return (
              <button key={item} type="button" className={selected ? "on" : undefined} aria-current={selected ? "page" : undefined}
                aria-label={attention ? `More, ${reviewAttention ? "Code Review needs you" : "A terminal is waiting for you"}` : label}
                onClick={() => { if (item === "alfred") { openAlfred(); return; } setQuestionLink(null); setTab(item); if (item === "threads") setOpenId(null); }}>
                {item === "alfred" && (alfredAvatar || <Avatar seed={alfredFallback.seed} color={alfredFallback.color} size="sm" />)}
                {item === "threads" && <SectionThread size={24} />}
                {item === "more" && <SectionGrid size={24} />}
                {attention && <i className="ph-tabs-amber-dot" aria-hidden="true" />}
              </button>
            );
          })}
        </nav>}
        {shared && (() => {
          // Keep Undo reachable while a different share is choosing its destination.
          const undo = shareUndo && (
            <div className="ph-share-undo" role="status">
              <span>Shared note removed.</span>
              <button type="button" onClick={undoDropShared}>Undo</button>
            </div>
          );
          if (shareProjectQuery !== null) {
            const draft = pending && draftFor(pending.id);
            const draftProject = pending && draft && draftVisible(draft.text, draft.files.length) ? pending.workspaceId : "";
            const rows = pickerRows(workspaces, panes, draftProject, (id) => linkOf(id)?.status !== "online");
            const blockedReason = (workspace: Workspace) => canStartOn(workspace).reason
              || (draftProject && workspace.id !== draftProject ? "Send or clear your current draft first." : "");
            const draftRow = rows.find((row) => row.current);
            return (
              <Sheet key="share-project" title="New thread in…" onClose={() => setShareProjectQuery(null)}>
                {undo}
                {draftProject && <p className="ph-sheet-text">{draftRow && !blockedReason(draftRow.workspace)
                  ? "Choose your current project to add this share to its unsent draft."
                  : "Your draft’s project is unavailable. Close this picker to choose another destination."}</p>}
                {rows.length > 0
                  ? <ProjectSheet rows={rows} links={links} query={shareProjectQuery} machineIcon={machineIcon} onQuery={setShareProjectQuery} onPick={shareToNew} blockedReason={blockedReason} />
                  : <p className="ph-sheet-text">{machines.length === 0 ? "Pair a machine first." : "No projects available."}</p>}
              </Sheet>
            );
          }
          return (
            <Sheet key="share-destination" title="Send to" onClose={dropShared}>
              {undo}
              <SharePicker
                note={shared}
                threads={panes.filter((pane) => pane.kind === "chat" && !pane.archived && linkOf(sessionHost(pane)) !== null)}
                alfred={{
                  name: alfredName,
                  avatar: alfredAvatar || <Avatar seed={alfredFallback.seed} color={alfredFallback.color} size="sm" />,
                  ready: Boolean(personal?.assistant && !personal.offline) && !tooLongForAssistant(shared.text),
                  detail: tooLongForAssistant(shared.text) ? `Too long for ${alfredName}. A thread can take it.` : !personal?.assistant ? "Looking for your assistant…" : personal.offline ? `${personal.hostName} is offline` : `Your assistant on ${personal.hostName}`,
                }}
                workspaceOf={(pane) => workspaces.find((item) => item.id === pane.workspaceId)}
                hostOf={sessionHost}
                hostName={(id) => linkOf(id)?.name ?? id}
                stateOf={(pane) => {
                  const hostId = sessionHost(pane);
                  const at = machineThreadKey(hostId, pane.id);
                  const active = busy[at] ?? [];
                  return threadState({
                    down: machineNote(linkOf(hostId)).down,
                    waiting: (waiting[at]?.length ?? 0) > 0,
                    working: active.map((id) => workingName(id, hostId, pane.id)),
                    watching: (watchingBots[at] ?? []).filter((id) => !active.includes(id)).map((id) => workingName(id, hostId, pane.id)),
                    unread: Boolean(pane.unread),
                  });
                }}
                machineIcon={machineIcon}
                now={Date.now()}
                onAlfred={shareToAlfred}
                onChooseProject={() => setShareProjectQuery("")}
                onThread={shareToThread}
              />
            </Sheet>
          );
        })()}
        {assistantWorkspace && assistantWorkspaceHost && (
          <div className="apex-agent-backdrop"><ApexAgentSources phone
            key={JSON.stringify([assistantWorkspace.id, workspaceHost(assistantWorkspace), assistantWorkspace.path])}
            workspace={assistantWorkspace}
            backend={assistantWorkspaceHost.backend}
            profiles={rosterFor(assistantWorkspaceHost.machine.id)?.profiles ?? []}
            panes={panes}
            assistantName={personal?.name}
            onBack={() => setAssistantWorkspaceId(null)}
            onClose={() => setAssistantWorkspaceId(null)}
          /></div>)}
        {!pairing && pairedRoute && <PairedAlfred collection={personalCollection} routeId={pairedRoute} onOpen={openAlfred} onClose={() => setPairedEndpoint(null)} />}
        {pairing && plugin && (
          <Sheet title={`Pair ${pairing.name}`} onClose={() => endLink("cancelled")}>
            <PairSheet key={pairing.attempt} plugin={plugin} link={pairing.link} os={pairing.os} label={deviceLabel} customRelay={pairing.customRelay} nameForEndpoint={endpoint => pairedMachineFor(endpoint)?.name} ready={ready} onFailed={() => settle("failed", false)} onClose={(why) => endLink(why === "failed" ? "failed" : "cancelled")} onPaired={(paired) => {
              const made: PairedMachine = { id: pairing.id, name: pairing.name, kind: pairing.kind, transport: "iroh", hostEndpointId: paired.hostEndpointId, addrs: paired.addrs, ...(paired.relay ? { relay: paired.relay } : {}), pairedAt: Date.now() };
              setMachines((list) => { try { return withPairedMachine(list, made); } catch (error) { setNotice(words(error)); return list; } });
              setPairedEndpoint(paired.hostEndpointId);
              settle("paired", false);
            }} />
          </Sheet>
        )}
        {runnerDiff&&<div className="ph-runner-review-backdrop"><section className="ph-runner-review" role="dialog" aria-label="Review what changed"><button type="button" onClick={()=>setRunnerDiff(null)}>Close changes</button><p>{runnerDiff.note||'Changes in this thread folder. Review attribution before applying or reverting anything.'}</p>{runnerDiff.files.map(file=><details key={file.path}><summary>{file.path} (+{file.added} −{file.removed})</summary><pre>{file.patchOmitted?'This change is too large to show here.':file.patch}</pre></details>)}</section></div>}
        {composerOpen && openWorkspace && openLink && <ComposerPanel
          onClose={() => setComposerOpen(false)}
          onPaste={typeof navigator.clipboard?.read === "function" ? () => readAttachments(openKey ?? openId, readClipboardFiles) : undefined}
          onPickerStart={startPicker}
          onPick={(_kind, files) => {
            const target = pickerDraft.current;
            pickerDraft.current = null;
            void readAttachments(target, files);
          }}
          files={draft.files}
          onRemoveFile={(id) => openKey && setDrafts((all) => { const now = all[openKey] ?? emptyDraft(); return { ...all, [openKey]: { ...now, files: now.files.filter((file) => file.id !== id) } }; })}
          onTools={() => { setComposerOpen(false); openSheet("tools"); }}
          project={openWorkspace.name}
          machine={openLink.name}
          onLocation={() => { setComposerOpen(false); openSheet("where"); }}
          plan={pending && openId === pending.id ? pendingDraftPlans[pending.id] ?? false : openRoom?.plan ?? false}
          planPending={(composerPlan.pending && composerPlan.roomId === openPane?.id) || sending}
          planDisabledReason={composerPlanDisabledReason({ pendingDraft: Boolean(pending && openId === pending.id), sending, online: openLink.status === "online", offlineReason: downLine(openLink) })}
          onPlanChange={(on) => { void changeComposerPlan(on); }}
          runnerDisabledReason={runnerBackend?.supports?.('room_runner_v1')===false?'Update this host to use goals and loops.':runnerUnfinished?oneAtATime(runner!.kind):viewingPending?'Send the first message before starting a goal or loop.':null}
          onRunner={armRunner}

          planError={composerPlan.roomId === openPane?.id ? composerPlan.error : null}
        />}
        {ask && openPane && askTarget && (
          <Sheet title={workspaceHost(askTarget) === openHostId ? "Work in another project?" : "Work on another machine?"} onClose={() => setAsk(null)}>
            <p className="ph-sheet-text">{workspaceHost(askTarget) === openHostId
              ? `“${openPane.title}” has started in ${openWorkspace?.name ?? "its project"}, and a started thread stays in its folder.`
              : `“${openPane.title}” has started on ${openLink?.name ?? "this machine"}, and a started thread stays on its machine.`} Open {askTarget.name} on {linkOf(workspaceHost(askTarget))?.name ?? "that machine"} as:</p>
            <button type="button" className="primary ph-wide" onClick={() => { setAsk(null); startIn(askTarget); }}>New thread</button>
            <button type="button" className="ph-wide" onClick={() => { void forkTo(openPane, askTarget); }}>Fork this thread<small>Copies the history. Nothing runs until you send.</small></button>
            <button type="button" className="ph-plain ph-wide" onClick={() => setAsk(null)}>Cancel</button>
          </Sheet>
        )}
        {worktreesOpen && worktreesShown && worktreeHost && openPane && openWorkspace && openLink && (
          <WorktreesPane backend={worktreeHost.backend} root={openWorkspace.path} thread={openPane.id} threadTitle={openPane.title} project={openWorkspace.name} machine={openLink.name}
            state={threadTrees} busyTurn={Object.keys(openRoom?.working ?? {}).length > 0} options={NEW_THREAD}
            feedback={feedback} onClose={() => setWorktreesOpen(false)} onNotice={setNotice} />
        )}
        {agentSheet && (() => {
          // The agent this sheet changes, as last seen if it has since gone from the list.
          const editing = agentSheet.id ? sheetProfiles.current.find((profile) => profile.id === agentSheet.id) ?? sheetAgent.current : null;
          if (agentSheet.id && !editing) return null;
          sheetAgent.current = editing;
          const host = agentSheet.owner.host;
          const close = () => setAgentSheet(null);
          return (
            <Sheet title={editing ? editing.display_name : "New agent"} onClose={() => { if (agentClose.current) agentClose.current.close(); else close(); }}>
              <AgentSheet agent={editing} guard={agentClose} onClose={close}
                others={sheetProfiles.current.filter((profile) => profile.id !== agentSheet.id)}
                templates={editing ? null : agentTemplates} templatesProblem={agentTemplatesProblem}
                saveProblem={agentSaveProblem} saving={agentSaving}
                drafter={personaDrafter}
                listModels={(tool) => host.backend.agentModels(tool)}
                listApiModels={host.backend.agentBotModels ? (agent) => host.backend.agentBotModels!(agent) : undefined}
                onSave={(config) => { void saveAgent(config); }}
                onDelete={() => { if (editing) void deleteAgent(editing.id); }} />
            </Sheet>
          );
        })()}
        {skillsOn && (() => {
          const owner = rosterFor(skillsOn), host = phoneHost(skillsOn);
          return host && <Sheet title={`Skills on ${host.machine.name}`} onClose={() => setSkillsOn(null)}>
            <DeckSkillsSettings phone backend={host.backend} profiles={owner?.profiles ?? NO_PROFILES} disabledProviders={owner?.disabledProviders ?? []} machine={host.machine.name} />
          </Sheet>;
        })()}
        {sheet && openWorkspace && openLink && (
          <Sheet title={sheet === "project" ? "Project" : sheet === "worktree" ? "Worktree" : sheet === "where" ? "Where this runs" : "Tools"} onClose={() => setSheet(null)} variant={sheet === "where" ? "location" : undefined}>
            {sheet === "project" && <ProjectSheet rows={pickerRows(workspaces, panes, openWorkspace.id, (id) => linkOf(id)?.status !== "online")} links={links} query={query} machineIcon={machineIcon} onQuery={setQuery} onPick={pickWhere} />}
            {sheet === "project" && newProjectRows(openPane ? "Then choose a new thread or a fork" : "Starts this thread there", (hostId) => { setSheet(null); void openBrowse(hostId, null, openPane); })}
            {sheet === "where" && (
              <WorkSheet
                rows={workInRows(workspaces, machines.map((machine) => machine.id), openWorkspace, (id) => linkOf(id)?.status !== "online")}
                links={links}
                workspaces={workspaces}
                project={openWorkspace.name}
                stays={started ? openLink.name : null}
                machineIcon={machineIcon}
                onPick={pickWhere}
                /* This project already has a folder on its own machine, so another folder there is another project. */
                onBrowse={(hostId) => { void openBrowse(hostId, hostId === openHostId ? null : openWorkspace, openPane); setSheet(null); }}
                onProject={() => openSheet("project")}
                worktree={threadTree}
              />
            )}
            {sheet === "worktree" && draftTrees && treesHost && (
              <WorktreeSheet key={pending?.id} backend={treesHost.backend} state={worktreeState} choices={draftTrees.choices} current={draftTrees.current} project={openWorkspace.path} query={query} onQuery={setQuery}
                onPick={(item) => { setPending((now) => now && { ...now, tree: samePath(item.path, openWorkspace.path) ? undefined : item.path }); setSheet(null); }} />
            )}
            {sheet === "tools" && (() => {
              const selectedSkills = draft.skills ?? [];
              const atCap = selectedSkills.length >= MAX_MESSAGE_SKILLS;
              const toggleSkill = (skillId: string) => {
                if (!openKey) return;
                setDrafts((all) => {
                  const now = all[openKey] ?? emptyDraft();
                  const cur = now.skills ?? [];
                  const next = cur.includes(skillId)
                    ? cur.filter((item) => item !== skillId)
                    : cur.length >= MAX_MESSAGE_SKILLS ? cur : [...cur, skillId];
                  return { ...all, [openKey]: { ...now, skills: next } };
                });
              };
              const clearSkills = () => {
                if (!openKey) return;
                setDrafts((all) => {
                  const now = all[openKey] ?? emptyDraft();
                  return { ...all, [openKey]: { ...now, skills: [] } };
                });
              };
              const matchedSkills = searchDeckSkills(toolQuery, mySkills);
              return <>
                <div className="ph-tools-tabs" role="tablist" aria-label="Tools sections">
                  <button type="button" role="tab" aria-selected={toolTab === "skills"} className={`ph-tools-tab${toolTab === "skills" ? " active" : ""}`} onClick={() => { setToolTab("skills"); setToolQuery(""); }}>
                    Skills{selectedSkills.length > 0 && <span className="tools-tab-count">{selectedSkills.length}</span>}
                  </button>
                  <button type="button" role="tab" aria-selected={toolTab === "servers"} className={`ph-tools-tab${toolTab === "servers" ? " active" : ""}`} onClick={() => { setToolTab("servers"); setToolQuery(""); }}>
                    Servers{tools && tools.length > 0 && <span className="tools-tab-count">{tools.length}</span>}
                  </button>
                </div>
                {toolTab === "skills" ? <>
                  <input className="ph-search" type="search" placeholder="Search skills…" value={toolQuery} onChange={(event) => setToolQuery(event.target.value)} aria-label="Search skills" />
                  {matchedSkills.length === 0 && <p className="ph-sheet-text">No skills match “{toolQuery.trim()}”.</p>}
                  {matchedSkills.length > 0 && <div role="listbox" aria-label="Deck skills" aria-multiselectable="true">{matchedSkills.map((skill) => {
                    const checked = selectedSkills.includes(skill.id);
                    const blocked = !checked && atCap;
                    return (
                      <button key={skill.id} type="button" role="option" aria-selected={checked} disabled={blocked} className={`ph-srow${checked ? " checked" : ""}`} onClick={() => { if (!blocked) toggleSkill(skill.id); }}>
                        <span className="ph-skill-check" aria-hidden="true">✓</span>
                        <span className="ph-grow">
                          <strong>{skill.title} <span className="ph-tool-source">· {deckSkillCategory(skill.id)}</span></strong>
                          <small>{skill.description}</small>
                        </span>
                      </button>
                    );
                  })}</div>}
                  {skillsReady && <button type="button" className="ph-list-add" onClick={() => { setSheet(null); openSkills(openHostId, true); }}>+ Create a skill</button>}
                  <div className="ph-skills-foot">
                    <span>{selectedSkills.length}/{MAX_MESSAGE_SKILLS} selected · clears on send</span>
                    <span>
                      {selectedSkills.length > 0 && <button type="button" className="ghost small" onClick={clearSkills}>Clear</button>}
                      <button type="button" className="ghost small" onClick={() => setSheet(null)}>Done</button>
                    </span>
                  </div>
                </> : (tools === null
                  ? <p className="ph-sheet-text">Looking for tools on {openLink.name}…</p>
                  : tools.length === 0
                    ? <p className="ph-sheet-text">{openLink.status !== "online" ? downLine(openLink) : !openPane ? "Tools show once the thread has started." : `No tools on ${openLink.name} for this thread.`}</p>
                    : <>
                      {tools.length > 8 && <input className="ph-search" type="search" placeholder="Search tools…" value={toolQuery} onChange={(event) => setToolQuery(event.target.value)} aria-label="Search tools" />}
                      {toolSearch(toolRows(tools), toolQuery).length === 0 && <p className="ph-sheet-text">No tools match “{toolQuery.trim()}”.</p>}
                      {toolSearch(toolRows(tools), toolQuery).map((tool) => (
                      <button key={tool.token} type="button" className="ph-srow" aria-label={`${tool.name}${tool.source ? `, from ${tool.source}` : ""}. Adds !${tool.token}`} onClick={() => { if (openKey) setDraft(openKey, { ...draft, text: appendToolToken(draft.text, tool.token) }); setSheet(null); }}>
                        <span className="ph-srow-icon"><Plug size={18} /></span>
                        <span className="ph-grow"><strong>{tool.name}{tool.source && <span className="ph-tool-source">· {tool.source}</span>}</strong><small className="ph-tool-token">!{tool.token}</small></span>
                      </button>
                      ))}
                    </>)}
              </>;
            })()}
          </Sheet>
        )}
        {botPanel && openRoom && room === openRoom && openLink && (() => {
          const who = room.participants.find((p) => p.id === botPanel.id);
          const config = room.configs.find((c) => c.id === botPanel.id);
          if (!who || !config) return null;
          const provider = planProvider(config);
          const reported = config.backend.kind === "agent" ? offered[`${openLink.id}:${config.backend.tool}`] ?? [] : [];
          const account = config.backend.kind === "open_ai_compatible" ? apiOffered[apiAccountKey(openLink.id, config.backend)] : undefined;
          const apiModels = account?.models ?? [];
          const turn = room.working[who.id];
          const asking = room.approvals.some((card) => card.id === who.id);
          const next = answerers?.paneId === room.id && answerers.ids.includes(who.id);
          const compactAgent = Capacitor.getPlatform() === "ios";
          const { copyOf, reasonFor } = rosterState(room, openChat);
          const sharing = provider ? room.configs.filter((other) => planProvider(other) === provider && planModel(other) === planModel(config)).length : 0;
          return (
            <BotSheet key={`${room.id}:${who.id}`} compact={compactAgent} pull={botPanel.pull} who={who} config={config} reported={reported} apiModels={apiModels}
              status={asking ? "Waiting for you" : turn ? `${room.plan ? "Planning" : "Working"} · ${elapsed(Math.max(0, Date.now() - turn.startedAt))}` : next ? "Answers your next message" : "Ready"}
              statusWarn={asking} working={Boolean(turn)} asking={asking}
              meters={botMeters(provider, room.fill[who.id], planOf(room.plans, provider, planModel(config)), new Date(), gatewayPlan(config) ? null : account?.balance ?? null)}
              shared={provider && sharing > 1 ? `The plan is shared by all ${sharing} ${TOOL_WORDS[provider] ?? provider} agents in this thread.` : ""}
              tokens={tokenWords(room.used[who.id])}
              resets={(() => {
                const credits = provider ? room.credits[provider] : undefined;
                const resetBackend = phoneHost(openLink.id)?.backend;
                const spend = resetBackend?.roomPlanReset;
                if (!provider || !credits || !resetBackend || !spend || gatewayPlan(config)) return null;
                return <PhoneResets compact={compactAgent} credits={credits} windows={planOf(room.plans, provider, planModel(config)) ?? []} provider={toolName(provider)} tool={provider} backend={resetBackend} offline={openLink.status !== "online" ? downLine(openLink) : ""} use={(credit, account) =>
                  spendOnce(resetKeys, `${openLink.id}:${provider}`, credit, (key) => spend(room.id, provider, credit?.id ?? null, key, account))
                    // A refused one means this list is out of date: another account's, or already used.
                    .then((outcome) => { if (outcome !== "reset") void resetBackend.roomRefreshPlans(room.id).catch(() => {}); return outcome; },
                      (error) => { void resetBackend.roomRefreshPlans(room.id).catch(() => {}); throw error; })} />;
              })()}
              offline={openLink.status !== "online" ? downLine(openLink) : ""}
              turn={turn?.startedAt}
              accessFrom={heldAccess(accessHeld, `${openLink.id}:${room.id}:${who.id}`, turn?.startedAt)}
              onAccessFrom={(from) => holdReplyAccess(openLink.id, room.id, who.id, turn?.startedAt, from)}
              onSave={(change, pick) => openChat ? saveChatTurn(openChat, who.id)({ change, reported, apiModels }) : saveTurn(room.id, openLink.id, who.id)({ change, pick, reported, apiModels, folder: room.cwd ?? undefined })}
              accessEditable={!openChat}
              extra={openChat ? <TalkOnlyRow name={who.display_name} onMove={openChat.promotedTo ? undefined : () => { setBotPanel(null); setChatSheet({ kind: "move" }); }} /> : undefined}
              onMention={() => { if (openKey) setDraft(openKey, { ...draft, text: tagFromBar(draft.text, who, room.participants) }); setBotPanel(null); }}
              onStop={() => { void stopBot(who.id); setBotPanel(null); }}
              kick={{
                word: copyOf(config) ? "Dismiss" : "Kick",
                blocked: reasonFor(config, true),
                run: () => void kickAgent(room, openChat, config),
              }}
              onClose={() => setBotPanel(null)} />
          );
        })()}
        {menu?.kind === "new" && (
          <Sheet title="New thread in…" onClose={() => setMenu(null)}>
            <ProjectSheet rows={pickerRows(workspaces, panes, "", (id) => linkOf(id)?.status !== "online")} links={links} query={query} machineIcon={machineIcon} onQuery={setQuery} onPick={startIn} />
            {/* A project that isn't saved yet: pick its folder on a machine, then the thread starts there. */}
            {newProjectRows("Starts a new thread there", (hostId) => { setMenu(null); void openBrowse(hostId, null, null, "start"); })}
          </Sheet>
        )}
        {menu?.kind === "fork" && menuPane && (
          <Sheet title="Fork to…" onClose={() => setMenu(null)}>
            <p className="ph-sheet-text">Copies the history of “{menuPane.title}” into a new thread. Nothing runs until you send.</p>
            <ProjectSheet rows={pickerRows(workspaces, panes, menuPane.workspaceId, (id) => linkOf(id)?.status !== "online")} links={links} query={query} machineIcon={machineIcon} onQuery={setQuery} onPick={(workspace) => { setMenu(null); void forkTo(menuPane, workspace); }} />
            {newProjectRows("Forks this thread there", (hostId) => { setMenu(null); void openBrowse(hostId, null, menuPane, "fork"); })}
          </Sheet>
        )}
        {menu?.kind === "thread" && menuPane && (() => {
          const workspace = workspaces.find((item) => item.id === menuPane.workspaceId) ?? null;
          const link = workspace ? hostOf(workspace) : null;
          if (menuPane.assistantTaskId) {
            const hostId = sessionHost(menuPane);
            const row = findRoom(catalog, hostId, menuPane.id);
            const shown = openRoom?.id === menuPane.id && openRoom.hostId === hostId ? openRoom : undefined;
            const blocked = workerProblem(menuPane, shown);
            const active = Object.keys(shown?.working ?? {});
            const trash = blocked ?? (!phoneHost(hostId)?.supports("room_trash_v1") ? "Update Apex Deck on the project machine to use Trash." : undefined)
              ?? workerTrashBlock(menuPane, active.length > 0)
              ?? (row?.assistantTaskId !== menuPane.assistantTaskId ? "Waiting for this machine’s thread list." : undefined);
            return <Sheet title={menuPane.title} onClose={() => setMenu(null)}>
              <p className="ph-sheet-text">{[workspace?.name, link?.name, blocked].filter(Boolean).join(" · ")}</p>
              {shown ? <>
                <MenuRow label="Agents" detail="Add or remove agents" onClick={() => { setBotChange(null); setMenu({kind:"bots",id:menuPane.id,hostId}); }} />
                {active.map(id => <MenuRow key={id} label={`Stop ${roomAgentLabel(shown, id)}`}
                  disabled={!!blocked} onClick={() => { setMenu(null); void stopBot(id); }} />)}
                {(active.length > 0 || menuPane.assistantTaskStatus === "running") && <MenuRow label="Stop all" detail="Stop the work in this thread" disabled={!!blocked}
                  onClick={() => { setMenu(null); void stopBot(); }} />}
                <MenuRow label="Close thread" onClick={() => closeThread(threadKey(menuPane, hostId))} />
              </> : <MenuRow label="Open thread" detail="Manage agents and stop replies" onClick={() => openThread(menuPane.id, hostId)} />}
              <MenuRow label="Move to Trash" detail={trash ?? "Restore later from Threads"} danger disabled={!!trash || trashBusy}
                onClick={() => { if (row) void changeWorkerTrash(row, true); }} />
            </Sheet>;
          }
          return (
            <Sheet title={menuPane.title} onClose={() => setMenu(null)}>
              <div className="ph-card">
                <p><strong>{workspace?.name ?? "No project"}</strong>{link ? ` · ${link.name}` : ""}</p>
                {workspace?.path && <p className="ph-path">{plainPath(workspace.path)}</p>}
                <p className="ph-meta">{link && link.status !== "online" ? `${downLine(link)} · ` : ""}{menuPane.activeAt ? activeWords(ageWords(Date.now() - menuPane.activeAt)) : "Not started"}</p>
              </div>
              {/* Close first and Delete last: they sit in the same menu and sound alike, but one keeps the
                  conversation and the other removes it. */}
              <MenuRow label="Close thread" detail="Closes its window. Stays in Threads" onClick={() => closeThread(threadKey(menuPane, sessionHost(menuPane)))} />
              {menuPane.id === openId && room && room.id === openPane?.id && (
                <button type="button" className="ph-srow ph-bots-menu" onClick={() => { setBotChange(null); setMenu({ kind: "bots", id: menuPane.id, hostId: menu.hostId }); }}>
                  <span className="ph-grow"><strong>Agents</strong><small>{room.participants.length} in this thread</small></span>
                  <span className="ph-bots-preview">{room.participants.slice(0, 4).map((who) => <Avatar key={who.id} seed={who.look.seed} color={who.look.color} size="sm" />)}</span>
                  <ChevronRight size={18} />
                </button>
              )}
              {menuPane.kind === "chat" && (
                <MenuRow label="New sub-thread" detail={menuPane.parentId ? "1-level max" : "Separate thread under this thread"} disabled={Boolean(menuPane.parentId)} onClick={() => { void subThreadFrom(menuPane); }} />
              )}
              {/* A task's thread belongs to its assistant, and one that hasn't started has nothing to copy. */}
              {menuPane.kind === "chat" && !menuPane.assistantTaskId && workspace && menuPane.activeAt && (
                <MenuRow label="Fork to another project" detail="A copy of this thread, in any project or folder" onClick={() => { setQuery(""); setMenu({ kind: "fork", id: menuPane.id, hostId: menu.hostId }); }} />
              )}
              <MenuRow label={menuPane.pinned ? "Unpin" : "Pin"} onClick={() => { patchPane(menuPane, { pinned: !menuPane.pinned }); setMenu(null); }} />
              <MenuRow label="Rename…" onClick={() => setMenu({ kind: "rename", id: menuPane.id, hostId: menu.hostId, text: menuPane.title })} />
              {!menuPane.unread && <MenuRow label="Mark as unread" onClick={() => { patchPane(menuPane, { unread: true }); setMenu(null); if (openId === menuPane.id) setOpenId(null); }} />}
              {workspace?.path && <MenuRow label="Copy folder path" onClick={() => { copyPath(workspace.path); setMenu(null); }} />}
              {menuPane.id === openId && worktreesShown && (
                <MenuRow label="Worktrees" detail={copyNeedsYou(worktreeState.listing) ? "An agent copy needs you" : "Branches and agent copies for this project"} onClick={() => { setMenu(null); setWorktreesOpen(true); }} />
              )}
              <MenuRow label="Artifacts" detail="Pages, drawings and documents its replies made" onClick={() => setMenu({ kind: "artifacts", id: menuPane.id, hostId: menu.hostId })} />
              <MenuRow label="Archive" danger onClick={() => { patchPane(menuPane, { archived: true, pinned: false }); setMenu(null); if (openId === menuPane.id) setOpenId(null); }} />
              <MenuRow label="Delete thread…" danger onClick={() => {
                const target = menuPane;
                const ws = workspaces.find((item) => item.id === target.workspaceId) ?? null;
                const hId = ws ? workspaceHost(ws) : "local";
                const host = phoneHost(hId);
                const needsPreview = Boolean(host && toLink(host.connection.get().status) === "online" && host.backend.supports?.(SUB_THREADS_CAPABILITY) === true);
                setMenu({ kind: "delete", id: target.id, hostId: menu.hostId, previewLoading: needsPreview });
                if (needsPreview && host) {
                  host.backend.call<SubThreadDeletePreview>("room_delete_preview", { id: target.id }).then((preview) => {
                    setMenu((cur) => (cur?.kind === "delete" && cur.id === target.id ? { ...cur, preview, previewLoading: false, previewError: undefined } : cur));
                  }).catch((error: unknown) => {
                    setMenu((cur) => (cur?.kind === "delete" && cur.id === target.id ? { ...cur, previewLoading: false, previewError: `Could not check sub-threads: ${words(error)}` } : cur));
                  });
                }
              }} />
            </Sheet>
          );
        })()}
        {(menu?.kind === "draft-bots" || botPanel?.pull) && viewingPending && pending && (
          <Sheet title="Agents for this thread" pull={botPanel?.pull} onClose={() => { setMenu(null); setBotPanel(null); }}>
            <p className="ph-sheet-text">Choose who joins before the first message. These choices apply to this thread.</p>
            <div className="ph-bot-list">{draftProfiles.map(config => {
              const who = toPerson(config);
              const picked = pendingAgents.some(agent => agent.id === config.id);
              return <div className="ph-bot-entry" key={config.id}><div className="ph-bot-row">
                <span className="ph-bot-info"><Avatar seed={who.look.seed} color={who.look.color} size="sm" /><span className="ph-bot-label"><strong>{config.display_name}</strong><small>@{mentionFor(config)}</small></span></span>
                <button type="button" className="ph-bot-action" role="checkbox" aria-checked={picked} aria-label={`${picked ? "Remove" : "Add"} ${config.display_name}`} disabled={sending} onClick={() => {
                  setPending(current => current?.id === pending.id ? { ...current, agents: picked ? pendingAgents.filter(agent => agent.id !== config.id).map(agent => agent.id) : [...pendingAgents.map(agent => agent.id), config.id] } : current);
                  if (picked && botPanel?.id === config.id) setBotPanel(null);
                }}>{picked ? <Check size={18} /> : <Plus size={18} />}</button>
              </div></div>;
            })}</div>
            {!draftProfiles.length && <p className="ph-sheet-text">No saved agents yet. Add one in Agents first.</p>}
            {!pendingAgents.length && <p className="ph-sheet-text ph-amber">Choose at least one agent to send a message.</p>}
            <button type="button" className="primary ph-wide" onClick={() => { setMenu(null); setBotPanel(null); }}>Done</button>
          </Sheet>
        )}
        {menu?.kind === "bots" && menuPane && room && room.id === menuPane.id && room.hostId === sessionHost(menuPane) && (() => {
          const { worker, blocked, copyOf, working, reasonFor } = rosterState(room, null);
          const { available, status, retry } = threadAgentOptions(rosterFor(room.hostId), room.configs);
          const change = async (config: ParticipantConfig, remove: boolean) => {
            if (botChangeLock.current || reasonFor(config, remove)) return;
            botChangeLock.current = true;
            setBotChange({ roomId: room.id, botId: config.id, pending: true, error: "" });
            try {
              await changeRoster(room, null, config, remove);
              setBotChange(null);
            } catch (error) {
              setBotChange({ roomId: room.id, botId: config.id, pending: false, error: words(error) });
            } finally { botChangeLock.current = false; }
          };
          const row = (config: ParticipantConfig, member: boolean) => {
            const who = toPerson(config);
            const state = botChange?.roomId === room.id && botChange.botId === config.id ? botChange : null;
            const original = member ? copyOf(config) : null;
            const reason = reasonFor(config, member);
            if (original) return <div className="ph-bot-entry ph-bot-copy" key={config.id}>
              <div className="ph-bot-row">
                <button type="button" className="ph-bot-info" onClick={() => { setMenu(null); setBotPanel({ id: config.id }); }}>
                  <Avatar seed={who.look.seed} color={who.look.color} size="sm" />
                  <span className="ph-bot-label"><strong>{config.display_name}</strong><small>{working(config.id) ? "working" : "idle"} · @{mentionFor(config)}</small></span>
                </button>
                <button type="button" className="ph-bot-action remove" aria-label={`Dismiss ${config.display_name}`} disabled={!!reason} title={reason} onClick={() => void change(config, true)}>
                  {state?.pending ? <span className="ph-bot-spinner" aria-label="Saving" /> : <span aria-hidden="true">✕</span>}
                </button>
              </div>
              {state?.error && <p className="ph-bot-error" role="alert">{state.error} <button type="button" disabled={!!reason} onClick={() => void change(config, true)}>Retry</button></p>}
            </div>;
            return <div className="ph-bot-entry" key={config.id}>
              <div className="ph-bot-row">
                <button type="button" className="ph-bot-info" disabled={!member} onClick={() => { setMenu(null); setBotPanel({ id: config.id }); }}>
                  <Avatar seed={who.look.seed} color={who.look.color} size="sm" />
                  <span className="ph-bot-label"><strong>{config.display_name}</strong><small>@{mentionFor(config)}{member && "model" in config.backend && config.backend.model ? ` · ${config.backend.model}` : ""}</small></span>
                </button>
                <button type="button" className={`ph-bot-action${member ? " remove" : ""}`} aria-label={`${member ? "Remove" : "Add"} ${config.display_name}`} disabled={!!reason} title={reason} onClick={() => void change(config, member)}>
                  {state?.pending ? <span className="ph-bot-spinner" aria-label="Saving" /> : member ? <span aria-hidden="true">−</span> : <Plus size={18} />}
                </button>
              </div>
              {!blocked && reason && !botChangeLock.current && <p className="ph-meta">{reason}</p>}
              {state?.error && <p className="ph-bot-error" role="alert">{state.error} <button type="button" disabled={!!reason} onClick={() => void change(config, member)}>Retry</button></p>}
            </div>;
          };
          return (
            <Sheet title="Agents" onClose={() => setMenu(null)}>
              {(blocked || worker) && <p className="ph-sheet-text">{blocked || teammateHint(menuPane)}</p>}
              <div className="ph-section">In this thread</div>
              {room.configs.length === 0 ? <div className="ph-card"><strong>No agents yet</strong>{!blocked && available.length > 0 && <p className="ph-meta">Add an agent below to send a message.</p>}</div> : <div className="ph-bot-list">{copiesUnderOriginals(room.configs).map((config) => row(config, true))}</div>}
              <div className="ph-section">Add an agent</div>
              {available.length > 0 && <div className="ph-bot-list">{available.map((profile) => row(profile, false))}</div>}
              {retry ? <p className="ph-bot-error" role="alert">{status} <button type="button" onClick={() => void retry()}>Retry</button></p>
                : status && <p className="ph-meta" role="status">{status}</p>}
            </Sheet>
          );
        })()}
        {menu?.kind === "artifacts" && menuPane && (() => {
          const workspace = workspaces.find((item) => item.id === menuPane.workspaceId) ?? null;
          const host = workspace ? phoneHost(workspaceHost(workspace)) : null;
          return (
            <Sheet title="Artifacts" onClose={() => setMenu(null)}>
              {host
                ? <PhoneArtifacts key={menu.artifact ?? ""} backend={host.backend} room={menuPane.id} open={menu.artifact} read={readPictureFor(host.machine.id, menuPane.id)} />
                : <p className="ph-sheet-text">This thread's machine isn't paired with this phone, so its artifacts can't be read here.</p>}
            </Sheet>
          );
        })()}
        {menu?.kind === "delete" && menuPane && (() => {
          const asked = deleteThreadWords(menuPane.title, menu.preview?.count ?? 0);
          const workspace = workspaces.find((item) => item.id === menuPane.workspaceId) ?? null;
          const hostId = workspace ? workspaceHost(workspace) : "local";
          const host = phoneHost(hostId);
          // The host decides, from this phone's level on that machine; the phone only says so before trying.
          const why = deleteThreadGate({ paired: !!host, online: !!host && toLink(host.connection.get().status) === "online", full: true, machine: host?.machine.name ?? "its machine" })
            || (menu.previewLoading ? "Checking sub-threads…" : null)
            || (menu.previewError ?? null);
          return (
            <Sheet title={asked.title} onClose={() => setMenu(null)}>
              <p className="ph-sheet-text">{asked.body}</p>
              {why && <p className="ph-sheet-text ph-quiet">{why}</p>}
              <button type="button" className="danger ph-wide" disabled={!!why} onClick={() => void deleteThread(menuPane, menu.preview)}>{asked.action}</button>
              <button type="button" className="ph-plain ph-wide" onClick={() => setMenu(null)}>Cancel</button>
            </Sheet>
          );
        })()}
        {menu?.kind === "rename" && menuPane && (
          <Sheet title="Rename thread" onClose={() => setMenu(null)}>
            <form onSubmit={(event) => { event.preventDefault(); const title = menu.text.trim(); if (!title) return; patchPane(menuPane, { title }); setMenu(null); }}>
              <label className="ph-label">Thread title<input value={menu.text} autoFocus onChange={(event) => setMenu({ ...menu, text: event.target.value })} /></label>
              <button type="submit" className="primary ph-wide" disabled={!menu.text.trim()}>Save</button>
              <button type="button" className="ph-plain ph-wide" onClick={() => setMenu(null)}>Cancel</button>
            </form>
          </Sheet>
        )}
        {menu?.kind === "project" && menuProject && (() => {
          const link = hostOf(menuProject);
          const count = panes.filter((pane) => pane.workspaceId === menuProject.id && pane.kind === "chat" && !pane.archived && !pane.parentId).length;
          return (
            <Sheet title={menuProject.name} onClose={() => setMenu(null)}>
              <div className="ph-card">
                <p><span className={`ph-dot${link?.status === "online" ? " on" : link?.status === "offline" ? " off" : ""}`} /><strong>{link?.name ?? workspaceHost(menuProject)}</strong> · {link ? link.status === "online" ? "Connected" : downLine(link) : "Not paired with this phone"}</p>
                {menuProject.path && <p className="ph-path">{menuProject.path}</p>}
                <p className="ph-meta">{threadCount(count)}</p>
              </div>
              <MenuRow label="New thread here" onClick={() => startIn(menuProject)} />
              {!menuProject.id.startsWith("chat-work:") && <MenuRow label={menuProject.pinned ? "Unpin project" : "Pin project"} onClick={() => {
                saveSession((current) => ({ ...current, workspaces: current.workspaces.map((item) => item.id === menuProject.id ? { ...item, pinned: item.pinned ? undefined : true } : item) })).catch((error) => setNotice(words(error)));
                setMenu(null);
              }} />}
              {menuProject.path && <MenuRow label="Copy folder path" detail={folderCopyText(menuProject.path)} onClick={() => { copyPath(menuProject.path); setMenu(null); }} />}
              {!menuProject.id.startsWith("chat-work:") && <MenuRow label="Remove project…" danger onClick={() => setMenu({ kind: "remove", id: menuProject.id })} />}
            </Sheet>
          );
        })()}
        {menu?.kind === "trash" && (
          <Sheet title="Trash" onClose={() => setMenu(null)}>
            <p className="ph-sheet-text">Restore a thread to its project without restarting the work.</p>
            {workerTrash.map(row => {
              const host = phoneHost(row.hostId);
              const blocked = workerControlBlock(host?.connection.get().status.kind === "connected", !!host?.supports(WORKER_THREADS) && host.supports("room_trash_v1"), host?.tier === "full");
              return <MenuRow key={machineThreadKey(row.hostId, row.id)} label={`Restore ${row.title}`} disabled={!!blocked || trashBusy}
                detail={[host?.machine.name, row.folderName, blocked].filter(Boolean).join(" · ")} onClick={() => void changeWorkerTrash(row, false)} />;
            })}
          </Sheet>
        )}
        {menu?.kind === "archived" && (
          <Sheet title="Archived" onClose={() => setMenu(null)}>
            <p className="ph-sheet-text">{sections.archived.length === 0 ? "No archived threads." : "Tap one to bring it back to its project and open it."}</p>
            {sections.archived.map((pane) => {
              const workspace = workspaces.find((item) => item.id === pane.workspaceId) ?? null;
              const link = workspace ? hostOf(workspace) : null;
              return (
                <button key={pane.id} type="button" className="ph-arch-row" onClick={() => { void restoreArchived(pane); }}>
                  <strong>{pane.title}</strong>
                  <small>{archivedDetail({ project: workspace?.name, machine: link?.name, age: pane.activeAt ? ageWords(Date.now() - pane.activeAt) : undefined })}</small>
                </button>
              );
            })}
          </Sheet>
        )}
        {menu?.kind === "remove" && (() => {
          const project = workspaces.find((workspace) => workspace.id === menu.id);
          if (!project) return null;
          const threads = panes.filter((pane) => pane.workspaceId === project.id && pane.kind === "chat");
          const asked = removeProjectWords(project.name, threads.filter((pane) => !pane.archived).length, threads.filter((pane) => pane.archived).length);
          return (
            <Sheet title={asked.title} onClose={() => setMenu(null)}>
              <p className="ph-sheet-text">{asked.body}</p>
              <button type="button" className="danger ph-wide" onClick={() => removeProject(project.id)}>{asked.action}</button>
              <button type="button" className="ph-plain ph-wide" onClick={() => setMenu(null)}>Cancel</button>
            </Sheet>
          );
        })()}
        {chatSheet?.kind === "new" && (
          <Sheet title="New" onClose={() => setChatSheet(null)}>
            {(() => {
              const start = newChatStart(catalog, chatMachines, (hostId) => chatProfiles.current.get(hostId));
              const where = start ? chatMachine(start.hostId).name : null;
              return <NewMenuBody chatLine={start ? `On ${where}. No folder; agents talk only.` : null} workLine="Pick a folder. Agents can read or edit files there."
                onChat={() => setChatSheet({ kind: "new-chat" })} onWork={() => { setChatSheet(null); setQuery(""); setMenu({ kind: "new" }); }} />;
            })()}
          </Sheet>
        )}
        {chatSheet?.kind === "new-chat" && (
          <Sheet title="New chat" onClose={() => setChatSheet(null)}>
            <NewChatBody machines={chatMachines} start={newChatStart(catalog, chatMachines, (hostId) => chatProfiles.current.get(hostId)) ?? (catalog.last ? { hostId: catalog.last.hostId, picked: catalog.last.profiles } : null)}
              saved={(hostId) => catalog.last?.hostId === hostId ? catalog.last.profiles : []}
              machineIcon={machineIcon} loadProfiles={chatProfilesOn} onStart={startChat} onSignIn={signInOn} />
          </Sheet>
        )}
        {chatSheet?.kind === "menu" && sheetChat && (
          <Sheet title={sheetChat.title} onClose={() => setChatSheet(null)}>
            <div className="ph-card">
              <p><strong>Chat</strong> · {chatMachine(sheetChat.hostId).name}</p>
              <p className="ph-meta">{botNames(sheetChat)} · Talk only</p>
            </div>
            <MenuRow label="Close chat" detail="Closes its window. Stays in Threads" onClick={() => closeThread(threadKey({ id: sheetChat.id, hostId: sheetChat.hostId }, sheetChat.hostId))} />
            <MenuRow label="Agents" detail={`${sheetChat.bots.length} in this chat`} onClick={() => setChatSheet({ kind: "bots", hostId: sheetChat.hostId, id: sheetChat.id })} />
            {sheetRights?.post ? <>
              <MenuRow label="New sub-thread" detail={sheetChat.parentId ? "1-level max" : "Separate thread under this chat"} disabled={Boolean(sheetChat.parentId)} onClick={() => {
                if (sheetChat.parentId) return;
                const row = sheetChat;
                const host = hostsRef.current.find((item) => item.machine.id === row.hostId);
                if (!host) { setNotice("Connect to this machine first."); return; }
                const id = crypto.randomUUID();
                host.backend.call("sub_thread_create", { parentId: row.id, id }).then(() => { setChatSheet(null); void refreshChats(row.hostId); }, (error: unknown) => setNotice(words(error)));
              }} />
              <MenuRow label="Where this chat runs" detail={chatMachine(sheetChat.hostId).name} onClick={() => setChatSheet({ kind: "where", hostId: sheetChat.hostId, id: sheetChat.id })} />
              {!sheetChat.promotedTo && <MenuRow label="Move to a Work thread…" onClick={() => setChatSheet({ kind: "move", hostId: sheetChat.hostId, id: sheetChat.id })} />}
              <MenuRow label="Rename…" onClick={() => setChatSheet({ kind: "rename", hostId: sheetChat.hostId, id: sheetChat.id, text: sheetChat.title })} />
              <MenuRow label={sheetChat.archived ? "Unarchive" : "Archive"} danger={!sheetChat.archived} onClick={() => {
                const row = sheetChat;
                updateChatMeta(row, { archived: !row.archived }).then(() => { setChatSheet(null); if (!row.archived && openId === row.id) setOpenId(null); }, (error) => setNotice(words(error)));
              }} />
            </> : <p className="ph-sheet-text ph-quiet">{sheetRights?.postWhy}</p>}
          </Sheet>
        )}
        {chatSheet?.kind === "work-menu" && sheetChat && (
          <Sheet title={sheetChat.title} onClose={() => setChatSheet(null)}>
            <div className="ph-card">
              <p><strong>{sheetChat.folderName ?? sheetChat.cwd ?? "Work thread"}</strong> · {chatMachine(sheetChat.hostId).name}</p>
              <p className="ph-meta">{botNames(sheetChat)} · Made from a chat</p>
            </div>
            <MenuRow label="Close thread" detail="Closes its window. Stays in Threads" onClick={() => closeThread(threadKey({ id: sheetChat.id, hostId: sheetChat.hostId }, sheetChat.hostId))} />
            {sheetChat.promotedFrom && findRoom(chatView, sheetChat.hostId, sheetChat.promotedFrom) && <MenuRow label="Open the chat it came from" onClick={() => openChatRow({ hostId: sheetChat.hostId, id: sheetChat.promotedFrom! })} />}
            {sheetRights?.post ? <>
              <MenuRow label="New sub-thread" detail={sheetChat.parentId ? "1-level max" : "Separate thread under this thread"} disabled={Boolean(sheetChat.parentId)} onClick={() => {
                if (sheetChat.parentId) return;
                const row = sheetChat;
                const host = hostsRef.current.find((item) => item.machine.id === row.hostId);
                if (!host) { setNotice("Connect to this machine first."); return; }
                const id = crypto.randomUUID();
                host.backend.call("sub_thread_create", { parentId: row.id, id }).then(() => { setChatSheet(null); void refreshChats(row.hostId); }, (error: unknown) => setNotice(words(error)));
              }} />
              <MenuRow label="Rename…" onClick={() => setChatSheet({ kind: "rename", hostId: sheetChat.hostId, id: sheetChat.id, text: sheetChat.title })} />
              <MenuRow label={sheetChat.archived ? "Unarchive" : "Archive"} danger={!sheetChat.archived} onClick={() => {
                const row = sheetChat;
                updateChatMeta(row, { archived: !row.archived }).then(() => { setChatSheet(null); if (!row.archived && openId === row.id) setOpenId(null); }, (error) => setNotice(words(error)));
              }} />
            </> : <p className="ph-sheet-text ph-quiet">{sheetRights?.postWhy}</p>}
            <p className="ph-sheet-text ph-quiet">Tap an agent in the bar to change its model, reasoning or Speed.</p>
          </Sheet>
        )}
        {chatSheet?.kind === "rename" && sheetChat && (
          <Sheet title={sheetChat.kind === "chat" ? "Rename chat" : "Rename thread"} onClose={() => setChatSheet(null)}>
            <form onSubmit={(event) => { event.preventDefault(); const title = (chatSheet.text ?? "").trim(); if (!title) return; updateChatMeta(sheetChat, { title }).then(() => setChatSheet(null), (error) => setNotice(words(error))); }}>
              <label className="ph-label">{sheetChat.kind === "chat" ? "Chat title" : "Thread title"}<input value={chatSheet.text ?? ""} autoFocus onChange={(event) => setChatSheet({ ...chatSheet, text: event.target.value })} /></label>
              <button type="submit" className="primary ph-wide" disabled={!(chatSheet.text ?? "").trim()}>Save</button>
              <button type="button" className="ph-plain ph-wide" onClick={() => setChatSheet(null)}>Cancel</button>
            </form>
          </Sheet>
        )}
        {chatSheet?.kind === "bots" && sheetChat && (
          <Sheet title="Agents in this chat" onClose={() => setChatSheet(null)}>
            <ChatBotsBody machine={chatMachine(sheetChat.hostId)} locked={sheetRights?.post ? "" : sheetRights?.postWhy ?? ""} bots={chatBots(sheetChat)} working={[...(busy[queueKey(sheetChat.hostId, sheetChat.id)] ?? [])]} loadProfiles={chatProfilesOn}
              onOpen={(botId) => { if (openId === sheetChat.id) { setChatSheet(null); setBotPanel({ id: botId }); } else openChatRow(sheetChat); }}
              onAdd={(profile) => changeChatBots(sheetChat, { add: profile })} onRemove={(botId) => changeChatBots(sheetChat, { remove: botId })} />
          </Sheet>
        )}
        {chatSheet?.kind === "where" && sheetChat && (
          <Sheet title="Where this chat runs" onClose={() => setChatSheet(null)}>
            <ChatWhereBody machines={chatMachines} current={sheetChat.hostId} machineIcon={machineIcon} onPick={(hostId, pendingAnswers) => moveChat(sheetChat, hostId, pendingAnswers)} />
          </Sheet>
        )}
        {chatSheet?.kind === "move" && sheetChat && (
          <Sheet title="Move to a Work thread" onClose={() => setChatSheet(null)}>
            <MoveToWorkBody machine={chatMachine(sheetChat.hostId)} bots={chatBots(sheetChat)}
              blocked=""
              unconfirmed={promoteTicket(sheetChat) ?? null}
              listFolder={(path) => { const host = phoneHost(sheetChat.hostId); return host ? host.backend.listFolder(path) : Promise.reject(new Error("That machine isn't paired with this phone.")); }}
              createFolder={(parent, name) => { const host = phoneHost(sheetChat.hostId); return host ? host.backend.createFolder(parent, name) : Promise.reject(new Error("That machine isn't paired with this phone.")); }}
              onMove={(cwd, access) => promoteChat(sheetChat, cwd, access)} onStartOver={() => startPromoteOver(sheetChat)} />
          </Sheet>
        )}
        {chatSheet?.kind === "legacy" && legacy.length > 0 && (
          <Sheet title="Your old Local chat" onClose={() => setChatSheet(null)}>
            <LegacyImportBody chats={legacy} machines={chatMachines} machineIcon={machineIcon} onCopy={importLegacy}
              onLater={() => setChatSheet(null)} onDiscard={() => { dropLegacy(); setChatSheet(null); }} />
          </Sheet>
        )}
        {subThreadPick && (
          <Sheet title="Add to sub-thread" onClose={() => setSubThreadPick(null)}>
            <MenuRow label={START_NEW_SUB_THREAD} onClick={() => { const pick = subThreadPick; setSubThreadPick(null); void subThreadFrom(pick.parent, { anchor: pick.anchor, quote: pick.quote }); }} />
            {subThreadPick.targets.map((target) => (
              <MenuRow key={target.id} label={`↳ ${target.title}`} detail={subThreadUsed(target)} onClick={() => addToSubThread(subThreadPick.hostId, target.id, subThreadPick.quote)} />
            ))}
          </Sheet>
        )}
        {browse && (
          <Sheet title="Choose a folder" onClose={() => { setBrowse(null); setCreatingFolder(false); setNewFolderName(""); setCreateFolderBusy(false); }}>
            <p className="ph-sheet-text">{browse.projectName ? `For ${browse.projectName} on ${linkOf(browse.hostId)?.name ?? browse.hostId}.` : `New project on ${linkOf(browse.hostId)?.name ?? browse.hostId}.`}{browse.macCopy ? ` This is a separate copy from ${mac?.name ?? "your Mac"}'s. Nothing is copied over.` : ""}</p>
            {browse.error && <p className="ph-sheet-text ph-red">{browse.error}</p>}
            {!browse.listing && !browse.error && <p className="ph-sheet-text">Opening {linkOf(browse.hostId)?.name ?? "the machine"}…</p>}
            {browse.listing && <>
              <p className="ph-path">{browse.listing.path}</p>
              <DrivePicker listing={browse.listing} disabled={createFolderBusy} onOpen={(path) => { void lookIn(browse.hostId, path); }} />
              {createFolderUnsupportedHost !== browse.hostId && !creatingFolder && (
                <button type="button" className="ph-srow" disabled={createFolderBusy} onClick={() => { setCreatingFolder(true); setNewFolderName(""); setBrowse((current) => current ? { ...current, error: "" } : current); }}>
                  <span className="ph-srow-icon"><Plus size={18} /></span><span className="ph-grow"><strong>New folder</strong></span>
                </button>
              )}
              {creatingFolder && (
                <div className="ph-srow" style={{ gap: 8 }}>
                  <input type="text" className="ph-grow" autoFocus placeholder="Folder name" aria-label="New folder name"
                    value={newFolderName} onChange={(event) => { setNewFolderName(event.target.value); setBrowse((current) => current ? { ...current, error: "" } : current); }}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        void makeFolder(browse, newFolderName.trim());
                      } else if (event.key === "Escape") {
                        event.preventDefault();
                        setCreatingFolder(false);
                        setNewFolderName("");
                      }
                    }} />
                  <button type="button" className="primary" disabled={createFolderBusy || !newFolderName.trim()} onClick={() => { void makeFolder(browse, newFolderName.trim()); }}>Create</button>
                  <button type="button" onClick={() => { setCreatingFolder(false); setNewFolderName(""); }}>Cancel</button>
                </div>
              )}
              {browse.listing.parent !== null && <button type="button" className="ph-srow" onClick={() => { void lookIn(browse.hostId, browse.listing!.parent); }}><span className="ph-srow-icon"><ArrowLeft size={18} /></span><span className="ph-grow"><strong>Up</strong></span></button>}
              {folderRows(browse.listing, "directory", true).map((row) => (
                <button key={row.path} type="button" className="ph-srow" onClick={() => { void lookIn(browse.hostId, row.path); }}><span className="ph-srow-icon"><Folder size={18} /></span><span className="ph-grow"><strong>{row.name}</strong></span><ChevronRight size={16} /></button>
              ))}
              <button type="button" className="primary ph-wide" onClick={() => { if (browse.listing) void useFolder(browse.listing.path).catch((error) => setBrowse((current) => current ? { ...current, error: words(error) } : current)); }}>Use this folder</button>
            </>}
          </Sheet>
        )}
      </div>
    </div>
  </ReasoningIconContext.Provider>;
}

/** The phone's one back button: the iOS chevron, as in a thread's title bar, then where it goes. */
function BackButton({ label, short, onClick, className }: { label: string; short?: boolean; onClick(): void; className?: string }) {
  return <button type="button" className={`ph-back${className ? ` ${className}` : ""}`} aria-label={`Back to ${label}`} onClick={onClick}><ChevronLeft size={26} />{short ? "Back" : label}</button>;
}

function Sheet({ title, tag, onClose, children, variant, pull, header }: { title: string; tag?: ReactNode; onClose(): void; children: ReactNode; variant?: "location" | "app-permissions" | "agent-compact"; pull?: BotPull; header?: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const backdrop = useRef<HTMLDivElement>(null);
  const anchor = pull?.anchor;
  const pullPreview = pull?.preview;
  const preview = !!pullPreview;
  const fromPreview = useRef(preview);
  useBackLayer(onClose, !preview);
  useLayoutEffect(() => {
    const sheet = ref.current;
    if (!pullPreview || !sheet) return;
    pullPreview.sheet = sheet;
    paintPillReveal(pullPreview);
    return () => {
      pullPreview.sheet = null;
      sheet.style.removeProperty("--agent-mask");
    };
  }, [pullPreview]);
  useLayoutEffect(() => {
    const overlay = backdrop.current;
    const frame = overlay?.parentElement;
    if (!anchor || !overlay || !frame) return;
    const place = () => {
      if (!anchor.isConnected) return;
      const chip = anchor.getBoundingClientRect();
      const bounds = frame.getBoundingClientRect();
      overlay.style.setProperty("--agent-x", `${Math.max(10, Math.min(frame.clientWidth - 10, chip.left + chip.width / 2 - bounds.left))}px`);
      overlay.style.setProperty("--agent-top", `${chip.bottom - bounds.top + 2}px`);
    };
    place();
    overlay.style.setProperty("--agent-color", anchor.style.getPropertyValue("--who"));
    const observer = new ResizeObserver(place);
    observer.observe(frame);
    observer.observe(anchor);
    return () => observer.disconnect();
  }, [anchor]);
  const view = anchor ? title : null;
  useEffect(() => {
    if (!preview) ref.current?.focus({ preventScroll: true });
  }, [preview, view]);
  useEffect(() => {
    if (!anchor || preview) return;
    return () => {
      if (anchor.isConnected && !anchor.closest("[inert]")) anchor.focus({ preventScroll: true });
    };
  }, [anchor, preview]);
  return (
    <div ref={backdrop} className={`ph-sheet-back${anchor ? " ph-agent-pull-back" : ""}`} data-preview={preview || undefined} inert={preview} onClick={onClose}>
      <div className={`ph-sheet${variant ? ` ph-sheet-${variant}` : ""}${anchor ? " ph-agent-pull-sheet" : ""}`}
        data-unfold={!!anchor && !fromPreview.current || undefined}
        role={preview ? undefined : "dialog"} aria-modal={preview ? undefined : true} aria-label={title} tabIndex={preview ? undefined : -1} ref={ref} onClick={(event) => event.stopPropagation()} onKeyDown={(event) => { if (event.key === "Escape") onClose(); }}>
        {!anchor && <div className="ph-handle" />}
        <div className={`ph-sheet-title${variant ? ` ph-sheet-title-${variant}` : ""}`}>
          {header ?? <h3>{title}{tag}</h3>}
          <button type="button" className="ph-icon" aria-label="Close" onClick={onClose}><X size={20} /></button>
        </div>
        <div key={anchor ? title : undefined} className={`ph-sheet-body${variant ? ` ph-sheet-body-${variant}` : ""}`}>{children}</div>
      </div>
    </div>
  );
}

/** A held bot: what it runs on, how much it has left, and its model and reasoning, which save as they're picked, as on the desktop. */
function BotSheet(props: {
  who: Person; config: ParticipantConfig; reported: ModelChoice[];
  pull?: BotPull;
  /** Native iOS quick menu; the Android and web sheets keep their existing layout. */
  compact?: boolean;
  /** What an API bot's provider lists; empty for other bots, or until the machine answers. */
  apiModels: ApiModel[];
  status: string; statusWarn: boolean; working: boolean; asking: boolean;
  meters: MeterRow[]; shared: string; tokens: string;
  /** The provider's usage resets, when it granted any. */
  resets: ReactNode;
  /** Why the bot's machine can't take changes right now; empty while it's online. */
  offline: string;
  /** `pick` is the Access pick in `change`, when it holds one. */
  onSave(change: TurnChange, pick: AccessPick | null): Promise<void>; onMention(): void; onStop(): void; onClose(): void;
  /** Takes the agent out of this thread. `blocked` says why it can't right now; empty when it can. */
  kick?: { word: string; blocked: string; run(): void };
  /** Shown above Mention: a chat's locked Access row. */
  extra?: ReactNode;
  /** A Work thread's bot can change Access here; a chat's Access is fixed. */
  accessEditable?: boolean;
  /** When the running reply began. */
  turn?: number;
  /** The Access the running reply started with, when it was changed during it. */
  accessFrom?: Access | null;
  onAccessFrom?(from: Access): void;
}) {
  const backend = props.config.backend;
  const tool = backend.kind === "agent" ? backend.tool : null;
  const savedModel = "model" in backend ? backend.model ?? "" : "";
  const [model, setModel] = useState(savedModel);
  const [effort, setEffort] = useState(props.config.effort ?? "");
  const [speed, setSpeed] = useState<Speed | "">(props.config.speed ?? "");
  const [access, setAccess] = useState<Access>(props.config.access);
  // The Access the bot had when it was changed mid-reply; the change waits for that reply to end.
  const [accessFrom, setAccessFrom] = useState<Access | null>(props.accessFrom ?? null);
  const [typed, setTyped] = useState(savedModel);
  const [view, setView] = useState<"bot" | "models">("bot");
  const [result, setResult] = useState<{ saving: boolean; error: string; saved: boolean }>({ saving: false, error: "", saved: false });
  // Picks not yet saved go in each write together, so a newer pick never drops an older one.
  // Once saved they're dropped, so a later write doesn't undo a change made on the Mac since.
  const touched = useRef<TurnChange>({});
  const accessPicked = useRef<AccessPick | null>(null);
  const version = useRef(0);
  const saved = useRef(props.config);
  saved.current = props.config;
  // Bumped once a save lands and its picks leave `touched`, so the effect below runs again after that.
  const [settled, setSettled] = useState(0);
  // Show the bot as its machine has it (after a save, or a change from the Mac), except picks still saving.
  const savedEffort = props.config.effort ?? "";
  const savedSpeed = props.config.speed ?? "";
  const savedAccess = props.config.access;
  const shownModel = useRef(savedModel);
  useEffect(() => {
    if (!("model" in touched.current)) {
      const before = shownModel.current;
      shownModel.current = savedModel;
      setModel(savedModel);
      // A model name half typed into the box stays; only one still showing the old model follows.
      setTyped((current) => current === before ? savedModel : current);
    }
    if (!("effort" in touched.current)) setEffort(savedEffort);
    if (!("speed" in touched.current)) setSpeed(savedSpeed);
    if (!("access" in touched.current)) setAccess(savedAccess);
  }, [savedModel, savedEffort, savedSpeed, savedAccess, settled]);
  // Once the reply ends the bot starts its next one with the new Access, so nothing waits any more.
  useEffect(() => { if (!props.working) setAccessFrom(null); }, [props.working]);
  // A queued reply can start right as the last one ends, with no pause between them.
  const heldFrom = props.accessFrom ?? null;
  useEffect(() => setAccessFrom(heldFrom), [props.turn]); // eslint-disable-line react-hooks/exhaustive-deps
  const choices = tool ? modelChoices(tool, props.reported) : backend.kind === "open_ai_compatible" ? apiModelChoices(props.apiModels, savedModel) : null;
  // Who lists an API bot's models, for the menu's note.
  const lister = tool ? toolName(tool) : apiProviderName(props.config) ?? "this provider";
  const groups = choices?.groups ?? [];
  const all = choices ? [...choices.shown, ...choices.extra] : [];
  const [more, setMore] = useState(() => choices?.extra.some((m) => m.id === savedModel) ?? false);
  const levels = reasoningLevels(props.config, groups, model);
  const editable = backend.kind === "agent" || backend.kind === "open_ai_compatible";
  const name = props.who.display_name;
  // The row is narrow, so an API model's context size is left to the line under the bot's name.
  const modelName = (id: string) => id ? (tool ? all.find((m) => m.id === id)?.label : apiModelName(props.apiModels, id)) ?? id : "Default";
  const note = model ? all.find((m) => m.id === model)?.note : undefined;

  const apply = async (change: TurnChange) => {
    const sent = { ...touched.current, ...change };
    touched.current = sent;
    const picked = "access" in sent ? accessPicked.current : null;
    const mine = ++version.current;
    setResult({ saving: true, error: "", saved: false });
    try {
      await props.onSave(sent, picked);
      const left: TurnChange = { ...touched.current };
      if (left.model === sent.model) delete left.model;
      if (left.effort === sent.effort) delete left.effort;
      if (left.speed === sent.speed) delete left.speed;
      if (accessPicked.current?.id === picked?.id) delete left.access;
      touched.current = left;
      setSettled((n) => n + 1);
      if (mine === version.current) setResult({ saving: false, error: "", saved: true });
    } catch (error) {
      if (mine !== version.current) return;
      // Nothing was written: show the bot as its machine has it.
      touched.current = {};
      const now = saved.current;
      setModel("model" in now.backend ? now.backend.model ?? "" : "");
      setEffort(now.effort ?? "");
      setSpeed(now.speed ?? "");
      setAccess(now.access);
      setResult({ saving: false, error: words(error), saved: false });
    }
  };
  const pickAccess = (value: Access) => {
    if (value === access) return;
    // Only the first change mid-reply counts as "from": a second one still compares with what the bot runs on.
    if (props.working) {
      const from = accessFrom ?? access;
      setAccessFrom(from);
      props.onAccessFrom?.(from);
    }
    setAccess(value);
    accessPicked.current = accessPick(saved.current.access, "access" in touched.current ? accessPicked.current : null);
    void apply({ access: value });
  };
  const accessWaits = accessFrom !== null && accessFrom !== access && props.working;
  const pick = (id: string) => {
    setModel(id);
    if (!reasoningLevels(props.config, groups, id).includes(effort)) setEffort("");
    setView("bot");
    if (id !== model) void apply({ model: id });
  };
  const modelRow = (m: { id: string; label?: string | null }) => (
    <button key={m.id || "default"} type="button" role="menuitemradio" aria-checked={model === m.id} className="ph-srow" onClick={() => pick(m.id)}>
      <span className="ph-grow"><strong>{m.id ? m.label ?? m.id : "Default"}</strong>{m.id ? m.label && <small>{m.id}</small> : <small>Whatever {tool ? toolName(tool) : "the tool"} picks for this account</small>}</span>
      {model === m.id && <span className="ph-srow-icon"><Check size={18} /></span>}
    </button>
  );

  if (view === "models" && choices) {
    return (
      <Sheet title="Model" pull={props.pull} onClose={props.onClose}>
        <BackButton className="ph-sheet-back-link" label={name} onClick={() => setView("bot")} />
        <div className="ph-group" role="menu" aria-label={`Model for ${name}`}>
          {tool && modelRow({ id: "" })}
          {model && !all.some((m) => m.id === model) && modelRow({ id: model })}
          {choices.shown.map(modelRow)}
          {choices.extra.length > 0 && (
            <button type="button" className="ph-srow" aria-expanded={more} onClick={() => setMore((open) => !open)}>
              <span className="ph-grow"><strong>{more ? "Fewer models" : "More models"}</strong></span>
              <span className="ph-srow-icon ph-muted-icon">{more ? <ChevronUp size={18} /> : <ChevronDown size={18} />}</span>
            </button>
          )}
          {more && choices.extra.map(modelRow)}
        </div>
        <p className="ph-sheet-text ph-quiet">{!tool ? `The models ${lister} offers this account.` : props.reported.length ? `The models ${lister} offers this account, then other known ones.` : `The models Deck knows for ${lister}.`}</p>
      </Sheet>
    );
  }

  if (props.compact) {
    const fastAvailable = editable && compactAgentSpeed(props.config, model);
    const showReasoning = editable && levels.length > 0;
    const showAccess = editable && !!props.accessEditable;
    const showSettings = showReasoning || fastAvailable || showAccess;
    const options = accessOptions(tool);
    const accessIcon = { read: Eye, ask: AskAccess, edits: EditAccess, full: FullAccess };
    const bolt = fastAvailable && <button type="button" className="ph-agent-bolt" aria-label={speed === "fast" ? "Fast mode on; turn off" : speed === "" ? "Fast mode follows provider setting; turn on" : "Fast mode off; turn on"} aria-pressed={speed === "fast"} title={`${speed === "" ? "Following provider setting. " : ""}${speedHint(tool ?? undefined)}`} onClick={() => {
      const next = toggleAgentSpeed(speed);
      setSpeed(next);
      void apply({ speed: next });
    }}><Lightning size={20} /></button>;
    const compactHeader = <div className="ph-agent-menu-head">
      <Avatar seed={props.who.look.seed} color={props.who.look.color} size="lg" working={props.working && !props.asking} />
      <span className="ph-agent-menu-name">
        <strong>{name}</strong>
        {editable && choices
          ? <button type="button" className="ph-agent-model" aria-label={`Model: ${modelName(model)}`} disabled={Boolean(props.offline)} onClick={() => setView("models")}><span>{modelName(model)}</span><ChevronDown size={14} /></button>
          : <small>{editable ? modelName(model) : settingsLine(props.config, props.reported, props.apiModels)}</small>}
        <small className={props.statusWarn ? "ph-amber" : undefined}>{props.status}</small>
      </span>
    </div>;
    return <Sheet title="In this thread" variant="agent-compact" header={compactHeader} pull={props.pull} onClose={props.onClose}>
      <AgentMenuUsage name={name} meters={props.meters} resets={props.resets} shared={props.shared} tokens={props.tokens} />
      {editable && !choices && <form className="ph-srow ph-model-typed" onSubmit={(event) => {
        event.preventDefault();
        if (!props.offline && typed.trim() && typed.trim() !== model) { setModel(typed.trim()); void apply({ model: typed.trim() }); }
      }}>
        <label className="ph-grow"><strong>Model</strong><input disabled={Boolean(props.offline)} value={typed} onChange={(event) => setTyped(event.target.value)} placeholder="Model name" autoCapitalize="off" autoCorrect="off" spellCheck={false} /></label>
        <button type="submit" disabled={Boolean(props.offline) || !typed.trim() || typed.trim() === model}>Save</button>
      </form>}
      {showSettings && <fieldset className="ph-turn ph-agent-settings" disabled={Boolean(props.offline)} aria-busy={result.saving}>
        {(showReasoning || fastAvailable) && <div className="ph-agent-effort">
          {showReasoning ? <ReasoningSlider key={JSON.stringify([model, levels])} compact efforts={levels} value={levels.includes(effort) ? effort : ""}
            defaultLabel={props.apiModels.find(m => m.id === model)?.default_effort ?? undefined} accessory={bolt}
            onCommit={(value) => { setEffort(value); if (value !== (levels.includes(effort) ? effort : "")) void apply({ effort: value }); }} />
            : <div className="ph-agent-fast-only"><span>Fast mode</span>{bolt}</div>}
          {fastAvailable && speed !== "" && <button type="button" className="ph-agent-speed-default" onClick={() => { setSpeed(""); void apply({ speed: "" }); }}>Use default speed</button>}
        </div>}
        {showAccess && <div className="ph-agent-access">
          <span className="ph-agent-setting-label">Access</span>
          <div className="ph-agent-access-options" role="radiogroup" aria-label="Access">
            {options.map(option => {
              const Icon = accessIcon[option.value];
              return <button key={option.value} type="button" role="radio" aria-label={option.text} aria-checked={access === option.value} title={option.title} onClick={() => pickAccess(option.value)}>
                <Icon size={20} />
                <span className="ph-agent-access-value">{option.value === "read" ? "Read" : option.text}</span>
              </button>;
            })}
          </div>
          <small className="ph-agent-access-description">{options.find(option => option.value === access)?.title}</small>
        </div>}
      </fieldset>}
      {accessWaits && <p className="ph-sheet-text ph-quiet ph-access-wait" role="status">Applies after this reply. {name} finishes it with its current Access.</p>}
      {note && <p className="ph-sheet-text ph-quiet">{note}</p>}
      {editable && <p className={`ph-agent-save-note${result.error ? " ph-red" : props.offline ? " ph-amber" : ""}`} role={result.error ? "alert" : "status"}>
        {props.offline ? `${props.offline}. Settings can change once it's back.`
          : result.error ? `Couldn't save: ${result.error}`
          : result.saving ? "Saving…"
          : result.saved ? props.working ? `Saved. ${name} finishes this reply first, then uses it.` : "Saved for the next reply."
          : "Changes save for this thread only."}
        {fastAvailable && <span className={speed === "fast" ? "ph-agent-fast-cost" : undefined}> Fast may cost more or use more of your plan.</span>}
      </p>}
      {props.extra}
      <div className="ph-agent-menu-actions">
        <button type="button" onClick={props.onMention}>Mention {name}</button>
        {props.working && !props.offline && <button type="button" onClick={props.onStop}>Stop {name}</button>}
        {props.kick && <button type="button" className="ph-agent-kick" disabled={!!props.kick.blocked} title={props.kick.blocked} onClick={props.kick.run}>{props.kick.word} {name}</button>}
      </div>
    </Sheet>;
  }

  return (
    <Sheet title="In this thread" pull={props.pull} onClose={props.onClose}>
      <div className="ph-bot-head" style={{ "--agent-color": props.who.look.color } as CSSProperties}>
        <Avatar seed={props.who.look.seed} color={props.who.look.color} size="lg" working={props.working && !props.asking} />
        <span className="ph-grow">
          <strong>{name}</strong>
          <small>{settingsLine({ ...props.config, backend: "model" in backend ? { ...backend, model: model || null } as ParticipantConfig["backend"] : backend, effort: effort || null, speed: speed || null }, props.reported, props.apiModels)}</small>
          <small className={props.statusWarn ? "ph-amber" : undefined}>{props.status}</small>
        </span>
      </div>
      <div className="ph-card ph-meters" role="group" aria-label={`What ${name} has left`} style={{ "--who": props.who.look.color } as CSSProperties}>
        {props.meters.map((row) => (
          <div key={row.key} className={`ph-meter${row.low ? " low" : ""}`}>
            <p><span>{row.label}</span><b>{row.value}{row.low && " low"}</b></p>
            <span className="ph-meter-track" aria-hidden="true">{row.left !== null && <i style={{ width: `${percent(row.left)}%` }} />}</span>
            {row.detail && <small>{row.detail}</small>}
          </div>
        ))}
        {props.shared && <p className="ph-meter-note">{props.shared}</p>}
        <p className="ph-meter-note">{props.tokens}</p>
      </div>
      {props.resets}
      {editable ? <>
        <div className="ph-section">Model and reasoning</div>
        <fieldset className="ph-group ph-turn" disabled={Boolean(props.offline)} aria-busy={result.saving}>
          {choices ? (
            <button type="button" className="ph-srow" onClick={() => setView("models")}>
              <span className="ph-grow"><strong>Model</strong></span>
              <span className="ph-srow-value">{modelName(model)}</span>
              <ChevronRight size={16} />
            </button>
          ) : (
            <form className="ph-srow ph-model-typed" onSubmit={(event) => { event.preventDefault(); if (typed.trim() && typed.trim() !== model) { setModel(typed.trim()); void apply({ model: typed.trim() }); } }}>
              <label className="ph-grow"><strong>Model</strong><input value={typed} onChange={(event) => setTyped(event.target.value)} placeholder="Model name" autoCapitalize="off" autoCorrect="off" spellCheck={false} /></label>
              <button type="submit" className="primary" disabled={!typed.trim() || typed.trim() === model}>Save</button>
            </form>
          )}
          <div className="ph-reasoning">
            <ReasoningSlider key={JSON.stringify([model, levels])} efforts={levels} value={levels.includes(effort) ? effort : ""} onCommit={(value) => { setEffort(value); if (value !== (levels.includes(effort) ? effort : "")) void apply({ effort: value }); }} />
          </div>
          {phoneSpeed(props.config) && (
            <div className="ph-speed">
              <strong>Speed</strong>
              <div className="ph-segment" role="radiogroup" aria-label="Speed">
                {SPEED_OPTIONS.map((option) => (
                  <button key={option.value || "default"} type="button" role="radio" aria-checked={speed === option.value} title={option.title} onClick={() => { if (option.value !== speed) { setSpeed(option.value); void apply({ speed: option.value }); } }}>{option.text}</button>
                ))}
              </div>
              <small>{speedHint(tool!)}</small>
            </div>
          )}
          {props.accessEditable && (
            <div className="ph-speed ph-access">
              <strong>Access</strong>
              <div className="ph-segment" role="radiogroup" aria-label="Access">
                {accessOptions(tool).map((option) => (
                  <button key={option.value} type="button" role="radio" aria-checked={access === option.value} title={option.title} onClick={() => pickAccess(option.value)}>{option.text}</button>
                ))}
              </div>
              <small>{accessOptions(tool).find((option) => option.value === access)?.title}</small>
            </div>
          )}
        </fieldset>
        {accessWaits && <p className="ph-sheet-text ph-quiet ph-access-wait" role="status">Applies after this reply. {name} finishes it with its current Access.</p>}
        {note && <p className="ph-sheet-text ph-quiet">{note}</p>}
        <p className={`ph-sheet-text ph-turn-note${result.error ? " ph-red" : props.offline ? " ph-amber" : ""}`} role={result.error ? "alert" : "status"}>
          {props.offline ? `${props.offline}. ${props.accessEditable ? "Model, reasoning, speed and access" : "Model, reasoning and speed"} can change once it's back.`
            : result.error ? `Couldn't save: ${result.error}`
            : result.saving ? "Saving…"
            : result.saved ? props.working ? `Saved. ${name} finishes this reply first, then uses it.` : `Saved. ${name} uses it from its next reply.`
            : "Changes save as you pick them, for this thread only."}
        </p>
      </> : <p className="ph-sheet-text ph-quiet">This agent has no model or reasoning to change.</p>}
      {props.extra}
      <button type="button" className="primary ph-wide" onClick={props.onMention}>Mention {name}</button>
      {props.working && !props.offline && <button type="button" className="ph-wide" onClick={props.onStop}>Stop {name}</button>}
      {props.kick && <button type="button" className="ph-wide ph-red" disabled={!!props.kick.blocked} title={props.kick.blocked} onClick={props.kick.run}>{props.kick.word} {name}</button>}
      <p className="ph-sheet-text ph-quiet">Add or remove agents from Agents in the thread’s ⋯ menu.</p>
    </Sheet>
  );
}

/** The original a copy came from, while that original is still in the thread. */
const copyIn = (configs: readonly ParticipantConfig[], id: string) => { const original = copyOriginalId(id); return original && configs.some((item) => item.id === original) ? original : null; };
const toolName = (tool: AgentTool) => TOOL_WORDS[tool] ?? tool;
const apiModelName = (models: ApiModel[], id: string) => models.find((m) => m.id === id)?.label || undefined;
/** One API account on one machine: its address and the name its key is saved under. */
const apiAccountKey = (hostId: string, backend: { base_url: string; api_key_env: string | null }) => `${hostId}:${backend.base_url.trim().replace(/\/+$/, "")}|${backend.api_key_env ?? ""}`;

function MenuRow({ label, detail, danger, disabled, onClick }: { label: string; detail?: string; danger?: boolean; disabled?: boolean; onClick(): void }) {
  return (
    <button type="button" className={`ph-srow${danger ? " ph-red" : ""}`} disabled={disabled} onClick={onClick}>
      <span className="ph-grow"><strong>{label}</strong>{detail && <small>{detail}</small>}</span>
    </button>
  );
}

/** The thread on either side of the open one, for the peek shown while a finger drags. */
interface SwipeRow { id: string; hostId: string; title: string; where: string; words: string }

function ThreadView(props: {
  gitActions?: ReactNode;
  /** The reply whose receipt the host accepted: the Git actions sit under it when it's shown. */
  gitReceiptSeq?: number | null;
  suggestionHost: PhoneHost | null;
  feedback: ReactNode;
  onDecisionResult(message: string): void;
  /** The mic beside Send and the call's sheet; `button` is false while the box shows Send in its place. */
  call?: (button: boolean) => ReactNode;
  callSlot: { live: boolean; hint: string };
  title: string; draftThread: boolean; emptyWorkerThread: boolean; project: string; machine: string; path: string; kind: MachineKind; link: LinkView;
  /** The worktree this thread works in. Null in the project's own folder. */
  worktree: string | null;
  /** Where a new thread will start, to change under the opening question. Null when no worktree is available. */
  startIn: string | null;
  cardHostId?: string; cardEpoch: string; cardSessionFresh: boolean;
  hostIcon: ReactNode; started: boolean; covered: boolean;
  messages: Message[]; approvals: { id: string; request: string; action: import("../types").ProposedAction }[];
  /** The thread hasn't arrived yet: on its way (slow past 10 s), or failed with why and being tried again. Null once it is here. */
  load?: { failed: string | null; slow?: boolean } | null;
  /** The messages shown are the copy from the last visit, until the fresh thread replaces them. */
  stale?: boolean;
  onRetryLoad?(): void;
  /** Where /compact cut in, drawn as a line the person can open to read the summary. */
  compaction: Room["compaction"];
  /** Who the @ list offers: the roster, copies under their originals. The participants when absent. */
  mentionPeople?: ReadonlyArray<{ id: string; display_name: string; mention?: string }>;
  participants: Person[]; working: PhoneWorking; backgroundCommands?: readonly BackgroundCommand[]; backgroundHostOffset?: number; progress?: TurnProgress; cut: PhoneCuts;
  formerParticipants?: Room["formerParticipants"];
  paneId: string; stepsIndex: import("../types").StepsIndex | null; loadedSteps: Map<number, import("../types").ReplySteps>; loadSteps(seq: number): Promise<import("../types").ReplySteps | null>; draft: Draft; imageNotice?: string; gate: { enabled: boolean; reason: string };
  /** Who a message without an @name goes to: "Null", "everyone"; null while unknown. */
  to: string | null;
  /** The same, as bot ids, for the bar to light up. */
  toIds: string[] | null;
  workingPhrases?: readonly string[];
  /** The bot bar is folded into the title bar; the phone remembers this for every thread. */
  /** What the heading over a reply names, and a model in words: the one a reply recorded, or with none given the agent's current one. */
  replyNames?: ReplyNames; modelName?(id: string, model?: string | null): string | null;
  crewShut: boolean; chipStyle?: ChipStyle; thinkingIndicator?: ThinkingIndicator; onCrew(shut: boolean): void;
  botOpen: string | null; onBot(id: string, pull: BotPull | null): void;
  /** Open the Bots sheet: add a bot to this thread, or take one out. */
  onBots(): void;
  /** Each bot's context hairline and plan dot, for its pill. */
  meters: Record<string, PillMeter>;
  fork?: Pane["fork"]; approvalStays: boolean; other: LinkView | null; endRef: RefObject<HTMLDivElement | null>;
  backLabel?: string; onBack(): void; onMenu(): void; onDraft(text: string): void; onRemoveFile(id: string): void; mySkills: DeckSkill[]; onRemoveSkill(id: string): void; onScrolled(near: boolean): void; onResized(chat: HTMLElement): void;
  /** Where you were reading each thread, kept by the app so it outlives this screen. */
  places: Map<string, ReadingPlace>;
  sending: boolean; attaching: boolean; onSend(): void; onDecide(request: string, approve: boolean, always: boolean): Promise<void>; onRetry(): void;
  onStop(id: string): void; onStopBackground?(id: string): void; onOpenOther(hostId: string): void; onSheet(sheet: SheetKind): void; onOpenComposer(): void; onPasteFiles(files: File[]): void;
  /** Messages waiting on the phone for a bot to finish, oldest first. */
  queued: QueuedView[];
  holds?: Room["holds"];
  interrupted?: Room["interrupted"];
  onRetryInterrupted(message: Message): Promise<void>;
  onHoldAction(participant: string, pauseId: string, action: PhoneHoldAction): Promise<void>;
  /** Everyone the next message goes to is mid-reply, so Send queues it. */
  queueing: boolean;
  /** What a message here would do, shown in the empty box in place of the usual words. */
  composerHint?: string | null;
  /** The queued message whose Steer now is asking first. */
  steerAsk: number | null; onSteerAsk(id: number | null): void; onSteer(id: number): void;
  onRetryQueued(id: number): void; onUnqueue(id: number): void; onRemoveQueued(id: number): void; onResume(): void;
  /** The question, above the composer. */
  form: ReactNode;
  /** The next steps the newest reply offered, drawn under that reply. */
  steps: { offer: Offer; onStep(step: NextStep, by: string): void } | null;
  /** Reads a picture a message carries: `by` names the bot for a reply's picture, null for one you sent. */
  pictures: { read(path: string, by: string | null): Promise<ArrayBuffer>; readMedia(path: string, by: string | null, options?: Parameters<MediaRead>[1]): Promise<ArrayBuffer>; blocked: string | null }; plan: boolean; onStopPlanning(): void;
  /** Swiping between threads: the ones on either side, and where this one sits among the open ones. */
  swipe: { next: SwipeRow | null; previous: SwipeRow | null; place: { at: number; of: number } | null };
  onSwipe(to: "next" | "previous"): void;
  /** The goal or loop in this thread, if any: one quiet line and its questions in the transcript, a pill in the header, everything else in the sheet. */
  runner: RunnerSnapshot|null; runnerHostOffset:number; onRunnerAction(action:RunnerActionTag,limits?:RunnerLimits):void; onRunnerAnswer(answer:RunnerAnswer):void; onRunnerReview():void; runnerSetup:ReactNode; runnerSheetOpen:boolean; onRunnerSheet(open:boolean):void; onRunnerInterval?(seconds:number):void;

  /** TL;DR mode: every bot is asked for a short answer. */
  tldr: boolean; onTldr(): void;
  /** Pinned for every model in the thread; a pinned message's pin jumps to it. */
  pins: string[]; pinning: boolean; onUnpin(index: number): void;
  /** Messages quoted in the box, waiting to go with the next message. */
  quotes: ReplyQuote[]; onQuotes(next: ReplyQuote[]): void;
  /** The row under each message, as on the desktop. Absent in an unsent new thread. */
  actions?: {
    /** Quote the message, or only the `part` picked in it (Add to chat). */
    onQuote(message: Message, part?: string): void;
    /** More details on a part picked in a message. */
    onExplain(message: Message, part: string): void;
    onCopy(text: string): Promise<boolean>;
    onPin(message: Message): void;
    onGoBack(message: Message): void;
    /** Absent where a thread can't be forked. */
    onFork?: (seq: number) => void;
    /** Start a sub-thread from a reply, or add the picked `part` to one. Absent where a thread can't have them. */
    onSubThread?: (message: Message, part?: string) => void;
    /** The machine can anchor a sub-thread to a reply; without it there's no icon under replies. */
    subThreadAnchors?: boolean;
    /** Why this thread can't have sub-threads of its own. */
    subThreadBlocked?: string;
  };
  /** The Retry or Revert question open under a message. */
  goingBack: GoingBack | null; onGoingBack(next: GoingBack | null): void; onAnswerGoBack(always: boolean): void;
  /** Set for a talk-only chat: no folder, no files, and its own outbox that outlives the app. */
  chat?: ChatThreadExtras;
  /** Open a web link or internal linked-thread citation (`apex-thread://...`). */
  onOpenLink?: (target: string) => void;
  /** The ↰ link at the top of a sub-thread and what it was started from; the ↳ links to this thread's own. */
  parentThread?: ParentThread;
  startedFrom?: Room["startedFrom"];
  subThreads?: SubThreadTarget[];
  /** The conversation is here, from its machine or a saved copy, though it may be empty. */
  loaded: boolean;
  onOpenThread(target: ParsedThreadCitationLink): void;
  /** An agent copy in the Worktrees pane (opened from ⋯) needs you: ⋯ wears an amber dot. */
  worktreesNeedYou?: boolean;
}) {
  const openMarkdownLink = (target: string) => {
    if (props.onOpenLink) { props.onOpenLink(target); return; }
    if (/^https?:/i.test(target)) window.open(target, "_blank", "noopener");
  };
  const linksReady = !props.load || props.messages.length > 0;
  // Until the thread itself is here there's nothing to place the ↳ links by, also when its machine is off and no copy was kept.
  const placedSubThreads = useMemo(() => props.loaded && props.subThreads?.length ? placeSubThreads(props.messages, props.subThreads) : null, [props.messages, props.subThreads, props.loaded]);
  const subThreadLinks = (key: string, targets: readonly SubThreadTarget[] | undefined) => targets?.length
    ? [<SubThreadLinks key={key} targets={targets} onOpen={(roomId) => props.onOpenThread({ roomId, messageRef: null })} />] : [];
  const linksAfter = (message: Message) => subThreadLinks(`sub-links-${message.seq}`, placedSubThreads?.after.get(message.seq));
  const paused = props.link.status !== "online";
  const decisionBackend = props.suggestionHost?.backend ?? null;
  const latest = props.messages.at(-1);
  const busy = Object.keys(props.working).length > 0;
  const { offer, refresh } = useReplyOffer(decisionBackend, props.paneId, !paused && !props.stale, latest?.seq ?? null, busy);
  // A Git card sits under the reply whose receipt Deck accepted, never a newer one.
  const decisionAt = decisionPlace(offer, props.messages.map(m => ({ seq: m.seq, bot: m.speaker.kind === "bot" })));
  const decisionSeq = decisionAt.at;
  const gitAt = props.gitActions && props.gitReceiptSeq != null && props.messages.some(m => m.seq === props.gitReceiptSeq && m.speaker.kind === "bot") ? props.gitReceiptSeq : null;
  const pendingMerge = offer?.decision?.kind === "merging";
  // Older transports and some platforms cannot admit phone Git writes.
  const canShowDecision = offer?.decision?.kind === "question" ||
    props.suggestionHost?.supports("phone_thread_git_v1");
  const decisionCard = decisionBackend && offer?.decision && canShowDecision && (pendingMerge || (!busy && decisionAt.fresh)) &&
    <ReplyDecisionCard key={offer.decision.key} backend={decisionBackend} room={props.paneId}
      who={offer.decision.to && agentLabel(offer.decision.to, props.participants, props.formerParticipants)}
      phone offer={offer} refresh={refresh} focused={false} report={props.onDecisionResult} />;
  const showList = !props.suggestionHost || (offer && offer.mode !== "off" && !offer.decision);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const composerHistory = useComposerHistory(
    JSON.stringify([props.link.id, props.paneId]), props.draft.text,
    value => props.onDraft(typeof value === "function" ? value(props.draft.text) : value),
    () => threadHistoryTexts(props.messages),
  );
  // The keyboard is up while the box has focus; the bot bar folds away until it goes down.
  const [typing, setTyping] = useState(false);
  // A phone on its side folds the bot bar into the title bar. That is decided here, every render,
  // and never saved: rotating once must not change how the thread looks held upright.
  const short = useShortScreen();
  const [shortOpen, setShortOpen] = useState(false);
  useEffect(() => { if (!short) setShortOpen(false); }, [short]);
  // A new thread keeps its bar open: with no agents yet there are no title-bar avatars to tap.
  const crew = crewOpen(props.draftThread || props.emptyWorkerThread ? false : short ? !shortOpen : props.crewShut, typing);
  const foldCrew = (shut: boolean) => { if (short) setShortOpen(!shut); else props.onCrew(shut); };
  const pill = usePillPress(JSON.stringify([props.link.id, props.paneId]));
  // Comparison settings stay read-only here. Built-in controls use local component state.
  const versions = useMemo(() => cardVersions(props.messages), [props.messages]);
  const generatedCandidate = useMemo(() => latestGeneratedCard(props.messages), [props.messages]);
  // One stable reader per sender, so a picture isn't read again on every render.
  const pictureReaders = useMemo(() => new Map<string, (path: string) => Promise<ArrayBuffer>>(), [props.pictures.read]);
  const readPicture = (by: string | null) => {
    const key = by ?? "";
    let read = pictureReaders.get(key);
    if (!read) pictureReaders.set(key, read = (path) => props.pictures.read(path, by));
    return read;
  };
  // The same for videos and songs, which are read in pages and not cached.
  const mediaReaders = useMemo(() => new Map<string, MediaRead>(), [props.pictures.readMedia]);
  const readMedia = (by: string | null) => {
    const key = by ?? "";
    let read = mediaReaders.get(key);
    if (!read) mediaReaders.set(key, read = (path, options) => props.pictures.readMedia(path, by, options));
    return read;
  };
  // Each bot's newest reply, by seq: only that one carries its next steps.
  const newestReply = useMemo(() => {
    const newest = new Map<string, number>();
    for (const message of props.messages) if (message.speaker.kind === "bot") newest.set(message.speaker.id, message.seq);
    return newest;
  }, [props.messages]);
  // The message whose › (or ‹) is open, and the one whose Copy reads "Copied" for a moment, by seq.
  const [messageMenu, setMessageMenu] = useState<number | null>(null);
  const [copied, setCopied] = useState<number | null>(null);
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(copiedTimer.current), []);
  useEffect(() => { setMessageMenu(null); setCopied(null); }, [props.link.id, props.paneId]);
  // A tap anywhere but a message's actions folds them, as a click away does on the desktop; so does Escape.
  useEffect(() => {
    if (messageMenu === null) return;
    const away = (event: Event) => { if (!(event.target as Element).closest?.(".message-actions")) setMessageMenu(null); };
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      chatRef.current?.querySelector<HTMLButtonElement>(`[data-message-more="${messageMenu}"]`)?.focus();
      setMessageMenu(null);
    };
    window.addEventListener("pointerdown", away);
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("pointerdown", away); window.removeEventListener("keydown", key, true); };
  }, [messageMenu]);
  // The Retry or Revert question opens under its message; bring it into view.
  useEffect(() => {
    if (props.goingBack) chatRef.current?.querySelector(".ph-goback")?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [props.goingBack?.message.seq]);
  // Send to ▾ over the quotes: who they're handed to.
  const [handOffOpen, setHandOffOpen] = useState(false);
  useEffect(() => { if (props.quotes.length === 0) setHandOffOpen(false); }, [props.quotes.length]);
  const quoteTo = props.quotes.length ? quoteTarget(props.draft.text.trim(), props.quotes, props.participants) : null;
  const copy = (seq: number, text: string) => {
    void props.actions?.onCopy(text).then((ok) => {
      if (!ok) return;
      setCopied(seq);
      clearTimeout(copiedTimer.current);
      copiedTimer.current = setTimeout(() => setCopied(null), COPIED_MS);
    });
  };
  /** The row under a message and, when it is asking, its Retry or Revert question. */
  const actionsFor = (message: Message, shown: string) => {
    const actions = props.actions;
    if (!actions) return null;
    const going = props.goingBack && props.goingBack.paneId === props.paneId && props.goingBack.message.seq === message.seq ? props.goingBack : null;
    const who = message.speaker.kind === "bot" ? person(message.speaker.id).display_name : "";
    return <>
      <MessageActions message={message} now={now} who={who} shown={shown}
        expanded={messageMenu === message.seq} onToggle={() => setMessageMenu((open) => open === message.seq ? null : message.seq)}
        copied={copied === message.seq} onCopy={() => copy(message.seq, shown)}
        onQuote={() => { actions.onQuote(message); inputRef.current?.focus(); }}
        pinned={props.pins.some((pin) => pinSource(pin) === message.seq)} pinning={props.pinning} onPin={() => actions.onPin(message)}
        busy={working.length > 0} onGoBack={() => actions.onGoBack(message)}
        onFork={actions.onFork && (() => actions.onFork?.(message.seq))}
        onSubThread={actions.onSubThread && actions.subThreadAnchors && message.speaker.kind === "bot" ? () => actions.onSubThread?.(message) : undefined}
        subThreadBlocked={actions.subThreadBlocked}
        asking={going !== null} />
      {going && <GoBackAsk going={going} who={who || "the agent"} nameOf={(id) => person(id).display_name}
        onScope={(scope) => props.onGoingBack({ ...going, scope })}
        onTick={(path) => props.onGoingBack({ ...going, ticked: going.ticked.includes(path) ? going.ticked.filter((p) => p !== path) : [...going.ticked, path] })}
        onAnswer={props.onAnswerGoBack} onCancel={() => props.onGoingBack(null)} />}
    </>;
  };
  const tag = (id: string) => {
    const text = tagFromBar(props.draft.text, props.participants.find((p) => p.id === id), props.participants);
    composerHistory.setText(text);
    requestAnimationFrame(() => { inputRef.current?.focus(); inputRef.current?.setSelectionRange(text.length, text.length); });
  };
  // A suggestion goes into the box to be changed before sending, never straight out.
  const fillStep = (step: NextStep, by: string) => {
    const text = stepDraft(props.draft.text, step.prompt, props.participants.find((p) => p.id === by));
    composerHistory.setText(text);
    requestAnimationFrame(() => { inputRef.current?.focus(); inputRef.current?.setSelectionRange(text.length, text.length); });
  };
  const everyone = props.participants.length > 1 && props.toIds !== null && props.participants.every((p) => props.toIds!.includes(p.id));
  // Typing @ offers the thread's bots above the box; only while the box has the keyboard.
  const [caret, setCaret] = useState<number | null>(null);
  const picking = caret !== null && !paused && props.participants.length > 0 ? mentionPicks(props.draft.text, caret, props.mentionPeople ?? props.participants) : null;
  const choose = (handle: string) => {
    const next = pickMention(props.draft.text, caret ?? props.draft.text.length, picking?.trigger ?? null, handle);
    composerHistory.setText(next.text);
    setCaret(next.caret);
    requestAnimationFrame(() => { inputRef.current?.focus(); inputRef.current?.setSelectionRange(next.caret, next.caret); });
  };
  // Size the box to its text whenever the draft loads or changes, not only while typing.
  useLayoutEffect(() => {
    const input = inputRef.current;
    if (input) fitPhoneComposer(input);
  }, [props.draft.text]);
  const working = Object.entries(props.working);
  const cut = Object.entries(props.cut);
  // Steer now's question opens at the bottom of the chat; bring it above the message box.
  const steerRef = useRef<HTMLDivElement>(null);
  useBackLayer(() => props.onSteerAsk(null), props.queued.some((item) => item.id === props.steerAsk));
  useEffect(() => { if (props.steerAsk !== null) steerRef.current?.scrollIntoView({ block: "nearest" }); }, [props.steerAsk]);
  // The keyboard, or a taller message box, shortens the chat from below. If you were at the end,
  // keep the end in view, as Messages does, instead of letting the newest messages slide under the box.
  const chatRef = useRef<HTMLElement>(null);
  const chatContentRef = useRef<HTMLDivElement>(null);
  const jumpingRef = useRef(false);
  const jumpTimerRef = useRef<number | null>(null);
  const clearJump = () => {
    jumpingRef.current = false;
    if (jumpTimerRef.current !== null) { window.clearTimeout(jumpTimerRef.current); jumpTimerRef.current = null; }
  };
  useEffect(() => () => clearJump(), []);
  /** Opening the quote at the top is reading it: don't follow the end past its start. Folded, go by where you are. */
  const onStartedFrom = (open: boolean) => {
    if (open) { props.onScrolled(false); return; }
    requestAnimationFrame(() => { const box = chatRef.current; if (box) props.onScrolled(isAtBottom(box.scrollTop, box.scrollHeight, box.clientHeight)); });
  };
  const resizedRef = useRef(props.onResized);
  resizedRef.current = props.onResized;
  useEffect(() => {
    const box = chatRef.current;
    if (!box) return;
    const watch = new ResizeObserver(() => resizedRef.current(box));
    watch.observe(box);
    if (chatContentRef.current) watch.observe(chatContentRef.current);
    return () => watch.disconnect();
  }, []);
  // ---- Where you were reading ------------------------------------------------------------------
  // A thread's place is kept as the reply at the top of the screen and how far into it you were, not
  // as a pixel offset: replies that arrived while you were away push the page without moving what you
  // were reading. Swiping back, or reopening the app, finds that reply again. A thread with nothing
  // remembered, or whose reply is gone, follows the newest message; one you left at the end does too.
  const placeKey = `${props.link.id}\u0000${props.paneId}`;
  const places = props.places;
  const restoredFor = useRef<string | null>(null);
  /** The place was found in the copy this phone kept, which can still hold a reply the machine took back. */
  const unchecked = useRef(false);
  // The machine's own copy of the thread is here, so a reply that isn't in it won't come.
  const whole = props.loaded && !props.stale && !props.load;
  const rememberPlace = (box: HTMLElement) => {
    if (restoredFor.current !== placeKey || jumpingRef.current) return;
    // At the end there is no place to keep: the thread follows the newest message from there.
    const place = readReadingPlace(box);
    if (!place) { places.delete(placeKey); return; }
    places.set(placeKey, namedPlace(place, props.messages));
  };
  useLayoutEffect(() => {
    const box = chatRef.current;
    if (!box) return;
    if (restoredFor.current === placeKey) {
      if (!whole || !unchecked.current) return;
      unchecked.current = false;
      const kept = places.get(placeKey);
      if (kept && placeInThread(kept, props.messages, true) === "end") { places.delete(placeKey); props.onScrolled(true); }
      return;
    }
    const place = placeInThread(places.get(placeKey), props.messages, whole);
    // Its replies are still arriving: this runs again when they do, and until then nothing moves.
    if (place === "wait") return;
    if (place !== "end" && applyReadingPlace(box, place)) { props.onScrolled(false); }
    // Hand the thread back to following the newest message; the thread scrolls there as it does for new replies.
    else { places.delete(placeKey); props.onScrolled(true); }
    restoredFor.current = placeKey;
    unchecked.current = !whole;
  }, [placeKey, props.messages.length, whole]);
  // Reply decision cards ("Deck asks:") and next-step pills mount asynchronously after the thread
  // opens; keep the real bottom in view when the reader is still following the end.
  const decisionKey = decisionCard ? offer?.decision?.key ?? "" : "";
  const stepsKey = showList && props.steps ? `${props.steps.offer.by}:${props.steps.offer.steps.length}` : "";
  useLayoutEffect(() => {
    const box = chatRef.current;
    if (!box || restoredFor.current !== placeKey) return;
    if (!decisionKey && !stepsKey) return;
    resizedRef.current(box);
  }, [placeKey, decisionKey, stepsKey, props.messages.length]);
  // ---- Jump to the newest message ------------------------------------------------------------------
  // More than a screen from the end, a round ↓ sits over the chat's bottom-right corner. Replies that land
  // while you're up there widen it to say how many. It reads the same distance the thread uses to decide
  // whether to follow new replies, and a tap hands following back to the thread.
  const [far, setFar] = useState(false);
  const [seenAt, setSeenAt] = useState<number | null>(null);
  const lastSeq = props.messages.at(-1)?.seq ?? 0;
  const lastSeqRef = useRef(lastSeq);
  lastSeqRef.current = lastSeq;
  const measure = (box: HTMLElement) => {
    const gap = box.scrollHeight - box.scrollTop - box.clientHeight;
    setFar(gap > box.clientHeight);
    if (isAtBottom(box.scrollTop, box.scrollHeight, box.clientHeight)) setSeenAt(null);
    else setSeenAt((seen) => seen ?? lastSeqRef.current);
  };
  useEffect(() => { clearJump(); setFar(false); setSeenAt(null); }, [placeKey]);
  // A thread that opens away from the end, or grows while you read, fires no scroll of its own.
  useEffect(() => {
    const frame = requestAnimationFrame(() => { if (chatRef.current) measure(chatRef.current); });
    return () => cancelAnimationFrame(frame);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [placeKey, props.messages.length]);
  const fresh = newBelow(props.messages, seenAt);
  const jump = () => {
    clearJump();
    jumpingRef.current = true;
    jumpTimerRef.current = window.setTimeout(() => {
      jumpingRef.current = false;
      jumpTimerRef.current = null;
      if (chatRef.current) resizedRef.current(chatRef.current);
    }, 600);
    places.delete(placeKey);
    setFar(false);
    setSeenAt(null);
    props.onScrolled(true);
    props.endRef.current?.scrollIntoView({ block: "end", behavior: "smooth" });
  };
  // The title's second line: the project always shows in full, and the machine shortens into the room left.
  // When not even 5.5em is left, the machine drops out; tapping the title still names it in "Where this runs".
  // A worktree comes last, on the same terms, once the machine shows in full.
  const contextRef = useRef<HTMLParagraphElement>(null);
  const [machineFits, setMachineFits] = useState(true);
  const [treeFits, setTreeFits] = useState(true);
  useLayoutEffect(() => {
    const line = contextRef.current;
    if (!line) return;
    const fit = () => {
      const parts = [...line.children] as HTMLElement[];
      const project = parts.find((part) => part.classList.contains("ph-context-project"));
      if (!project) return;
      const style = getComputedStyle(line);
      const icons = parts.filter((part) => !part.classList.contains("ph-context-project") && !part.classList.contains("ph-context-machine") && !part.classList.contains("ph-context-tree"))
        .reduce((sum, part) => sum + part.getBoundingClientRect().width, 0);
      // Three gaps once the machine is in: icon, project, machine, chevron.
      const gap = parseFloat(style.columnGap) || 0, least = 5.5 * parseFloat(style.fontSize);
      const room = line.clientWidth - icons - project.scrollWidth - 3 * gap;
      setMachineFits(room >= least);
      const machine = parts.find((part) => part.classList.contains("ph-context-machine"));
      setTreeFits(machine !== undefined && room - machine.scrollWidth - gap >= least);
    };
    fit();
    const watch = new ResizeObserver(fit);
    watch.observe(line);
    return () => watch.disconnect();
  }, [props.project, props.machine, props.started, props.swipe.place?.of, props.worktree, machineFits]);
  // ---- Swiping to the thread on either side ----------------------------------------------------
  // The Code tab's own detector (swipeIntent, in swipeRelease), so a thumb works the same in both.
  // The messages follow the finger a quarter of the way, as a terminal does, and the thread on that
  // side shows in the gap; letting go past a quarter of the width, or with a flick, opens it.
  const [dragX, setDragX] = useState(0);
  const swiping = useRef<{ x: number; y: number; id: number; at: number; width: number; active: boolean } | null>(null);
  const swipeDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    swiping.current = null;
    if (event.pointerType === "mouse" && event.button !== 0) return;
    // The left edge is iOS's own back gesture, and anything that scrolls sideways keeps its swipe.
    if (edgeSwipe(event.clientX) || swipeBlocked(event.target as Element, event.currentTarget)) return;
    swiping.current = { x: event.clientX, y: event.clientY, id: event.pointerId, at: Date.now(), width: event.currentTarget.clientWidth || window.innerWidth, active: false };
  };
  const swipeMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const start = swiping.current;
    if (!start || start.id !== event.pointerId) return;
    const dx = event.clientX - start.x, dy = event.clientY - start.y;
    if (!start.active) {
      // A tap, a scroll up or down, or a wiggle is not a swipe.
      if (swipeIntent(dx, dy) === null) return;
      start.active = true;
      // From here the gesture is this box's even if the finger leaves it, so the release is never
      // missed and a tap can't fire under a swipe.
      try { event.currentTarget.setPointerCapture(event.pointerId); } catch { /* older WebViews */ }
    }
    setDragX(dx);
  };
  const swipeDrop = () => { swiping.current = null; setDragX(0); };
  const swipeEnd = (event: ReactPointerEvent<HTMLDivElement>) => {
    const start = swiping.current;
    if (!start || start.id !== event.pointerId) return;
    swipeDrop();
    if (!start.active) return;
    const way = swipeRelease({ dx: event.clientX - start.x, dy: event.clientY - start.y, width: start.width, ms: Date.now() - start.at });
    if (way !== "back") props.onSwipe(way);
  };
  /** The thread the finger is dragging towards, or null at the end of the strip. */
  const peek = dragX === 0 ? null : dragX < 0 ? props.swipe.next : props.swipe.previous;
  const lost = cut.filter(([id, part]) => !part.ended && !(id in props.working)).map(([id]) => id);
  const ended = cut.filter(([, part]) => part.ended).map(([id]) => id);
  // Count working seconds and keep message dates current while idle or after sleep.
  const backgroundCommands = props.backgroundCommands ?? [];
  const backgroundHostOffset = props.backgroundHostOffset ?? 0;
  const bgRunning = backgroundCommands.length > 0;
  const bgBots = new Set(backgroundCommands.map((cmd) => cmd.bot));
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const refresh = () => setNow(Date.now());
    refresh();
    const timer = setInterval(refresh, working.length > 0 || bgRunning ? 1000 : 60000);
    document.addEventListener("visibilitychange", refresh);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", refresh); };
  }, [working.length > 0, bgRunning]);
  // Each bot's working line is one line until its chevron opens it: then its steps and the reply so far
  // show as they come in. Remembered per bot while the app is open, so a bot you watch stays open.
  const [watching, setWatching] = useState<Record<string, boolean>>({});
  const watch = (id: string) => {
    const open = !watching[id];
    setWatching((all) => ({ ...all, [id]: open }));
    // Follow it from here, so what streams in next stays in view.
    if (open) requestAnimationFrame(() => props.endRef.current?.scrollIntoView({ block: "end" }));
  };
  const names = useMemo(() => threadNames(props), [props.participants, props.formerParticipants]);
  const person = (id: string) => ({
    id, display_name: speakerLabel(id, names.get(id)),
    look: props.participants.find(participant => participant.id === id)?.look ?? legacyAppearance(id),
  });
  const onlyTarget = props.toIds?.length === 1 ? props.toIds[0] : null;
  const hold = onlyTarget ? props.holds?.participants?.[onlyTarget] : null;
  const heldTarget = onlyTarget && hold && !hold.draining ? person(onlyTarget).display_name : null;
  // Where this thread sits among the open ones: one small dot each, the one on screen lit. No numbers
  // to read and nothing to tap — swiping is what moves you, so the dots only say where you are.
  const place = props.swipe.place;
  const dots = place && (
    <span className="ph-nav-dots" aria-hidden="true">
      {Array.from({ length: place.of }, (_, at) => <i key={at} className={at === place.at ? "on" : ""} />)}
    </span>
  );
  const among = place ? `, ${place.at + 1} of ${place.of} open` : "";
  // A quiet pill in the title bar keeps the run reachable once its line has scrolled away, and says
  // nothing at all once it is over.
  const runnerPill = runnerStatus(props.runner);
  /** What the run is asking, held back while its agent is mid-reply. */
  const runnerQuestion = props.runner && !(props.runner.workers[0] in props.working) ? runnerAsk(props.runner) : null;

  const queueCopy = props.queueing && props.to ? phoneQueueCopy(props.to) : null;
  // One round button: the mic while the box is empty, Send once it has something; while live the call pill stays beside Send.
  const round = composerButton({ hasContent: props.draft.text.trim() !== "" || props.draft.files.length > 0, canCall: !!props.call, live: props.callSlot.live, look: "pill" });
  const asking = (id: string) => props.approvals.some((card) => card.id === id);
  const by = (id: string, live = false, model?: string | null, doing?: string) => {
    const who = person(id);
    const { title, subtitle } = doing ? { title: who.display_name, subtitle: doing } : replyHeading(props.replyNames ?? DEFAULT_REPLY_NAMES, who.display_name, props.modelName?.(id, model) ?? null);
    return <div className="ph-by" style={{ "--agent-color": who.look.color } as CSSProperties}><Avatar seed={who.look.seed} color={who.look.color} size="sm" working={live && !asking(id)} /><span className="ph-by-text"><span className="ph-by-name">{title}</span>{subtitle && <><span className="ph-by-sep" aria-hidden="true">·</span><small>{subtitle}</small></>}</span></div>;
  };
  // The line /compact leaves, as on the desktop: tap it to read what the models now see instead.
  const compactedLine = (cut: NonNullable<Room["compaction"]>) => (
    <details key={`s${cut.upto}`} className="compacted ph-compacted">
      <summary>{cut.by ? `Summarized by ${person(cut.by).display_name}` : "Summarized"} · the models see this instead of the messages above</summary>
      <div className="ph-md"><Markdown text={cut.summary} onOpen={(target) => { if (/^https?:/i.test(target)) window.open(target, "_blank", "noopener"); }} /></div>
    </details>
  );
  return (
    <>
      <header className="ph-nav" inert={props.covered}>
        <button type="button" className="ph-icon ph-nav-back" aria-label={props.backLabel ?? "Back to Threads"} onClick={props.onBack}><ChevronLeft size={26} /></button>
        {/* Tap the title for project and machine, like the model picker in the ChatGPT app. */}
        <button type="button" className="ph-nav-title" aria-label={`${props.draftThread ? "New thread" : props.title}. ${props.project} on ${props.machine}${props.worktree ? `, worktree ${props.worktree}` : ""}${among}. Change where this runs`} onClick={() => props.onSheet("where")}>
          {dots}
          <h2>{props.draftThread ? "New thread" : props.title}</h2>
          <p ref={contextRef} className="ph-context">
            {props.started ? <Lock size={11} /> : props.hostIcon}
            <span className="ph-context-project">{props.project}</span>
            {machineFits && <span className="ph-context-machine">· {props.machine}</span>}
            {machineFits && treeFits && props.worktree && <span className="ph-context-tree">· {props.worktree.split("/").pop()}</span>}
            <ChevronDown size={12} />
          </p>
        </button>
        {!crew && props.participants.length > 0 && (
          <button type="button" className="ph-cluster" aria-label={`Show the agents: ${props.participants.map((p) => p.display_name).join(", ")}`} onClick={() => { inputRef.current?.blur(); foldCrew(false); }}>
            {props.participants.slice(0, 3).map((participant) => (
              <Avatar key={participant.id} seed={participant.look.seed} color={participant.look.color} size="sm" working={(participant.id in props.working || bgBots.has(participant.id)) && !asking(participant.id)} />
            ))}
            {props.participants.length > 3 && <b>+{props.participants.length - 3}</b>}
          </button>
        )}
        {runnerPill && (
          <button type="button" className={`rs-pill ${runnerPill.tone}`} aria-label={`${runnerPill.text}. Open the ${props.runner!.kind}`} aria-expanded={props.runnerSheetOpen} onClick={() => props.onRunnerSheet(true)}>
            <span aria-hidden="true">{props.runner!.kind === "loop" ? "↻" : "◎"}</span><span className="rs-pill-text">{runnerPill.text}</span>
          </button>
        )}
        {props.draftThread
          ? <span className="ph-nav-spacer" />
          : <button type="button" className="ph-icon ph-menu-btn" aria-label={`Thread actions${props.worktreesNeedYou ? ". An agent copy needs you" : ""}`} onClick={props.onMenu}><More size={20} />{props.worktreesNeedYou && <i className="ph-wt-badge" />}</button>}
      </header>
      {/* The thread's bots, pinned under the title: tap to @tag, hold or pull down for details. Folds into the title bar, and while the keyboard is up. */}
      {(props.participants.length > 0 || props.draftThread || props.emptyWorkerThread) && (
        <div className={`ph-crew${crew ? "" : " shut"}`} data-chip-style={props.chipStyle ?? "classic"} inert={props.covered || !crew} aria-hidden={!crew}>
          <div className="ph-crew-row composer-bots" data-chip-style={props.chipStyle ?? "classic"} role="group" aria-label="Agents in this thread">
            {props.participants.length > 1 && (
              <button type="button" className={`ph-crew-pill ph-crew-control${everyone ? " to" : ""}`} aria-label={everyone ? "Everyone. Answers your next message" : "Tag everyone"} onClick={() => tag("all")}>
                <span className={`ph-crew-chip chip chip-name${everyone ? " to" : ""}`}><span className="ph-crew-name chip-label">@everyone</span></span>
              </button>
            )}
            {props.participants.map((participant) => {
              const next = !everyone && props.toIds?.includes(participant.id);
              const live = participant.id in props.working;
              const watchingBg = !live && bgBots.has(participant.id);
              const meter = props.meters[participant.id];
              const left = meter?.context ?? null;
              return (
                <button key={participant.id} type="button" className={`ph-crew-pill${next ? " to" : ""}${asking(participant.id) ? " asking" : ""}`} style={{ "--who": participant.look.color } as CSSProperties}
                  aria-label={`${participant.display_name}${asking(participant.id) ? ", waiting for you" : live ? ", working" : watchingBg ? ", watching" : next ? ", answers your next message" : ""}${left !== null ? `, ${percent(left)}% context left` : ""}${meter?.planLow ? ", plan nearly used up" : ""}. Tap to tag. Hold or pull down for details and settings`}
                  aria-expanded={props.botOpen === participant.id}
                  {...pill.bind(participant.id, (placement) => props.onBot(participant.id, placement), () => tag(participant.id))}>
                  <span className={`ph-crew-chip chip chip-name${next ? " to" : ""}`}>
                    <span className="ph-crew-face">
                      <Avatar seed={participant.look.seed} color={participant.look.color} size="sm" working={(live || watchingBg) && !asking(participant.id)} />
                      {meter?.planLow && <i className="ph-crew-plan" />}
                    </span>
                    <span className="chip-copy">
                      <span className="ph-crew-name chip-label">
                        {participant.display_name}
                        {left !== null && <i className={`ph-crew-meter${meter.low ? " low" : ""}`} style={{ "--left": `${percent(left)}%` } as CSSProperties} />}
                      </span>
                      {(props.chipStyle === "ledger" || props.chipStyle === "two-line") && <span className="chip-details"><span className="chip-phase">{asking(participant.id) ? "Waiting for you" : live ? "Working" : watchingBg ? "Watching" : "Idle"}</span></span>}
                    </span>
                    <span className="ph-crew-chevron" aria-hidden="true"><ChevronDown size={12} /></span>
                  </span>
                </button>
              );
            })}
            {/* Adding and removing bots used to be two levels into ⋯ → Bots, and only while this thread was open. Now it is where the bots are. */}
            <button type="button" className="ph-crew-pill ph-crew-add ph-crew-control" aria-label="Add or remove agents in this thread" onClick={() => { inputRef.current?.blur(); props.onBots(); }}>
              <span className="ph-crew-chip chip chip-name"><span className="ph-crew-control-icon" aria-hidden="true"><Plus size={15} /></span><span className="ph-crew-name chip-label">Agents</span></span>
            </button>
          </div>
          {!props.emptyWorkerThread && <button type="button" className="ph-icon ph-crew-fold" aria-label="Fold the agents into the title bar" onClick={() => foldCrew(true)}><ChevronUp size={18} /></button>}
        </div>
      )}
      {props.feedback}
      {props.imageNotice && <p role="status" className="ph-caption warn">{props.imageNotice}</p>}
      {paused && <p className="ph-caption warn">{props.gate.reason}</p>}
      {/* Pinned for every model, folded to one line; a pin from a message jumps to it. */}
      {props.pins.length > 0 && (
        <details className="pins ph-pins" aria-label="Pinned for every model" inert={props.covered}>
          <summary className="pins-label">Pinned <span>({props.pins.length})</span></summary>
          <div className="pins-list">
            {props.pins.map((pin, index) => <div className="pin" key={pin}>
              {pinSource(pin) !== null
                ? <button type="button" className="pin-text pin-jump" title={pinText(pin)} onClick={() => chatRef.current?.querySelector<HTMLElement>(`[data-seq="${pinSource(pin)}"]`)?.scrollIntoView({ behavior: "smooth", block: "center" })}>{pinText(pin)}</button>
                : <span className="pin-text" title={pin}>{pin}</span>}
              <button type="button" className="icon small" aria-label={`Unpin ${pinText(pin)}`} disabled={props.pinning} onClick={() => props.onUnpin(index)}>×</button>
            </div>)}
          </div>
        </details>
      )}
      <div className={`ph-swap${dragX !== 0 ? " dragging" : ""}`} style={dragX !== 0 ? { transform: `translateX(${dragX / 4}px)` } : undefined}
        onPointerDown={swipeDown} onPointerMove={swipeMove} onPointerUp={swipeEnd} onPointerCancel={swipeDrop} onLostPointerCapture={(event) => { if (swipeLostCapture(event)) swipeDrop(); }}>
      <main ref={chatRef} className="ph-content ph-chat" inert={props.covered}
        onTouchStart={clearJump} onWheel={clearJump}
        onScroll={(event) => {
          const box = event.currentTarget;
          const near = isAtBottom(box.scrollTop, box.scrollHeight, box.clientHeight);
          if (jumpingRef.current) {
            measure(box);
            if (near) { clearJump(); places.delete(placeKey); props.onScrolled(true); }
            return;
          }
          rememberPlace(box);
          measure(box);
          props.onScrolled(near);
        }}>
        <div ref={chatContentRef} className="ph-chat-content">
        {props.parentThread && linksReady && <ParentThreadLink parent={props.parentThread} seed={props.startedFrom} onQuote={onStartedFrom}
          onOpen={() => { const { id } = props.parentThread!; props.onOpenThread({ roomId: id, messageRef: props.startedFrom?.parentId === id ? originRef(props.startedFrom.branchOriginSeq) : null }); }} />}
        {props.fork && <p className="ph-banner">{forkLine(props.fork, props.messages.length, props.approvalStays)}</p>}
        {!paused && props.link.mismatch && (
          <div className="ph-banner warn" role="status">
            <strong>Different builds</strong>
            <p>{props.link.mismatch}</p>
          </div>
        )}
        {props.chat?.banner}
        {paused && !props.chat && (
          <div className={`ph-banner${props.link.problem ? " bad" : ""}`} role="status">
            <strong>{props.link.problem ? `${props.machine} can't connect` : `${props.machine} ${props.link.status === "offline" ? "can’t be reached" : "is connecting"}`}</strong>
            <p>{downLine(props.link).replace(/\.$/, "")}. Your draft stays on this phone until you reconnect.</p>
            <div className="ph-banner-actions">
              {!props.link.problem && <button type="button" onClick={props.onRetry}>Retry now</button>}
              {props.kind === "mac" && props.other && <button type="button" onClick={() => props.onOpenOther(props.other!.id)}>Open {props.other.name} thread</button>}
            </div>
          </div>
        )}
        {/* An old copy on screen says so only if the fresh one is slow, so a quick open doesn't flicker. */}
        {props.stale && !paused && props.messages.length > 0 && (props.load?.failed
          ? <p className="ph-stale failed" role="status">Showing an earlier copy · {props.load.failed.replace(/\.$/, "")} · <button type="button" onClick={props.onRetryLoad}>Try again</button></p>
          : <p className="ph-stale" role="status">{props.load?.slow ? "Still updating…" : "Updating…"}</p>)}
        {props.load && !props.stale && props.messages.length === 0 && working.length === 0 && !paused && (props.chat?.outbox.length ?? 0) === 0 && (
          props.load.failed
            ? <div className="ph-empty ph-loading failed" role="status">
              <h3>Couldn’t load this thread</h3>
              <p>{props.load.failed}</p>
              <button type="button" onClick={props.onRetryLoad}>Try again</button>
            </div>
            : <div className="ph-empty ph-loading" role="status"><p>{props.load.slow ? "Still loading…" : "Loading…"}</p></div>
        )}
        {!props.load && props.messages.length === 0 && working.length === 0 && (!paused || props.chat) && (props.chat?.outbox.length ?? 0) === 0 && (
          <div className="ph-empty">
            <MessageSquare size={30} />
            <h3>{props.chat ? "Start the group chat" : "What are we working on?"}</h3>
            <p>{props.chat ? `${props.participants.map((who) => who.display_name).join(" · ") || "No agents yet"} · ${props.machine}` : <>{props.project} · {props.machine}{props.path && <><br />{props.path}</>}</>}</p>
            {props.startIn && <button type="button" className="ph-empty-tree" aria-label={`Worktree ${props.startIn}. Choose another`} disabled={props.sending} onClick={() => props.onSheet("worktree")}>
              <GitBranch size={16} /><span>{props.startIn}</span><ChevronDown size={14} />
            </button>}
          </div>
        )}
        {subThreadLinks("sub-links-first", placedSubThreads?.first)}
        {/* Each message, then its actions under it: a bot's at the left, yours at the right, as on the desktop. */}
        {props.messages.flatMap((message,index)=>{
          const note=runnerNote(message,props.participants);
          const renderMessage=(message:Message)=>note?.event==="started" ? (
          <section key={message.seq} className="ph-said mine" data-seq={message.seq}>
            <div className="ph-msg human"><p>{note.words}</p><RunnerStartedLabel note={note} /></div>
          </section>
        ) : note ? (
          <section key={message.seq} className="ph-said" data-seq={message.seq}>
            <RunnerNoteLine note={note} onReviewChanges={note.event!=="checked_in"&&props.runner?.id===note.id&&props.runner.changedPaths?.length ? props.onRunnerReview : undefined} />
          </section>
        ) : message.speaker.kind === "human" ? (
          <section key={message.seq} className="ph-said mine" data-seq={message.seq}>
            <div className="ph-msg human">
              <p>{splitTldr(message.text).text}</p>
              {(message.skills?.length ?? 0) > 0 && <div className="msg-skills" aria-label="Attached skills">
                {message.skills!.map((skillId) => {
                  const skill = getDeckSkill(skillId, props.mySkills);
                  return <span key={skillId} className="msg-skill-pill" title={skill ? `${deckSkillCategory(skillId)} — ${skill.description}` : skillId}>{deckSkillTitle(skillId, props.mySkills)}</span>;
                })}
              </div>}
              {(message.droppedSkills?.length ?? 0) > 0 && <div className="msg-skills-dropped" role="status">
                Skills skipped: {message.droppedSkills!.map((id) => deckSkillTitle(id, props.mySkills)).join(", ")}
              </div>}
              <PhonePictures paths={attachedImages(message.text)} read={readPicture(null)} blocked={props.pictures.blocked} /><PhoneMedia videos={attachedVideos(message.text)} audio={attachedAudio(message.text)} by={null} read={readMedia(null)} blocked={props.pictures.blocked} /><LinkedMedia text={splitTldr(message.text).text} onOpenLink={(url) => { if (/^https?:/i.test(url)) window.open(url, "_blank", "noopener"); }} />
            </div>
            {props.interrupted?.[message.seq] && <PhoneInterruptedWorkReply key={JSON.stringify([props.link.id, props.paneId, message.seq])}
              name={person(props.interrupted[message.seq].participant).display_name} disabled={paused || !!props.stale || !!props.load}
              retry={() => props.onRetryInterrupted(message)} />}
            {actionsFor(message, splitTldr(message.text).text)}
          </section>
        ) : (
          <section key={message.seq} className="ph-said" data-seq={message.seq}>
            <div className="ph-msg">
              {by(message.speaker.id, false, message.model ?? null)}
              {message.lateReplyFrom && <p className="late-reply-label">Late reply from {message.lateReplyFrom}</p>}
              {(() => {
                const renderText = (text: string, final = false) => <div className="ph-md"><Markdown text={text} onOpen={openMarkdownLink} fence={(code) => (code.language === CARD_LANGUAGE
                ? <ThreadCard threadId={props.paneId} hostId={props.link.id} source={code.text} seq={message.seq} author={message.speaker.kind === "bot" ? person(message.speaker.id).display_name : "Human"} versions={versions} answers={null} readOnly autoStartKey={generatedCandidate?.key}
                  renderGenerated={final && generatedCandidate?.source === code.text && nativeCards && props.cardHostId && !props.load?.failed && (props.cardSessionFresh || props.stale || props.load) ? (card, version) =>
                    <PhoneGeneratedCard key={JSON.stringify([props.link.id, props.paneId, message.seq, code.text, props.cardEpoch])}
                      hostId={props.covered || !props.cardSessionFresh ? undefined : props.cardHostId} threadId={props.paneId}
                      messageId={JSON.stringify([message.origin ?? null, message.originSeq ?? message.seq, message.at ?? null, message.speaker])} card={card}
                      onDiscuss={snapshot => {
                        const author = message.speaker.kind === "bot" ? person(message.speaker.id).display_name : "";
                        props.onDraft(discussDraft(props.draft.text, `From ${author}'s interface "${card.title}" (v${version}):\n${snapshot}`));
                        inputRef.current?.focus();
                      }} /> : undefined} onOpen={openMarkdownLink} />
                : undefined)} /></div>;
                const saved = savedEntry(props.stepsIndex, message.seq);
                return saved ? <SavedSteps key={`${props.link.id}:${props.paneId}:${message.seq}`} count={saved.count} todoCount={saved.todo_count} todoCompleted={saved.todo_completed} cached={props.loadedSteps.get(message.seq) ?? null} load={() => props.loadSteps(message.seq)} finalText={visibleReply(message.text)} renderText={renderText} renderFinalText={generatedCandidate?.seq === message.seq ? text => renderText(text, true) : undefined} /> : renderText(visibleReply(message.text), true);
              })()}
              <PhonePictures paths={replyImages(message.text)} read={readPicture(person(message.speaker.id).display_name)} blocked={props.pictures.blocked} />
              <PhoneMedia videos={replyVideos(message.text)} audio={replyAudio(message.text)} by={person(message.speaker.id).display_name} read={readMedia(person(message.speaker.id).display_name)} blocked={props.pictures.blocked} />
              <LinkedMedia text={visibleReply(message.text)} onOpenLink={(url) => { if (/^https?:/i.test(url)) window.open(url, "_blank", "noopener"); }} />
              {message.seq === decisionSeq && decisionCard}
              {gitAt === message.seq && props.gitActions}
              {showList && props.steps && message.speaker.kind === "bot" && props.steps.offer.by === message.speaker.id && newestReply.get(message.speaker.id) === message.seq &&
                <ReplyNextSteps key={`${props.link.id}:${props.paneId}:${message.seq}:${JSON.stringify(props.steps.offer.steps)}`} limit={offer?.mode === "next_steps" ? 3 : 1} offer={props.steps.offer} onStep={fillStep} />}
            </div>
            {actionsFor(message, visibleReply(message.text))}
          </section>
        );
          const cutIn=props.compaction&&index===props.compaction.upto?[compactedLine(props.compaction)]:[];
          return [...cutIn,renderMessage(message),...linksAfter(message)];
        })}
        {props.compaction && props.compaction.upto >= props.messages.length && compactedLine(props.compaction)}
        {/* Cut off mid-reply: what it had written stays, dimmed, until its reply lands, even after a reload. */}
        {cut.map(([id, part]) => (
          <section key={`c-${id}`} className="ph-msg ph-was">
            {by(id)}
            {part.text && <div className="ph-md"><Markdown text={part.text} onOpen={() => {}} /></div>}
          </section>
        ))}
        {lost.length > 0 && <p className="ph-cut" role="status">{cutLine(lost.map((id) => person(id).display_name), props.machine)}</p>}
        {ended.length > 0 && <p className="ph-cut" role="status">{endedLine(ended.map((id) => person(id).display_name))}</p>}
        {Object.entries(props.progress ?? {}).filter(([, turn]) => turn.outcome).map(([id, turn]) => {
          // A longer local partial survives host truncation; show its text once, above these retained tool details.
          const displayed = props.cut[id]?.text ? { ...turn, timeline: turn.timeline?.filter((entry) => entry.kind !== "text") } : turn;
          return <InterruptedSteps key={`ended-${id}`} name={person(id).display_name} turn={displayed} renderText={(text) => <Markdown text={text} onOpen={openMarkdownLink} />} />;
        })}
        {/* Each bot's turn: one line with what it is doing and a Stop. Its chevron opens the steps and the reply so far. */}
        {working.map(([id, turn]) => {
          const name = person(id).display_name;
          const structured = turn.work.structured || turn.work.todo.length > 0;
          const open = Boolean(watching[id]);
          const words = toolLine(turnWords(turn, asking(id), props.plan));
          // "Null is writing…", but a named step reads as itself: "Running: npm test".
          const phaseLabel = /^(Thinking|Writing|Working|Planning|Waiting for you)$/.test(words);
          const doing = paused ? "Waiting for connection" : phaseLabel ? `${name} is ${words.toLowerCase()}…` : words;
          const stepCount = turn.work.structured ? turn.work.steps.length : turn.steps.length;
          const companion = phoneCompanionMode({
            asking: asking(id), planning: Boolean(props.plan), phase: turn.phase, offline: paused,
            toolOutsideWindow: !structured && !phaseLabel,
          });
          return (
            <PhoneWorkingTurn key={`w-${id}`} name={name} doing={doing} header={by(id, true)} open={open}
              progressId={`ph-progress-${id}`} onToggle={() => watch(id)} stepCount={stepCount}
              time={elapsed(Math.max(0, now - turn.startedAt))} asking={asking(id)}
              companion={companion} thinkingIndicator={props.thinkingIndicator}
              workingPhrases={props.workingPhrases} activity={phaseLabel ? null : words}
              runKey={`${props.paneId}:${id}:${turn.startedAt}`}
              onStop={!paused ? () => props.onStop(id) : undefined}>
              {structured && <div className="ph-progress"><WorkSteps turn={turn.work} live maxShown={MAX_STEPS_SHOWN} renderText={(text) => <Markdown text={text} onOpen={openMarkdownLink} />} /></div>}
              {open && (
                <div id={`ph-progress-${id}`} className="ph-progress">

                  {!turn.work.structured && turn.steps.length > 0 && <PhoneActivitySteps name={name} steps={turn.steps} active={turn.phase === "tool"} />}
                  {turn.text && !(structured && turn.work.timeline?.length)
                    ? <div className="ph-md ph-draft"><Markdown text={turn.text} onOpen={openMarkdownLink} fence={(code) => (code.language === CARD_LANGUAGE ? <PreparingCard author={name} /> : undefined)} /></div>
                    : turn.steps.length === 0 && !turn.work.structured && <p className="ph-progress-none">Nothing to show yet. Steps and the reply appear here as {name} works.</p>}
                </div>
              )}
            </PhoneWorkingTurn>
          );
        })}
        {backgroundCommands.filter((cmd) => !(cmd.bot in props.working)).map((cmd) => {
          const name = person(cmd.bot).display_name;
          const open = Boolean(watching[`bg:${cmd.id}`]);
          const doing = paused ? "Waiting for connection" : backgroundCommandLabel(cmd);
          const elapsedMs = Math.max(0, now + backgroundHostOffset - cmd.startedMs);
          return (
            <PhoneWorkingTurn
              key={`bg-${cmd.id}`}
              name={name}
              doing={doing}
              header={by(cmd.bot, true)}
              open={open}
              progressId={`ph-bg-${cmd.id}`}
              onToggle={() => watch(`bg:${cmd.id}`)}
              time={cmd.status === "delivering" ? undefined : elapsed(elapsedMs)}
              companion={null}
              runKey={`${props.paneId}:bg:${cmd.id}`}
              onStop={!paused && props.onStopBackground ? () => props.onStopBackground?.(cmd.bot) : undefined}
            >
              {open && (
                <div id={`ph-bg-${cmd.id}`} className="ph-progress">
                  <p className="ph-progress-none"><code>{cmd.command}</code></p>
                </div>
              )}
            </PhoneWorkingTurn>
          );
        })}
        {decisionSeq === null && decisionCard}
        {gitAt === null && props.gitActions}
        {props.approvals.map((card) => (
          <div key={card.request} className="ph-approval">
            <ApprovalCard phoneLook={person(card.id).look} action={card.action.kind === "tool" ? { ...card.action, title: toolLine(card.action.title) } : card.action} request={card.request} by={card.id} name={person(card.id).display_name} hostName={approvalWhere(props.machine, props.path, props.kind)} disabled={paused} onDecide={(approve, always) => props.onDecide(card.request, approve, always)} />
          </div>
        ))}
        {Object.entries(props.holds?.participants ?? {}).map(([id, hold]) =>
          <PhoneParticipantHold key={JSON.stringify([props.link.id, props.paneId, id, hold.pauseId])}
            name={person(id).display_name} hold={hold} disabled={paused || !!props.stale || !!props.load}
            tag={() => tag(id)} act={action => props.onHoldAction(id, hold.pauseId, action)} />)}
        {/* Sent while a bot was mid-reply: it waits here, on the phone, and goes when that bot finishes. */}
        {props.queued.map((item) => (
          <section key={`q-${item.id}`} className={`ph-queued${item.held ? " held" : ""}`} aria-label={`${item.line}: ${item.text}`}>
            <div className="ph-msg human"><p>{item.text}</p></div>
            {props.steerAsk === item.id ? (
              <div ref={steerRef} className="ph-queued-ask" role="alertdialog" aria-label="Steer now?">
                <p><strong>Steer now stops {item.who} mid-reply.</strong> {item.who.includes(" and ") ? "What they were doing may be left half-done. Your message goes as soon as they stop." : "What it was doing may be left half-done. Your message goes as soon as it stops."}</p>
                <div className="ph-queued-actions">
                  <button type="button" className="ph-queued-go" onClick={() => props.onSteer(item.id)}>Steer now</button>
                  <button type="button" onClick={() => props.onSteerAsk(null)}>Cancel</button>
                </div>
              </div>
            ) : (
              <div className="ph-queued-meta">
                <span className="ph-queued-line" role="status">{item.line}</span>
                <span className="ph-queued-actions">
                  {item.unconfirmed ? <button type="button" disabled={paused} onClick={() => props.onRetryQueued(item.id)}>Check delivery</button> : <>
                    {item.steerable && !paused && <button type="button" onClick={() => props.onSteerAsk(item.id)}>Steer now</button>}
                    {item.held && !paused && <button type="button" onClick={props.onResume}>Resume</button>}
                    <button type="button" aria-label={`Edit queued message: ${item.text}`} onClick={() => props.onUnqueue(item.id)}>Edit</button>
                    <button type="button" className="ph-queued-x" aria-label={`Remove queued message: ${item.text}`} onClick={() => props.onRemoveQueued(item.id)}><X size={15} /></button>
                  </>}
                </span>
              </div>
            )}
          </section>
        ))}
        {/* A chat's messages still on the phone, or not yet answered, with what is known about each. */}
        {props.chat?.outbox.map((item) => (
          <section key={`o-${item.id}`} className={`ph-queued${item.kind === "blocked" || item.kind === "interrupted" || item.kind === "fenced" ? " held" : ""}`} aria-label={`${item.line}: ${item.text}`}>
            <div className="ph-msg human"><p>{splitTldr(item.text).text}</p></div>
            <div className="ph-queued-meta">
              <span className="ph-queued-line" role="status">{item.line}</span>
              <span className="ph-queued-actions">
                {item.canRetry && <button type="button" onClick={() => props.chat?.onRetry(item.id)}>Retry</button>}
                {item.canSendAnyway && <button type="button" onClick={() => props.chat?.onSendAnyway(item.id)}>Send here anyway</button>}
                {item.canTakeBack && <button type="button" onClick={() => props.chat?.onTakeBack(item.id)}>Take back</button>}
              </span>
            </div>
          </section>
        ))}
        {/* What the goal or loop asks, in its agent's own bubble. Otherwise one quiet line says where it is. */}
        {runnerQuestion && <section className="ph-msg runner-asking">
          {by(props.runner!.workers[0], false, null, runnerQuestion.state)}
          <RunnerQuestion ask={runnerQuestion} disabled={paused || props.sending} onAnswer={props.onRunnerAnswer} />
        </section>}
        {props.runner && !props.runner.dismissed && (
          <RunnerProgressLine snapshot={props.runner} hostNowOffsetMs={props.runnerHostOffset}
            nameOf={(id) => person(id).display_name} onOpenControls={() => props.onRunnerSheet(true)} />
        )}
        <div ref={props.endRef} />
        </div>
      </main>
        {far && dragX === 0 && (
          <button type="button" className={`ph-jump${fresh > 0 ? " fresh" : ""}`} inert={props.covered} onClick={jump}
            aria-label={fresh > 0 ? `Jump to the newest message. ${fresh} new ${fresh === 1 ? "reply" : "replies"}` : "Jump to the newest message"}>
            <ArrowDown size={fresh > 0 ? 16 : 20} />{fresh > 0 && <span>{fresh} new</span>}
          </button>
        )}
        {/* The thread on that side, while the finger is down: its name, where it lives and what it is
            doing. Not read out — the title line says "3 of 9" and the thread speaks for itself once open. */}
        {dragX !== 0 && (
          <div className={`ph-swap-peek ${dragX < 0 ? "next" : "previous"}`} aria-hidden="true">
            {peek
              ? <><b>{peek.title}</b>{peek.where && <span>{peek.where}</span>}{peek.words && <em>{peek.words}</em>}</>
              : <span className="ph-swap-end">{dragX < 0 ? "Last thread" : "First thread"}</span>}
          </div>
        )}
      </div>
      {/* Text picked inside one message: the desktop's Add to chat and More details, clear of iPhone's own menu. */}
      {props.actions && <PickedText key={`${props.link.id}:${props.paneId}`} chat={chatRef} covered={props.covered} canExplain={!paused && props.participants.length > 0}
        onAdd={(seq, text) => {
          const message = props.messages.find((m) => m.seq === seq);
          if (!message) return;
          props.actions?.onQuote(message, text);
          inputRef.current?.focus();
        }}
        onSubThread={props.actions.onSubThread && ((seq, text) => {
          const message = props.messages.find((m) => m.seq === seq);
          if (message) props.actions?.onSubThread?.(message, text);
        })}
        subThreadBlocked={props.actions.subThreadBlocked}
        onExplain={(seq, text) => {
          const message = props.messages.find((m) => m.seq === seq);
          if (message) props.actions?.onExplain(message, text);
        }} />}
      {/* The start bar stands on its own, above the pill: the composer keeps its shape throughout. */}
      {props.runnerSetup}
      <form className={`ph-composer${props.plan ? " plan" : ""}${props.tldr ? " tldr" : ""}`} inert={props.covered} onSubmit={(event) => {
        event.preventDefault();
        if (props.tldr && props.gate.enabled && !props.sending && !props.attaching) wiggle(inputRef.current?.parentElement ?? null);
        props.onSend();
      }}>
        {props.quotes.length > 0 && (
          <div className="quote-preview ph-quotes">
            <div className="quote-preview-head">
              <span className="quote-count">{props.quotes.length === 1 ? "1 quote" : `${props.quotes.length} quotes`}</span>
              <span className="quote-head-actions">
                <span className="pane-menu-wrap hand-off">
                  {/* These keep the keyboard as it is: the box keeps focus while you pick. */}
                  <button type="button" className="ghost small" aria-expanded={handOffOpen} onPointerDown={(event) => event.preventDefault()} onClick={() => setHandOffOpen((open) => !open)}>
                    {handOffLabel(quoteTo, (id) => person(id).display_name)} ▾
                  </button>
                  {handOffOpen && <span className="pane-menu hand-off-menu" role="menu">
                    {handOffChoices(quoteTo, props.participants.map((p) => ({ id: p.id, name: p.display_name }))).map((choice) => (
                      <button type="button" role="menuitem" key={choice.to} onPointerDown={(event) => event.preventDefault()} onClick={() => { props.onQuotes(props.quotes.map((quote) => ({ ...quote, to: choice.to }))); setHandOffOpen(false); }}>{choice.label}</button>
                    ))}
                  </span>}
                </span>
                {props.quotes.length > 1 && <button type="button" className="quote-clear-all" onPointerDown={(event) => event.preventDefault()} onClick={() => props.onQuotes([])}>Clear all</button>}
              </span>
            </div>
            <div className="quote-preview-list">{props.quotes.map((item, index) => (
              <div className="quote-preview-row" key={`${item.id}:${item.name}:${index}`}>
                <span className="quote-author" title={item.id ? item.name : "You"}>{item.id ? item.name : "You"}</span>
                <blockquote>{item.text}</blockquote>
                <button type="button" className="quote-cancel" aria-label={`Remove quote ${index + 1}`} onPointerDown={(event) => event.preventDefault()} onClick={() => props.onQuotes(props.quotes.filter((_, i) => i !== index))}>×</button>
              </div>
            ))}</div>
          </div>
        )}
        {(props.draft.skills?.length ?? 0) > 0 && (
          <div className="ph-skill-chips" role="list" aria-label="Selected skills for this message">
            {props.draft.skills!.map((skillId) => {
              const skill = getDeckSkill(skillId, props.mySkills);
              const label = deckSkillTitle(skillId, props.mySkills);
              return <span key={skillId} className="skill-chip" role="listitem" title={skill ? `${deckSkillCategory(skillId)} — ${skill.description}` : label}>
                <span className="skill-chip-name">{label}</span>
                <button type="button" className="skill-chip-remove" aria-label={`Remove ${label} skill`} onClick={() => props.onRemoveSkill(skillId)}>×</button>
              </span>;
            })}
          </div>
        )}
        {props.draft.files.length > 0 && (
          <DraftFiles files={props.draft.files} onRemove={props.onRemoveFile} />
        )}
        {props.form}
        {props.plan && <button type="button" className="plan-chip ph-plan" aria-label="Plan is on. Turn it off" onClick={props.onStopPlanning}><span aria-hidden="true">◇</span><span className="plan-chip-label">Plan</span><span className="plan-chip-x" aria-hidden="true">✕</span></button>}
        {picking && picking.picks.length > 0 && (
          <div className="ph-mentions composer-bots" data-chip-style={props.chipStyle ?? "classic"} role="listbox" aria-label="Mention an agent">
            {picking.picks.map((pick) => {
              const isEveryone = pick.id === "all";
              // A "new copy" pick is not on the roster yet, so its id is synthetic: the chip
              // names the original and falls back to the pick's detail, never to that id.
              const asked = pick.id.startsWith("new-copy:") ? pick.id.slice("new-copy:".length) : copyOriginalId(pick.id);
              const live = isEveryone ? null : props.participants.find((participant) => participant.id === pick.id);
              const who = live ?? (asked ? person(asked) : null);
              const name = isEveryone ? "@everyone" : live ? live.display_name : pick.detail || pick.label;
              return (
                // Keep the keyboard up: the box keeps focus while you pick.
                <button key={pick.id} type="button" role="option" aria-selected="false" className={`ph-mention chip chip-name${isEveryone ? " ph-crew-control" : ""}`} style={who ? { "--who": who.look.color } as CSSProperties : undefined} onMouseDown={(event) => event.preventDefault()} onClick={() => choose(pick.handle)}>
                  {who ? <Avatar seed={who.look.seed} color={who.look.color} size="sm" /> : null}
                  <span className="chip-label">{name}</span>
                  <small className="chip-meta">{pick.label}</small>
                </button>
              );
            })}
          </div>
        )}
        {/* One row, as in Messages: + for files and tools, then the message box. */}
        <PhoneComposerRow tools={!props.chat && <button type="button" className="ph-add" aria-label={(props.draft.files.length + (props.draft.skills?.length ?? 0)) > 0 ? `Add files or tools. ${props.draft.files.length + (props.draft.skills?.length ?? 0)} attached` : "Add files or tools"} onClick={props.onOpenComposer}>
            <Plus size={22} />
            {(props.draft.files.length + (props.draft.skills?.length ?? 0)) > 0 && <b className="ph-count">{props.draft.files.length + (props.draft.skills?.length ?? 0)}</b>}
          </button>} inputClassName={props.callSlot.live ? "ph-in-call" : ""}>
            <textarea ref={inputRef} aria-label={props.to ? `Message ${props.to}` : "Message this thread"} rows={1} value={props.draft.text}
              onPaste={(event) => {
                if (props.chat) return;
                const clipboard = event.clipboardData;
                const files = Array.from(clipboard.files);
                if (!files.length) {
                  for (const item of Array.from(clipboard.items)) {
                    const file = item.kind === "file" ? item.getAsFile() : null;
                    if (file) files.push(file);
                  }
                }
                if (!files.length) return;
                event.preventDefault();
                props.onPasteFiles(files);
              }}
              placeholder={props.callSlot.live ? props.callSlot.hint : props.quotes.length ? "e.g. Check this against the tests and say what breaks" : props.plan ? "Plan with the agents — nothing gets changed…" : heldTarget ? `Hold for ${heldTarget}…` : queueCopy ? queueCopy.placeholder : props.composerHint ? props.composerHint : props.tldr ? (props.to ? `TL;DR to ${props.to}…` : "TL;DR: short answers…") : props.to ? `Message ${props.to}…` : "Message the group…"}
              onChange={(event) => { composerHistory.setText(event.target.value); setCaret(event.target.selectionStart); }}
              onKeyDown={(event) => {
                if (picking && picking.picks.length > 0) return;
                composerHistory.onKeyDown(event);
              }}
              onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
              onFocus={(event) => { setCaret(event.currentTarget.selectionStart); setTyping(true); }}
              onBlur={() => { setCaret(null); setTyping(false); }} />
            <button type="button" className="tldr-pill" aria-pressed={props.tldr} aria-label="TL;DR mode"
              // Keep the keyboard up when it is: the box keeps focus.
              onPointerDown={(event) => event.preventDefault()}
              onClick={props.onTldr}><span aria-hidden="true">TL;</span><span aria-hidden="true">DR</span></button>
            {props.call?.(round.mic)}
            {round.send && <button type="submit" className="ph-send" aria-label={props.sending ? `Sending to ${props.machine}` : props.attaching ? "Attaching a file" : heldTarget ? `Hold for ${heldTarget} until resumed` : queueCopy?.sendLabel ?? `Send to ${props.machine}`} disabled={!props.gate.enabled || props.sending || props.attaching}><ArrowUp size={21} /></button>}
        </PhoneComposerRow>
      </form>
      {props.runner && !props.runner.dismissed && props.runnerSheetOpen && (
        <RunnerSheet snapshot={props.runner} hostNowOffsetMs={props.runnerHostOffset} nameOf={(id) => person(id).display_name}
          disabled={paused || props.sending} onAction={props.onRunnerAction} onAnswer={props.onRunnerAnswer} onReviewChanges={props.onRunnerReview} onClose={() => props.onRunnerSheet(false)}
          onUpdateInterval={props.onRunnerInterval} />
      )}
    </>
  );
}

function ProjectSheet({ rows, links, query, machineIcon, onQuery, onPick, blockedReason }: { rows: PickerRow[]; links: LinkView[]; query: string; machineIcon(hostId: string, size?: number): ReactNode; onQuery(value: string): void; onPick(workspace: Workspace): void; blockedReason?(workspace: Workspace): string }) {
  const shown = rows.filter((row) => pickerMatches(row, links.find((link) => link.id === row.hostId)?.name ?? row.hostId, query));
  return (
    <>
      <input className="ph-search" type="search" placeholder="Search projects…" value={query} onChange={(event) => onQuery(event.target.value)} aria-label="Search projects" />
      {shown.length === 0 && <p className="ph-sheet-text">No projects match.</p>}
      {shown.map((row) => {
        const link = links.find((item) => item.id === row.hostId);
        const reason = blockedReason?.(row.workspace);
        const detail = reason || (row.offline && link ? downLine(link) : "");
        return (
          <button key={row.workspace.id} type="button" className="ph-srow" disabled={Boolean(reason) || (row.offline && !row.current)} onClick={() => onPick(row.workspace)}>
            <span className="ph-srow-icon"><Folder size={18} /></span>
            <span className="ph-grow">
              <strong>{row.workspace.name}</strong>
              <small>{link?.name ?? row.hostId} · {homeShort(row.workspace.path) || "no folder"}{detail && ` · ${detail}`}</small>
            </span>
            {row.current ? <span className="ph-srow-icon"><Check size={18} /></span> : machineIcon(row.hostId)}
          </button>
        );
      })}
    </>
  );
}

function WorkSheet({ rows, links, workspaces, project, stays, machineIcon, onPick, onBrowse, onProject, worktree }: {
  /** The worktree an existing thread works in, to read only: ⋯ → Worktrees changes it. */
  worktree: Worktree | null;
  rows: ReturnType<typeof workInRows>; links: LinkView[]; workspaces: Workspace[]; project: string; stays: string | null;
  machineIcon(hostId: string, size?: number): ReactNode; onPick(workspace: Workspace): void; onBrowse(hostId: string): void; onProject(): void;
}) {
  return (
    <div className="ph-location-options">
      <div className="ph-group ph-location-group">
        <div className="ph-location-label">Project</div>
        <button type="button" className="ph-location-choice ph-location-project" onClick={onProject}>
          <span className="ph-location-badge"><Folder size={20} /></span>
          <span className="ph-location-copy"><strong>{project}</strong><small>Change project</small></span>
          <ChevronRight size={18} />
        </button>
      </div>
      <div className="ph-group ph-location-group">
        <div className="ph-location-label">Machine</div>
        <div className="ph-location-machine-list">{rows.map((row) => {
          const link = links.find((item) => item.id === row.hostId);
          const workspace = row.workspaceId ? workspaces.find((item) => item.id === row.workspaceId) ?? null : null;
          const status = link?.status === "online" ? "Online" : link ? downLine(link) : "Unavailable";
          return (
            <button key={`${row.hostId}:${row.path}`} type="button" aria-current={row.current ? "true" : undefined} className={`ph-location-choice ph-location-machine${row.current ? " current" : ""}`} disabled={row.offline && !row.current} onClick={() => workspace && !row.current ? onPick(workspace) : onBrowse(row.hostId)}>
              <span className="ph-location-machine-icon">{machineIcon(row.hostId, 20)}</span>
              <span className="ph-location-copy"><strong>{link?.name ?? row.hostId}</strong><small>{row.path ? homeShort(row.path) : "No copy yet · choose a folder"}</small><small className={`ph-location-status${row.offline ? " offline" : ""}`}>{status}{row.current && !row.offline ? " · tap for another folder" : ""}</small></span>
              {row.current ? <CheckCircle size={22} /> : <ChevronRight size={18} />}
            </button>
          );
        })}</div>
      </div>
      {worktree && <div className="ph-group ph-location-group">
        <div className="ph-location-label">Worktree</div>
        <div className="ph-location-choice">
          <span className="ph-location-badge"><GitBranch size={20} /></span>
          <span className="ph-location-copy"><strong>{worktreeName(worktree)}</strong><small>{tailPath(worktree.path)}</small></span>
        </div>
      </div>}
      {stays && <p className="ph-location-note ph-location-lock"><Lock size={14} /> <span>This thread stays on {stays}. Choose another to start a new thread or fork.</span></p>}
      <p className="ph-location-note">Files stay on each machine.</p>
    </div>
  );
}

/** How a new machine is reached: its QR code, or an address and token typed in. */
type AddHow = "qr" | "ssh" | "address";

function Machines({ machines, links, routes, covered, machineIcon, missing, pairing, setup, openSshSignal, scan, incoming, onIncomingHandled, onIncomingFailed, reserve, adopt, giveBack, onSelect, onAdd, onPair, onRetry, onError }: {
  machines: Machine[]; links: LinkView[]; routes: Record<string, Route | null>; covered: boolean; machineIcon(hostId: string, size?: number): ReactNode; missing: string[];
  /** The native plugin can pair from a QR code. */
  pairing: boolean;
  /** Runs Add a machine's SSH setup. Null outside the iPhone app. */
  setup: SetupRuns | null;
  /** Bumped when Repair with saved sign-in opens SSH setup from a machine page. */
  openSshSignal: number;
  scan: (() => Promise<string>) | null;
  /** A pairing link opened from outside this screen. Uses the same identity rules as a scan. */
  incoming: { id: number; url: string; adding: true } | null;
  /** The link has been handed to pairWith, so a later visit must not pair it again. */
  onIncomingHandled(): void;
  onIncomingFailed(): void;
  /** Camera and paste take the same slot as a link. False leaves the open sheet where it is. */
  reserve(link: string): boolean;
  /** The open camera read a link. True only when that scan still holds the slot. */
  adopt(link: string): boolean;
  /** The slot was taken, then the link was rejected before a sheet opened. */
  giveBack(link: string): void;
  onSelect(id: string): void;
  onAdd(machine: DirectMachine): void; onPair(request: { link: string; kind: MachineKind; id: string; name: string; os: string; customRelay?: string }): void;
  onRetry(id: string): void; onError(message: string): void;
}) {
  const hasMac = machines.some((machine) => machine.kind === "mac");
  const blank = (kind: MachineKind) => ({ name: "", url: "", token: "", kind, id: kind === "server" ? missing[0] ?? "" : "" });
  const [form, setForm] = useState(() => blank(hasMac ? "server" : "mac"));
  const [how, setHow] = useState<AddHow>(defaultAddHow(pairing));
  const [pasted, setPasted] = useState("");
  const [adding, setAdding] = useState(machines.length === 0);
  useEffect(() => {
    if (!openSshSignal) return;
    setHow("ssh");
    setAdding(true);
  }, [openSshSignal]);
  const pairWith = (link: string, held = false): boolean => {
    const trimmed = link.trim();
    // A link already holds the slot. Camera and paste take it here, or leave the open sheet alone.
    if (!held && !reserve(trimmed)) return false;
    try {
      const preview = parsePairingLink(trimmed, undefined, { allowCustomRelay: true });
      const { kind, name, id } = identityFor(machines, preview);
      // Checked now, so a bad name or id doesn't surface only after the machine approved.
      withPairedMachine(machines, { id, name, kind, transport: "iroh", hostEndpointId: preview.host, addrs: preview.addrs, relay: preview.relay, pairedAt: 0 });
      onPair({ link: trimmed, kind, id, name, os: preview.os, ...(preview.customRelay ? { customRelay: preview.relay } : {}) });
      setAdding(false);
      setPasted("");
      return true;
    } catch (error) {
      if (!held) giveBack(trimmed);
      onError(words(error));
      return false;
    }
  };
  // A link from any screen. Kind is taken from the link, not from whatever form was open.
  useEffect(() => {
    if (!incoming) return;
    const link = incoming;
    onIncomingHandled();
    setHow("qr");
    if (link.adding) setAdding(true);
    if (!pairWith(link.url, true)) onIncomingFailed();
  }, [incoming]);
  return (
    <main className="ph-content" inert={covered}>
      <h2>Machines</h2>
      <p className="ph-intro">This phone connects to each machine itself. Servers stay reachable when your Mac sleeps.</p>
      {machines.map((machine) => {
        const link = links.find((item) => item.id === machine.id);
        const paired = isPaired(machine);
        const route = paired && link?.status === "online" ? routes[machine.id] : null;
        const state = !link ? "Connecting…" : link.status === "online" ? route === "direct" ? "Connected · Direct" : route === "relayed" ? "Connected · Relayed" : "Connected" : link.problem ? "Can't connect" : link.status === "offline" ? "Offline" : "Connecting…";
        return (
          <div key={machine.id} className={`ph-group ph-padded${link?.problem ? " bad" : ""}`}>
            <button type="button" className="ph-srow ph-preference" onClick={() => onSelect(machine.id)}>
              {machineIcon(machine.id, 18)}
              <span className="ph-grow">
                <strong>{machine.name}</strong>
                <small><i className={`ph-dot${link?.status === "online" ? " on" : link?.status === "offline" ? " off" : ""}`} />{state}</small>
              </span>
              <ChevronRight size={16} />
            </button>
            {link && link.status !== "online" && link.status !== "connecting" && <p className={link.problem ? "ph-red" : "ph-muted"}>{downLine(link)}</p>}
            {link && link.status === "offline" && !link.problem && <button type="button" className="ph-wide" onClick={() => onRetry(machine.id)}>Retry now</button>}
          </div>
        );
      })}
      {missing.length > 0 && <p className="ph-intro">Your Mac's threads also use {missing.join(", ")}. Pair each one so those threads work here too.</p>}
      {!adding && <button type="button" className="primary ph-wide" onClick={() => { setForm(blank(hasMac ? "server" : "mac")); setHow(defaultAddHow(pairing)); setAdding(true); }}>Add a machine…</button>}
      {adding && how === "ssh" && (
        <div className="ph-group ph-padded ph-form">
          <img className="ph-logo-wide" src="/branding/logo-horizontal.svg" alt="Apex Deck" width="160" height="40" />
          <h3>Add a machine</h3>
          <AddHowPicker pairing={pairing} how={how} onHow={setHow} />
          <RemoteSsh setup={setup} onCancel={machines.length > 0 ? () => setAdding(false) : undefined} onDone={() => setAdding(false)} onPairByQr={() => setHow("qr")} />
        </div>
      )}
      {adding && how !== "ssh" && (
        <form className="ph-group ph-padded ph-form" onSubmit={(event) => {
          event.preventDefault();
          if (how === "qr") { pairWith(pasted); return; }
          try {
            onAdd({ id: form.kind === "mac" ? "local" : form.id.trim(), name: form.name, kind: form.kind, url: form.url, token: form.token });
            setAdding(false);
          } catch (error) { onError(words(error)); }
        }}>
          <img className="ph-logo-wide" src="/branding/logo-horizontal.svg" alt="Apex Deck" width="160" height="40" />
          <h3>Add a machine</h3>
          <AddHowPicker pairing={pairing} how={how} onHow={setHow} />
          {how === "qr" ? <>
            <p className="ph-muted">{PAIR_MACHINE_HINT} On a server, run <code>apex-daemon pair</code>. The name comes from the code.</p>
            {scan && <ScanCodeButton scan={scan} reserve={reserve} adopt={adopt} giveBack={giveBack} onCode={(text) => pairWith(text, true)} onError={onError} />}
            <label className="ph-label">Or paste the pairing link<input value={pasted} onChange={(event) => setPasted(event.target.value)} placeholder="apexdeck://pair?p=…" autoCapitalize="off" autoCorrect="off" spellCheck={false} /></label>
            <button type="submit" className={scan ? "ph-wide" : "primary ph-wide"} disabled={!pasted.trim()}>Pair with link</button>
          </> : <>
            <div className="ph-segment" role="radiogroup" aria-label="Kind">
              <button type="button" role="radio" aria-checked={form.kind === "mac"} disabled={hasMac} onClick={() => setForm({ ...form, kind: "mac", id: "" })}><Laptop size={16} />Mac</button>
              <button type="button" role="radio" aria-checked={form.kind === "server"} onClick={() => setForm({ ...form, kind: "server", id: form.id || missing[0] || "" })}><Globe size={16} />Server</button>
            </div>
            <label className="ph-label">Name<input value={form.name} onChange={(event) => setForm({ ...form, name: event.target.value })} placeholder={form.kind === "mac" ? "Mac Studio" : "Apex-Terminal"} required autoCapitalize="words" /></label>
            {form.kind === "server" && <label className="ph-label">Id<input value={form.id} onChange={(event) => setForm({ ...form, id: event.target.value })} placeholder={missing[0] ?? "h-…"} required autoCapitalize="off" autoCorrect="off" spellCheck={false} /><small>{missing.length > 0 ? `The id your Mac uses for it: ${missing.join(" or ")}` : "The id your Mac uses for this server"}</small></label>}
            <label className="ph-label">Address<input value={form.url} onChange={(event) => setForm({ ...form, url: event.target.value })} placeholder={form.kind === "mac" ? "ws://your-Mac's-address:7421" : "ws://server-address:7420"} required inputMode="url" autoCapitalize="off" autoCorrect="off" spellCheck={false} /></label>
            <label className="ph-label">Daemon token<input type="password" value={form.token} onChange={(event) => setForm({ ...form, token: event.target.value.trim() })} autoComplete="off" autoCapitalize="off" autoCorrect="off" spellCheck={false} required /><small>Paste only the token. Spaces and line breaks are removed.</small></label>
            <button type="submit" className="primary ph-wide">Pair {form.kind === "mac" ? "Mac" : "server"}</button>
          </>}
          {machines.length > 0 && <button type="button" className="ph-plain ph-wide" onClick={() => setAdding(false)}>Cancel</button>}
        </form>
      )}
      <p className="ph-foot">{how === "address" ? "The token works like a password. It stays on this phone." : `Pairing keys stay in this phone's ${Capacitor.getPlatform() === "android" ? "Keystore" : "Keychain"}.`}</p>
    </main>
  );
}

function SideTab({ tab, link, codeMachineId, onCodeMachine, hosts, terminalCwd, agents, bots, covered, library, assistantProjects, assistantRegistryErrors, terminalSwitcherOpen, onTerminalSwitcherOpened, terminalResumeSignal, onTerminalWaiting, terminalHomeSignal, onTerminalViewing, onAssistant, onMachine, agentStatus, assistantRoster, canEditAgents, onNewAgent, onEditAgent }: { tab: Tab; link: LinkView | null; codeMachineId: string | null; onCodeMachine(id: string): void; hosts: PhoneHost[]; terminalCwd(machineId: string): string | null; agents: string[]; bots: (Person & { tool: string; working: string | null; cutOff: string | null })[]; covered: boolean; library: ReactNode; assistantProjects: { workspace: Workspace; link: LinkView | null; allowed: boolean }[]; assistantRegistryErrors: Record<string, string>; terminalSwitcherOpen: boolean; onTerminalSwitcherOpened(): void; terminalResumeSignal: number; onTerminalWaiting(waiting: boolean): void; terminalHomeSignal: number; onTerminalViewing(viewing: boolean): void; onAssistant(workspaceId: string): void; onMachine(id: string): void; agentStatus: string; assistantRoster: ReactNode; canEditAgents: boolean; onNewAgent(): void; onEditAgent(id: string): void }) {
  // The Library lists every paired machine itself, so it doesn't follow one machine or wait on the Mac.
  if (tab === "library") return <main className="ph-content" inert={covered}>{library}</main>;
  const offline = !link || link.status !== "online";
  return (
    <main className="ph-content" inert={covered}>
      {/* Code names its project and machine itself, so only Agents says which machine it follows. */}
      {link && tab === "agents" && <p className="ph-intro"><i className={`ph-dot${link.status === "online" ? " on" : link.status === "offline" ? " off" : ""}`} />{hosts.length > 1 ? <label>Machine <select aria-label="Agents machine" value={link.id} onChange={event => onMachine(event.target.value)}>
        {hosts.map(({ machine }) => <option key={machine.id} value={machine.id}>{machine.name}</option>)}
      </select></label> : <>Follows {link.name}</>}</p>}
      {!link && <div className="ph-empty"><h3>Pair a machine first</h3><p>Open Settings → Machines.</p></div>}
      {link && offline && tab === "agents" && <div className="ph-banner"><strong>{link.name} can't be reached</strong><p>{downLine(link)}</p></div>}
      {tab === "agents" && !offline && agentStatus && <p className="ph-list-note">{agentStatus}</p>}
      {tab === "agents" && !offline && canEditAgents && <>
        <div className="ph-section">Your agents</div>
        <div className="ph-list">
          {/* Making one comes first, so the agent you want is never hidden behind a scroll of the ones you have. */}
          <button type="button" className="ph-srow ph-project-assistant" disabled={!canEditAgents} onClick={onNewAgent}>
            <span className="ph-grow"><strong>+ New agent</strong><small>Start from an agent or tool on this machine.</small></span>
            {canEditAgents && <ChevronRight size={15} />}
          </button>
          {bots.map((bot) => {
            const doing = bot.working ? `Working in ${bot.working}` : bot.cutOff ?? bot.tool;
            return (
              <button key={bot.id} type="button" className="ph-srow ph-project-assistant" disabled={!canEditAgents} onClick={() => onEditAgent(bot.id)} aria-label={`${bot.display_name}, ${bot.working ? `working in ${bot.working}` : bot.cutOff ?? bot.tool}. Change or delete this agent`}>
                <Avatar seed={bot.look.seed} color={bot.look.color} working={bot.working !== null} />
                <span className="ph-grow"><strong>{bot.display_name}</strong><small className={bot.working ? "ph-mint" : bot.cutOff ? "ph-amber" : undefined}>{doing}</small></span>
                {canEditAgents && <ChevronRight size={15} />}
              </button>
            );
          })}
        </div>
        {bots.length === 0 && <p className="ph-list-note">No agents yet. Make one with + New agent, or save one from a thread on this machine.</p>}
      </>}
      {tab === "agents" && assistantRoster}
      {tab === "agents" && <>
        <div className="ph-section">Project assistants</div>
        {assistantProjects.length === 0
          ? <p className="ph-list-note">No projects yet. Add one from Threads to set up the assistant.</p>
          : <div className="ph-list">{assistantProjects.map(({ workspace, link: projectLink, allowed }) => {
            const available = projectLink?.status === "online" && allowed;
            const error = assistantRegistryErrors[workspace.id];
            const detail = error ? `Assistant unavailable: ${error}`
              : !projectLink ? "Pair its machine to this phone"
              : projectLink.status !== "online" ? downLine(projectLink)
                : `${projectLink.name} · Open project assistant`;
            return <button key={workspace.id} type="button" className="ph-srow ph-project-assistant" disabled={!available} onClick={() => onAssistant(workspace.id)}>
              <span className="ph-grow"><strong>{workspace.name}</strong><small>{detail}</small></span>
              {available && <ChevronRight size={15} />}
            </button>;
          })}</div>}
      </>}
      {link && !offline && tab === "agents" && <>
        <div className="ph-section">Installed on {link.name}</div>
        {agents.length === 0
          ? <p className="ph-list-note">No coding agents found.</p>
          : <div className="ph-list">{agents.map((agent) => <div key={agent} className="ph-srow"><span className="ph-grow"><strong>{agent}</strong><small>Ready</small></span></div>)}</div>}
      </>}
      {codeMachineId && <PhoneTerminal machineId={codeMachineId} onMachineChange={onCodeMachine} hosts={hosts} cwdForMachine={terminalCwd} hidden={tab !== "code"} openSwitcher={terminalSwitcherOpen} onSwitcherOpened={onTerminalSwitcherOpened} resumeSignal={terminalResumeSignal} onWaitingChange={onTerminalWaiting} homeSignal={terminalHomeSignal} onViewingChange={onTerminalViewing} />}
    </main>
  );
}
