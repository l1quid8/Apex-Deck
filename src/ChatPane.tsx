import { useComposerHistory } from "./useComposerHistory";
import { spendOnce } from "./resetCredits";
import { threadHistoryTexts } from "./composerHistory";
import { stepDraft } from "./phone/stepDraft";
import { addTokenUsage } from "./tokenUsage";
import { gatewayPlan, planProvider, planModel } from "./gatewayTelemetry";
import { RunnerProgressLine } from "./runner/RunnerProgressLine.tsx";
import { RunnerControlsView } from "./runner/RunnerControlsView.tsx";
import { RunnerStartBar } from "./runner/RunnerStartBar.tsx";
import { RunnerNoteLine, RunnerStartedLabel } from "./runner/RunnerNoteLine.tsx";
import { RunnerQuestion } from "./runner/RunnerQuestion.tsx";
import { oneAtATime, runnerAsk, type RunnerAnswer } from './runner/ask.ts';
import { runnerNote } from './runner/notes.ts';
import { runnerAnswerTalk, runnerTalk, type RunnerOutcome } from './runner/talk.ts';
import { useRunner } from './runner/useRunner.ts';
import { runnerCommand, runnerAction } from './runner/client.ts';
import { applyIntervalUpdate, runnerHeaderPill } from './runner/desktopHost.ts';
import { useRunnerOffer, type RunnerOffer } from './runner/useRunnerOffer.ts';
import { defaultLimitsForKind, formatInterval, type RunnerKind, type RunnerConfig, type RunnerSnapshot } from './runner/types.ts';
import { ThreadComposerBox, ComposerModeControls } from './ThreadComposer';
import { pathBase } from "./paths";
import { LOCAL_HOST_NAME } from "./hostFacts.ts";
import './runner/runner.css';
import { changeFolder, type MountBoundary } from "./worktreeMount";
import { VoiceCallBar, VoiceCallCapsule, VoiceCallControls, useVoiceHint, useVoiceSlot, type VoiceWho } from './voice/VoiceCallControls';
import { PaneVoicePortal } from './PaneHead';
import { VoiceSampleButton } from './voice/VoiceSampleButton';
import { composerButton } from './voice/callView';
import { registerVoiceThread, unregisterVoiceThread, scopeKey } from './voice/coordinator';
import { createThreadVoiceBridge } from './voice/threadBridge';
import { CALL_VOICES, defaultVoiceOf, readVoiceSettings, preferenceFor } from './voice/settings';
import { voiceLabel } from './voice/callView';
import type { VoiceSettings, VoiceTurn } from './voice/types';
import { useHostConnection } from "./useHostConnection";
import { composerRef } from "./composerIdentity";
import { ConnectionBanner } from "./ConnectionBanner";
import { subscribeToImports } from "./legacyImportRefresh.ts";
import { LegacyBadge, LegacyImportPanel } from "./LegacyImportScreen";
import { hostCanMutate } from "./hostAvailability";
import { isThreadCitationUrl, parseThreadCitationLink, type ParsedThreadCitationLink } from "./subThreads.ts";
import { createAttachRetry, createRoomRecovery, createRoomTotalsRefresh, isWaitingForOwner, loadRoomAttach, loadRoomState, loadRoomTotals, logMessageCollision, messageDedup, representedRoomEvent } from "./roomRecovery.ts";
import { aboveAnchor } from "./floating";
import { fitHeight, fitSteps } from "./fit";
import { actionChevron, messageTime } from "./messageActions";
import { useThreadPinActions } from "./thread/useThreadPinActions";
import { messagePinChange, type PinChange } from "./thread/threadActions";
import { pinSource, pinText, pinsBefore, pinsAfterClear } from "./messagePins";
import { CURATE_WORKING, curateNotice, failedNotice, isCurating, isSealed, noteLines, noteTitle, undoNotice, withCurationNotes } from "./curationNotes";
import { REPLY_POLICIES } from "./ReplyPolicyPicker";
import { BotSettings } from "./BotSettings";
import type { AllowedRule, BackgroundCommand, Curation, NextStep, PlanRun, PlanWindow, RevertPlan, Speaker, ThreadStatus, ToolInventorySource, ToolServer } from "./types";
import { resolveMessage, type MessageTarget } from "./globalSearch.ts";
import { QuickResets } from "./PlanResets";
import { ArtifactButton, type CodeChoice } from "./ArtifactButton";
import { DesignChip } from "./DesignChip";
import { CodeRunBox, RunButton, outputForMessage } from "./CodeRunBox";
import { commandFrom, isRunnable } from "./codeRun.ts";
import { useCodeRuns } from "./useCodeRuns.ts";
import type { CodeInfo } from "./Markdown";
import { parseBlocks } from "./markdownText";
import { ModDock, useMods } from "./ModView";
import { modHost } from "./mods/host";
import { ArtifactsPanel, DEFAULT_VIEW, type ArtifactsHost, type PanelView } from "./ArtifactsPanel";
import { MediaPinContext } from "./media/MediaView";
import { useArtifactPins } from "./media/artifactPins";
import { updateArtifacts } from "./artifactUpdates";
import { EMPTY_ARTIFACTS, MAX_SOURCE, addArtifact, addVersion, codeChoices, kindForPath, kindOf, pickVersion, opensItself, readArtifacts, artifactAutoOpen, upsertFromFile, fromReply, type ArtifactFile } from "./artifacts";
import { parseServerRequests, resolveServerRequests } from "./serverRequests";
import { findServerUrls, isLocalHost, normalizeAddress } from "./previewAddress";
import { applyHistoryChange, historyConfirmation, planHistoryChange, retryBot } from "./threadHistoryActions";
import { failedLine, goBackTitle, saveGoBackAlways, type GoBack, type RevertScope } from "./revertConfirm";
import { saveThreadSteer, steerAnswer, steerAsks, threadSteer, type SteerAnswer, type ThreadSteer } from "./steerConfirm";
import { backgroundCommandLabel, composerCopy, doingNow, elapsed, headLine, heardFrom, isCommandLine, quietLine, threadStatusOf, type BotProgress } from "./composerStatus";
import { botIdentity, mentionable, mentionFor, slug } from "./slug";
import { copyRenamer, savedToAgents, type CopyOutcome, type CopyRename } from "./agentRenames";
import { cleanRoles, withRoles, type AgentRole } from "./agentRoles";
import { AgentRolesField } from "./AgentRolesField";
import { nameForModel, uniqueName } from "./quickAdd";
import { changeRoster, copiesUnderOriginals, copyOriginalId, speakerLabel, threadNames, type ThreadRoster } from "./copyNames";
import { addInOrder, batchLabel, checkBatch, lineupText, MAX_NEW_BOTS, splitAdded } from "./batchAdd";
import { Fragment, memo, type CSSProperties, type ReactNode, type WheelEvent, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { ComposerMenu, type ComposerMenuHandle } from "./ComposerTools";
import { appendToolToken, findTrigger, insertAt } from "./composerMenu";
import { deckSkillCategory, deckSkillTitle, getDeckSkill, MAX_MESSAGE_SKILLS } from "./deckSkills";
import { useMySkills } from "./useMySkills";

export const INSERT_COMPOSER_EVENT = "deck:insert-composer";
import { createPortal } from "react-dom";
import { ThreadDetails, type DetailsHost } from "./ThreadDetails";
import type { Backend, KeyState, ProviderConnection } from "./backend";
import { DEFAULT_LANDING_TEXTURE, keyNameFor, type LandingTextureSettings } from "./settings";
import { LandingTexture } from "./landing/LandingTexture";
import { DEEPSEEK_BASE_URL, providerEnabled, providerForConfig, savedAgentOn } from "./providers";
import { registerRoom, startHub } from "./hub";
import { rememberModel, rememberedModels } from "./modelMemory";
import { AGENT_EFFORTS, AGENT_MODELS, API_EFFORTS, apiModelGroups, defaultEffortFor, effortLabel, effortsFor, findModel, modelGroups } from "./models";
import type { PickerGroup } from "./Picker";
import { ModelSearchList, ProviderGrid, Segmented, versionBadge } from "./AgentPicker";
import { PersonaDraft } from "./PersonaDraft.tsx";
import { personaWriters } from "./personaDraft";
import { ProviderLogo } from "./providerLogos";
import { ProviderDialog } from "./ProviderDialog";
import { lacksKey, providerHost, providerLogoFor, providerOf } from "./providerList.ts";
import { keepsProviders, useProviders } from "./useProviders";
import { DeckIcon } from "./DeckIcon";
import { ReadAloudAction } from "./ReadAloudAction.tsx";
import { Avatar, type Refills } from "./Avatar";
import { contextLevel, countdown, resetLabel, resetTooltip, contextLine, isLow, liveWindows, percent, planLevel, planLine, shortCount, spendLine, tokenLine, windowLabel, type Levels } from "./battery";
import { CompactIcon, TokenIcon, UsageRing } from "./QuickControls";
import { AGENT_LABEL, chipDescription, foldedFor, levelsShown, saveFolded, type ChipParts } from "./botChip";
import { planOf, planRefreshEvery, usePlans } from "./plans";
import { DEFAULT_REPLY_NAMES, modelSetting, modelWords, replyHeading, type ReplyNames } from "./replyNames";
import { AGENT_COLORS, createAppearance, legacyAppearance, type AgentAppearance } from "./identicon";
import { HexColorPicker } from "./HexColorPicker";
import { afterRound, type Attention, type Signal } from "./attention";
import { ApprovalCard, type MadeChange } from "./ApprovalCard";
import { QuestionForm } from "./QuestionForm";
import { ReplyDecisionCard, useReplyOffer } from "./ReplyDecisionCard";
import { ReplyNextSteps } from "./ReplyNextSteps";
import { decisionPlace, visibleReply } from "./replyDecision";
import { gitCardBranchActions, gitCardReply } from "./gitChanges";
import { CLEAR_BUSY, CLEARED, commandRefusal, imageLabel, imageMessage, unknownCommand } from "./commandRules";
import { answerText, dismissSteps, formKey, formView, forgetQuestions, questionSignal, questionSnapshot, recordQuestion, restoreRoomQuestions, subscribeQuestions, suggestionHint, type FormView } from "./questions";
import { recordApproval, approvalSignal, approvalSnapshot, cardsByBot, deadlineNote, forgetRoom, openCards, subscribeApprovals } from "./approvals";
import { REMOVED_NOTE_MS, allowedLine, describeRule, removedLine } from "./allowedRules";
import { accessNoteExpiry } from "./accessChange";
import { exportFileName, exportHtml, exportJson, exportMarkdown, type ThreadExport } from "./exportThread";
import { lastReply } from "./threadCopy.ts";
import { threadStarted } from "./destinations.ts";
import { WorkBar, type WorkContext, type WorkTool } from "./WorkBar";
import { recentFiles } from "./recentFiles.ts";

/** What a ⋯ menu can ask an open or closed thread to do. */
export type ThreadMenuRequest = "fork" | "export" | "share_pdf" | "copy_markdown" | "copy_reply";
import { DiffPanel } from "./DiffPanel";
import { ChangedFilesStrip } from "./ChangedFilesStrip";
import { GitChangesMenu, type GitMenuRequest } from "./GitChangesMenu";
import { MAX_STEPS_SHOWN, SavedSteps, WorkSteps, InterruptedSteps } from "./WorkSteps.tsx";
import { WorkingReplyActions } from "./WorkingReplyActions";
import { ParticleActivity } from "./ParticleActivity.tsx";
import { DEFAULT_THINKING_INDICATOR, type ThinkingIndicator } from "./thinkingMotion";
import { companionModeFor, companionStatusFor } from "./liveCompanionState.ts";
import { applyStepEvent, createStepsIndexLoader, currentActivityLabel, dropStepsFrom, emptyTurnSteps, hasLiveActivityWindow, restoreTurnSteps, readReplySteps, savedEntry, type TurnSteps } from "./workSteps.ts";
import { applyProgressEvent, restoreProgress, type TurnProgress as TurnProgressMap } from "./turnProgress.ts";
import { createLiveText } from "./liveText.ts";
import { LiveReplies, type DrawReply } from "./LiveReplies.tsx";
import { turnFilesFor } from "./turnChanges";
import { nextReviewNumber, reviewDraft, reviewFileNames, reviewPatch, reviewPatches, reviewerRows } from "./review";
import { RichText } from "./RichText";
import { Markdown } from "./Markdown";
import { StillWhileTyping, useTyping } from "./StillWhileTyping";
import { PlanChip } from "./PlanChip";
import { chipRun, planShowsChip, upsertRun } from "./planRunModel";
import { PreparingCard } from "./interactiveAnswers/AnswerCard.tsx";
import { createAnswerStore, discardAnswerSettingsAfter, flushAnswerStores, retainAnswerStore } from "./interactiveAnswers/answerStore.ts";
import { CARD_LANGUAGE, type AnswerStore } from "./interactiveAnswers/contract.ts";
import { cardVersions, discussDraft, latestGeneratedCardKey } from "./interactiveAnswers/share.ts";
import { ThreadCard } from "./interactiveAnswers/ThreadCard.tsx";
import { copyText, plainCopy } from "./copyText";
import { ParticipantQueues, queuedSticky, type ParticipantMessage, type QueueHold, type TurnKind } from "./turnQueue";
import { queueSync } from "./phoneQueue";
import { handOffChoices, handOffLabel, moreDetailsText, partQuote, quoteFor, quoteTarget, replyText, replyLead, replyWith, type ReplyQuote } from "./reply";
import { SelectionActions } from "./SelectionActions";
import { MenuList } from "./Menu";
import { originRef, type ParentThread, placeSubThreads, resolveThreadCitationSeq, START_NEW_SUB_THREAD, SUB_THREAD_FROM_REPLY, subThreadAnchor, subThreadUsed, type SubThreadRequest, type SubThreadTarget } from "./subThreads";
import { ParentThreadLink, SubThreadLinks } from "./SubThreadLinks";
import { checkingImages, imageInputNotice } from "./imageInput";
import { attachedAudio, attachedImages, attachedVideos, attachmentName, isImage, replyAudio, replyImages, replyVideos, withAttachments, type Attachment } from "./attachments";
import { keptMedia, mediaKind, priceLabel, unknownModel } from "./media";
import { atAddress, keyHomes, keyNameOf, providerAt, withKeyHome, type KeyHome } from "./keyHome";
import { mediaSendsFor, missingPicture, priceSend, sourceKey } from "./mediaPrice";
import { ModelMetricPills } from "./ModelMetricPills";
import { METRICS_CAPABILITY, metricsRequest } from "./modelMetrics.ts";
import { botGroups, reasoningLevels, toolLine } from "./phoneRules";
import { AttachedMedia } from "./AttachedImages";
import type { MediaRead } from "./media/useMediaUrl";
import { LinkedMedia } from "./media/LinkedMedia";
import { saveTldr, splitTldr, tldrFor, wiggle, withTldr } from "./tldr";
import { applyReadingPlace, cardsOutOfView, firstUnseen, isAtBottom, nestedScrollTakesWheelUp, stillFollowing, newPill, owners, placeToRestore, readReadingPlace, seenList, seenMark, unseenCount, waitingLine, type CardBox, type ReadingPlace } from "./transcriptPlace";
import { exampleRows, recipientName, pickLead, namedIn, keptNames, hasMention, asksOnlyNewCopyOf } from "./recipients";
import { askerOf, hopNotice, letLabel, liveActions, retryFor, stillHere, type NoticeAction } from "./noticeActions";
import { FEEDBACK_NOTICE_MS, appendInlineNotice, earliestInlineNotice, expireInlineNotices, removeInlineNotice } from "./feedbackNotice";
import { parseComposer, parseQueueEdit, postable, type Command } from "./commands";
import type {
  Access,
  AgentInfo,
  AgentTool,
  Message,
  ApiModel,
  ModelChoice,
  ParticipantBackend,
  ParticipantConfig,
  RoomEvent,
  RoomOptions,
  Speed,
  TurnPolicy,
  ThreadDiff,
  TokenTotals,
} from "./types";
import { SPEED_OPTIONS, supportsSpeed } from "./speed";

/** What the Plan tab needs from a thread. */
export interface PlanFeed {
  runs: PlanRun[];
  decide: (request: string, approve: boolean, skip: string[]) => Promise<void>;
  stop: (who: string) => Promise<void>;
}

import { composeWire } from "./wireText";
import { Unsent } from "./turnQueue";
import type { AssistantVisiblePane } from "./assistantRegistry";
import { WORKER_THREADS, confirmOriginalRemoval, originalAgent, teammate, teammateBlock, teammateHint, workerControlBlock, workerMemberBlock } from "./workerThread";
import { filterRemoteWorkerProfiles, openWorkerPicker, type WorkerProfiles } from "./workerProfiles";
import { interruptedWorkReplies } from "./workParticipantHolds";
import { HostHeldRow, InterruptedReply } from "./HostHeldRow";
import type { ParticipantHold, SubThreadSeed } from "./generated/protocol";
import { ParticipantPause, QueueRowResume } from "./QueueResumeControls";
import type { PendingFile, QueueRef, ThreadSendApi } from "./threadSendApi";

interface Props {
  tagThreads?: { paneId: string; hostId: string; title: string; project: string; outside?: boolean }[];
  onTagThread?: (fromPaneId: string, picked: { paneId: string; hostId: string }, draft: { text: string; tldr: boolean }, triggerStart: number, triggerEnd: number) => void;
  multiWaiting?: boolean;
  multiBlocked?: boolean;
  onOpenMulti?: () => void;
  onSendApi?: (paneId: string, api: ThreadSendApi | null) => void;
  dock?: { target: boolean; slot: HTMLElement | null; multi?: boolean; since?: number };
  onWantComposer?: (paneId: string) => boolean;
  /** Feeds the Plan tab. Left out where there is no tab, which keeps the approval card. */
  onPlanRuns?: (id: string, feed: PlanFeed) => void;
  onOpenPlan?: (paneId: string, request: string) => void;
  talkOnly?: boolean;
  chatDraft?: string;
  onChatDraft?: (text: string) => void;
  onChatSend?: (text: string, skills?: string[]) => void;
  onManageSkills?: () => void;
  onCreateSkill?: () => void;
  chatBlocked?: string | null;
  /** What a message here would do, shown in the empty box in place of the usual words. */
  composerHint?: string | null;
  /** Set for a job's own thread: how many attempts it had if it is over and a message may start it again, else null. */
  jobReopenAfter?: number | null;
  /** In a job's own thread: how many attempts the job has, so Steer ends the one on screen and no later one. */
  jobAttempt?: number;
  workerTier?: "read_only" | "chat" | "full";
  chatReadOnly?: boolean;
  onChatAddBot?: () => void;
  chatDelivery?: import('react').ReactNode;
  onChatParticipants?: (bots: ParticipantConfig[]) => void;

  voiceSettings?: VoiceSettings;
  onVoiceSettings?: (settings:VoiceSettings)=>void;
  onVoiceFocus?: (roomId:string)=>void;
  /** The side panel's Goal and Loop tabs. This thread draws its run into the one that matches. */
  goalSlot?: HTMLElement | null;
  loopSlot?: HTMLElement | null;
  /** Bring that tab to the front. */
  onOpenRunnerControls?: (kind: RunnerKind) => void;
  /** This thread's goal or loop as it changes, on any machine, so the panel tab can name it. */
  onRunner?: (paneId: string, snapshot: RunnerSnapshot | null) => void;
  /** A goal or loop started here, with these words. */
  onRunnerStarted?: (objective: string) => void;
  pane: AssistantVisiblePane;
  /** The workspace folder. Command-line participants run here. */
  cwd: string;
  onFolder?: (cwd: string) => void;
  onWorktrees?: () => void;
  /** Which coding agents are installed, to enable their presets. */
  agents: AgentInfo[];
  backend: Backend;
  focused: boolean;
  /** Keep background subscriptions active without rendering hidden transcripts. */
  visible?: boolean;
  /** The workspace's name, for the details sidebar heading. */
  workspaceName?: string;
  /** What the thread reports to App: the pane head's words, and who is replying or waiting on a card. */
  onStatus?: (paneId: string, status: ThreadStatus) => void;
  /** Save where you stopped reading: the seq of the newest message you saw at the bottom, or -1 after /clear. */
  onSeen?: (paneId: string, seq: number) => void;
  /** Agents only: bumped to open the new agent form. */
  addRequest?: number;
  onActivity: (paneId: string) => void;
  /** Raise or clear (with `null`) this chat's request for attention. */
  onSignal?: (paneId: string, kind: Attention | null, note?: string) => void;
  /** Raise (with the flag) or clear (with `null`) this chat's blocking flag for its open approval cards. */
  onApprovals?: (paneId: string, signal: Signal | null) => void;
  /** The newest local server address a bot mentioned in a finished reply. */
  onServer?: (paneId: string, address: string) => void;
  /** Show a local server in a Preview beside this thread: a link you clicked, or (`auto`) one a bot just named. */
  onPreview?: (address: string, auto: boolean) => void;
  profiles: ParticipantConfig[];
  onProfilesChange: (profiles: ParticipantConfig[]) => void;
  profileMode?: boolean;
  /** Agents renamed in the Agents tab: this chat renames its copy of each, once. */
  copyRenames?: CopyRename[];
  /** What this chat did with a rename, for the note in the app. */
  onCopyRenamed?: (seq: number, outcome: CopyOutcome) => void;
  onFork?: (title: string, upto: number | null, at: number) => Promise<string>;
  /** Start or add to a sub-thread. Absent where this thread can't have any. Rejects with the reason on failure. */
  onSubThread?: (request: SubThreadRequest) => Promise<void>;
  /** This host can start a sub-thread from one reply; without it the reply action is hidden. */
  subThreadAnchors?: boolean;
  /** Why sub-threads are off here, such as "1-level max". */
  subThreadBlocked?: string;
  /** This thread's live sub-threads, for the highlight menu and the ↳ links in the conversation. */
  subThreads?: readonly SubThreadTarget[];
  /** The thread this one was started under, for the ↰ link at the top of the conversation. */
  parentThread?: ParentThread;
  /** Quotes sent here from the parent thread, added to the message box once per id. */
  incomingQuotes?: { id: string; quotes: ReplyQuote[] };
  onIncomingQuotesTaken?: (id: string) => void;
  /** The Work bar above the message box: project, Files, Tools and where it runs. Threads only. */
  work?: WorkContext;
  /** A started thread was pointed somewhere else: ask New thread or Fork there. With `why`, it couldn't move there, and Fork isn't offered. */
  moveAsk?: { stays: string; project: string; host: string; why?: string; onNew(): void; onFork?(): void; onCancel(): void };
  /** Fork, Export, Share or Copy chosen in a ⋯ menu. Cleared after it is taken. */
  menuRequest?: { id: string; action: ThreadMenuRequest };
  /** A message Search Deck landed on: scroll to it and outline it, once per `id`. */
  reveal?: { id: string; target: MessageTarget };
  /** `changed` when that message is gone or no longer the one that was found. */
  onRevealed?(id: string, changed: boolean): void;
  /** Open a linked-thread citation (`apex-thread://...`) clicked inside a reply. */
  onOpenThreadCitation?: (target: ParsedThreadCitationLink) => void;
  /** A cited message landed on from a linked-thread citation link: scroll to it and outline it. */
  citationReveal?: { id: string; messageRef: string | null };
  /** `missing` when the cited message could not be found in this transcript. */
  onCitationRevealed?: (id: string, missing: boolean) => void;
  /** Copy › text this thread built (as Markdown, or its last reply), for App to put on the clipboard. */
  onCopy?: (text: string, kind: "markdown" | "reply") => void;
  /** The request was taken, so a remount must not run it again. */
  onMenuDone?: (id: string) => void;
  disabledProviders: string[];
  /** Settings › New threads: what a thread never saved before starts with. */
  newThread?: RoomOptions;
  /** Settings › New threads: the access the add-bot form starts at. */
  newBotAccess?: Access;
  /** Settings › Ask before interrupting. A thread can override it. */
  confirmSteer?: boolean;
  /** What the bot chips show (Settings). */
  chipParts?: ChipParts;
  /** The glyph field behind an empty thread (Settings › Appearance). */
  landingTexture?: LandingTextureSettings;
  /** The shape and color of the busy indicator (Settings › Appearance). */
  thinkingIndicator?: ThinkingIndicator;
  workingPhrases?: readonly string[];
  /** "Always" in the steer prompt turns the setting off everywhere. */
  onConfirmSteer?: (confirm: boolean) => void;
  details?: DetailsHost;
  /** The side panel's Artifacts tab. Without one the panel sits beside the conversation. */
  artifactsHost?: ArtifactsHost;
  /** A design opens in the right sidebar's one Design tab, wherever it was opened from. */
  onOpenDesign?: (designPath: string, originCwd?: string) => void;
  /** A detached Artifacts tab observes the owner's saved file instead of collecting a second copy. */
  followArtifacts?: boolean;
  /** Where the Artifacts and Changes counts render, when the host names the slot itself
   *  (a pop-out's top bar) instead of leaving a `.pane-head .pane-counts` to find. */
  countsSlot?: HTMLElement | null;
  /** Attach mode for pop-out windows: subscribe and read, never create or close.
   *  Sends, approvals, answers and live updates stay on; only the Deck window owns the room. */
  attach?: boolean;
  /** Settings → General "Run buttons on code". */
  codeRunButtons?: boolean;
  /** Settings → General "Name above replies". */
  replyNames?: ReplyNames;
  /** Open a terminal in this thread's project with `command` typed in, not run. */
  onOpenTerminal?: (command: string) => void;
}

/** A line from the app, shown below the agent picker and auto-dismissed by default. `action` adds Try again, Let them answer, or Undo. */
type Notice = { key: number; text: string; tone: "info" | "error"; action?: NoticeAction; source?: "room-load" | "mount"; at?: number };
/** Where `/compact` cut in: the models see `summary` instead of the messages above it. */
type Summary = { by: string | null; summary: string; upto: number };
/** An agent's context has just dropped to the low mark; shown below the agent picker. */
type LowContext = { key: number; id: string; left: number; at?: number };
type Entry =
  | { kind: "message"; message: Message }
  | { kind: "notice"; notice: Notice }
  | { kind: "summary"; summary: Summary }
  | { kind: "curation"; curation: Curation }
  | { kind: "low"; low: LowContext };

function messagesOf(entries: Entry[]): Message[] {
  return entries.flatMap((entry) => entry.kind === "message" ? [entry.message] : []);
}
function compactionOf(entries: Entry[]) {
  const summary = entries.filter((entry) => entry.kind === "summary").at(-1);
  return summary?.kind === "summary" ? { upto: summary.summary.upto, summary: summary.summary.summary } : null;
}
const noteTime = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
/** One line of a /curate note: its message numbers bold, the line bots see as code. */
const noteLine = (line: string, key: number) => (
  <p key={key}>
    {line.split(/(^Messages? [^·]+(?= · )|\[#[^\]]+\])/).map((part, i) => i % 2 === 0 ? part : part.startsWith("[") ? <code key={i}>{part}</code> : <strong key={i}>{part}</strong>)}
  </p>
);

export { slug };

/** Split a command line into arguments, honouring single and double quotes. */
export function splitArgs(line: string): string[] {
  const out: string[] = [];
  let current = "";
  let quote: string | null = null;
  let started = false;
  for (const ch of line) {
    if (quote) {
      if (ch === quote) quote = null;
      else current += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      started = true;
    } else if (/\s/.test(ch)) {
      if (started || current) out.push(current);
      current = "";
      started = false;
    } else {
      current += ch;
    }
  }
  if (started || current) out.push(current);
  return out;
}

type PresetKey = "claude_code" | "codex" | "gemini" | "grok" | "muse" | "deepseek" | "ollama" | "api" | "command" | "scripted";

interface Preset {
  key: PresetKey;
  label: string;
  /** Every effort level the backend understands. Empty means it has no such setting. */
  efforts: string[];
  /** Set for presets that run a known coding agent. Its models are listed in models.ts. */
  agent?: { tool: AgentTool; detectKey: string; enforcesAccess: boolean; asksFirst: boolean };
  /** Set for presets that call an HTTP API. `key` shows the API key box. */
  api?: { baseUrl: string; autoLoad: boolean; key?: boolean };
}

// Model names and effort levels are suggestions. Both pickers also accept
// anything you type, and names you type are remembered on this computer.
export const PRESETS: Preset[] = [
  {
    key: "claude_code",
    label: "Claude Code",
    efforts: AGENT_EFFORTS.claude_code,
    agent: { tool: "claude_code", detectKey: "claude", enforcesAccess: true, asksFirst: true },
  },
  {
    key: "codex",
    label: "Codex",
    efforts: AGENT_EFFORTS.codex,
    agent: { tool: "codex", detectKey: "codex", enforcesAccess: true, asksFirst: true },
  },
  {
    key: "gemini",
    label: "Antigravity / Gemini",
    efforts: AGENT_EFFORTS.gemini,
    agent: { tool: "gemini", detectKey: "gemini", enforcesAccess: true, asksFirst: true },
  },
  {
    key: "grok",
    label: "Grok",
    efforts: AGENT_EFFORTS.grok,
    agent: { tool: "grok", detectKey: "grok", enforcesAccess: true, asksFirst: false },
  },
  {
    key: "muse",
    label: "Muse Code (Meta)",
    efforts: AGENT_EFFORTS.muse,
    agent: { tool: "muse", detectKey: "muse", enforcesAccess: true, asksFirst: false },
  },
  { key: "deepseek", label: "DeepSeek", efforts: API_EFFORTS, api: { baseUrl: DEEPSEEK_BASE_URL, autoLoad: true, key: true } },
  { key: "ollama", label: "Ollama (local models)", efforts: API_EFFORTS, api: { baseUrl: "http://localhost:11434/v1", autoLoad: true } },
  { key: "api", label: "Other API (OpenAI-compatible)", efforts: API_EFFORTS, api: { baseUrl: "", autoLoad: false, key: true } },
  { key: "command", label: "Custom command", efforts: [] },
  { key: "scripted", label: "Scripted (no model, for testing)", efforts: [] },
];


interface Draft {
  appearance?: AgentAppearance;
  name: string;
  preset: PresetKey;
  /** Empty means the backend's own default (agent presets only). */
  model: string;
  /** Empty means the backend's own default. */
  effort: string;
  /** Empty follows the tool's own setting (Codex and Claude Code only). */
  speed?: Speed | "";
  baseUrl: string;
  keyEnv: string;
  /** The key name the form came with or last used, and the provider it is for. */
  keyHome?: KeyHome;
  /** A key typed into the form and not yet saved. Saved to the machine, never into the bot's settings. */
  apiKey?: string;
  canReadImages?: boolean;
  command: string;
  persona: string;
  access: Access;
  /** Its voice on calls. Empty uses the default voice from Settings. */
  voice?: string;
  /** Set on the Agents page only. */
  roles?: AgentRole[];
}

/** Whether the preset's form asks for an API key. */
function takesKey(key: PresetKey): boolean {
  return !!PRESETS.find((p) => p.key === key)?.api?.key;
}

/** Whether access is enforced: by an agent's own permission settings, or,
 * for a bot reached through an API, by Apex Deck, which runs its tools. */
function enforcesAccess(preset?: Preset): boolean {
  return !!(preset?.agent?.enforcesAccess || preset?.api);
}

/** Whether the backend can stop and ask before an edit or command. */
function asksFirst(preset?: Preset): boolean {
  return !!(preset?.agent?.asksFirst || preset?.api);
}

/** `access` is the default from settings; a tool that can't ask first gets Read only. */
function emptyDraft(preset: PresetKey, access: Access = "read"): Draft {
  const found = PRESETS.find((p) => p.key === preset);
  const allowed = access === "ask" && !asksFirst(found) ? "read" : access;
  return { name: "", preset, model: "", effort: "", baseUrl: found?.api?.baseUrl ?? "", keyEnv: "", command: "", persona: "", access: allowed };
}

function keyNote(state: KeyState | null, name: string): string {
  if (state === "saved") return `Saved on this machine as ${name}. Leave blank to keep it.`;
  if (state === "environment") return `Using ${name} from the environment.`;
  return "Kept in this Mac's Keychain (a private file on Linux), never in your chats.";
}

/** How a bot's access reads in menus. */
function accessLabel(access: Access): string {
  switch (access) {
    case "read": return "Read only";
    case "ask": return "Ask first";
    case "edits": return "Can edit files";
    default: return "Full access";
  }
}
/** Put an argument back into command-line form, quoting it if it has spaces. */
function quoteArg(arg: string): string {
  if (arg !== "" && !/[\s"']/.test(arg)) return arg;
  return arg.includes('"') ? `'${arg}'` : `"${arg}"`;
}

/** The form values that would recreate `config`, for editing it. */
export function configToDraft(config: ParticipantConfig): Draft {
  const base = { appearance: config.appearance ?? legacyAppearance(config.id), name: config.display_name, persona: config.persona, access: config.access, canReadImages: config.can_read_images ?? false, effort: config.effort ?? "", speed: config.speed ?? ("" as const), voice: config.voice ?? "", roles: cleanRoles(config.roles), keyEnv: "", command: "", baseUrl: "", model: "" };
  const b = config.backend;
  if (b.kind === "agent") return { ...base, preset: b.tool, model: b.model ?? "" };
  if (b.kind === "open_ai_compatible") {
    const preset = providerForConfig(config) as PresetKey;
    return withKeyHome({ ...base, preset, baseUrl: b.base_url, model: b.model, keyEnv: b.api_key_env ?? "" });
  }
  if (b.kind === "cli") return { ...base, preset: "command", command: [b.program, ...b.args].map(quoteArg).join(" ") };
  return { ...base, preset: "scripted" };
}

export function draftToConfig(draft: Draft): ParticipantConfig | string {
  const id = slug(draft.name);
  if (!id) return "Give the participant a name.";
  const preset = PRESETS.find((p) => p.key === draft.preset);
  let backend: ParticipantBackend;
  if (preset?.agent) {
    backend = { kind: "agent", tool: preset.agent.tool, model: draft.model.trim() || null };
  } else if (preset?.api) {
    if (!draft.baseUrl.trim()) return "Enter the API base URL.";
    if (!draft.model.trim()) return "Pick or type a model name.";
    backend = { kind: "open_ai_compatible", base_url: draft.baseUrl.trim(), model: draft.model.trim(), api_key_env: draft.keyEnv.trim() || null };
  } else if (draft.preset === "command") {
    const [program, ...args] = splitArgs(draft.command);
    if (!program) return "Enter the command to run.";
    backend = { kind: "cli", program, args };
  } else {
    backend = { kind: "scripted", lines: ["Hello from a scripted participant.", "I only have a few lines.", "[pass]"] };
  }
  // A model with no effort setting must not be sent one.
  const levels = preset?.agent ? effortsFor(preset.efforts, AGENT_MODELS[preset.agent.tool], draft.model) : (preset?.efforts ?? []);
  const effort = levels.length > 0 ? draft.effort.trim().toLowerCase() || null : null;
  return withRoles({ id, display_name: draft.name.trim(), backend, persona: draft.persona.trim(), access: draft.access, can_read_images: draft.canReadImages ?? false, effort, ...(draft.speed && supportsSpeed(backend) ? { speed: draft.speed } : {}), ...(draft.voice ? { voice: draft.voice } : {}), ...(draft.appearance ? { appearance: draft.appearance } : {}) }, draft.roles);
}

/** A turn that is still running. */
interface TurnProgress {
  startedAt: number;
  /** What the bot has done so far, oldest first. */
  steps: string[];
  /** The same work as structured steps, when the daemon sends them. */
  work: TurnSteps;
  phase: "thinking" | "tool" | "writing";
}

/** How long Copy reads "Copied". */
const COPIED_MS = 1500;
/** Said beside a paused queued message, so Resume is never a mystery. */
const HOLD_REASON: Record<Exclude<QueueHold, "connection">, string> = { stopped: "you stopped this agent", failed: "its last reply failed", behind: "a message ahead needs Retry or Remove" };

function phaseLabel(phase: TurnProgress["phase"] | undefined): string {
  if (phase === "tool") return "Working";
  if (phase === "writing") return "Writing";
  return "Thinking";
}


const contextKey = (pane: string) => `apex-deck.context.${pane}`;

/** The context readings last saved for a pane, or none. */
function savedContext(pane: string): Record<string, ContextFill> {
  try {
    return JSON.parse(localStorage.getItem(contextKey(pane)) ?? "{}") ?? {};
  } catch {
    return {};
  }
}

function saveContext(pane: string, fill: Record<string, ContextFill>) {
  if (Object.keys(fill).length) localStorage.setItem(contextKey(pane), JSON.stringify(fill));
  else localStorage.removeItem(contextKey(pane));
}

/** One custom provider account: its address and the name its key is saved under. */
function accountOf(config: ParticipantConfig | undefined): { key: string; baseUrl: string; keyEnv: string | null } | null {
  const b = config?.backend;
  if (b?.kind !== "open_ai_compatible" || gatewayPlan(config)) return null;
  const baseUrl = b.base_url.trim().replace(/\/$/, "");
  return { key: `${baseUrl} ${b.api_key_env ?? ""}`, baseUrl, keyEnv: b.api_key_env };
}

function dollars(usd: number): string {
  return usd > 0 && usd < 0.01 ? "under $0.01" : `$${usd.toFixed(2)}`;
}

/** Tokens the latest request filled, against the window. */
interface ContextFill {
  estimated?: boolean;
  used: number;
  window: number;
}

const ALL_PARTS: ChipParts = { tool: true, effort: true, usage: true };

/** The two scripted bots of the sample thread. */
const SAMPLE_BOTS: ParticipantConfig[] = [
  { id: "ada", display_name: "Ada", persona: "", access: "read", effort: null, appearance: { seed: "sample-ada", color: "#a78bfa" },
    backend: { kind: "scripted", lines: ["Hi, I'm Ada. Mention me with @ada, or everyone with @all.", "Ben sees everything I say, and I see what he says.", "[pass]"] } },
  { id: "ben", display_name: "Ben", persona: "", access: "read", effort: null, appearance: { seed: "sample-ben", color: "#60a5fa" },
    backend: { kind: "scripted", lines: ["I'm Ben. I answer when you @ben me. Try @all to hear from both of us.", "Add a real model with + Add agent when you're ready.", "[pass]"] } },
];



/** Below this width the artifacts panel covers the conversation instead of sitting beside it. */
const NARROW_PX = 760;
/** A message box narrower than this stacks its text above +, TL;DR and Send. */
const STACK_PX = 330;

/** The widest a bot's usage card gets (.usage-card max-width). */
const USAGE_CARD_WIDTH = 340;
const viewport = () => ({ width: window.innerWidth, height: window.innerHeight });


/** How much of each bot chip shows, most first. */
const CHIP_STEPS = ["full", "levels", "names", "faces"] as const;
/** How much of the pane's top line shows: then the count labels go, then the status words, then the server chip. */
const HEAD_STEPS = ["full", "compact", "tight", "min"] as const;
/** A thread title cut shorter than this makes the top line give up something else. */
const TITLE_ROOM = 150;

/** Show the most of each bot chip that lets the whole row fit: details, then usage levels, go first. Names go last; the avatars always stay. */
function fitChips(row: HTMLElement) {
  fitSteps(CHIP_STEPS, (step) => { row.dataset.fit = step; }, () => row.scrollWidth <= row.clientWidth);
}

/** Give up words on the pane's top line until it fits and the title keeps its room. */
function fitHead(head: HTMLElement) {
  const title = head.querySelector<HTMLElement>(".pane-title");
  head.removeAttribute("data-flag-hidden");
  fitSteps(HEAD_STEPS, (step) => { head.dataset.fit = step; }, () =>
    head.scrollWidth <= head.clientWidth && (!title || title.scrollWidth <= title.clientWidth || title.clientWidth >= TITLE_ROOM));
  // Still too wide at the last step: a flag ("New reply") goes rather than the buttons. The dot keeps its colour and names it.
  head.toggleAttribute("data-flag-hidden", Boolean(head.querySelector(".flag")) && head.scrollWidth > head.clientWidth);
}

/** Short avatar moves for saved-agent tiles; styles.css has one keyframe per name. */
export const TILE_MOVES = ["hop", "wiggle", "spin", "squash", "tilt", "pulse"];
/** Plays a random move on a tile's avatar, never the move that tile played last. */
export function playTileMove(tile: HTMLElement) {
  const choices = TILE_MOVES.filter((move) => move !== tile.dataset.last);
  const move = choices[Math.floor(Math.random() * choices.length)];
  delete tile.dataset.move;
  void tile.offsetWidth; // restart the animation
  tile.dataset.move = move;
  tile.dataset.last = move;
}
/** A saved agent in the add menu: ticks on click; hover or keyboard focus plays a move and scrambles its dots. */
function AgentTile({ name, seed, color, picked, onToggle }: { name: string; seed: string; color: string; picked: boolean; onToggle: () => void }) {
  const [scramble, setScramble] = useState(0);
  const play = (tile: HTMLElement) => { playTileMove(tile); setScramble((n) => n + 1); };
  return (
    <button type="button" className="quick-add-tile" style={{ "--ring": color } as CSSProperties} onClick={onToggle} role="checkbox" aria-checked={picked} onPointerEnter={(e) => play(e.currentTarget)} onFocus={(e) => { if (e.currentTarget.matches(":focus-visible")) play(e.currentTarget); }} onAnimationEnd={(e) => { if (e.animationName.startsWith("tile-")) delete e.currentTarget.dataset.move; }}>
      <span className="quick-add-tick" aria-hidden="true">✓</span>
      <Avatar seed={seed} color={color} scramble={scramble} />
      <span className="quick-add-tile-name">{name}</span>
    </button>
  );
}
// Keep the relative weekday current across midnight without formatting every
// message again for each stream update, disclosure or elapsed-time tick.
const MessageStamp = memo(function MessageStamp({ at, today }: { at: number; today: number }) {
  const date = new Date(at);
  return <time className="message-time" dateTime={date.toISOString()} title={date.toLocaleString()}>{messageTime(at, today)}</time>;
});

/** No renames to apply: one array, so the default never looks like a change. */
const NO_RENAMES: CopyRename[] = [];

/** Where each thread was last scrolled (session-scoped, keyed by host and pane id). */
const savedReadingPlaces = new Map<string, ReadingPlace>();

export function ChatPane({ onRunner, onRunnerStarted, tagThreads, onTagThread, multiWaiting = false, multiBlocked = false, onOpenMulti, onSendApi, dock, onWantComposer, onPlanRuns, onOpenPlan, talkOnly = false, chatDraft = "", onChatDraft, onChatSend, onManageSkills, onCreateSkill, chatBlocked, composerHint, jobReopenAfter, jobAttempt, workerTier, chatReadOnly = false, onChatAddBot, chatDelivery, onChatParticipants, voiceSettings, onVoiceSettings, onVoiceFocus, goalSlot, loopSlot, onOpenRunnerControls, pane, cwd, onFolder, onWorktrees, workspaceName = "", onStatus, onSeen, addRequest, agents, backend, focused, visible = true, onActivity, onSignal, onApprovals, onServer, onPreview, onFork, moveAsk, work, menuRequest, onMenuDone, reveal, onRevealed, onOpenThreadCitation, citationReveal, onCitationRevealed, onCopy, profiles, onProfilesChange, disabledProviders, newThread = { policy: "mention", max_bot_hops: null, status_emojis: false }, newBotAccess = "read", confirmSteer = true, onConfirmSteer, chipParts = ALL_PARTS, landingTexture = DEFAULT_LANDING_TEXTURE, thinkingIndicator = DEFAULT_THINKING_INDICATOR, workingPhrases, profileMode = false, copyRenames = NO_RENAMES, onCopyRenamed, details, artifactsHost, onOpenDesign, followArtifacts = false, countsSlot, attach = false, codeRunButtons = true, replyNames = DEFAULT_REPLY_NAMES, onOpenTerminal, onSubThread, subThreadAnchors = false, subThreadBlocked, subThreads, parentThread, incomingQuotes, onIncomingQuotesTaken }: Props) {
  // Hydrate on first display, then keep the DOM so switching chats preserves
  // selection, scroll position, expanded messages and loaded media.
  const transcriptMounted = useRef(visible);
  if (visible) transcriptMounted.current = true;
  // Read when a thread is first made, so changing settings never restarts an open one.
  const defaults = useRef({ newThread, newBotAccess });
  defaults.current = { newThread, newBotAccess };
  const [threadRoster, setThreadRoster] = useState<ThreadRoster<ParticipantConfig>>({ participants: profileMode ? profiles : [] });
  const { participants, formerParticipants } = threadRoster;
  const setParticipants = useCallback((next: React.SetStateAction<ParticipantConfig[]>) => {
    setThreadRoster(before => changeRoster(before, typeof next === "function" ? next(before.participants) : next));
  }, []);
  const [options, setOptions] = useState<RoomOptions>(newThread);
  const [entries, setEntries] = useState<Entry[]>([]);
  /** What this sub-thread was started from, as its machine saved it. */
  const [startedFrom, setStartedFrom] = useState<SubThreadSeed | null>(null);
  // Saved steps per finished reply: the index says which replies have them; a reply's own steps load when its line is opened.
  const [stepsIndex, setStepsIndex] = useState<import("./types").StepsIndex | null>(null);
  const [turnProgress, setTurnProgress] = useState<TurnProgressMap>({});
  const loadedSteps = useRef(new Map<number, import("./types").ReplySteps>());
  const refreshSteps = useRef<() => void>(() => {});
  const entriesRef = useRef(entries);
  entriesRef.current = entries;
  const [legacy, setLegacy] = useState<import("./types").RoomState["legacy"]>();
  const [runner, setRunner, runnerHostOffset] = useRunner(backend, pane.id);
  const runnerRef=useRef(runner);runnerRef.current=runner;
  const [runnerMode,setRunnerMode]=useState<RunnerKind|null>(null);
  const [runnerInterval,setRunnerInterval]=useState(600);
  const [runnerConfig]=useState<RunnerConfig>({});
  const runnerClear=useRef<string|null>(null);
  useEffect(()=>{runnerClear.current=null;},[pane.id,runner?.id]);
  useEffect(()=>{onRunner?.(pane.id,runner);},[onRunner,pane.id,runner]);
  useEffect(()=>()=>onRunner?.(pane.id,null),[onRunner,pane.id]);
  const [bgCommands, setBgCommands] = useState<BackgroundCommand[]>([]);
  const [bgHostOffset, setBgHostOffset] = useState(0);
  const bgRevision = useRef(0);
  const bgCommandsRef = useRef(bgCommands);
  // The idle event can arrive in the same batch, before React renders the command.
  const updateBgCommands = (commands: BackgroundCommand[]) => {
    bgCommandsRef.current = commands;
    setBgCommands(commands);
  };
  useEffect(() => {
    updateBgCommands([]);
    if (profileMode || !backend.onRoomBackgroundCommandsChanged) return;
    let alive = true;
    let off: (() => void) | undefined;
    void backend.onRoomBackgroundCommandsChanged((room, commands, hostNow) => {
      if (!alive || room !== pane.id) return;
      bgRevision.current++;
      updateBgCommands(commands);
      if (typeof hostNow === "number") setBgHostOffset(hostNow - Date.now());
    }).then((stop) => { if (alive) off = stop; else stop(); }).catch(() => {});
    return () => { alive = false; off?.(); };
  }, [backend, pane.id, profileMode]);
  const runnerUnfinished=!!runner&&!['completed','ended'].includes(runner.phase);
  const armRunner=(kind:RunnerKind)=>{
    if(runnerUnfinished){notify(oneAtATime(runner!.kind));return;}
    if(planOn){notify('Turn off Plan before selecting Goal or Loop.');return;}
    setRunnerMode(kind);input.current?.focus();
  };
  const [pins, setPins] = useState<string[]>([]);
  const [allowed, setAllowed] = useState<AllowedRule[]>([]);
  /** "Removed. Null asks again next time.", shown for a moment after Remove. */
  const [removedNote, setRemovedNote] = useState<string | null>(null);
  useEffect(() => {
    if (!removedNote) return;
    const timer = setTimeout(() => setRemovedNote(null), REMOVED_NOTE_MS);
    return () => clearTimeout(timer);
  }, [removedNote]);
  const { actions: pinActions, pending: unpinning } = useThreadPinActions();
  const changePin = (change: PinChange) => {
    void pinActions.apply(backend, pane.id, change, setPins)
      .catch(error => notify(`Could not ${change.kind}: ${String(error)}`, "error"));
  };
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  /** Each running turn: when it began, the steps taken so far, and whether
   *  the bot is thinking, using a tool, or writing right now. */
  const [working, setWorking] = useState<Record<string, TurnProgress>>({});
  /** Words streamed since drafts and working last changed. */
  const [liveText] = useState(() => createLiveText());
  /** The clock, ticking once a second while any turn runs, for "12s". */
  const [now, setNow] = useState(() => Date.now());
  /** Tokens each participant has used in this thread, saved with it. */
  const [used, setUsed] = useState<Record<string, TokenTotals>>({});
  /** Prepaid dollars left on each custom provider account that offers a balance check. */
  const [balances, setBalances] = useState<Record<string, number>>({});
  /** How full each agent's context window was on its latest request. Missing
   *  means unknown: not reported yet, or refilled by /compact since. */
  const [contextFill, setContextFill] = useState<Record<string, ContextFill>>({});
  /** Goes up on each /compact, to play the left side's refill. */
  const [compactions, setCompactions] = useState(0);
  const plans = usePlans(backend.host?.id);
  /** One key per reset the person asked for, by credit id ("" for the provider's pick). Kept after
   *  a failure, so trying again can't spend a second credit if the first went through. */
  const resetKeys = useRef(new Map<string, string>());
  /** The chip whose usage card is open. */
  const [card, setCard] = useState<string | null>(null);
  /** Where the hovered bot's usage card sits: above its badge, at the bottom of the pane. */
  const [cardAt, setCardAt] = useState<{ left: number; bottom: number } | null>(null);
  /** The open usage card, drawn on the page body so the Glass pane's blur cannot shift where it lands.
   *  React still passes its pointer, focus and key events up to the badge that opened it. */
  const cardBox = useRef<HTMLDivElement | null>(null);
  /** A short wait before the card closes, so the pointer can cross from the badge to the card. */
  const cardClose = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const keepCard = () => clearTimeout(cardClose.current);
  const leaveCard = (id: string) => { keepCard(); cardClose.current = setTimeout(() => setCard((open) => (open === id ? null : open)), 200); };
  useEffect(() => keepCard, []);
  const hoverCard = (id: string, badge: HTMLElement) => { keepCard(); setCard(id); setCardAt(aboveAnchor(badge.getBoundingClientRect(), viewport(), USAGE_CARD_WIDTH)); };

  /** What each bot has proposed and is waiting on a yes or no for, from the app-wide store (approvals.ts). */
  const approvalState = useSyncExternalStore(subscribeApprovals, approvalSnapshot);
  const roomCards = openCards(pane.id, approvalState);
  const asks = useMemo(() => cardsByBot(roomCards), [roomCards]);
  const [planRuns, setPlanRuns] = useState<PlanRun[]>([]);
  const planTab = !talkOnly && !!onPlanRuns && backend.supports?.("plan_run_v1") === true;
  useEffect(() => {
    onPlanRuns?.(pane.id, {
      runs: planTab ? planRuns : [],
      decide: (request, approve, skip) => current.current.roomDecide(pane.id, request, approve, false, skip),
      stop: (who) => current.current.roomStop(pane.id, who),
    });
  }, [planRuns, planTab, onPlanRuns, pane.id]);
  const planChipRun = planTab ? chipRun(planRuns) : null;
  /** Files the bots have changed since this chat was opened. */
  const [changes, setChanges] = useState<MadeChange[]>([]);
  /** Files written this turn, by path, with who wrote them; see collectWritten. */
  const written = useRef(new Map<string, string>());
  /** Bots currently mid-turn; post-fold `changed` events arrive once they are idle. */
  const activeBots = useRef(new Set<string>());
  /** Design paths already checked against `changes` so silent backfill runs once per path. */
  const backfilledDesigns = useRef(new Set<string>());
  const collectWritten = useRef<(bot: string) => void>(() => {});
  /** HTML or SVG fenced in a reply as it arrives; see collectReply below. */
  const collectReply = useRef<(message: { seq: number; text: string; speaker: Speaker }) => void>(() => {});
  const showChanges = Boolean(details?.open && details.target === pane.id && !details.collapsed.changes);
  const showChangesRef = useRef(false);
  showChangesRef.current = showChanges;
  const [diff, setDiff] = useState<ThreadDiff | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const diffRequest = useRef(0);
  const loadDiff = () => {
    const request = ++diffRequest.current;
    setDiffLoading(true);
    backend.roomDiff(pane.id).then((next) => { if (request === diffRequest.current) setDiff(next); })
      .catch((error) => notify(`Could not read changes: ${String(error)}`, "error"))
      .finally(() => { if (request === diffRequest.current) setDiffLoading(false); });
  };
  const refreshDiff = useRef(loadDiff);
  refreshDiff.current = loadDiff;
  useEffect(() => { if (showChanges) refreshDiff.current(); }, [showChanges]);
  /** Scope the changes panel to one reply's files, set by its strip. Null shows everything. */
  const [turnPaths, setTurnPaths] = useState<string[] | null>(null);
  /** Which file to auto-expand in the changes panel after a strip file click. Null expands none. */
  const [focusPath, setFocusPath] = useState<string | null>(null);
  /** Files each bot reply changed, from the change events' author and round offset. Model-agnostic. */
  const [mountHistory, setMountHistory] = useState<MountBoundary[]>([]);
  const turnFiles = useMemo(() => turnFilesFor(messagesOf(entries), changes, mountHistory), [entries, changes, mountHistory]);
  const currentPlace = useRef({backend,cwd});
  // Keep an identity for each folder lifecycle, including a switch away and back.
  if (currentPlace.current.backend !== backend || currentPlace.current.cwd !== cwd) currentPlace.current = {backend,cwd};
  const folderChanged = useRef(onFolder); folderChanged.current = onFolder;
  const [gitMenuRequest, setGitMenuRequest] = useState<GitMenuRequest | null>(null);
  const [gitCardSeq, setGitCardSeq] = useState<number | null>(null);
  const [gitCardTarget, setGitCardTarget] = useState<HTMLDivElement | null>(null);
  const closeGitCard = useCallback(() => { setGitMenuRequest(null); setGitCardSeq(null); }, []);
  /** The reply whose receipt the host accepted for the thread's merge request; its Git card goes there. */
  const [receiptSeq, setReceiptSeq] = useState<number | null | undefined>(null);
  // A later reply's own changed files still open their own diff from its strip.
  const latestGitSeq = gitCardReply(entries.flatMap(entry => entry.kind === "message" ? [{ seq: entry.message.seq, bot: entry.message.speaker.kind === "bot", files: Boolean(turnFiles.get(entry.message.seq)?.length) }] : []), receiptSeq);
  const openGitCard = (seq: number, paths: string[] | null) => {
    setGitCardSeq(seq);
    setGitMenuRequest(previous => ({ paths, nonce: (previous?.nonce ?? 0) + 1 }));
  };
  const openStandaloneGitCard = () => {
    setGitCardSeq(-1);
    setGitMenuRequest(previous => ({ paths: null, nonce: (previous?.nonce ?? 0) + 1 }));
  };
  const openTurnDiff = (seq: number) => {
    if (gitMenuRequest && gitCardSeq === seq) { closeGitCard(); return; }
    const origin = changeFolder(mountHistory, seq, cwd);
    setGitCardSeq(seq);
    setGitMenuRequest(previous => ({paths: origin === cwd ? (turnFiles.get(seq) ?? []).map(file => file.path) : [], nonce:(previous?.nonce ?? 0)+1, ...(origin === cwd ? {} : {note:`These changes were made in ${origin.split(/[\\/]/).filter(Boolean).at(-1)}.`})}));
  };
  const [quickSettings, setQuickSettings] = useState<{ id: string; anchor: HTMLElement } | null>(null);
  const [pendingSettings, setPendingSettings] = useState<Record<string, boolean>>({});
  /** Access changed while a bot works: what it was, until the reply ends or it is applied. */
  /** "Access changed to Read at 3:04 PM" lines for this sitting. */
  const [accessNotes, setAccessNotes] = useState<{ key: number; text: string }[]>([]);
  useEffect(() => {
    const next = accessNoteExpiry(accessNotes, Date.now());
    if (!next) return;
    const timer = setTimeout(() => setAccessNotes((notes) => notes.filter((note) => note.key !== next.key)), next.delay);
    return () => clearTimeout(timer);
  }, [accessNotes]);
  const closeQuickSettings = () => setQuickSettings(null);
  const [busy, setBusy] = useState(false);
  const [text, writeText] = useState(talkOnly ? chatDraft : "");
  const composerHistory = useComposerHistory(JSON.stringify([backend.host?.id, pane.id]), text, writeText, () => threadHistoryTexts(messagesOf(entries)));
  const setText = composerHistory.setText;
  const chatCallbacks = useRef({onChatDraft, onChatParticipants});
  chatCallbacks.current = {onChatDraft, onChatParticipants};
  useEffect(() => { if (talkOnly) chatCallbacks.current.onChatDraft?.(text); }, [text, talkOnly]);
  useEffect(() => { if (talkOnly) chatCallbacks.current.onChatParticipants?.(participants); }, [participants, talkOnly]);
  const [caret, setCaret] = useState(0);
  const composerMenu = useRef<ComposerMenuHandle>(null);
  const [interruptedReplies, setInterruptedReplies] = useState<ReturnType<typeof interruptedWorkReplies>>({});
  const [hostHolds, setHostHolds] = useState<Record<string, ParticipantHold>>({});
  const [holdBackend, setHoldBackend] = useState<typeof backend | null>(null);
  const hostHoldsEnabled = holdBackend === backend && !talkOnly && !profileMode && !("assistantTaskId" in pane && pane.assistantTaskId);
  const [canPickAgent, setCanPickAgent] = useState(false);
  const canHold = useRef(false);
  canHold.current = hostHoldsEnabled;
  const [queued, setQueued] = useState<ParticipantMessage[]>([]);
  const [editor, setEditor] = useState<string | null>(null);
  const [replies, setReplies] = useState<ReplyQuote[]>([]);
  /** Whether the quote's Send to ▾ menu is open. */
  const [handOffOpen, setHandOffOpen] = useState(false);
  const handOffButton = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (replies.length === 0) setHandOffOpen(false); }, [replies.length]);
  useEffect(() => {
    if (!handOffOpen) return;
    const away = (event: MouseEvent) => { if (!(event.target as Element).closest?.(".hand-off")) setHandOffOpen(false); };
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      setHandOffOpen(false);
      handOffButton.current?.focus();
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("mousedown", away); window.removeEventListener("keydown", key, true); };
  }, [handOffOpen]);
  const [adding, setAdding] = useState(false);
  /** Where the quick add menu is open: grown out of the message box, or in the sidebar. */
  const [quickAdd, setQuickAdd] = useState<"dock" | "details" | null>(null);
  /** True once the person types a name, so choosing a model stops renaming the bot. */
  const nameTouched = useRef(false);
  /** New bots set up and waiting in the quick add batch, oldest first. */
  const [queuedBots, setQueuedBots] = useState<Draft[]>([]);
  /** Ids of saved agents ticked in the quick add menu. */
  const [pickedAgents, setPickedAgents] = useState<Set<string>>(new Set());
  /** Whether the quick add editor is open and counts as one more new bot. */
  const [editorOpen, setEditorOpen] = useState(false);
  /** Goes up each time an agent is opened to change. */
  const [editOpened, setEditOpened] = useState(0);
  /** Remount the persona writer when switching drafts, cancelling late answers. */
  const [quickPersonaId, setQuickPersonaId] = useState(0);
  useEffect(() => {
    if (!quickAdd) return;
    const away = (event: MouseEvent) => { if (!(event.target as Element).closest?.(".quick-add-wrap, .quick-add, .confirm-backdrop")) setQuickAdd(null); };
    // Adding a provider opens over this menu, and Escape closes only that.
    const key = (event: KeyboardEvent) => { if (event.key === "Escape" && !document.querySelector(".provider-dialog")) { event.stopPropagation(); setQuickAdd(null); } };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("mousedown", away); window.removeEventListener("keydown", key, true); };
  }, [quickAdd]);
  /** The docked add menu, so focus can move into it when it opens. */
  const quickAddForm = useRef<HTMLFormElement>(null);
  useEffect(() => { if (quickAdd) quickAddForm.current?.querySelector<HTMLElement>(".quick-add-tile, .quick-add-another")?.focus(); }, [quickAdd]);
  /** The button that opened the add menu, so focus can go back to it on close. */
  const quickAddOpener = useRef<HTMLElement | null>(null);
  useEffect(() => {
    const back = quickAddOpener.current;
    if (quickAdd || !back) return;
    quickAddOpener.current = null;
    if (document.activeElement === document.body || document.activeElement === null) {
      (back.isConnected ? back : input.current)?.focus();
    }
  }, [quickAdd]);
  /** The bot whose ⋯ menu is open in the details sidebar. */
  const [botMenu, setBotMenu] = useState<string | null>(null);
  useEffect(() => {
    if (!botMenu) return;
    const away = (event: MouseEvent) => { if (!(event.target as Element).closest?.(".pane-menu-wrap")) setBotMenu(null); };
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") setBotMenu(null); };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", key);
    return () => { window.removeEventListener("mousedown", away); window.removeEventListener("keydown", key); };
  }, [botMenu]);
  const installed = (preset: Preset) => !preset.agent || agents.some((a) => a.key === preset.agent!.detectKey && a.found);
  // Start on the first agent that is installed, or on local models.
  // A machine that keeps API providers offers those by name in place of an address and a key.
  const byProvider = keepsProviders(backend);
  const presetOn = (key: PresetKey) => (byProvider && !!PRESETS.find((p) => p.key === key)?.api) || providerEnabled(key, disabledProviders);
  const availablePresets = PRESETS.filter((p) => !(byProvider && p.api) && providerEnabled(p.key, disabledProviders));
  const canAdd = byProvider || availablePresets.length > 0;
  const firstPreset = (availablePresets.find((p) => p.agent && installed(p)) ?? availablePresets[0] ?? PRESETS[0]).key;
  const [draft, setDraft] = useState<Draft>(() => emptyDraft(firstPreset, newBotAccess));
  const [apiModels, setApiModels] = useState<ApiModel[]>([]);
  const [modelNote, setModelNote] = useState("");
  /** Where the form's API key would come from on this machine. */
  const [keyState, setKeyState] = useState<KeyState | null>(null);
  /** What each coding agent reports it can use, asked once per tool. */
  const [reported, setReported] = useState<Partial<Record<AgentTool, ModelChoice[]>>>({});
  const [formError, setFormError] = useState("");
  /** The id of the participant being edited, or null when adding a new one. */
  const editingBase = useRef<ParticipantConfig | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [roomReady, setReady] = useState(profileMode);
  const hostConnection = useHostConnection(backend);
  const mySkills = useMySkills(backend, visible && hostCanMutate(hostConnection.status));
  const ready = roomReady && (talkOnly || hostCanMutate(hostConnection.status));
  const [workerId, setWorkerId] = useState<string | null>(null);
  const worker = !!pane.assistantTaskId || !!workerId;
  const workerChanged = worker && pane.assistantTaskId !== workerId;
  const controlsBlocked = worker ? workerControlBlock(ready, backend.supports?.(WORKER_THREADS) === true, !workerTier || workerTier === 'full')
    ?? (workerChanged ? 'Waiting for the current worker thread.' : undefined) : undefined;
  const membersBlocked = controlsBlocked ?? workerMemberBlock(pane);
  const remoteWorker = worker && !talkOnly && !profileMode && !!backend.host && backend.host.id !== "local";
  const [workerPicker, setWorkerPicker] = useState<ReturnType<typeof openWorkerPicker>>(null);
  const [ownerProfiles, setOwnerProfiles] = useState<WorkerProfiles | null>();
  const [addingCrew, setAddingCrew] = useState(false);
  useLayoutEffect(() => {
    if (!quickAdd) {
      setWorkerPicker(null);
      setOwnerProfiles(undefined);
      setAddingCrew(false);
    } else if (remoteWorker !== !!workerPicker || (workerPicker && (membersBlocked || !workerPicker.current(backend, pane)))) {
      setQuickAdd(null);
      setPickedAgents(new Set());
    }
  }, [quickAdd, workerPicker, remoteWorker, membersBlocked, backend, pane, hostConnection.status, hostConnection.revision]);
  useLayoutEffect(() => {
    if (!workerPicker) return;
    void workerPicker.read().then(list => { if (workerPicker.current()) setOwnerProfiles(list); });
    return workerPicker.close;
  }, [workerPicker]);
  const [loadError, setLoadError] = useState("");
  /** Structured attach-mode waiting state: the owner hasn't opened the room yet. Drives the retry loop. */
  const [waitingForOwner, setWaitingForOwner] = useState(false);

  useEffect(() => { if (profileMode) setParticipants(profiles); }, [profiles, profileMode]);
  /** The window has focus; a thread counts as watched only then. */
  const [windowFocused, setWindowFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    const on = () => setWindowFocused(true);
    const off = () => setWindowFocused(false);
    window.addEventListener("focus", on);
    window.addEventListener("blur", off);
    return () => { window.removeEventListener("focus", on); window.removeEventListener("blur", off); };
  }, []);
  const watching = focused && windowFocused && ready && !profileMode;
  const watchingRef = useRef(watching);
  watchingRef.current = watching;

  const noticeKey = useRef(0);
  const scroller = useRef<HTMLDivElement>(null);
  const transcriptContent = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const composerMounted = !dock || (dock.target && !!dock.slot);
  const savedInput = useRef<{ start: number; end: number; direction: "forward" | "backward" | "none"; scroll: number; height: string; text: string } | null>(null);
  const restoreInput = useRef(false);
  const wantInputFocus = useRef(false);
  const wantedCaret = useRef<number | 'end' | null>(null);
  const bindInput = useCallback((node: HTMLTextAreaElement | null) => {
    const old = input.current;
    if (old) savedInput.current = { start: old.selectionStart, end: old.selectionEnd, direction: old.selectionDirection, scroll: old.scrollTop, height: old.style.height, text: old.value };
    input.current = node;
    restoreInput.current = !!node;
  }, []);
  const showComposer = () => {
    if (onWantComposer && !onWantComposer(pane.id)) {
      return false;
    }
    wantInputFocus.current = true;
    input.current?.focus();
    return true;
  };
  useLayoutEffect(() => {
    const node = input.current;
    if (!node) return;
    if (restoreInput.current) {
      restoreInput.current = false;
      const saved = savedInput.current;
      fitHeight(node);
      if (saved) {
        if (saved.text === node.value) node.style.height = saved.height;
        node.setSelectionRange(saved.start, saved.end, saved.direction);
        node.scrollTop = saved.scroll;
      }
    }
    if (wantInputFocus.current) { wantInputFocus.current = false; node.focus(); }
    if (wantedCaret.current !== null) {
      const end = wantedCaret.current === 'end' ? node.value.length : wantedCaret.current;
      wantedCaret.current = null;
      node.focus(); node.setSelectionRange(end, end);
    }
  });
  useEffect(() => {
    const insert = (event: Event) => {
      const detail = (event as CustomEvent<{ paneId: string; text: string }>).detail;
      if (detail?.paneId !== pane.id || !detail.text || !showComposer()) return;
      const field = input.current;
      const caret = field?.selectionStart ?? savedInput.current?.start ?? text.length;
      const next = insertAt(text, null, caret, detail.text);
      setText(next.text); setCaret(next.caret);
      wantedCaret.current = next.caret;
    };
    window.addEventListener(INSERT_COMPOSER_EVENT, insert);
    return () => window.removeEventListener(INSERT_COMPOSER_EVENT, insert);
  }, [pane.id, text, onWantComposer]);
  /** Ids of the incoming quotes already added: a re-render or a repeated effect must not add them again. */
  const takenQuotes = useRef(new Set<string>());
  useEffect(() => {
    if (!incomingQuotes || takenQuotes.current.has(incomingQuotes.id) || profileMode || !visible || !roomReady || !showComposer()) return;
    takenQuotes.current.add(incomingQuotes.id);
    setReplies((list) => incomingQuotes.quotes.reduce((all, next) => all.some((q) => q.id === next.id && q.name === next.name && q.text === next.text) ? all : [...all, next], list));
    onIncomingQuotesTaken?.(incomingQuotes.id);
  }, [incomingQuotes, profileMode, visible, roomReady, onWantComposer]); // eslint-disable-line react-hooks/exhaustive-deps
  const composer = useRef<HTMLDivElement>(null);
  // Grow the message box with its text, up to the CSS max-height.
  useLayoutEffect(() => {
    if (input.current) fitHeight(input.current);
  }, [text, composerMounted, dock?.slot]);
  // Refit when its width changes: a pane opened from hiding, or resized so
  // the text wraps differently. Height changes are its own and are skipped.
  useEffect(() => {
    const box = input.current;
    if (!box) return;
    let width = box.clientWidth;
    const observer = new ResizeObserver(() => {
      if (box.clientWidth === width) return;
      width = box.clientWidth;
      fitHeight(box);
    });
    observer.observe(box);
    return () => observer.disconnect();
  }, [composerMounted, dock?.slot]);
  /** Whether the transcript sat at its bottom when it was last scrolled. New
   *  content follows only then; scrolled up, the transcript keeps your place. */
  const stuck = useRef(true);
  /** True after an upward wheel/scroll while still near the bottom, so streaming does not pull back down. */
  const manualUp = useRef(false);
  /** Last scrollTop observed by settle or scroll handler, to distinguish upward vs downward movement. */
  const lastScrollTop = useRef(0);
  /** Preference key whose saved reading place has already been restored (or resolved to bottom/divider). */
  const restoredPlaceFor = useRef<string | null>(null);
  /** Set while the transcript is hidden (clientHeight === 0), so showing it restores a saved spot. */
  const wasHidden = useRef(false);
  /** Bot replies that arrived while you were scrolled up. */
  const [unread, setUnread] = useState(0);
  /** The chat's root element; its pane's size decides what fits. */
  const root = useRef<HTMLDivElement>(null);
  // The empty landing screen extends its texture under the composer.
  useEffect(() => {
    const box = composer.current;
    if (!box) return;
    const publish = () => root.current?.style.setProperty("--composer-h", `${box.offsetHeight}px`);
    publish();
    const obs = new ResizeObserver(publish);
    obs.observe(box);
    return () => obs.disconnect();
  }, [profileMode, composerMounted, dock?.slot]);
  /** Open approval cards wholly out of view, oldest first. */
  const [cardsAway, setCardsAway] = useState<CardBox[]>([]);
  const cardsAwayNow = useRef("");
  /** Find the open cards on screen and note which are out of view. */
  const measureCards = () => {
    const el = scroller.current;
    if (!el || el.clientHeight === 0) return;
    const view = el.getBoundingClientRect();
    const boxes = [...el.querySelectorAll<HTMLElement>(".approval[data-request]:not([data-answered])")].map((card) => {
      const box = card.getBoundingClientRect();
      return { by: card.dataset.by ?? "", request: card.dataset.request ?? "", top: box.top, bottom: box.bottom };
    });
    const away = cardsOutOfView(boxes, view.top, view.bottom);
    // This runs with every word. Setting the same cards would still redraw the chat.
    const requests = away.map((c) => c.request).join("\n");
    if (requests === cardsAwayNow.current) return;
    cardsAwayNow.current = requests;
    setCardsAway(away);
  };
  /** Bring a card to the middle of the view and put focus on its Allow once. */
  const showCard = (request: string) => {
    const el = scroller.current;
    const card = el?.querySelector<HTMLElement>(`.approval[data-request="${CSS.escape(request)}"]`);
    if (!el || !card) return;
    const box = card.getBoundingClientRect();
    const view = el.getBoundingClientRect();
    el.scrollTop += box.top - view.top - Math.max(12, (el.clientHeight - box.height) / 2);
    card.querySelector<HTMLButtonElement>('button[data-answer="once"]')?.focus({ preventScroll: true });
  };
  /** "New since you looked" sits above the message with this seq. */
  const [dividerAt, setDividerAt] = useState<number | null>(null);
  /** Set when the thread opens with replies you missed, until the view has moved to the divider. */
  const opening = useRef(false);
  /** The newest message seen at the bottom, as last saved. */
  const lastSeenRef = useRef(pane.lastSeenSeq);
  const filePicker = useRef<HTMLInputElement>(null);
  const [attached, setAttached] = useState<Attachment[]>([]);
  /** Send was pressed: from then on the thread has started and stays where it runs. */
  const [sendingFirst, setSendingFirst] = useState(false);
  /** Where the room was last opened, to tell a move to another machine or folder. */
  const place = useRef<{ backend: Backend; cwd: string } | null>(null);
  /** TL;DR and the folded panel belong to one thread on one machine: two machines can each have a
   *  thread with the same id. A choice saved under the bare id, before keys named the machine, is
   *  carried over the first time it is read. */
  const preferenceKey = JSON.stringify([backend.host?.id ?? "local", pane.id]);
  const [tldr, setTldr] = useState(() => tldrFor(preferenceKey, pane.id));
  const [folded, setFolded] = useState(() => foldedFor(preferenceKey, pane.id));
  const toggleFolded = () => setFolded((on) => { saveFolded(preferenceKey, !on); return !on; });
  const toggleTldr = () => setTldr((on) => { saveTldr(preferenceKey, !on); return !on; });
  // The thread's Plan switch, as the host keeps it.
  const [planOn, setPlanOn] = useState(false);
  const setPlan = (on: boolean) => backend.roomSetPlan(pane.id, on).catch((error) => notify(`Could not ${on ? "turn Plan on" : "turn Plan off"}: ${String(error)}`, "error"));
  // Questions and the suggestion hint share the composer.
  const questionState = useSyncExternalStore(subscribeQuestions, questionSnapshot);
  const lastMessage = useMemo(() => messagesOf(entries).at(-1), [entries]);
  const { offer, refresh: refreshDecision } = useReplyOffer(backend, pane.id, visible && ready && !profileMode && !chatReadOnly && !chatBlocked, lastMessage?.seq ?? null, busy);
  const pendingMerge = offer?.decision?.kind === "merging";
  // A Git card sits under the reply whose receipt Deck accepted, never a newer one.
  const decisionAt = decisionPlace(offer, messagesOf(entries).map(m => ({ seq: m.seq, bot: m.speaker.kind === "bot" })));
  const decisionSeq = decisionAt.at;
  const inline = offer?.mode === "next_steps";
  const rawForm = formView(questionState[pane.id], inline ? 3 : 1);
  const allowList = (backend.demo || offer?.mode === "decision_card") && !offer?.decision;
  const form: FormView = rawForm.kind === "steps" && !allowList ? { kind: "none" } : rawForm;
  const inlineSteps = inline && !offer?.decision && rawForm.kind === "steps" ? rawForm.offer : null;
  const composerForm: FormView = form.kind === "question" ? form : { kind: "none" };
  const [highlighted, setHighlighted] = useState(-1);
  const [formFolded, setFormFolded] = useState(false);
  const [formNotice, setFormNotice] = useState<string | null>(null);
  /** What the person answered each waiting bot, shown in its turn until it finishes. */
  const [answered, setAnswered] = useState<Record<string, string>>({});
  const answeredHere = useRef<string | null>(null);
  const shownForm = useRef<FormView>(form);
  const formKeyId = form.kind === "question" ? form.ask.request : form.kind;
  useEffect(() => { setHighlighted(-1); setFormFolded(false); }, [formKeyId]);
  useEffect(() => { shownForm.current = form; });
  const flashForm = (line: string) => { setFormNotice(line); setTimeout(() => setFormNotice((now) => (now === line ? null : now)), 3500); };
  const field = useRef<HTMLDivElement>(null);
  // A very narrow box puts the text on its own line, with +, TL;DR and Send under it.
  const [stacked, setStacked] = useState(false);
  useEffect(() => {
    const box = field.current;
    if (!box) return;
    const observer = new ResizeObserver(([entry]) => { if (entry.contentRect.width) setStacked(entry.contentRect.width < STACK_PX); });
    observer.observe(box);
    return () => observer.disconnect();
  }, [composerMounted, dock?.slot]);
  const saving = attached.some((a) => !a.path && !a.error);
  const sendable = attached.filter((a) => a.path);
  const activity = useRef(onActivity);
  activity.current = onActivity;
  const signal = useRef(onSignal);
  signal.current = onSignal;
  const runnerSignalKey=useRef('');
  useEffect(()=>{
    if(!runner)return;
    const key=`${runner.id}:${runner.phase}:${runner.reason}`;
    if(runnerSignalKey.current===key)return;runnerSignalKey.current=key;
    if(runner.phase==='completed')signal.current?.(pane.id,'done',`${runner.kind==='goal'?'Goal':'Loop'} finished`);
    else if(runner.phase==='waiting'||runner.phase==='paused'&&!['human','recovery','none'].includes(runner.reason))signal.current?.(pane.id,'needs_input',runnerAsk(runner)?.short??'Needs your answer');
    else if(['running','scheduled'].includes(runner.phase))signal.current?.(pane.id,null);
  },[runner?.id,runner?.phase,runner?.reason,pane.id]);

  const approvals = useRef(onApprovals);
  approvals.current = onApprovals;
  const preview = useRef(profileMode ? undefined : onPreview);
  preview.current = profileMode ? undefined : onPreview;
  // What happened in the round of replies now running, to decide when it
  // ends whether the chat wants attention. See afterRound in attention.ts.
  const round = useRef<{ failed: string[]; lastReply: string | null; stopped: boolean }>({ failed: [], lastReply: null, stopped: false });
  /** When each bot was last heard from in its turn, for the quiet warning. See heardFrom. */
  const heard = useRef(new Map<string, number>());
  /** Agents whose context is at or under the low mark, so the notice shows
   *  once per crossing; and notices waiting for the agent's reply to land. */
  const lowContext = useRef(new Set<string>());
  const pendingLow = useRef(new Map<string, number>());

  const availableProfiles = !remoteWorker
    ? profiles.filter((p) => !originalAgent(pane, p.id) && savedAgentOn(p, disabledProviders, byProvider))
    : ownerProfiles === undefined
      ? []
      : filterRemoteWorkerProfiles(
        profiles,
        ownerProfiles,
        (p) => savedAgentOn(p, disabledProviders, byProvider),
        (p) => !originalAgent(pane, p.id) && !teammateBlock(pane, p),
      );
  const noAddChoices = !remoteWorker && !canAdd && availableProfiles.length === 0;

  // Retry and mention targets must never include former speakers.
  const liveNames = useMemo(() => threadNames({ participants }), [participants]);
  const namesRef = useRef(liveNames);
  namesRef.current = liveNames;
  const names = useMemo(() => threadNames(threadRoster), [threadRoster]);
  const displayNames = useRef(names);
  displayNames.current = names;
  const agentName = (id: string) => speakerLabel(id, displayNames.current.get(id));
  const identities = useRef(new Map<string, AgentAppearance>());
  for (const p of remoteWorker ? participants : [...participants, ...profiles]) {
    identities.current.set(p.id, p.appearance ?? legacyAppearance(p.id));
  }
  const appearance = (id: string) => identities.current.get(id) ?? legacyAppearance(id);
  const color = (id: string) => appearance(id).color;
  const decisionCard = offer?.decision && (pendingMerge || (!busy && decisionAt.fresh)) ?
    <ReplyDecisionCard key={offer.decision.key} offer={offer} backend={backend} room={pane.id} refresh={refreshDecision}
      who={offer.decision.to && agentName(offer.decision.to)} color={offer.decision.to && color(offer.decision.to)}
      focused={focused} report={(message, error) => notify(message, error ? "error" : "info")} /> : null;
  // Who is at work right now, for the line above the composer: bots still
  // replying, and bots stopped on an approval card waiting for you.
  /** Who a quote will lead with right now, for its Send to ▾ button. */
  const quoteTo = !replies.length ? null : quoteTarget(text.trim(), replies, participants);

  // Keep the last context reading so the meters show it straight after a restart.
  const contextLoaded = useRef(false);
  useEffect(() => {
    if (contextLoaded.current) saveContext(pane.id, contextFill);
  }, [pane.id, contextFill]);

  const forgetContext = () => {
    setContextFill({});
    lowContext.current.clear();
    pendingLow.current.clear();
  };

  // A different message under a number already shown is a host bug, never
  // a replay; say so in the console instead of losing it without a trace.
  const messageNumbers = useRef(messageDedup(logMessageCollision(`chat ${pane.id}`))).current;

  const notify = useCallback((message: string, tone: Notice["tone"] = "info", action?: NoticeAction, source?: Notice["source"]) =>
    setEntries((list) => appendInlineNotice(list, { kind: "notice", notice: { key: noticeKey.current++, text: message, tone, at: Date.now(), ...(source ? { source } : {}), ...(action ? { action } : {}) } })), []);

  const dismissInlineNotice = useCallback((key: number) => {
    setEntries((list) => removeInlineNotice(list, key));
  }, []);

  const inlineNoticeEntries = useMemo(
    () => entries.filter((entry): entry is Extract<Entry, { kind: "notice" | "low" }> => entry.kind === "notice" || entry.kind === "low"),
    [entries],
  );
  const nextInlineNotice = earliestInlineNotice(inlineNoticeEntries);
  useEffect(() => {
    if (!nextInlineNotice) return;
    const delay = Math.max(0, nextInlineNotice.at + FEEDBACK_NOTICE_MS - Date.now());
    const timer = setTimeout(() => {
      setEntries((list) => expireInlineNotices(list, nextInlineNotice.key, Date.now()));
    }, delay);
    return () => clearTimeout(timer);
  }, [nextInlineNotice?.key, nextInlineNotice?.at]);

  useEffect(() => {
    if (profileMode) return;
    let alive = true;
    const nameOf = (id: string) => agentName(id);
    /** Tell the app what this thread's open cards want. The store has seen the event already (hub.ts). */
    const reportApprovals = () => approvals.current?.(pane.id, approvalSignal(openCards(pane.id), namesRef.current, Date.now()) ?? questionSignal(questionSnapshot()[pane.id], namesRef.current));
    let recoveredState: import("./types").RoomState | null = null;
    setLegacy(undefined);
    setTurnProgress({});
    loadedSteps.current = new Map();
    const stepsLoader = createStepsIndexLoader(
      () => backend.roomSteps(pane.id, null),
      (index) => {
        if (!alive) return;
        // A reply whose entry is gone (rewind, edit) must not keep showing old steps.
        for (const seq of [...loadedSteps.current.keys()]) if (!index?.replies[String(seq)]) loadedSteps.current.delete(seq);
        setStepsIndex(index);
      },
    );
    refreshSteps.current = () => { void stepsLoader.refresh(); };
    const durableRecovery = createRoomTotalsRefresh({
      // Attach mode never touches lifecycle reads either; usage arrives with the attached snapshot on live backends.
      load: () => attach ? Promise.resolve({ usage: {}, changes: [] }) : loadRoomTotals(backend, pane.id),
      apply: saved => {
        if (!alive || !recoveredState || recoveredState.recovery_seq != null) return;
        setUsed(saved.usage ?? {});
        setChanges((saved.changes ?? []).map(c => ({ seq: c.seq, by: c.by, change: { path: c.path, added: c.added, removed: c.removed, diff: "" } })));
      },
      fail: error => { if (alive) notify(`Could not refresh chat totals: ${String(error)}`, "error"); },
    });
    const applyHolds = (snapshot?: import("./types").RoomSnapshot) => {
      const holds = snapshot?.participantHolds?.participants ?? {};
      setHostHolds(holds);
      setInterruptedReplies(snapshot ? interruptedWorkReplies(snapshot) : {});
      turnQueue.syncHostHolds(Object.keys(holds));
    };
    const holdRefresh = createRoomTotalsRefresh({
      load: async () => (await backend.roomState?.(pane.id))?.snapshot,
      apply: applyHolds,
      fail: error => notify(`Could not refresh paused agents: ${String(error)}`, "error"),
    });
    const addWords = (id: string, text: string) => {
      const event = { type: "delta" as const, id, text };
      setTurnProgress((progress) => applyProgressEvent(progress, event));
      setDrafts((d) => ({ ...d, [id]: (d[id] ?? "") + text }));
      setWorking((w) => {
        const turn = w[id];
        if (!turn) return w;
        return { ...w, [id]: { ...turn, work: applyStepEvent(turn.work, event), phase: "writing" } };
      });
    };
    const onEvent = (event: RoomEvent) => {
      if (!alive) return;
      if (recoveredState && representedRoomEvent(recoveredState, event)) return;
      if (event.type === "message_added") {
        if (!messageNumbers.accept(event.message)) return;
      }
      // Anything but more words needs the chat's own state up to date first.
      if (event.type !== "delta") {
        for (const [id, text] of liveText.take()) addWords(id, text);
        setTurnProgress((progress) => applyProgressEvent(progress, event));
      }
      recordApproval(pane.id, event, backend.host?.id);
      recordQuestion(pane.id, event);
      if (event.type === "question_requested") reportApprovals();
      if (event.type === "question_resolved") {
        reportApprovals();
        if (event.end === "answered" && event.request !== answeredHere.current) flashForm("Answered on another device");
      }
      activity.current(pane.id);
      const heardId = heardFrom(event);
      if (heardId) heard.current.set(heardId, Date.now());
      if (event.type === "tool_servers") {
        inventoryVersions.current.set(event.id, (inventoryVersions.current.get(event.id) ?? 0) + 1);
        setServerErrors(errors => { const next = {...errors}; delete next[event.id]; return next; });
        setServerLists(lists => ({...lists, [event.id]: event.servers}));
        setServerCheckedAt(times => ({...times, [event.id]: Date.now()}));
        setServerSources(sources => ({...sources, [event.id]: "live"}));
        return;
      }
      switch (event.type) {
        case "state_changed":
          if (canHold.current) void holdRefresh.refresh();
          break;
        case "participants_changed":
          setParticipants(event.participants);
          break;
        case "participant_changed":
          setParticipants(list => list.map(p => p.id === event.participant.id ? event.participant : p));
          break;
        case "message_added":
          if (event.message.speaker.kind === "bot") {
            const id = event.message.speaker.id;
            if (!stuck.current) setUnread((n) => n + 1);
            setDrafts(({ [id]: _done, ...rest }) => rest);
            setWorking(({ [id]: _done, ...rest }) => rest);
            round.current.lastReply = event.message.text;
            // A server a bot names as it replies opens beside the thread.
            // Replies loaded with the thread don't: those were seen already.
            const servers = findServerUrls(event.message.text);
            if (servers.length > 0) preview.current?.(servers[servers.length - 1], true);
            collectReply.current(event.message);
            const left = pendingLow.current.get(id);
            pendingLow.current.delete(id);
            if (left !== undefined) {
              const low: Entry = { kind: "low", low: { key: noticeKey.current++, id, left, at: Date.now() } };
              setEntries((list) => appendInlineNotice([...list, { kind: "message", message: event.message }], low));
              break;
            }
          } else {
            // The person has just written: a new round, and nothing is waiting on them.
            round.current = { failed: [], lastReply: null, stopped: false };
            signal.current?.(pane.id, null);
          }
          setEntries((list) => [...list, { kind: "message", message: event.message }]);
          break;
        case "editor_changed":
          setEditor(event.id);
          break;
        case "read_only_turn":
          notify(event.line, "info");
          break;
        case "participant_idle":
          setAnswered(({ [event.id]: _said, ...rest }) => rest);
          setPendingSettings(({ [event.id]: _applied, ...rest }) => rest);
          setDrafts(({ [event.id]: _done, ...rest }) => rest);
          setWorking(({ [event.id]: _done, ...rest }) => rest);
          activeBots.current.delete(event.id);
          reportApprovals();
          turnQueue.idle(event.id);
          heard.current.delete(event.id);
          collectWritten.current(event.id);
          refreshSteps.current();
          break;
        case "turn_started":
          activeBots.current.add(event.id);
          turnQueue.started(event.id);
          setDrafts((d) => ({ ...d, [event.id]: "" }));
          setNow(Date.now());
          setWorking((w) => ({ ...w, [event.id]: { startedAt: Date.now(), steps: [], work: emptyTurnSteps, phase: "thinking" } }));
          break;
        case "delta":
          if (liveText.add(event.id, event.text)) break;
          addWords(event.id, event.text);
          liveText.open(event.id);
          break;
        case "activity":
          setWorking((w) => {
            const turn = w[event.id] ?? { startedAt: Date.now(), steps: [], work: emptyTurnSteps, phase: "thinking" as const };
            return { ...w, [event.id]: { ...turn, steps: [...turn.steps, event.text], phase: "tool" } };
          });
          break;
        case "work_step":
        case "todo":
          // A helper can report after its bot's turn ended; only a running turn shows steps.
          setWorking((w) => {
            const turn = w[event.id];
            if (!turn) return w;
            const work = applyStepEvent(turn.work, event);
            const phase = event.type === "work_step" && event.step.status === "running" ? "tool" : turn.phase;
            return work === turn.work && phase === turn.phase ? w : { ...w, [event.id]: { ...turn, work, phase } };
          });
          break;
        case "approval_requested":
        case "approval_resolved":
          // The turn is stuck until the person answers, wherever they are
          // looking, so the flag is blocking until the last card is answered.
          reportApprovals();
          break;
        case "changed":
          if (recoveredState?.recovery_seq == null) void durableRecovery.refresh();
          else {
            // Match the daemon's next transcript position even before React paints.
            const seq = messageNumbers.nextSeq();
            setChanges((list) => [...list, { seq, by: event.id, change: event.change }]);
          }
          written.current.set(event.change.path, event.id);
          backfilledDesigns.current.add(event.change.path);
          // Bot-copy folds emit `changed` after `participant_idle`, once the
          // files have landed in the main folder. Collect immediately when the
          // bot is no longer mid-turn instead of waiting for a future turn.
          if (!activeBots.current.has(event.id)) collectWritten.current(event.id);
          break;
        case "allowed_changed":
          setAllowed(event.allowed);
          break;
        case "access_changed":
          setAccessNotes((notes) => [...notes, { key: Math.max(Date.now(), (notes.at(-1)?.key ?? 0) + 1), text: `${nameOf(event.id)}: Access changed to ${accessLabel(event.access)} at ${new Date().toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}` }]);
          break;
        case "plan_changed":
          setPlanOn(event.on);
          break;
        case "plan_run":
          setPlanRuns((runs) => upsertRun(runs, event.run));
          break;
        case "plan_runs_reset":
          setPlanRuns(event.runs);
          break;
        case "usage":
          if (recoveredState?.recovery_seq == null) { void durableRecovery.refresh(); break; }
          setUsed((u) => ({ ...u, [event.id]: addTokenUsage(u[event.id], event) }));
          break;
        case "context_usage": {
          const fill = { used: event.used_tokens, window: event.window_tokens, estimated: event.estimated };
          const level = contextLevel(fill);
          const low = isLow(level);
          // The notice goes under the reply this figure belongs to, which
          // lands just after it.
          if (low && !lowContext.current.has(event.id)) pendingLow.current.set(event.id, percent(level ?? 0));
          if (low) lowContext.current.add(event.id);
          else {
            lowContext.current.delete(event.id);
            pendingLow.current.delete(event.id);
          }
          setContextFill((all) => ({ ...all, [event.id]: fill }));
          break;
        }
        case "passed":
          setDrafts(({ [event.id]: _gone, ...rest }) => rest);
          setWorking(({ [event.id]: _gone, ...rest }) => rest);
          activeBots.current.delete(event.id);
          notify(`${nameOf(event.id)} had nothing to add.`);
          break;
        case "journal_warning":
          notify(event.error, "error");
          break;
        case "failed":
          turnQueue.error(event.id);
          setDrafts(({ [event.id]: _gone, ...rest }) => rest);
          setWorking(({ [event.id]: _gone, ...rest }) => rest);
          activeBots.current.delete(event.id);
          round.current.failed.push(nameOf(event.id));
          notify(`${nameOf(event.id)} could not reply: ${event.error}`, "error", retryFor(event.id, [...namesRef.current.keys()]) ?? undefined);
          break;
        case "hop_limit_reached": {
          const roster = [...namesRef.current].map(([id, display_name]) => ({ id, display_name }));
          const action: NoticeAction | undefined = event.next.length > 0 ? { kind: "let", ids: event.next } : undefined;
          // Read the asker from the newest list: its reply may have landed in this same tick.
          setEntries((list) => {
            const asker = askerOf(messagesOf(list), event.next, roster);
            const text = hopNotice(event.limit, asker && nameOf(asker), event.next.map(nameOf));
            return appendInlineNotice(list, { kind: "notice", notice: { key: noticeKey.current++, text, tone: "info", at: Date.now(), ...(action ? { action } : {}) } });
          });
          break;
        }
        case "compacted":
          setDrafts(({ [event.id]: _done, ...rest }) => rest);
          setWorking(({ [event.id]: _done, ...rest }) => rest);
          setEntries((list) => list.some(e => e.kind === "summary" && e.summary.upto === event.upto && e.summary.summary === event.summary)
            ? list : [...list, { kind: "summary", summary: { by: event.id, summary: event.summary, upto: event.upto } }]);
          // Every model now sees the summary instead, so how full each window
          // is stays unknown until its next turn says.
          forgetContext();
          setCompactions((n) => n + 1);
          break;
        case "curations_changed":
          setEntries((list) => withCurationNotes(list, event.curations));
          // Every model now sees a different chat, so how full each window is
          // stays unknown until its next turn says.
          forgetContext();
          break;
        case "stopped":
          setDrafts({});
          setWorking({});
          activeBots.current.clear();
          round.current.stopped = true;
          notify("Stopped.");
          break;
        case "idle": {
          setPendingSettings({});
          reportApprovals();
          turnQueue.roomIdle();
          refreshSteps.current();
          if (turnQueue.active) break;
          if (showChangesRef.current) refreshDiff.current();
          // A round the person stopped themselves needs no flag.
          const wants = round.current.stopped ? null : afterRound(round.current.failed, round.current.lastReply);
          if (wants && !(wants.kind==='done'&&((runnerRef.current&&!['completed','ended'].includes(runnerRef.current.phase))||bgCommandsRef.current.length>0))) signal.current?.(pane.id, wants.kind, wants.note);
          round.current = { failed: [], lastReply: null, stopped: false };
          setBusy(turnQueue.active);
          setDrafts({});
          setWorking({});
          activeBots.current.clear();
          break;
        }
      }
    };
    // App moved this thread before it started: it reopens where it runs now. Files
    // attached on another machine stay there, so they come off the message.
    const before = place.current;
    place.current = { backend, cwd };
    if (before && before.backend !== backend && attached.length > 0) {
      setAttached([]);
      notify("Attached files stay on the machine they were sent to. Attach them again here.");
    }
    // Attach mode reads again while the owner hasn't opened the room; cancelled on unmount or room change.
    const attachRetry = createAttachRetry(() => { if (alive) void refresh(); });
    const recovery = createRoomRecovery({
      // Attach mode reads the owner's room without creating it; a missing room waits for the owner.
      load: async () => {
        const watcherRevision = bgRevision.current;
        const [state, caps] = await Promise.all([
          attach || pane.assistantTaskId ? loadRoomAttach(backend, pane.id) : loadRoomState(backend, pane.id, pane.sample ? SAMPLE_BOTS : [], defaults.current.newThread, cwd),
          talkOnly ? undefined : backend.postCapabilities?.().catch(() => undefined),
        ]);
        return { ...state, caps, watcherRevision };
      },
      apply: (state) => {
        if (!alive) return;
        const saved = state.snapshot;
        setWorkerId(state.assistantTaskId ?? null);
        setCanPickAgent(!!state.caps?.keep_default_v1);
        const enabled = (backend.supports?.("participant_holds_v1") === true || !!state.caps?.participant_holds_v1) && !talkOnly && saved.kind !== "chat" && !state.assistantTaskId && !("assistantTaskId" in pane && pane.assistantTaskId)
          && !!(backend.roomHoldPost && backend.roomHoldPause && backend.roomHoldResume && backend.roomHoldEdit && backend.roomHoldRemove);
        canHold.current = enabled;
        setHoldBackend(enabled ? backend : null);
        setLegacy(state.legacy);
        setRunner(state.runner ?? null);
        // Watcher events travel separately from the room recovery buffer.
        if (state.watcherRevision === bgRevision.current) {
          updateBgCommands(state.backgroundCommands ?? []);
          if (typeof state.hostNow === "number") setBgHostOffset(state.hostNow - Date.now());
        }
        setMountHistory(state.mounts ?? []);
        if (state.cwd && state.cwd !== cwd) folderChanged.current?.(state.cwd);
        closeGitCard();
        recoveredState = state;
        liveText.clear();
        setTurnProgress(restoreProgress(state.progress, state.active));
        refreshSteps.current();
        messageNumbers.restore(saved.transcript);
        forgetRoom(pane.id);
        state.approvals.forEach(ask => recordApproval(pane.id, { type: "approval_requested", ...ask }, backend.host?.id));
        // A question the pane was showing that the host no longer has was
        // lost with the bot's turn, as when Deck restarted.
        const before = shownForm.current;
        restoreRoomQuestions(pane.id, state);
        setPlanOn(Boolean(state.plan ?? saved.plan));
        setPlanRuns(saved.plan_runs ?? []);
        if (before.kind === "question" && !(state.questions ?? []).some((q) => q.request === before.ask.request)) {
          flashForm(`${nameOf(before.ask.id)}'s question was dropped when Deck restarted`);
        }
        reportApprovals();
        activeBots.current = new Set(state.active);
        setWorking(Object.fromEntries(state.active.map(id => {
          const text = state.streams?.[id] ?? "";
          const activity = state.activity?.[id];
          return [id, { startedAt: Date.now(), steps: activity ? [activity] : [], work: restoreTurnSteps(state.progress?.[id]), phase: activity ? "tool" as const : text ? "writing" as const : "thinking" as const }];
        })));
        // A bot that finished while this pane was away sent no event it could hear, so this releases its queue too.
        queueSync(turnQueue, state.active);
        applyHolds(enabled ? saved : undefined);
        setBusy(state.active.length > 0 || turnQueue.active);
        setDrafts(Object.fromEntries(state.active.map(id => [id, state.streams?.[id] ?? ""])));
        setChanges((saved.changes ?? []).map((c) => ({ seq: c.seq, by: c.by, change: { path: c.path, added: c.added, removed: c.removed, diff: "" } })));
        setThreadRoster({ participants: saved.participants, formerParticipants: saved.formerParticipants });
        setOptions(saved.options);
        setPins(saved.pins ?? []);
        setStartedFrom(saved.subThreadSeed ?? null);
        setAllowed(saved.allowed ?? []);
        setUsed(saved.usage ?? {});
        setContextFill(savedContext(pane.id));
        contextLoaded.current = true;
        const transcript: Entry[] = saved.transcript.map((message) => ({ kind: "message", message }));
        // A saved summary does not say who wrote it.
        if (saved.compaction) transcript.splice(Math.min(saved.compaction.upto, transcript.length), 0, { kind: "summary", summary: { by: null, ...saved.compaction } });
        const restored = withCurationNotes(transcript, saved.curations ?? []);
        const mounted = state.mounts?.at(-1);
        const mountNotice: Entry[] = mounted ? [{kind:"notice", notice:{key:noticeKey.current++, text:mounted.note ?? `Now working in ${mounted.to.split(/[\\/]/).filter(Boolean).at(-1)}.`, tone:"info", source:"mount", at:Date.now()}}] : [];
        setEntries(old => [...restored, ...mountNotice, ...old.filter(e => e.kind === "notice" && e.notice.source !== "room-load" && e.notice.source !== "mount")]);
        // Open at "New since you looked" when replies came in after you last looked.
        const seen = seenList(saved.transcript);
        const from = firstUnseen(seen, lastSeenRef.current);
        setDividerAt(from);
        if (from !== null) {
          opening.current = true;
          setUnread(unseenCount(seen, from));
        }
        setLoadError("");
        setWaitingForOwner(false);
        attachRetry.reset();
        setReady(true);
        reportApprovals();
      },
      fail: error => {
        if (!alive) return;
        setReady(false); setLoadError(String(error));
        // An attached view whose owner hasn't opened the room waits quietly and reads again; it never creates it.
        const waiting = attach && isWaitingForOwner(error);
        setWaitingForOwner(waiting);
        if (waiting) attachRetry.missed();
        else notify(`Could not load the chat: ${String(error)}`, "error", undefined, "room-load");
      },
      event: onEvent,
      represented: (state, event: RoomEvent) => representedRoomEvent(state, event),
    });
    const unregister = registerRoom(pane.id, (event: RoomEvent) => { if (!recovery.capture(event)) onEvent(event); }, backend.host?.id,
      event => !recoveredState || !representedRoomEvent(recoveredState, event));
    const refresh = async () => {
      if (!alive) return;
      const state = backend.host?.connection.get();
      if (!talkOnly && state && state.status.kind !== "connected" && state.status.kind !== "resync") return;
      setReady(false);
      recoveredState = null; // a new daemon boot starts its room event numbers over
      await recovery.refresh();
    };
    const offImports = subscribeToImports(() => { void refresh(); });
    const offRecovery = backend.host?.connection.recover?.(refresh, recovery.pending) ?? (() => {});
    let offHub = () => {};
    void startHub(backend, backend.host?.id).then(off => {
      if (!alive) { off(); return; }
      offHub = off;
      // Connected already, or browser demo. Otherwise first connection runs refresh.
      if (talkOnly || !backend.host || backend.host.connection.get().revision > 0) void refresh();
    });
    return () => {
      alive = false;
      attachRetry.dispose();
      recovery.dispose(); offRecovery(); offImports();
      holdRefresh.dispose();
      durableRecovery.dispose();
      offHub();
      unregister();
      forgetRoom(pane.id);
      forgetQuestions(pane.id);
      approvals.current?.(pane.id, null);
      // Attach mode only watches: closing the view must never close the owner's room.
      if (!attach && currentPlace.current.cwd === cwd && currentPlace.current.backend === backend) backend.roomClose(pane.id).catch(() => {});
    };
    // The room lives as long as the pane, where the pane runs. A thread that
    // hasn't started can be moved (App imports it there first), so it reopens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pane.id, profileMode, backend, cwd, attach]);

  // Keep the elapsed times moving while anything is running.
  const running = Object.keys(working).length > 0 || bgCommands.length > 0;
  useEffect(() => {
    if (!running && !quickSettings) return;
    const timer = setInterval(() => setNow(Date.now()), running ? 1000 : 30_000);
    return () => clearInterval(timer);
  }, [running, quickSettings]);

  /** Open a file, folder or web address a message links to. A local server opens in the Browser tab. */
  // Every message on screen holds this, so it has to stay the same when the App redraws.
  const openCitation = useRef(onOpenThreadCitation);
  openCitation.current = onOpenThreadCitation;
  const openTarget = useCallback((target: string, reveal = false) => {
    if (isThreadCitationUrl(target)) {
      const parsed = parseThreadCitationLink(target);
      if (parsed && openCitation.current) {
        openCitation.current(parsed);
      } else {
        notify("Source unavailable.", "info");
      }
      return;
    }
    if (talkOnly && !/^https?:\/\//i.test(target)) return;
    const address = /^https?:\/\//i.test(target) ? normalizeAddress(target) : null;
    if (address && isLocalHost(new URL(address).hostname) && preview.current) return preview.current(address, false);
    backend.openTarget(target, cwd || null, reveal).catch((error) => notify(`Could not open ${target}: ${String(error)}`, "error"));
  }, [backend, cwd, talkOnly, notify]);

  // Paths named in code spans, asked about once per folder; a file written
  // later is picked up when the thread is opened again.
  const pathChecks = useMemo(() => new Map<string, Promise<boolean>>(), [cwd, backend]);
  const pathExists = useCallback((path: string) => {
    if (talkOnly) return Promise.resolve(false);
    let known = pathChecks.get(path);
    if (!known) {
      known = backend.pathsExist([path], cwd || null).then(([yes]) => Boolean(yes), () => false);
      pathChecks.set(path, known);
    }
    return known;
  }, [pathChecks, cwd, backend, talkOnly]);

  // A model's picture lives outside Deck (Codex and Grok keep their own); the
  // Library takes a copy the first time it is shown. One reader per bot, so
  // pictures aren't read again on every render.
  const replyReaders = useMemo(() => new Map<string, MediaRead>(), [pane.id, backend]);
  const readReplyImage = useCallback((by: string) => {
    let read = replyReaders.get(by);
    if (!read) replyReaders.set(by, read = (path, options) => backend.importReplyImage(pane.id, path, by).then((saved) => backend.readAttachment(saved, options)));
    return read;
  }, [replyReaders, pane.id, backend]);

  const pinToBottom = () => {
    manualUp.current = false;
    stuck.current = true;
    savedReadingPlaces.delete(preferenceKey);
    restoredPlaceFor.current = preferenceKey;
  };
  const rememberDesktopPlace = () => {
    const el = scroller.current;
    if (!el || el.clientHeight === 0 || restoredPlaceFor.current !== preferenceKey) return;
    if (stuck.current) { savedReadingPlaces.delete(preferenceKey); return; }
    const place = readReadingPlace(el);
    if (place) savedReadingPlaces.set(preferenceKey, place);
    else savedReadingPlaces.delete(preferenceKey);
  };
  /** Bring the transcript to where it should be after anything changed in it. */
  const settle = useRef(() => {});
  settle.current = () => {
    const el = scroller.current;
    // A hidden pane cannot scroll; the resize when it is shown settles it.
    if (!el || el.clientHeight === 0) {
      wasHidden.current = true;
      return;
    }
    if (wasHidden.current) {
      wasHidden.current = false;
      if (savedReadingPlaces.has(preferenceKey)) restoredPlaceFor.current = null;
    }
    if (restoredPlaceFor.current !== preferenceKey) {
      const kept = savedReadingPlaces.get(preferenceKey);
      const seqs = messagesOf(entriesRef.current).map((m) => m.seq);
      const place = placeToRestore(kept, seqs);
      if (place === "wait") { measureCards(); return; }
      restoredPlaceFor.current = preferenceKey;
      if (place !== "end" && applyReadingPlace(el, place)) {
        // Your saved reading spot beats the "New since you looked" divider.
        opening.current = false;
        manualUp.current = false;
        lastScrollTop.current = el.scrollTop;
        stuck.current = isAtBottom(el.scrollTop, el.scrollHeight, el.clientHeight);
        if (stuck.current) { savedReadingPlaces.delete(preferenceKey); setUnread(0); }
        measureCards();
        return;
      }
      if (kept) savedReadingPlaces.delete(preferenceKey);
    }
    const mark = opening.current ? el.querySelector<HTMLElement>(".unseen-divider") : null;
    if (mark) {
      // A thread with replies you missed opens at its divider, just below the top.
      opening.current = false;
      manualUp.current = false;
      el.scrollTop += mark.getBoundingClientRect().top - el.getBoundingClientRect().top - 12;
      lastScrollTop.current = el.scrollTop;
      stuck.current = isAtBottom(el.scrollTop, el.scrollHeight, el.clientHeight);
      if (stuck.current) setUnread(0);
    } else if (stuck.current) {
      el.scrollTop = el.scrollHeight;
      lastScrollTop.current = el.scrollTop;
    }
    measureCards();
  };
  // Before paint, so following the bottom never flickers.
  useLayoutEffect(() => settle.current(), [entries, drafts, working, turnProgress, asks, dividerAt, visible]);
  // Showing the pane, a composer that grows, or content expanding inside the
  // transcript changes heights without scrolling: stay at the bottom if you were there.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const observer = new ResizeObserver(() => settle.current());
    observer.observe(el);
    if (transcriptContent.current) observer.observe(transcriptContent.current);
    return () => observer.disconnect();
  }, [profileMode]);
  /** While you watch the bottom of the thread, everything in it counts as seen. */
  const markSeen = useRef(() => {});
  markSeen.current = () => {
    if (!watchingRef.current || !stuck.current) return;
    const next = seenMark(seenList(messagesOf(entriesRef.current)), lastSeenRef.current);
    if (next === null) return;
    lastSeenRef.current = next;
    onSeen?.(pane.id, next);
  };
  // Coming back to the thread marks where the replies you missed begin.
  const wasWatching = useRef(false);
  useEffect(() => {
    if (watching && !wasWatching.current) {
      const from = firstUnseen(seenList(messagesOf(entriesRef.current)), lastSeenRef.current);
      if (from !== null) setDividerAt(from);
    }
    wasWatching.current = watching;
  }, [watching]);
  useEffect(() => markSeen.current(), [entries, watching]);
  const onTranscriptWheel = (event: WheelEvent<HTMLDivElement>) => {
    const el = scroller.current;
    if (!el || event.deltaY >= 0 || el.scrollHeight <= el.clientHeight) return;
    // A scrolled box inside the transcript (command output, a long code block) takes this wheel itself.
    if (nestedScrollTakesWheelUp(event.target as Element, el, (node) => getComputedStyle(node).overflowY)) return;
    manualUp.current = true;
    stuck.current = false;
  };
  const onTranscriptScroll = () => {
    const el = scroller.current;
    if (!el || el.clientHeight === 0) return;
    const gap = el.scrollHeight - el.scrollTop - el.clientHeight;
    const before = lastScrollTop.current;
    if (el.scrollTop > before + 1 || gap <= 4) manualUp.current = false;
    lastScrollTop.current = el.scrollTop;
    stuck.current = stillFollowing(stuck.current, before, el.scrollTop, el.scrollHeight, el.clientHeight) && !manualUp.current;
    rememberDesktopPlace();
    if (stuck.current) { setUnread(0); markSeen.current(); }
    measureCards();
  };
  /** Opening the quote at the top is reading it: don't follow the end past its start. Folded, go by where you are. */
  const onStartedFrom = (open: boolean) => {
    if (open) { manualUp.current = true; stuck.current = false; }
    else { manualUp.current = false; requestAnimationFrame(onTranscriptScroll); }
  };
  const jumpToLatest = () => {
    pinToBottom();
    setUnread(0);
    settle.current();
  };

  useEffect(() => {
    if (focused && !adding && ready) input.current?.focus();
  }, [focused, adding, ready]);

  const closeForm = (preset: PresetKey) => {
    listing.current++;
    setDraft(emptyDraft(byProvider && PRESETS.find((p) => p.key === preset)?.api ? firstPreset : preset, defaults.current.newBotAccess));
    setFormError("");
    setAdding(false);
    setEditing(null);
  };

  /** The name the draft's key is saved under, never one that agents here use at another provider. */
  const keyOf = (draft: Draft) => keyNameOf(draft, keyHomes([...profiles, ...participants]));
  /** Counts up when the form moves on, so a model list asked for before that is dropped. */
  const listing = useRef(0);
  /** Save a typed key to this machine and point the draft at it. A draft with no key named picks up one already saved for its provider. */
  const withKey = async (draft: Draft): Promise<Draft> => {
    if (byProvider || !takesKey(draft.preset)) return draft;
    const name = keyOf(draft);
    if (draft.apiKey?.trim()) {
      if (!name) throw new Error("Give the agent a name first, so its key can be saved.");
      await backend.apiKeySave(name, draft.apiKey);
      setDraft((d) => d.baseUrl === draft.baseUrl ? withKeyHome({ ...d, keyEnv: name, apiKey: "" }) : { ...d, apiKey: d.apiKey === draft.apiKey ? "" : d.apiKey });
      setKeyState("saved");
      return { ...draft, keyEnv: name, apiKey: "" };
    }
    return !draft.keyEnv.trim() && name && keyState && keyState !== "missing" ? { ...draft, keyEnv: name } : draft;
  };

  const saveParticipant = async () => {
    if (!editing && !presetOn(draft.preset)) return setFormError("This provider is disabled. Enable it in Providers to add an agent.");
    let ready: Draft;
    try { ready = await withKey(draft); } catch (error) { return setFormError(error instanceof Error ? error.message : String(error)); }
    const built = draftToConfig(ready);
    if (typeof built === "string") return setFormError(built);
    // The id a bot is saved under never changes; its @mention follows its name.
    const identity = botIdentity(built, { editing, others: participants, agents: profiles, place: profileMode ? "agents" : "chat" });
    if ("error" in identity) return setFormError(identity.error);
    // A picture agent moved to a model typed by hand: ask its provider what kind of model that is.
    const before = editing ? editingBase.current : null, next = built.backend;
    const listed = unknownModel(before, next, apiModels) ? await backend.apiModels(next.base_url, next.api_key_env).catch(() => []) : apiModels;
    const media = keptMedia(before, next, listed);
    const config = { ...built, id: identity.id, ...(media ? { media } : {}), appearance: built.appearance ?? (editing ? appearance(editing) : createAppearance([...identities.current.values()])) };
    try {
      if (profileMode) {
        const next = editing ? participants.map((p) => p.id === editing ? config : p) : [...participants, config];
        setParticipants(next);
        onProfilesChange(next);
      } else if (editing) {
        const saved = await backend.roomUpdateParticipant(pane.id, config, before ?? undefined, cwd);
        // Attach mode never creates the room: a popped view edits only while the owner has it open.
        if (!saved && attach) return setFormError("This chat isn't open in Deck right now. Return it to Deck and try again.");
        const actual = saved || (await backend.roomCreate(pane.id, [], { policy: "mention", max_bot_hops: 0, status_emojis: false }, "")).participants.find(p => p.id === config.id) || config;
        // A newer roster event may have arrived while the save was in flight.
        setParticipants((list) => list.map((p) => (p === before ? actual : p)));
        if (!remoteWorker && profiles.some(p => p.id === editing)) onProfilesChange(profiles.map(p => p.id === editing ? { ...p, appearance: config.appearance } : p));
      } else {
        const reason = membersBlocked ?? teammateBlock(pane, config);
        if (reason) return setFormError(reason);
        const added = teammate(pane, config);
        await backend.roomAddParticipant(pane.id, added);
        setParticipants((list) => list.some(p => p.id === added.id) ? list : [...list, added]);
      }
      if (config.backend.kind === "agent" && config.backend.model) rememberModel(draft.preset, config.backend.model);
      closeForm(draft.preset);
      return true;
    } catch (error) {
      setFormError(String(error));
    }
  };

  const startEditing = (config: ParticipantConfig) => {
    editingBase.current = config;
    setDraft(configToDraft({ ...config, appearance: appearance(config.id) }));
    setFormError("");
    listing.current++;
    setApiModels([]);
    setModelNote("");
    setEditOpened((n) => n + 1);
    setEditing(config.id);
    setAdding(true);
  };

  const waitingForAgent = busy || Object.keys(working).length > 0 || roomCards.length > 0 || form.kind === "question";
  const removalBlock = (id: string) => membersBlocked ?? workerMemberBlock(pane, id, waitingForAgent);
  const removeParticipant = async (id: string) => {
    if (originalAgent(pane, id) && (removalBlock(id) || !confirmOriginalRemoval(agentName(id)))) return;
    try {
      if (!profileMode) await backend.roomRemoveParticipant(pane.id, id);
      const next = participants.filter((p) => p.id !== id);
      if (profileMode) { setParticipants(next); onProfilesChange(next); }
      else setParticipants(list => list.filter(p => p.id !== id));
    } catch (error) { notify(`Could not remove the agent: ${String(error)}`, "error"); return; }
    if (editing === id) closeForm(draft.preset);
  };
  /** The ✕ on a copy: stop it if it is working and take it out. Its branch, pull request and folder stay. */
  const [dismissing, setDismissing] = useState<string | null>(null);
  // The @ list offers only agents that are here: a copy shows up once the host starts it.
  // Typing @name-2 still asks for a new copy (see requestedCopyOriginal).
  const mentionPeople = useMemo(() => copiesUnderOriginals(participants), [participants]);
  const dismissCopy = async (p: ParticipantConfig) => {
    setDismissing(p.id);
    try { await backend.call("room_dismiss_agent_copy", { id: pane.id, participant: p.id }); }
    catch (error) { notify(`Could not dismiss ${p.display_name}: ${String(error)}`, "error"); return; }
    finally { setDismissing(null); }
    setParticipants((list) => list.filter((q) => q.id !== p.id));
  };
  /** Kick: take a bot out from its chip at once, with Undo in the thread instead of a confirm box. */
  const kick = async (p: ParticipantConfig) => {
    setCard(null);
    if (quickSettings?.id === p.id) setQuickSettings(null);
    if (originalAgent(pane, p.id)) return removeParticipant(p.id);
    try { await backend.roomRemoveParticipant(pane.id, p.id); }
    catch (error) { notify(`Could not kick ${p.display_name}: ${String(error)}`, "error"); return; }
    setParticipants((list) => list.filter((q) => q.id !== p.id));
    notify(`${p.display_name} was kicked.`, "info", { kind: "rejoin", config: p });
  };

  // An agent renamed in the Agents tab: rename this chat's copy of it, once,
  // when the chat can take changes. A chat opened after the rename skips it.
  // One rename at a time, so a second one made while the first saves isn't lost.
  const renamedUpTo = useRef(copyRenames.at(-1)?.seq ?? 0);
  const renaming = useRef({ room: pane.id, participants, backend, onCopyRenamed });
  renaming.current = { room: pane.id, participants, backend, onCopyRenamed };
  const [renameCopies] = useState(() => copyRenamer(() => renaming.current.participants, async (next, base) => {
    await renaming.current.backend.roomUpdateParticipant(renaming.current.room, next, base);
    // The next rename starts from this list, so it shows the new name now, not once the chat's update arrives.
    const named = (list: ParticipantConfig[]) => list.map((p) => (p.id === next.id ? { ...p, display_name: next.display_name } : p));
    renaming.current.participants = named(renaming.current.participants);
    setParticipants(named);
  }, (seq, outcome) => renaming.current.onCopyRenamed?.(seq, outcome)));
  useEffect(() => {
    if (profileMode || !ready) return;
    const due = copyRenames.filter((r) => r.seq > renamedUpTo.current);
    if (due.length === 0) return;
    renamedUpTo.current = due[due.length - 1].seq;
    void renameCopies(due, pane.title);
  }, [copyRenames, ready]);

  /** Counts finished saves, so the recipients are asked again once the room has the new Who answers. */
  const [optionsSaved, setOptionsSaved] = useState(0);
  const changeOptions = (next: RoomOptions) => {
    // Show the change at once, so a second quick click builds on this one rather than on the saved copy.
    setOptions(next);
    backend.roomSetOptions(pane.id, next).then(() => setOptionsSaved(n => n + 1)).catch((error) => notify(`Could not save chat settings: ${String(error)}`, "error"));
  };

  /** Empty the chat so the models start fresh. The participants stay. */
  const clearChat = () => {
    setText("");
    setReplies([]);
    backend
      .roomClear(pane.id)
      .then(() => {
        turnQueue.items.forEach(item => turnQueue.remove(item.id));
        discardAnswerSettingsAfter(answerCurrent.current, 0);
        messageNumbers.truncate(0);
        setThreadRoster(({ participants }) => ({ participants }));
        setTurnProgress({});
        loadedSteps.current = new Map();
        setStepsIndex(null);
        refreshSteps.current();
        setEntries([]);
        setPins(pinsAfterClear);
        setDividerAt(null);
        pinToBottom();
        setUnread(0);
        // Messages count from 0 again; nothing in the cleared thread is new.
        lastSeenRef.current = -1;
        onSeen?.(pane.id, -1);
        forgetContext();
        notify(CLEARED);
      })
      .catch((error) => notify(`Could not clear the chat: ${String(error)}`, "error"));
  };

  const queueContextJob = (command: string, kind: TurnKind, keep: boolean): number => {
    const { id, done } = turnQueue.admit({ kind, routing: command, to: null, label: command, keep, prepare: async () => ({ text: command }) });
    void done.catch(error => { if (!keep) notify(String(error), "error"); });
    return id;
  };
  const contextJob = (command: string, kind: TurnKind) => {
    setText("");
    setReplies([]);
    setBusy(true);
    queueContextJob(command, kind, false);
  };
  /** Have a model summarize the chat. The models then see the summary in
   *  place of the messages so far; the person still sees them all. */
  const compactChat = () => contextJob("/compact", "compact");
  /** Have a model pick old messages to hide from the models, or bring them back. */
  const curateChat = () => contextJob("/curate", "curate");
  const undoCuration = () => contextJob("/curate undo", "curate_undo");

  const shownSendErrors = useRef(new Set<unknown>());
  const finalCheck = useRef<(to: string[], item: ParticipantMessage) => string | null>(() => null);
  const dispatch = useRef<(message: string, to: string[], kind: TurnKind, hops?: number | null, oneOff?: true, parts?: import("./turnQueue").WireParts, skills?: string[], reopenAfter?: number) => Promise<void>>(async () => {});
  dispatch.current = async (message, to, kind, hops, oneOff, parts, skills, reopenAfter) => {
    if (kind === "compact") {
      try { await backend.roomCompact(pane.id); }
      finally { to.forEach(id => turnQueue.idle(id)); }
    } else if (kind === "curate" || kind === "curate_undo") {
      try {
        if (kind === "curate") {
          const reply = await backend.roomCurate(pane.id);
          const notice = curateNotice({ ...reply, by: agentName(reply.by) });
          if (notice) notify(notice.text, notice.tone);
        } else {
          const notice = undoNotice(await backend.roomCurateUndo(pane.id));
          notify(notice.text, notice.tone);
        }
      } catch (error) {
        notify(failedNotice(message, error), "error");
        // A failed final save can leave what bots see changed, so show what the host has.
        const state = await backend.roomState?.(pane.id).catch(() => null);
        if (state) setEntries((list) => withCurationNotes(list, state.snapshot.curations ?? []));
        shownSendErrors.current.add(error);
        throw error;
      } finally {
        liveText.clear();
        setDrafts({});
        setWorking({});
        to.forEach(id => turnQueue.idle(id));
      }
    } else if (kind === "turn") await backend.roomTurn(pane.id, to, hops ?? null);
    else if (oneOff) {
      const named = namedIn(parts?.typed ?? message, participants);
      const posted = pickLead(to.filter(id => !named.includes(id)), participants) + message;
      await backend.roomPostTo(pane.id, posted, to, undefined, undefined, true, hostHoldsEnabled && to.length > 1, skills, reopenAfter);
    } else await backend.roomPostTo(pane.id, message, to, undefined, undefined, undefined, hostHoldsEnabled && to.length > 1, skills, reopenAfter);
  };
  // The queue lives as long as the pane; a thread moved before it started runs somewhere else, so it asks the current backend.
  const current = useRef(backend);
  current.current = backend;
  // The thread only hears a tag once its message is posted, so an untagged message behind a queued tag goes where that tag goes.
  const routing = useRef({ people: [] as ParticipantConfig[], policy: options.policy });
  routing.current = { people: participants, policy: options.policy };
  const stickyFor = (message: string, items: readonly ParticipantMessage[]) => queuedSticky(message, routing.current.people, routing.current.policy, items);
  const voiceBridges = useRef(new Map<string, ReturnType<typeof createThreadVoiceBridge>>());
  const [turnQueue] = useState(() => new ParticipantQueues(
    async (message): Promise<string[]> => stickyFor(message, turnQueue.items) ?? current.current.roomTargets(pane.id, message),
    async (message, to, kind, hops, voice, oneOff, parts, skills, reopenAfter) => {
      if (!voice) return dispatch.current(message, to, kind, hops, oneOff, parts, skills, reopenAfter);
      try { await current.current.roomPostTo(pane.id, message, to, false, {client_turn_id:voice.requestId,max_bot_hops:0}, undefined, undefined, skills?.length ? skills : undefined); }
      catch(error) { voiceBridges.current.get(to[0])?.fail(voice.requestId,error); throw error; }
    },
    id => current.current.roomStop(pane.id, id),
    // A one-off turn has no text to show or edit, so the queue line leaves it out.
    items => { setQueued(items.filter(item => item.kind !== "turn")); setBusy(turnQueue.active); },
    error => { if (shownSendErrors.current.delete(error)) return; if (error instanceof Unsent) { notify(error.message, "error"); return; } notify(`Could not send: ${String(error)}. Affected queues are paused. Check whether it arrived before retrying.`, "error"); },
    () => !current.current.host || hostCanMutate(current.current.host.connection.get().status),
    true, // A failed send keeps its message here, so the thread shows it and can retry.
    // Asked again when a queued message is actually sent, so a rule changed while it waited still applies.
    (message) => current.current.roomTargets(pane.id, message),
    (to, item) => finalCheck.current(to, item),
    {
      enabled: () => canHold.current,
      post: (item, messageId) => {
        const people = routing.current.people;
        const typed = item.parts?.typed ?? item.text;
        const named = namedIn(typed, people);
        // A picked agent whose new copy the text asks for ("@thadious-2 …") isn't tagged too: the copy answers.
        const lead = item.oneOff ? pickLead(item.to.filter(id => !named.includes(id) && !asksOnlyNewCopyOf(typed, people, id)), people) : "";
        item.hostWireText ??= lead + item.text;
        return current.current.roomHoldPost!(pane.id, item.to[0], messageId, item.hostWireText, item.hostOptions?.interactiveAnswers, item.oneOff || item.hostOptions?.keepDefault, item.skills ?? item.hostOptions?.skills);
      },
      newCopyOnly: item => asksOnlyNewCopyOf(item.parts?.typed ?? item.text, routing.current.people, item.to[0]),
    },
  ));
  turnQueue.job = () => jobReopenAfter;
  turnQueue.attempts = () => jobAttempt ?? 0;
  turnQueue.interrupt = () => current.current.roomStop(pane.id, undefined, jobAttempt ?? 0);
  useEffect(() => () => turnQueue.close(), [turnQueue]);
  useEffect(() => {
    const store = backend.host?.connection;
    if (!store) return;
    const changed = () => turnQueue.availabilityChanged();
    changed(); return store.subscribe(changed);
  }, [backend, turnQueue]);
  // Coming back to a thread, and every so often while it is on screen, reads the plan again.
  // The host shares reads, so several panes asking cost one; a finished turn it reads by itself.
  useEffect(() => {
    if (!watching) return;
    const refresh = () => void backend.roomRefreshPlans(pane.id).catch(() => {});
    refresh();
    const timer = setInterval(refresh, planRefreshEvery(busy));
    return () => clearInterval(timer);
  }, [watching, busy, backend, pane.id]);
  const voiceHost=backend.host?.id??'local';
  const voiceConfig=readVoiceSettings(voiceSettings);
  const voiceCandidates=profileMode || talkOnly?[]:participants.filter(p=>!p.media).map(p=>({hostId:voiceHost,roomId:pane.id,participantId:p.id,profileId:p.id,name:p.display_name,agentVoice:p.voice,roomTitle:pane.title,aliases:preferenceFor(voiceConfig,voiceHost,p.id,pane.id,p.id).aliases}));
  const voiceWho:VoiceWho=id=>{const p=participants.find(x=>x.id===id),look=appearance(id);return {...look,kind:p?.backend.kind==='agent'?AGENT_LABEL[p.backend.tool]:undefined};};
  const voiceHint=useVoiceHint({candidates:voiceCandidates,settings:voiceConfig});
  const voiceSlot=useVoiceSlot({candidates:voiceCandidates,settings:voiceConfig});
  const roundButton=composerButton({hasContent:!!text.trim()||sendable.length>0,canCall:!!window.apexDeck?.voice&&voiceCandidates.length>0,live:voiceSlot.live,look:voiceSlot.look});
  const voiceLive=useRef({ready,participants,voiceCandidates,voiceConfig,onVoiceSettings,onVoiceFocus});
  voiceLive.current={ready,participants,voiceCandidates,voiceConfig,onVoiceSettings,onVoiceFocus};
  useEffect(()=>{
    const key=scopeKey({hostId:voiceHost,roomId:pane.id});
    return ()=>{unregisterVoiceThread(key);for(const bridge of voiceBridges.current.values())bridge.dispose();voiceBridges.current.clear();};
  },[backend,pane.id,voiceHost]);
  useEffect(()=>{
    if(profileMode || talkOnly)return;
    // Ordinary thread bridges handle chat turns only; do NOT register them as
    // GPT-Live-1.2 delegation verifiers. Desktop delegation stays refused
    // unless an explicit ApexDriver Host verifier (`onDelegation`) is attached.
    registerVoiceThread(scopeKey({hostId:voiceHost,roomId:pane.id}),{
      candidates:voiceCandidates,settings:voiceConfig,save:s=>voiceLive.current.onVoiceSettings?.(s),focus:()=>voiceLive.current.onVoiceFocus?.(pane.id),
      realtimeSession: (args) => backend.call<{ client_secret: string; expires_at?: number; model: string; voice: string }>("voice_realtime_session", args),
      metaSession: (args) => backend.call<{ token: string; model: string }>("voice_meta_session", args),
      liveSession: (args) => backend.call<{ sdp: string; model: string; voice: string; session_id?: string | null; delegation: { type: "client" | string } }>("voice_live_session", args),
      bridge:id=>{
        let bridge=voiceBridges.current.get(id);if(bridge)return bridge;
        bridge=createThreadVoiceBridge({backend,scope:{hostId:voiceHost,roomId:pane.id,participantId:id},
          enqueue:async (turn:VoiceTurn,isCanceled:()=>boolean)=>{
            if(!voiceLive.current.ready||!voiceLive.current.participants.some(p=>p.id===id))throw Error('Agent thread is unavailable');
            // Same mod validation as typed sends, without command parsing or draft mutation.
            const hooked=await modHost.promptSubmit(pane.id,turn.text);
            if(hooked.deny)throw Error(hooked.deny);
            if(!hooked.text?.trim())throw Error('Voice transcript was empty after prompt processing');
            const invalid=resolveServerRequests(parseServerRequests(hooked.text).map(s=>s.name),serverLists[id]??[]).unknown;
            if(invalid.length)throw Error(`No tool server called ${invalid[0]} for this agent`);
            if(isCanceled())throw Error("Voice turn canceled");
            return turnQueue.sendTo(hooked.text,[id],{requestId:turn.requestId,canceled:isCanceled});
          },remove:requestId=>{const item=turnQueue.items.find(i=>i.voice?.requestId===requestId);if(!item)return false;turnQueue.remove(item.id);return true;}});
        voiceBridges.current.set(id,bridge);return bridge;
      },
    });
  });
  /** This thread's own steer choice, over Settings. */
  const [steerChoice, setSteerChoice] = useState<ThreadSteer>(() => threadSteer(pane.id));
  const chooseSteer = (choice: ThreadSteer) => { setSteerChoice(choice); saveThreadSteer(pane.id, choice); };
  /** The queued message whose Steer is asking first. */
  const [steerAsking, setSteerAsking] = useState<number | null>(null);
  /** Steer a queued message: stop its bots mid-turn and give it to them now. */
  const steerQueued = (item: ParticipantMessage) => void turnQueue.steerQueued(item.id);
  /** Steer, asking first unless this thread or Settings says not to. */
  const askToSteer = (item: ParticipantMessage) => {
    if (!turnQueue.canSteerQueued(item)) return;
    if (steerAsks(confirmSteer, steerChoice)) setSteerAsking(item.id);
    else steerQueued(item);
  };
  const answerSteer = (item: ParticipantMessage, answer: SteerAnswer) => {
    setSteerAsking(null);
    if (!turnQueue.canSteerQueued(item)) return;
    const result = steerAnswer(answer);
    if (result.thread) chooseSteer(result.thread);
    if (result.confirmSteer !== undefined) onConfirmSteer?.(result.confirmSteer);
    if (result.steer) steerQueued(item);
  };
  useEffect(() => {
    if (steerAsking !== null && !queued.some(item => item.id === steerAsking && turnQueue.canSteerQueued(item))) {
      setSteerAsking(null);
    }
  }, [queued, steerAsking, turnQueue]);
  /** The queued message being edited in the transcript. */
  const [editingQueued, setEditingQueued] = useState<number | null>(null);
  /** When the round button last flipped between Send and Stop; clicks right after are ignored. */
  const flippedAt = useRef(0);
  useEffect(() => { flippedAt.current = Date.now(); }, [busy]);
  /** Notices whose button you pressed; each works once. */
  const usedActions = useRef(new Set<number>());
  const [usedKeys, setUsedKeys] = useState<ReadonlySet<number>>(() => new Set());
  const liveKeys = liveActions(entries.map((entry) => ({
    key: entry.kind === "notice" && entry.notice.action ? entry.notice.key : null,
    human: entry.kind === "message" && entry.message.speaker.kind === "human",
  })), usedKeys);
  /** Try again or Let them answer: run those bots once on the transcript as it is. */
  const noticeButton = (key: number, action: NoticeAction) => {
    if (action.kind === "rejoin") {
      if (!liveKeys.has(key) || originalAgent(pane, action.config.id) || participants.some((p) => p.id === action.config.id)) return null;
      return <button type="button" className="ghost small" onClick={() => {
        if (usedActions.current.has(key)) return;
        usedActions.current.add(key);
        setUsedKeys(new Set(usedActions.current));
        dismissInlineNotice(key);
        backend.roomAddParticipant(pane.id, action.config)
          .then(() => setParticipants((list) => list.some((p) => p.id === action.config.id) ? list : [...list, action.config]))
          .catch((error) => notify(`Could not bring ${action.config.display_name} back: ${String(error)}`, "error"));
      }}>Undo</button>;
    }
    const ids = stillHere(action, participants.map((p) => p.id));
    if (ids.length === 0 || !liveKeys.has(key)) return null;
    const label = action.kind === "retry" ? "Try again" : letLabel(ids.map((id) => agentName(id)));
    return <button type="button" className="ghost small" disabled={ids.some((id) => working[id])} onClick={() => {
      if (usedActions.current.has(key)) return;
      usedActions.current.add(key);
      setUsedKeys(new Set(usedActions.current));
      dismissInlineNotice(key);
      // Let them answer buys exactly one reply each; Try again keeps the room's round limit.
      turnQueue.turn(ids, action.kind === "let" ? 0 : null);
    }}>{label}</button>;
  };
  const forkAt = (title: string, upto: number | null) => {
    if (!onFork) return notify("Forking is available in workspace threads.", "error");
    return flushAnswerStores(backend, pane.id).then(() => onFork(title, upto, upto ?? messagesOf(entries).length))
      .then((name) => notify(talkOnly ? `Copied into the new chat “${name}”.` : `Forked into “${name}”. Both threads work in the same folder, so file edits in one show up in the other.`))
      .catch((error) => notify(`Could not fork: ${String(error)}`, "error"));
  };
  const forkIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M5 2v5a3 3 0 0 0 3 3 3 3 0 0 1 3 3v1M11 2v4" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round"/><circle cx="5" cy="2.5" r="1.2" fill="currentColor"/><circle cx="11" cy="2.5" r="1.2" fill="currentColor"/></svg>;
  /** The message whose Copy reads "Copied" for a moment, by seq. */
  const [copied, setCopied] = useState<number | null>(null);
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(copiedTimer.current), []);
  /** Put a message on the clipboard as it reads on screen. */
  const copyMessage = async (message: Message) => {
    if (!await copyText(plainCopy(message.speaker.kind === "bot" ? visibleReply(message.text) : message.text))) return notify("Could not copy. Select the text and copy it by hand.", "error");
    setCopied(message.seq);
    clearTimeout(copiedTimer.current);
    copiedTimer.current = setTimeout(() => setCopied(null), COPIED_MS);
  };
  /** The message whose action controls are expanded, by seq. */
  const [messageMenu, setMessageMenu] = useState<number | null>(null);
  useEffect(() => {
    if (messageMenu === null) return;
    const away = (event: MouseEvent) => { if (!(event.target as Element).closest?.(".message-actions")) setMessageMenu(null); };
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      scroller.current?.querySelector<HTMLButtonElement>(`[data-message-more="${messageMenu}"]`)?.focus();
      setMessageMenu(null);
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("mousedown", away); window.removeEventListener("keydown", key, true); };
  }, [messageMenu]);
  /** Text picked inside one message, with where to float Add to chat / More details. */
  const [picked, setPicked] = useState<{ message: Message; text: string; x: number; y: number } | null>(null);
  const pickSelection = () => {
    const selection = window.getSelection();
    const text = selection?.toString().trim() ?? "";
    if (!selection || !text || selection.rangeCount === 0) return setPicked(null);
    const range = selection.getRangeAt(0);
    const start = (range.startContainer as Element).parentElement?.closest?.("[data-seq]") ?? (range.startContainer as Element).closest?.("[data-seq]");
    const end = (range.endContainer as Element).parentElement?.closest?.("[data-seq]") ?? (range.endContainer as Element).closest?.("[data-seq]");
    if (!start || start !== end) return setPicked(null);
    const message = messagesOf(entries).find((m) => m.seq === Number(start.getAttribute("data-seq")));
    if (!message) return setPicked(null);
    const box = range.getBoundingClientRect();
    setPicked({ message, text, x: box.left + box.width / 2, y: box.top });
  };
  const pickedQuote = (p: NonNullable<typeof picked>): ReplyQuote => partQuote(p.message, p.text, (id) => agentName(id));
  const addPicked = () => {
    if (!picked || !showComposer()) return;
    const next = pickedQuote(picked);
    setReplies((list) => list.some((q) => q.id === next.id && q.name === next.name && q.text === next.text) ? list : [...list, next]);
    setPicked(null);
    window.getSelection()?.removeAllRanges();
    input.current?.focus();
  };
  const explainPicked = () => {
    if (!picked || !ready || participants.length === 0) return;
    const message = moreDetailsText(pickedQuote(picked), participants);
    setPicked(null);
    window.getSelection()?.removeAllRanges();
    pinToBottom();
    if (talkOnly && onChatSend) {
      try { onChatSend(message); } catch (error) { notify(String(error), 'error'); }
    } else void turnQueue.send(message).catch((error) => notify(String(error), "error"));
  };
  /** One sub-thread request at a time, so a second click can't start a second sub-thread. */
  const subThreadInFlight = useRef(false);
  const askSubThread = async (request: SubThreadRequest) => {
    if (!onSubThread || subThreadInFlight.current) return;
    subThreadInFlight.current = true;
    try {
      await onSubThread(request);
    } catch (error) {
      notify(error instanceof Error ? error.message : String(error), "error");
    } finally {
      subThreadInFlight.current = false;
    }
  };
  /** Highlighted text waiting for you to choose which sub-thread it goes to. */
  const [subThreadPick, setSubThreadPick] = useState<{ x: number; y: number; quote: ReplyQuote; anchor: SubThreadRequest["anchor"] } | null>(null);
  useEffect(() => { setSubThreadPick(null); }, [pane.id, backend, visible]);
  const subThreadPicked = () => {
    if (!picked) return;
    const quote = pickedQuote(picked);
    const anchor = subThreadAnchors ? subThreadAnchor(picked.message) : undefined;
    setPicked(null);
    window.getSelection()?.removeAllRanges();
    if (!subThreads?.length) void askSubThread({ anchor, quote });
    else setSubThreadPick({ x: picked.x, y: picked.y, quote, anchor });
  };
  const retryIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v2.5h-2.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>;
  const revertIcon = <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true"><path d="M3 4v3.5h3.5M3.4 7.3A5 5 0 1 1 4.5 11.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/></svg>;
  /** The Retry or Revert waiting on its confirmation. */
  const [goingBack, setGoingBack] = useState<{ kind: GoBack; message: Message; plan: RevertPlan; scope: RevertScope; ticked: string[]; place: { backend: Backend; cwd: string } } | null>(null);
  useEffect(() => { setGoingBack(null); }, [backend, cwd]);
  /** Invalidates generated approval when Retry or Revert starts, before history or files can change. */
  const [goneBack, setGoneBack] = useState(0);
  /** Retry on a bot's reply, Revert on your message: delete from there, put this thread's files back. */
  const goBack = (message: Message) => {
    if (!ready || chatReadOnly) return;
    if (busy) return notify("Stop the agents first.", "error");
    const kind: GoBack = message.speaker.kind === "bot" ? "retry" : "revert";
    const bot = retryBot(message);
    if (kind === "retry" && !participants.some((p) => p.id === bot)) return notify(`${bot ? agentName(bot) : "That agent"} isn't in this thread any more, so it can't answer again.`, "error");
    const origin = currentPlace.current;
    void planHistoryChange(backend, pane.id, message).then((plan) => {
      if (currentPlace.current !== origin) return;
      const { ask, scope, ticked } = historyConfirmation(kind, plan);
      if (ask) setGoingBack({ kind, message, plan, scope, ticked, place: origin });
      else runGoBack(kind, message, plan, scope, ticked);
    }).catch((error) => notify(`Could not ${kind}: ${String(error)}`, "error"));
  };
  const runGoBack = (kind: GoBack, message: Message, plan: RevertPlan, scope: RevertScope, ticked: string[]) => {
    if (!ready || currentPlace.current.backend !== backend || currentPlace.current.cwd !== cwd) return;
    setGoingBack(null);
    setGoneBack((n) => n + 1);
    const origin = currentPlace.current;
    void applyHistoryChange(backend, pane.id, message, kind, scope, plan, ticked).then(({ failed, request, bot }) => {
      if (currentPlace.current !== origin) return;
      if (request.chat) discardAnswerSettingsAfter(answerCurrent.current, message.seq);
      if (request.chat) messageNumbers.truncate(message.seq);
      if (request.chat) {
        setStepsIndex((index) => dropStepsFrom(index, loadedSteps.current, message.seq));
        loadedSteps.current = new Map(loadedSteps.current);
        setTurnProgress({});
        refreshSteps.current();
      }
      if (request.chat) setPins(list => pinsBefore(list, message.seq));
      if (request.chat) setEntries((list) => {
        const first = list.findIndex((e) => e.kind === "message" && e.message.seq >= message.seq);
        return first < 0 ? list : list.slice(0, first);
      });
      const problem = failedLine(failed);
      if (problem) notify(problem, "error");
      else if (request.files.length) notify(`Put back ${request.files.length === 1 ? request.files[0] : `${request.files.length} files`}.`, "info");
      if (kind === "revert" && request.chat && showComposer()) { setText(message.text); input.current?.focus(); }
      if (kind === "retry" && bot) { pinToBottom(); turnQueue.turn([bot], null); }
    }).catch((error) => notify(`Could not ${kind}: ${String(error)}`, "error"));
  };
  const answerGoBack = (always: boolean) => {
    if (!goingBack) return;
    if (goingBack.place !== currentPlace.current) { setGoingBack(null); return; }
    if (always) saveGoBackAlways(goingBack.kind, true);
    runGoBack(goingBack.kind, goingBack.message, goingBack.plan, goingBack.scope, goingBack.ticked);
  };
  /** The Retry/Revert confirmation under a message's actions. */
  const goBackPop = (message: Message) => {
    if (!goingBack || goingBack.message.seq !== message.seq) return null;
    const { kind, plan, scope, ticked } = goingBack;
    const who = message.speaker.kind === "bot" ? agentName(message.speaker.id) : "the agent";
    const showFiles = plan.available && plan.files.length > 0 && !(kind === "revert" && scope === "chat");
    const toggle = (path: string) => setGoingBack((g) => g && { ...g, ticked: g.ticked.includes(path) ? g.ticked.filter((p) => p !== path) : [...g.ticked, path] });
    return <div className="steer-pop goback-pop" role="dialog" aria-label={kind === "retry" ? "Retry?" : "Revert?"}
      onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); setGoingBack(null); } }}>
      <strong>{goBackTitle(kind, plan, who)}</strong>
      {plan.note && <p>{plan.note}</p>}
      {kind === "revert" && plan.available && plan.files.length > 0 && <div className="goback-scope" role="radiogroup" aria-label="What goes back">
        {([["both", "Files and chat"], ["chat", "Chat only"], ["files", "Files only"]] as const).map(([value, label]) =>
          <label key={value}><input type="radio" name={`goback-${pane.id}`} checked={scope === value} onChange={() => setGoingBack((g) => g && { ...g, scope: value })} />{label}</label>)}
      </div>}
      {showFiles && <ul className="goback-files">
        {plan.files.map((file) => <li key={file.path}>
          <label title={file.conflict ? "Also changed outside this thread's turns. Untick to keep it as it is now." : undefined}>
            <input type="checkbox" checked={ticked.includes(file.path)} onChange={() => toggle(file.path)} />
            <code>{file.path}</code>
            {file.delete && <em>deleted</em>}
            {file.conflict && <em className="warn">also changed elsewhere</em>}
          </label>
        </li>)}
      </ul>}
      {showFiles && plan.skipped.length > 0 && <p>Not saved then, so left as they are: {plan.skipped.join(", ")}</p>}
      {plan.effects.length > 0 && <p className="goback-effects">Can't be undone: {plan.effects.map((effect, i) => <span key={i}><code>{effect.command}</code> ({agentName(effect.by)}){i < plan.effects.length - 1 ? ", " : ""}</span>)}</p>}
      {kind === "revert" && scope !== "files" && <p>Your message goes back in the box, unsent.</p>}
      <div className="row">
        <button type="button" className="primary small" autoFocus onClick={() => answerGoBack(false)}>Allow once</button>
        <button type="button" className="ghost small" onClick={() => answerGoBack(true)}>Allow always</button>
        <button type="button" className="link" onClick={() => setGoingBack(null)}>Cancel</button>
      </div>
    </div>;
  };
  /** Directional disclosure for message actions; the row wraps in a narrow pane. */
  const today = new Date().setHours(0, 0, 0, 0);
  const messageActions = (message: Message) => {
    const quote = () => { if (!showComposer()) return; const next = quoteFor(message, (id) => agentName(id)); setReplies((list) => list.some((q) => q.id === next.id && q.name === next.name && q.text === next.text) ? list : [...list, next]); input.current?.focus(); };
    const copy = () => void copyMessage(message);
    const fork = () => forkAt(`${pane.title} (fork)`, message.seq + 1);
    const goBackKind: GoBack | null = message.speaker.kind === "bot" ? "retry" : message.speaker.kind === "human" ? "revert" : null;
    const goBackLabel = goBackKind === "retry" ? "Retry" : "Revert to here";
    const goBackHint = busy ? "Stop the agents first" : goBackKind === "retry" ? "Retry: delete this reply and after, put files back, ask again" : "Revert: delete everything after, put files back, your text returns to the box";
    const copiedHere = copied === message.seq;
    const pinChange = messagePinChange(pins, message.seq, message.text);
    const pinned = pinChange.kind === "unpin";
    const canPin = message.speaker.kind === "bot" || message.speaker.kind === "human";
    const pinTarget = message.speaker.kind === "human" ? "your message" : "response";
    const pinLabel = `${pinned ? "Unpin" : "Pin"} ${pinTarget}`;
    const togglePin = () => changePin(pinChange);
    const expanded = messageMenu === message.seq;
    const disclosure = <button type="button" className="msg-action action-disclosure" data-message-more={message.seq}
      title={expanded ? "Hide message actions" : "Show message actions"}
      aria-label={expanded ? "Hide message actions" : "Show message actions"} aria-expanded={expanded}
      onClick={() => setMessageMenu(open => open === message.seq ? null : message.seq)}>
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d={actionChevron(message.speaker.kind, expanded) === "‹" ? "M15 6 9 12l6 6" : "m9 6 6 6-6 6"} />
      </svg>
    </button>;
    const stamp = message.at === undefined ? null
      : <MessageStamp at={message.at} today={today} />;
    const held = expanded || goingBack?.message.seq === message.seq;
    const primary = [
      <button key="quote" type="button" className="msg-action quote" title="Quote" onClick={quote}
        aria-label={message.speaker.kind === "bot" ? `Quote response from ${agentName(message.speaker.id)}` : "Quote your message"}>
        <DeckIcon name="reply" size={18} />
      </button>,
      <button key="copy" type="button" className="msg-action copy" title="Copy" aria-label={copiedHere ? "Copied" : "Copy message"} onClick={copy}>
        {copiedHere ? <span className="copied">Copied</span> : <DeckIcon name="copy" size={16} />}
      </button>,
      message.speaker.kind === "bot" && <ReadAloudAction key="read-aloud" text={message.text} />,
      canPin && <button key="pin" type="button" className="msg-action pin-action" title={pinLabel} aria-label={pinLabel} aria-pressed={pinned} disabled={unpinning || chatReadOnly} onClick={togglePin}>
        <svg width="16" height="16" viewBox="0 0 24 24" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M8 3h8l-1 7 4 4v2H5v-2l4-4Z" fill={pinned ? "currentColor" : "none"}/><path d="M12 16v6" /></svg>
      </button>,
    ];
    const extra = [
      goBackKind && <button key="goback" type="button" className={`msg-action ${goBackKind}`} disabled={busy || chatReadOnly} aria-label={goBackLabel} title={goBackHint} onClick={() => goBack(message)}>{goBackKind === "retry" ? retryIcon : revertIcon}</button>,
      onFork && <button key="fork" type="button" className="msg-action fork" aria-label={talkOnly ? "Copy into a new chat" : "Fork from here"} title={talkOnly ? "Copy into a new chat" : "Fork from here"} onClick={fork}>{forkIcon}</button>,
      onSubThread && subThreadAnchors && message.speaker.kind === "bot" && <button key="sub-thread" type="button" className="msg-action sub-thread" disabled={Boolean(subThreadBlocked) || chatReadOnly}
        aria-label={subThreadBlocked ? `${SUB_THREAD_FROM_REPLY} (${subThreadBlocked})` : SUB_THREAD_FROM_REPLY} title={subThreadBlocked || SUB_THREAD_FROM_REPLY}
        onClick={() => void askSubThread({ anchor: subThreadAnchor(message) })}><DeckIcon name="sub-thread" size={16} /></button>,
    ];
    // Your messages mirror a model's row: time, chevron, fork, revert, pin, copy, reply.
    const mine = message.speaker.kind === "human";
    const ordered = <T,>(items: T[]) => mine ? [...items].reverse() : items;
    return <span className={`message-actions collapsed-actions${held ? " held" : ""}`}>
      {mine && stamp}
      {mine && disclosure}
      {mine && expanded && <span className="message-action-items">{ordered(extra)}</span>}
      <span className="message-primary-actions">{ordered(primary)}</span>
      {!mine && expanded && <span className="message-action-items">{extra}</span>}
      {!mine && disclosure}
      {!mine && stamp}
      {goBackPop(message)}
    </span>;
  };
  const threadExport = async (): Promise<ThreadExport> => {
    await answersReady.current;
    return { title: pane.title, participants, formerParticipants, transcript: messagesOf(entries), pins, compaction: compactionOf(entries), answers: answerCurrent.current?.entries() };
  };
  /** Save the thread. Resolves with the path, "" when the browser started a download, or null if nothing was saved. */
  const saveExport = async (format: "markdown" | "json"): Promise<string | null> => {
    const at = new Date();
    const thread = await threadExport();
    const contents = format === "json" ? exportJson(thread, at) : exportMarkdown(thread, at);
    const path = await backend.exportThread(exportFileName(pane.title, format, at), contents);
    if (path) return path;
    return backend.demo ? "" : null;
  };
  /** Save the thread to Downloads as Markdown or JSON, then show the file. */
  const exportAs = (format: "markdown" | "json") => {
    saveExport(format)
      .then((path) => { if (path) { notify(`Exported to ${path}`); void backend.openTarget(path, null, true).catch(error => notify(String(error), "error")); } })
      .catch((error) => notify(`Could not export: ${String(error)}`, "error"));
  };
  const sharePdf = async () => {
    const at = new Date();
    try {
      const thread = await threadExport();
      const path = await backend.exportPdf(exportFileName(pane.title, "pdf", at), exportHtml(thread, at));
      if (path) {
        notify(`Saved PDF to ${path}`);
        await backend.openTarget(path, null, true);
        return;
      }
      notify("The PDF was not saved.", "error");
    } catch (error) {
      let markdown: string | null = null;
      try {
        markdown = await saveExport("markdown");
      } catch (fallback) {
        notify(`Could not save a PDF or a Markdown file: ${String(fallback)}`, "error");
        return;
      }
      if (markdown) notify(`Couldn't make a PDF, saved Markdown instead: ${String(error)} (${markdown})`, "error");
      else if (markdown === "") notify(`Couldn't make a PDF, saved Markdown instead: ${String(error)}`, "error");
      else notify(`Could not save a PDF or a Markdown file: ${String(error)}`, "error");
    }
  };
  /** Commands run locally and never reach the models. */
  const runCommand = (command: Command) => {
    const refused = commandRefusal(command, { talkOnly, readOnly: chatReadOnly });
    if (refused) { if (refused.reason === "talk_only") notify(refused.text, 'info'); return; }

    switch (command.name) {
      case "goal":
      case "loop": {
        void (async()=>{
          try {
            const workers=stickyFor(text,turnQueue.items)??await backend.roomTargets(pane.id,command.arg);
            const result=await runnerCommand(backend,pane.id,command.name,command.arg,workers,defaultLimitsForKind(command.name),runnerConfig);
            setRunner(result.snapshot??null);
            if(result.confirmEnd&&result.snapshot){runnerClear.current=result.snapshot.id;onOpenRunnerControls?.(command.name);}
            if(result.show)onOpenRunnerControls?.(command.name);
            if(result.message)notify(result.message);
            if(result.started)onRunnerStarted?.(result.started);
            setText('');setRunnerMode(null);
          }catch(error){notify(String(error),'error');}
        })();return;
      }
      case "clear":
        if (busy || turnQueue.active) return notify(CLEAR_BUSY);
        return clearChat();
      case "compact":
        return compactChat();
      case "curate":
        return curateChat();
      case "curate_undo":
        return undoCuration();
      case "fork":
        setText(""); return void forkAt(command.title || `${pane.title} (fork)`, null);
      case "export":
        setText(""); return exportAs(command.format);

      case "diff":
        setText(""); if (latestGitSeq !== null) openGitCard(latestGitSeq, null); else { setTurnPaths(null); setFocusPath(null); details?.show("changes"); loadDiff(); } return;
      case "plan":
        setText(""); if(runnerMode){setRunnerMode(null);notify("Goal/Loop start mode cleared; Plan selected.");} void setPlan(!planOn); return;
      case "image": {
        // The picture is posted as your message, so every model can see it,
        // without asking anyone to reply.
        setText("");
        const label = imageLabel(command.provider);
        notify(`Making a picture with ${label}…`);
        return void backend.generateImage(pane.id, command.provider, command.prompt)
          .then((path) => backend.roomPostTo(pane.id, withAttachments(imageMessage(label, command.prompt), [path]), []))
          .catch((error) => notify(`Could not make the picture: ${String(error)}`, "error"));
      }
      case "unknown":
        return notify(unknownCommand(command.typed), "error");

    }
  };
  // Fork, Export or Share from a ⋯ menu. Wait until the transcript has loaded.
  // Tell App as soon as it is taken so closing and reopening cannot run it twice.
  const takenMenu = useRef("");
  useEffect(() => {
    if (!menuRequest || menuRequest.id === takenMenu.current) return;
    if (!ready) {
      if (!loadError) return;
      takenMenu.current = menuRequest.id;
      notify(`Couldn't open this chat, so nothing was saved: ${loadError}`, "error");
      onMenuDone?.(menuRequest.id);
      return;
    }
    takenMenu.current = menuRequest.id;
    const id = menuRequest.id;
    onMenuDone?.(id);
    if (menuRequest.action === "fork") void forkAt(`${pane.title} (fork)`, null);
    else if (menuRequest.action === "share_pdf") void sharePdf();
    else if (menuRequest.action === "copy_markdown") void threadExport().then(thread => onCopy?.(exportMarkdown(thread, new Date()), "markdown")).catch(error => notify(`Could not export: ${String(error)}`, "error"));
    else if (menuRequest.action === "copy_reply") onCopy?.(lastReply(messagesOf(entries)), "reply");
    else void saveExport("markdown").then((path) => { if (path) { notify(`Exported to ${path}`); void backend.openTarget(path, null, true).catch(error => notify(String(error), "error")); } }).catch((error) => notify(`Could not export: ${String(error)}`, "error"));
  }, [menuRequest, ready, loadError]); // eslint-disable-line react-hooks/exhaustive-deps

  // Artifacts: code from replies, opened on request, saved beside the thread.
  // A file that can't be read is never written over. See artifacts.ts.
  const [artifacts, setArtifacts] = useState<ArtifactFile>(EMPTY_ARTIFACTS);
  /** The newest confirmed file, ahead of the next render. */
  const latestArtifacts = useRef<ArtifactFile>(EMPTY_ARTIFACTS);
  const [artifactsLoaded, setArtifactsLoaded] = useState(false);
  const [artifactProblem, setArtifactProblem] = useState("");
  const [panel, setPanel] = useState<PanelView | null>(null);
  /** The side panel's Artifacts tab is showing this thread. */
  const dockedHere = Boolean(artifactsHost?.open && artifactsHost.target === pane.id);
  /** What the person sees: in the tab it's always this thread's artifacts, starting from the list's newest. */
  const liveView = artifactsHost ? (dockedHere ? panel ?? DEFAULT_VIEW : null) : panel;
  const mods = useMods();
  const modDock = mods.hostPane === pane.id ? mods.panes.filter((p) => !p.focus) : [];
  const artifactsReadable = useRef(false);
  const artifactSaves = useRef<Promise<void>>(Promise.resolve());
  const artifactScope = useRef(0);
  useEffect(() => {
    if (profileMode) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let previous = "";
    artifactsReadable.current = false;
    setArtifactsLoaded(false);
    if (hostConnection.revision === 0 && backend.host) return;
    const load = async () => {
      try {
        const next = readArtifacts(await backend.artifactsLoad(pane.id));
        if (!live) return;
        const encoded = JSON.stringify(next);
        if (encoded !== previous) {
          previous = encoded;
          latestArtifacts.current = next;
          setArtifacts(next);
        }
        artifactsReadable.current = !followArtifacts;
        setArtifactProblem("");
        setArtifactsLoaded(true);
        if (artifactsReadable.current) {
          const idleWriters = [...new Set([...written.current.values()].filter((bot) => !activeBots.current.has(bot)))];
          for (const bot of idleWriters) collectWritten.current(bot);
        }
      } catch {
        if (!live) return;
        setArtifactProblem("Artifacts couldn't be read, so changes here won't be saved.");
        setArtifactsLoaded(true);
      } finally {
        // Artifact saves have no service event. A standalone tab has one reader,
        // no overlapping requests, and never writes over Deck's authoritative file.
        if (live && followArtifacts) timer = setTimeout(load, 1000);
      }
    };
    void load();
    return () => { live = false; artifactScope.current++; clearTimeout(timer); };
  }, [backend, pane.id, profileMode, hostConnection.revision, followArtifacts]);

  // Settings people chose on the cards in this thread's replies. See src/interactiveAnswers.
  const [answers, setAnswers] = useState<AnswerStore | null>(null);
  const answerCurrent = useRef<AnswerStore | null>(null);
  const answersReady = useRef<Promise<void>>(Promise.resolve());
  useEffect(() => {
    setAnswers(null);
    answerCurrent.current = null;
    if (profileMode) return;
    let live = true;
    const store = createAnswerStore(backend, pane.id);
    const release = retainAnswerStore(store);
    // Keep unsaved values and their base revisions across host recovery.
    // Writes resume only once recovery has reached Connected.
    let online = false;
    let refresh = Promise.resolve();
    const connection = backend.host?.connection;
    const connected = () => {
      const next = !connection || connection.get().status.kind === "connected";
      if (next && !online) refresh = refresh.then(async () => {
        await store.load();
        if (live) { answerCurrent.current = store; setAnswers(store); }
        await store.flush();
      });
      answersReady.current = refresh;
      online = next;
    };
    const stop = connection?.subscribe(connected);
    connected();
    return () => { live = false; stop?.(); void store.flush().finally(release); };
  }, [backend, pane.id, profileMode]);
  const versions = useMemo(() => cardVersions(messagesOf(entries)), [entries]);
  const autoStartKey = useMemo(() => latestGeneratedCardKey(messagesOf(entries)), [entries]);
  /** "Discuss these settings": the snapshot goes in the message box, never straight to the bots. */
  const discussCard = (snapshot: string) => {
    if (!showComposer()) return;
    const next = discussDraft(apiState.current.text, snapshot);
    setText(next);
    setCaret(next.length);
    if (details?.overlay) details.close();
    wantedCaret.current = next.length;
  };
  const cardIn = (message: Message) => (code: { language: string; text: string }) =>
    code.language === CARD_LANGUAGE
      ? <ThreadCard source={code.text} seq={message.seq} author={message.speaker.kind === "bot" ? agentName(message.speaker.id) : "Human"} versions={versions} answers={answers} threadId={pane.id} hostId={backend.host?.id ?? "local"} executionEpoch={`${hostConnection.revision}:${goneBack}:${cwd}`} executionAllowed={!chatReadOnly && focused && ready && hostCanMutate(hostConnection.status)} autoStartKey={autoStartKey} readOnly={chatReadOnly || message.speaker.kind !== "bot"} onDiscuss={discussCard} onOpen={openTarget} />
      : undefined;

  const changeArtifacts = <T,>(edit: (file: ArtifactFile) => { file: ArtifactFile; value: T }, done?: (value: T) => void) => {
    if (talkOnly || followArtifacts || !artifactsReadable.current) return;
    const scope = artifactScope.current;
    artifactSaves.current = artifactSaves.current.then(async () => {
      if (scope !== artifactScope.current) return;
      const { file, value } = await updateArtifacts(backend, pane.id, edit);
      if (scope !== artifactScope.current) return;
      latestArtifacts.current = file;
      setArtifacts(file);
      setArtifactProblem("");
      done?.(value);
    }).catch((error) => {
      if (scope === artifactScope.current) setArtifactProblem(`Couldn't save artifacts: ${String(error)}`);
    });
  };

  // Files a bot wrote that the pane can show become artifacts when its turn
  // ends, or new versions of the ones already made from them. The pane opens
  // beside the chat to show them, without taking focus, unless that would get
  // in the way: the person closed it since their last message, is typing, the
  // window is too narrow to share, or auto-open is off. Then the Artifacts
  // button glows briefly and keeps a dot.
  const [unseenArtifacts, setUnseenArtifacts] = useState(0);
  const [artifactGlow, setArtifactGlow] = useState(0);
  useEffect(() => { if (liveView) setUnseenArtifacts(0); }, [liveView]);
  const panelWasOpen = useRef(false);
  const panelDismissed = useRef(false);
  useEffect(() => {
    // Moving the tab to another thread isn't closing it.
    if (panelWasOpen.current && !liveView && (!artifactsHost || artifactsHost.target === pane.id)) panelDismissed.current = true;
    panelWasOpen.current = liveView !== null;
  }, [liveView]);
  const lastComposerKey = useRef(0);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (composer.current?.contains(event.target as Node)) lastComposerKey.current = Date.now(); };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, []);
  useEffect(() => {
    if (!artifactGlow) return;
    const timer = window.setTimeout(() => setArtifactGlow(0), 2200);
    return () => window.clearTimeout(timer);
  }, [artifactGlow]);
  const openTurnDesign = onOpenDesign && ((path: string, seq?: number | null) =>
    onOpenDesign(path, seq == null ? cwd : changeFolder(mountHistory, seq, cwd)));
  const announceArtifact = (artifactId: string, n: number) => {
    // A design is not a document to read: it opens in the Design tab. Same
    // checks either way — writing one is not consent to take the screen.
    const artifact = latestArtifacts.current.artifacts.find((item) => item.id === artifactId);
    const designPath = artifact?.kind === "design" ? artifact.path : null;
    const open = () => { if (designPath && openTurnDesign) openTurnDesign(designPath, artifact?.versions.find(version => version.n === n)?.seq); else showVersion(artifactId, n); };
    const typing = Date.now() - lastComposerKey.current < 2000;
    // In the side panel, only open it where it hides nothing and covers nothing.
    const roomy = artifactsHost ? artifactsHost.free && !artifactsHost.overlay && artifactsHost.target === pane.id : !narrow;
    if (opensItself({ wasOpen: panelWasOpen.current, autoOpen: artifactAutoOpen(), dismissed: panelDismissed.current, typing, roomy })) { open(); return; }
    setUnseenArtifacts((count) => count + 1);
    setArtifactGlow(Date.now());
  };
  const announceArtifactLatest = useRef(announceArtifact);
  announceArtifactLatest.current = announceArtifact;
  collectWritten.current = (bot: string) => {
    if (talkOnly || followArtifacts || !artifactsReadable.current) return;
    const paths = [...written.current].filter(([path, by]) => by === bot && kindForPath(path)).map(([path]) => path);
    if (paths.length === 0) return;
    for (const path of paths) written.current.delete(path);
    for (const path of paths) {
      backend.workspaceRead(path, cwd || null).then((source) => {
        if (source === null) return;
        const version = { source, by: bot, seq: null, at: Date.now() };
        const id = `art-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
        changeArtifacts((file) => {
          const out = upsertFromFile(file, path, version, id);
          return { file: out.file, value: out.added ? out.artifact : null };
        }, (artifact) => {
          if (artifact) announceArtifactLatest.current(artifact.id, artifact.versions.length);
        });
      }, () => {});
    }
  };

  // A design folded while this pane was closed, away, or reloading still sits in
  // `changes` even if it missed live collection. Backfill it silently into the
  // thread's Artifacts list so it can always be opened in the Design tab.
  const backfillGen = useRef(0);
  useEffect(() => {
    backfillGen.current += 1;
    backfilledDesigns.current.clear();
    return () => { backfillGen.current += 1; };
  }, [pane.id, cwd]);
  useEffect(() => {
    if (!artifactsLoaded || !artifactsReadable.current || talkOnly || followArtifacts || !cwd) return;
    const missing = new Map<string, string>();
    for (const record of changes) {
      const path = record.change.path;
      if (kindForPath(path) !== "design") continue;
      if (backfilledDesigns.current.has(path)) continue;
      if (latestArtifacts.current.artifacts.some((a) => a.path === path)) {
        backfilledDesigns.current.add(path);
        continue;
      }
      missing.set(path, record.by);
    }
    if (missing.size === 0) return;
    const gen = backfillGen.current;
    for (const [path, by] of missing) {
      backfilledDesigns.current.add(path);
      backend.workspaceRead(path, cwd).then((source) => {
        if (gen !== backfillGen.current || source === null) return;
        const version = { source, by, seq: null, at: Date.now() };
        const id = `art-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
        changeArtifacts((file) => ({
          file: file.artifacts.some((artifact) => artifact.path === path) ? file : upsertFromFile(file, path, version, id).file,
          value: undefined,
        }));
      }, () => {});
    }
  }, [artifactsLoaded, backend, changes, cwd, followArtifacts, talkOnly]);

  // HTML or SVG fenced in a live reply opens the same way. Replies loaded
  // with the thread don't: those were seen already.
  collectReply.current = (message) => {
    if (talkOnly || followArtifacts) return;
    if (!artifactsReadable.current || message.speaker.kind !== "bot") return;
    const code = parseBlocks(message.text).flatMap((block) => (block.kind === "code" ? [{ language: block.language, text: block.text }] : []));
    if (code.length === 0) return;
    const version = { source: "", by: message.speaker.id, seq: message.seq, at: Date.now() };
    const id = `art-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
    changeArtifacts((file) => {
      const out = fromReply(file, code, version, id);
      return { file: out.file, value: out.artifact };
    }, (artifact) => { if (artifact) announceArtifactLatest.current(artifact.id, 1); });
  };

  const showVersion = (artifactId: string, n: number) => {
    setPanel((view) => ({ ...(view ?? DEFAULT_VIEW), artifactId, n, list: false }));
    artifactsHost?.show();
  };
  // Pin on media in the transcript puts it in Artifacts (src/media/artifactPins.ts).
  const mediaPins = useArtifactPins({ enabled: !talkOnly && !followArtifacts, change: changeArtifacts, show: showVersion, readAttachment: backend.readAttachment, readReply: readReplyImage });
  const toggleArtifacts = () => {
    if (!artifactsHost) { setPanel((view) => (view ? null : DEFAULT_VIEW)); return; }
    artifactsHost.show();
  };

  /** A person chose what to do with a code block in a finished reply. */
  const openFromCode = (message: { seq: number; speaker: Speaker }, code: { language: string; text: string }, choice: CodeChoice) => {
    if (choice.kind === "show") {
      showVersion(choice.artifactId, choice.n);
      return;
    }
    const version = { source: code.text, by: message.speaker.kind === "bot" ? message.speaker.id : null, seq: message.seq, at: Date.now() };
    if (choice.kind === "version") {
      changeArtifacts((file) => {
        const added = addVersion(file, choice.artifactId, version);
        return { file: added.file, value: added.n };
      }, (n) => { if (n !== 0) showVersion(choice.artifactId, n); });
      return;
    }
    const kind = kindOf(code.language, code.text);
    if (!kind || code.text.length > MAX_SOURCE) return;
    const id = `art-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
    changeArtifacts((file) => ({ file: addArtifact(file, id, kind, version).file, value: id }),
      (artifactId) => showVersion(artifactId, 1));
  };

  const shownVersion = liveView && !liveView.list ? pickVersion(artifacts, liveView.artifactId, liveView.n) : null;
  /** The control for a code block in a finished bot reply, or nothing. */
  const artifactAction = (message: { seq: number; speaker: Speaker }, code: { language: string; text: string }) => {
    if (talkOnly) return null;
    if (!artifactsLoaded) return null;
    const choices = codeChoices(artifacts, message.seq, code.language, code.text);
    if (!choices) return null;
    const showing = Boolean(shownVersion && choices.opened && shownVersion.artifact.id === choices.opened.artifactId && shownVersion.version.n === choices.opened.n);
    return <ArtifactButton choices={choices} showing={showing} onChoose={(choice) => openFromCode(message, code, choice)} />;
  };

  // Running a shell block from a bot's reply. The click is the consent; the
  // browser preview has no shell, so it gets no button.
  const codeRuns = useCodeRuns(backend, pane.id);
  const runKey = (message: { seq: number }, code: CodeInfo) => `${message.seq}:${code.index}`;
  const runAction = (message: { seq: number }, code: CodeInfo) => {
    if (talkOnly || !codeRunButtons || backend.demo || !isRunnable(code.language, code.text)) return null;
    const command = commandFrom(code.language, code.text);
    if (!command.trim()) return null;
    const key = runKey(message, code);
    return <RunButton command={command} running={codeRuns.runs[key]?.state === "running"} onRun={() => codeRuns.run(key, command, cwd)} />;
  };
  const terminalOpenAction = (code: CodeInfo) => {
    if (talkOnly || !onOpenTerminal) return null;
    const text = code.text.trim();
    if (!text) return null;
    return (
      <button type="button" className="code-open-terminal" title="Open in right sidebar terminal" onClick={() => onOpenTerminal(text)}>
        Open in terminal
      </button>
    );
  };
  const runBelow = (message: { seq: number }, code: CodeInfo) => {
    const key = runKey(message, code);
    const run = codeRuns.runs[key];
    if (!run) return null;
    return (
      <CodeRunBox run={run} host={backend.host?.name ?? LOCAL_HOST_NAME}
        onStop={() => codeRuns.stop(key)} onDismiss={() => codeRuns.dismiss(key)}
        onOpenTerminal={onOpenTerminal && (() => onOpenTerminal(run.command))}
        onAddToMessage={() => {
    if (!showComposer()) return;
          const block = outputForMessage(run);
          setText((current) => current.trim() ? `${current.replace(/\s+$/, "")}\n\n${block}\n` : `${block}\n`);
          input.current?.focus();
        }} />
    );
  };

  // In a narrow thread the panel covers the conversation.
  const chatBody = useRef<HTMLDivElement>(null);
  const [narrow, setNarrow] = useState(false);
  useEffect(() => {
    const element = chatBody.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width < NARROW_PX));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // The bot chips refit when the row resizes or any chip's text changes.
  const chipRow = useRef<HTMLDivElement>(null);
  const chipText = useRef<string | null>(null);
  useLayoutEffect(() => {
    const row = chipRow.current;
    if (!row || `${chipParts.style}:${folded}:${row.textContent}` === chipText.current) return;
    chipText.current = `${chipParts.style}:${folded}:${row.textContent}`;
    fitChips(row);
  });
  useEffect(() => {
    const row = chipRow.current;
    if (!row) return;
    fitChips(row);
    let width = row.clientWidth;
    let frame = 0;
    const observer = new ResizeObserver(() => {
      if (row.clientWidth === width) return;
      width = row.clientWidth;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => fitChips(row));
    });
    observer.observe(row);
    return () => { observer.disconnect(); cancelAnimationFrame(frame); };
  }, [composerMounted, dock?.slot]);

  // The newest local server address a bot mentioned, for the chip in the pane
  // head. Only finished replies are messages; text still streaming is not, so
  // a half-written address never makes a chip.
  const newestServer = useMemo(() => {
    for (let i = entries.length - 1; i >= 0; i--) {
      const entry = entries[i];
      if (entry.kind !== "message" || entry.message.speaker.kind !== "bot") continue;
      const found = findServerUrls(entry.message.text);
      if (found.length > 0) return found[found.length - 1];
    }
    return "";
  }, [entries]);
  useEffect(() => {
    // "" when no reply mentions one, as after /clear: the chip goes.
    if (!profileMode) onServer?.(pane.id, newestServer);
  }, [newestServer, onServer, pane.id, profileMode]);

  /** Save each file as soon as it is attached, so sending never waits. */
  const track = (name: string, preview: string | undefined, save: () => Promise<string>, saved?: (path: string) => void) => {
    if (talkOnly) return;
    const id = `${Date.now()}-${Math.random()}`;
    setAttached((list) => [...list, { id, name, preview }]);
    save()
      .then((path) => {
        setAttached((list) => list.map((a) => (a.id === id ? { ...a, path } : a)));
        saved?.(path);
      })
      .catch((error) => {
        setAttached((list) => list.filter((a) => a.id !== id));
        if (preview) URL.revokeObjectURL(preview);
        notify(`Could not attach ${name}: ${String(error)}`, "error");
      });
  };
  const attachFiles = (files: Iterable<File>) => {
    if (!showComposer()) return;
    if (talkOnly) return;
    for (const file of files) {
      const name = attachmentName(file.name, file.type);
      const preview = file.type.startsWith("image/") ? URL.createObjectURL(file) : undefined;
      track(name, preview, async () => backend.saveAttachment(pane.id, name, new Uint8Array(await file.arrayBuffer())));
    }
    input.current?.focus();
  };
  /** Ask for review: attach the thread's change as a patch for `id` and fill
   *  the composer with the request. It never sends. */
  const askForReview = (id: string, split: boolean) => {
    if (!showComposer()) return;
    const files = diff?.files ?? [];
    const whole = reviewPatch(files);
    const parts = split ? reviewPatches(files) : whole ? [whole] : [];
    if (parts.length === 0) return;
    const taken = [...messagesOf(entries).filter((m) => m.speaker.kind === "human").map((m) => m.text), ...attached.map((a) => a.name)];
    const fileNames = reviewFileNames(nextReviewNumber(taken), parts.length);
    parts.forEach((text, i) => track(fileNames[i], undefined, () => backend.saveAttachment(pane.id, fileNames[i], new TextEncoder().encode(text))));
    const reviewer = participants.find((p) => p.id === id);
    if (reviewer) setText((draft) => reviewDraft(mentionFor(reviewer), draft));
    // In a narrow window the sidebar covers the composer; get it out of the way.
    if (details?.overlay) details.close();
    input.current?.focus();
  };
  const unattach = (id: string) => setAttached((list) => {
    const gone = list.find((a) => a.id === id);
    if (gone?.preview) URL.revokeObjectURL(gone.preview);
    return list.filter((a) => a.id !== id);
  });
  /** Attach a file or folder on this Mac by its path. A file that attached goes in Recent files,
   *  under its own path and the time it was picked. A folder's copy ends in a slash. */
  const trackLocal = (path: string) => {
    const at = Date.now();
    track(pathBase(path), undefined, () => backend.copyAttachment(pane.id, path), (copy) => {
      if (![path, copy].some((p) => /[\\/]$/.test(p))) recentFiles.remember(path, at);
    });
  };
  // The desktop window takes file drops itself and reports their paths.
  const attachDropped = useRef<(paths: string[], x: number, y: number) => void>(() => {});
  attachDropped.current = (paths, x, y) => {
    if (talkOnly || dock?.multi) return;
    const contains = (el: Element | null | undefined) => {
      const box = el?.getBoundingClientRect();
      return !!box && box.width > 0 && box.height > 0 && x >= box.left && x < box.right && y >= box.top && y < box.bottom;
    };
    const map = root.current?.closest('[data-pane-map-region]');
    const hit = map
      ? (contains(root.current) && contains(map)) || (!!dock?.target && contains(composer.current?.closest('.composer-dock')))
      : contains(composer.current?.parentElement);
    if (!hit || (dock && !dock.target && !showComposer())) return;
    for (const path of paths) trackLocal(path);
  };
  /** Attach a file on this Mac by its path: Files' list and Browse all. A server thread gets a copy. */
  const attachPath = (path: string) => {
    if (!showComposer()) return;
    trackLocal(path);
    input.current?.focus();
  };
  const recent = useSyncExternalStore(recentFiles.subscribe, recentFiles.get);
  /** The opening question's project name opens the picker too. */
  const [askPicker, setAskPicker] = useState(0);
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let live = true;
    backend.onFileDrop((paths, x, y) => attachDropped.current(paths, x, y)).then((stop) => (live ? (unlisten = stop) : stop()));
    return () => { live = false; unlisten?.(); };
  }, [backend]);

  // Artifacts and Changes sit on the pane's top line, in the slot App leaves for them.
  // A host that names its own slot (a pop-out's top bar) skips the lookup and the refit.
  const [ownSlot, setOwnSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (countsSlot !== undefined) return;
    setOwnSlot(root.current?.closest(".pane")?.querySelector<HTMLElement>(".pane-head .pane-counts") ?? null);
  }, [countsSlot]);
  const headSlot = countsSlot !== undefined ? countsSlot : ownSlot;
  // The top line refits when the pane resizes or anything on it changes: counts, status words, the server chip.
  useEffect(() => {
    if (countsSlot !== undefined) return;
    const head = headSlot?.closest<HTMLElement>(".pane-head");
    if (!head || head.hasAttribute("data-adaptive-head")) return;
    fitHead(head);
    const resized = new ResizeObserver(() => fitHead(head));
    resized.observe(head);
    // Only text and children: fitting sets an attribute, which must not trigger another fit.
    const changed = new MutationObserver(() => fitHead(head));
    changed.observe(head, { childList: true, characterData: true, subtree: true });
    return () => { resized.disconnect(); changed.disconnect(); };
  }, [headSlot, countsSlot]);

  const [serverLists, setServerLists] = useState<Record<string, ToolServer[]>>({});
  const [serverCheckedAt, setServerCheckedAt] = useState<Record<string, number | null>>({});
  const [serverSources, setServerSources] = useState<Record<string, ToolInventorySource>>({});
  const inventoryVersions = useRef(new Map<string, number>());
  const [serverRefreshing, setServerRefreshing] = useState(false);
  const [serverErrors, setServerErrors] = useState<Record<string, string>>({});
  const outgoing = replies.length ? replyText(text, replies, participants) : text;
  // An in-flight lookup for another room or roster is never evidence
  // about this one, even when its names and returned IDs happen to match.
  // A plain text change alone does not transfer ownership of the draft.
  const draftOwner = useMemo(() => ({ backend, room: pane.id }), [
    ready, backend, backend.host?.id, backend.host?.connection,
    hostConnection.hostId, hostConnection.revision, hostConnection.seenAt, hostConnection.status,
    pane.workspaceId, pane.id, pane.mount, cwd, queued, participants, optionsSaved, options.policy,
    lastMessage?.seq, replies, runnerMode,
  ]);
  const routeRequest = useMemo(() => ({ ...draftOwner, owner: draftOwner, outgoing, sticky: stickyFor(outgoing, queued) }),
    [draftOwner, outgoing, queued]);
  const [resolvedRoute, setResolvedRoute] = useState<{ request: typeof routeRequest; ids: string[]; error?: string } | null>(null);
  const serverTargets = resolvedRoute?.ids ?? [];
  // A key changes these three, and nothing the finished messages show: see StillWhileTyping.
  const typing = useTyping(useMemo(() => ({}), [text, caret, resolvedRoute]));
  useEffect(() => {
    if (!ready || !participants.length) return;
    let live = true;
    const { backend, room, outgoing, sticky } = routeRequest;
    if (sticky) { setResolvedRoute({ request: routeRequest, ids: sticky }); return; }
    backend.roomTargets(room, outgoing).then(ids => {
      if (live) setResolvedRoute({ request: routeRequest, ids });
    }).catch(() => {
      if (live) setResolvedRoute({ request: routeRequest, ids: [], error: "Couldn’t check who will receive this image. Edit the draft to retry." });
    });
    return () => { live = false; };
  }, [routeRequest, ready, participants.length]);
  /** Who gets the message as it stands, for the placeholder. */
  const recipient = recipientName({
    targets: serverTargets,
    roster: participants.map((p) => ({ id: p.id, name: p.display_name })),
    policy: options.policy,
  });
  const copy = composerCopy(busy, participants.length === 0, { quoting: replies.length > 0, to: recipient, tldr, plan: planOn });
  const inventoryAvailable = backend.demo || backend.supports?.("tool_inventory_v1") === true;
  useEffect(() => {
    if (!ready || talkOnly) return;
    const versions = new Map<string, number>();
    inventoryVersions.current = versions;
    setServerLists({});
    setServerCheckedAt({});
    setServerSources({});
    setServerErrors({});
    setServerRefreshing(false);
    for (const p of participants) {
      const fetchInventory = inventoryAvailable && backend.toolInventory
        ? backend.toolInventory(pane.id, p.id)
        : backend.listToolServers(pane.id, p.id).then(servers => ({servers, checked_at_ms: null, source: "none" as const}));
      const current = () => inventoryVersions.current === versions && !versions.has(p.id);
      fetchInventory.then(inv => {
        if (!current()) return;
        setServerLists(lists => ({...lists, [p.id]: inv.servers}));
        setServerCheckedAt(times => ({...times, [p.id]: inv.checked_at_ms}));
        setServerSources(sources => ({...sources, [p.id]: inv.source}));
      }).catch(error => { if (current()) setServerErrors(errors => ({...errors, [p.id]: String(error)})); });
    }
    return () => { inventoryVersions.current = new Map(); };
  }, [backend, pane.id, ready, talkOnly, participants, inventoryAvailable]);
  const refreshTargets = participants.filter(p => p.backend.kind === "agent" &&
    (p.backend.tool === "claude_code" || p.backend.tool === "codex"));
  const canRefreshTools = inventoryAvailable && !!backend.refreshToolServers && refreshTargets.length > 0;
  const refreshTools = () => {
    if (!canRefreshTools || serverRefreshing) return;
    const versions = inventoryVersions.current;
    setServerRefreshing(true);
    setServerErrors({});
    void Promise.allSettled(refreshTargets.map(async p => {
      const version = (versions.get(p.id) ?? 0) + 1;
      versions.set(p.id, version);
      const current = () => inventoryVersions.current === versions && versions.get(p.id) === version;
      try {
        const inv = await backend.refreshToolServers!(pane.id, p.id);
        if (!current()) return;
        setServerLists(lists => ({...lists, [p.id]: inv.servers}));
        setServerCheckedAt(times => ({...times, [p.id]: inv.checked_at_ms}));
        setServerSources(sources => ({...sources, [p.id]: inv.source}));
      } catch (error) {
        if (current()) setServerErrors(errors => ({...errors, [p.id]: String(error)}));
      }
    })).finally(() => { if (inventoryVersions.current === versions) setServerRefreshing(false); });
  };
  const checkedTimes = Object.values(serverCheckedAt).filter((t): t is number => t !== null && t > 0);
  const toolsLastChecked = checkedTimes.length
    ? `Last checked ${new Date(Math.max(...checkedTimes)).toLocaleString()}`
    : null;
  const toolsUpdateNotice = !inventoryAvailable && refreshTargets.length ? "Update the Apex Deck service on this host to refresh tools." : "";
  const toolsError = participants.filter(p => serverErrors[p.id])
    .map(p => `${p.display_name}: ${serverErrors[p.id]}`).join(" · ") || toolsUpdateNotice;
  // Tools in the Work bar: every bot's servers, apps and plugins here, once each.
  const workTools: WorkTool[] = [];
  for (const p of participants) for (const server of serverLists[p.id] ?? []) {
    if (!workTools.some((t) => t.token === server.token)) workTools.push({ token: server.token, label: server.label, bot: p.display_name });
  }
  const useTool = (token: string) => {
    if (!showComposer()) return;
    setText((current) => appendToolToken(current, token));
    wantedCaret.current = 'end';
  };
  const requestedServers = parseServerRequests(text).map(s => s.name);
  const unknownServers = serverTargets.length && serverTargets.every(id => serverLists[id] !== undefined && serverSources[id] === "live")
    ? resolveServerRequests(requestedServers, serverTargets.flatMap(id => serverLists[id])).unknown : [];
  // Picture and video bots: each provider's model list, so the composer knows what a message will cost.
  const [providerCatalog, setProviderCatalog] = useState<{ host: typeof backend; lists: Record<string, ApiModel[]> } | null>(null);
  const providerModels = providerCatalog?.host === backend ? providerCatalog.lists : {};
  const providerSources = participants.flatMap(p => p.backend.kind === "open_ai_compatible" ? [p.backend] : []);
  const providerSig = [...new Set(providerSources.map(b => sourceKey(b.base_url, b.api_key_env)))].join("\n");
  useEffect(() => {
    let live = true;
    for (const b of providerSources) {
      const key = sourceKey(b.base_url, b.api_key_env);
      backend.apiModels(b.base_url, b.api_key_env).catch(() => []).then(list => { if (live) setProviderCatalog(prev => ({ host: backend, lists: { ...(prev?.host === backend ? prev.lists : {}), [key]: list } })); }).catch(() => {});
    }
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backend, providerSig]);
  const picturesAttached = sendable.some(a => isImage(a.path!));
  const imageNoticeFor = (to: string[], roster: ParticipantConfig[], lists: Record<string, ApiModel[]>) =>
    imageInputNotice(to, roster, b => {
      const list = lists[sourceKey(b.base_url, b.api_key_env)];
      return list ? list.find(m => m.id === b.model) : null;
    });
  const draftImageNotice = attached.some(a => isImage(a.path ?? a.name))
    ? resolvedRoute?.request !== routeRequest ? checkingImages
      : resolvedRoute.error ? { blocked: true, text: resolvedRoute.error }
      : imageNoticeFor(serverTargets, participants, providerModels) : null;
  const mediaSends = mediaSendsFor(serverTargets, participants, providerModels, picturesAttached);
  const mediaSig = JSON.stringify(mediaSends);
  const [pricing, setPricing] = useState<{ sig: string; usd: number | null } | null>(null);
  useEffect(() => {
    if (!mediaSends.length) return;
    let live = true;
    const timer = setTimeout(() => {
      void priceSend(mediaSends, backend).then(({ usd }) => { if (live) setPricing({ sig: mediaSig, usd }); }).catch(() => {});
    }, 300);
    return () => { live = false; clearTimeout(timer); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backend, mediaSig]);
  const pricePill = pricing?.sig === mediaSig && mediaSends.length && pricing.usd != null && pricing.usd > 0 && (text.trim() || sendable.length) ? priceLabel(pricing.usd) : null;

  /** Answer the question on the form, or skip it with `null`. */
  const answerQuestion = (request: string, answers: string[][] | null) => {
    const by = form.kind === "question" ? form.ask.id : null;
    answeredHere.current = request;
    backend.roomAnswer(pane.id, request, answers).then(
      () => { if (answers && by) setAnswered((all) => ({ ...all, [by]: answerText(answers) })); },
      (error) => flashForm(String(error).replace(/^Error: /, "")),
    );
  };
  /** Put a next step in the composer for editing. It tags no agent: the composer decides who gets it. */
  const fillStep = (step: NextStep, by: string) => {
    if (!showComposer()) return;
    const next = stepDraft(apiState.current.text, step.prompt, participants.find(p => p.id === by));
    setText(next);
    setCaret(next.length);
    wantedCaret.current = next.length;
    dismissSteps(pane.id);
  };
  /** A key in the composer that the form takes. True when it was handled. */
  const formKeys = (key: string) => {
    // A question folded to one line takes no keys until it is opened again.
    if (form.kind === "question" && formFolded) return false;
    const act = formKey(key, text === "", form, highlighted);
    if (act.act === "none") return false;
    if (act.act === "move") setHighlighted(act.index);
    else if (act.act === "dismiss") dismissSteps(pane.id);
    else if (act.act === "collapse") setFormFolded(true);
    else if (act.act === "fill" && form.kind === "steps") fillStep(form.offer.steps[act.index], form.offer.by);
    else if (act.act === "pick" && form.kind === "question") {
      const [q] = form.ask.questions;
      // A single plain question is answered from the keyboard; anything
      // more is answered on the form itself.
      if (form.ask.questions.length === 1 && q && !q.multi_select && q.options[act.index]) answerQuestion(form.ask.request, [[q.options[act.index].label]]);
      else setHighlighted(act.index);
    }
    return true;
  };
  const admittingOwn = useRef(false);
  const [ownSending, setOwnSending] = useState(false);
  const [selectedSkills, setSelectedSkills] = useState<string[]>([]);
  const toggleSkill = (id: string) => {
    setSelectedSkills((current) => current.includes(id)
      ? current.filter((item) => item !== id)
      : current.length >= MAX_MESSAGE_SKILLS ? current : [...current, id]);
  };
  const clearSkills = () => setSelectedSkills([]);
  const sendChecks = useRef({ participants, serverLists, providerModels });
  sendChecks.current = { participants, serverLists, providerModels };
  // This identity covers only the unsent, active room draft. Its text
  // can change which bots a future Send would address. Typing carries
  // no permission to deliver it. Retire on any confirmed audience change.
  const activeEditor = ready && visible && focused && composerMounted && !dock?.multi
    && !profileMode && !talkOnly && !chatReadOnly && !chatBlocked && !ownSending
    && !backend.demo && participants.length > 0 && !runnerMode && !("command" in parseComposer(text.trim()))
    && resolvedRoute?.request.owner === draftOwner && !resolvedRoute.error;
  const audience = JSON.stringify(serverTargets);
  const composerName = useRef<HTMLSpanElement>(null);
  const bindComposer = useMemo(() => composerRef(bindInput, activeEditor, composerName), [
    bindInput, activeEditor, draftOwner, dock?.target, dock?.slot, audience,
  ]);
  const checkSend = (to: string[], servers: string[], pictures: boolean): string | null => {
    const now = sendChecks.current;
    const images = pictures && imageNoticeFor(to, now.participants, now.providerModels);
    if (images && images.blocked) return images.text;
    const unknown = to.length && to.every(id => now.serverLists[id] !== undefined)
      ? resolveServerRequests(servers, to.flatMap(id => now.serverLists[id])).unknown : [];
    if (unknown.length) return `No server, app or plugin called "${unknown[0]}" for ${to.map(agentName).join(", ")}`;
    const missing = missingPicture(mediaSendsFor(to, now.participants, now.providerModels, pictures));
    return missing ? `${missing.name} needs a picture: attach one to animate.` : null;
  };
  finalCheck.current = (to, item) => item.routing === undefined ? null : checkSend(to, item.servers ?? [], (item.parts?.paths ?? []).some(isImage));
  const submitDraft = (d: { body: string; routing: string; lead: string; servers: string[]; skills?: string[]; replies: ReplyQuote[] | null; paths: string[]; files: PendingFile[]; imageWarning?: string; tldr: boolean; to: string[] | null }, keep: boolean) => turnQueue.admit({
    kind: "message", routing: d.routing, servers: d.servers, skills: d.skills, to: d.to, label: d.body, keep,
    prepare: async to => {
      const refusal = checkSend(to, d.servers, d.paths.some(isImage) || d.files.some(file => isImage(file.name)));
      if (refusal) throw new Unsent(refusal);
      const hooked = d.body ? await modHost.promptSubmit(pane.id, d.body) : { text: d.body };
      if (hooked.deny) throw new Unsent(hooked.deny);
      const paths = [...d.paths];
      for (const file of d.files) {
        if (!file.bytes) throw new Unsent(`Still reading ${file.name}.`);
        paths.push(await current.current.saveAttachment(pane.id, attachmentName(file.name), file.bytes));
      }
      const body = postable(hooked.text);
      const named = keptNames(d.body, body, sendChecks.current.participants) + body;
      const typed = (named.trim() || d.lead) ? replyWith(named, d.replies ?? [], d.lead) : "";
      return { text: composeWire(typed, paths, d.tldr), parts: { typed, paths, tldr: d.tldr, imageWarning: d.imageWarning } };
    },
  });
  const apiState = useRef({ submitDraft, text, tldr, attached, replies, participants, clear: () => {} });
  apiState.current = { submitDraft, text, tldr, attached, replies, participants, clear: () => {
    setText(""); setReplies([]);
    attached.forEach(a => a.preview && URL.revokeObjectURL(a.preview)); setAttached([]);
  } };
  useEffect(() => {
    if (!onSendApi || profileMode || talkOnly) return;
    const same = (ref: QueueRef) => ref.queue === turnQueue.instance;
    const api: ThreadSendApi = {
      paneId: pane.id, hostId: backend.host?.id ?? "local", queue: turnQueue.instance, canPickAgent,
      agents: () => apiState.current.participants.map(p => ({ id: p.id, handle: mentionFor(p), name: p.display_name })),
      defaultTargets: () => current.current.roomTargets(pane.id, ""),
      previewImages: async (routing, override) => {
        const to = override ?? stickyFor(routing, turnQueue.items) ?? await backend.roomTargets(pane.id, routing);
        const { participants, providerModels } = sendChecks.current;
        return imageNoticeFor(to, participants, providerModels);
      },
      submit: p => {
        const { id, done } = apiState.current.submitDraft({ body: p.text, routing: p.routing, lead: "", servers: parseServerRequests(p.routing).map(s => s.name), replies: null, paths: [], files: p.files, imageWarning: p.imageWarning, tldr: p.tldr, to: p.to }, true);
        void done.catch(() => {});
        return { queue: turnQueue.instance, id };
      },
      command: name => ({ queue: turnQueue.instance, id: queueContextJob(name === "curate_undo" ? "/curate undo" : `/${name}`, name, true) }),
      status: ref => same(ref) ? turnQueue.status(ref.id) : "unknown",
      watch: (ref, cb) => { if (same(ref)) return turnQueue.watch(ref.id, cb); cb("unknown"); return () => {}; },
      retry: ref => { if (!same(ref) || turnQueue.status(ref.id) !== "failed") return "gone"; turnQueue.retry(ref.id); return "retried"; },
      remove: ref => { if (same(ref) && turnQueue.status(ref.id) === "failed") turnQueue.remove(ref.id); },
      giveUp: ref => { if (same(ref)) turnQueue.giveUp(ref.id); },
      unsent: () => turnQueue.unsent(), suspend: reason => turnQueue.suspend(reason),
      draft: () => { const d = apiState.current; return { text: d.text, tldr: d.tldr, attachments: d.attached.length, quotes: d.replies.length }; },
      clearDraft: () => apiState.current.clear(),
    };
    onSendApi(pane.id, api);
    return () => onSendApi(pane.id, null);
  }, [onSendApi, pane.id, backend, canPickAgent, turnQueue, profileMode, talkOnly, providerCatalog, participants, queued, lastMessage?.seq, options.policy]);

  /** Show what came of telling this thread's goal or loop something. */
  const showOutcome = ({ snapshot, notice, failed }: RunnerOutcome) => {
    if (snapshot) setRunner(snapshot);
    if (notice) notify(notice, failed ? "error" : "info");
  };
  /**
   * Do what the words ask once they are in the thread. Words that failed to send do it when Retry gets
   * them there, unless they were changed or taken away first. Returns what there is to wait for by now.
   */
  const onceSaid = (id: number, act: () => Promise<RunnerOutcome>) => {
    const words = () => turnQueue.items.find(item => item.id === id)?.text;
    const first = words();
    let acting: Promise<void> | undefined;
    const stop = turnQueue.watch(id, state => {
      const changed = (state === "waiting" || state === "failed") && words() !== first;
      if (!changed && !["posted", "removed", "closed", "unknown"].includes(state)) return;
      queueMicrotask(() => stop());
      if (state === "posted") acting = act().then(showOutcome);
    });
    return acting;
  };
  /** Answer the run's question with a button: it is said in the thread, then done. */
  const answerRunner = (answer: RunnerAnswer) => {
    if (!runner || admittingOwn.current || !ready || chatReadOnly || chatBlocked) return;
    const { to, act } = runnerAnswerTalk(backend, pane.id, runner, answer, participants);
    pinToBottom();
    // The buttons go away with the question, so the keyboard carries on from the message box.
    if (document.activeElement?.closest(".runner-question")) showComposer();
    admittingOwn.current = true; setOwnSending(true);
    const { done } = submitDraft({ body: answer.text, routing: answer.text, lead: "", servers: [], replies: null, paths: [], files: [], tldr: false, to: canPickAgent ? to : null }, false);
    void done.then(id => onceSaid(id, act))
      .catch(error => notify(String(error), "error"))
      .finally(() => { admittingOwn.current = false; setOwnSending(false); });
  };

  const send = async (steer = false) => {
    if (admittingOwn.current || (dock?.since && Date.now() - dock.since < 600)) return;
    if (!ready || chatReadOnly || chatBlocked || draftImageNotice?.blocked) return;
    if (talkOnly && onChatSend) {
      const body = text.trim();
      if (!body) return;
      const parsed = parseComposer(body);
      if ('command' in parsed) return runCommand(parsed.command);
      try {
        const sentSkills = [...selectedSkills];
        onChatSend(withTldr(replyText(postable(parsed.text), replies.length ? replies : null, participants), tldr), sentSkills.length ? sentSkills : undefined);
        setText(''); setReplies([]); setSelectedSkills([]); pinToBottom();
      } catch (error) { notify(String(error), 'error'); }
      return;
    }
    panelDismissed.current = false;
    const body = text.trim();
    // A command a mod registered runs in the mod, never reaching the models.
    const modCommand = body && !sendable.length ? modHost.commandFor(body) : null;
    if (modCommand) {
      setText("");
      const out = await modHost.run(pane.id, modCommand, 100);
      if (out?.text) notify(out.text);
      return;
    }
    if ((!body && !sendable.length) || !ready || saving) return;
    const parsed = body ? parseComposer(body) : { text: "" };
    if ("command" in parsed) return runCommand(parsed.command);
    if (participants.length === 0) return;
    // Sending takes you to the bottom, where your message and the replies land,
    // and clears "New since you looked".
    pinToBottom();
    setUnread(0);
    setDividerAt(null);
    const lead = replyLead(parsed.text, replies, participants);
    const sentSkills = [...selectedSkills];
    // Plain words can steer this thread's goal or loop: "pause", "keep going", "every 30 minutes".
    const talk = runner && !sendable.length && !replies.length && !sentSkills.length ? runnerTalk(backend, pane.id, runner, parsed.text, { people: participants, last: lastMessage, busy }) : null;
    admittingOwn.current = true; setOwnSending(true);
    if (talk?.first) showOutcome(await talk.act());
    const { done } = submitDraft({ body: parsed.text, routing: replyWith(parsed.text, replies, lead), lead, servers: parseServerRequests(text).map(s => s.name), skills: sentSkills, replies, paths: sendable.map(a => a.path!), files: [], imageWarning: draftImageNotice?.text, tldr, to: talk && canPickAgent ? talk.to : null }, false);
    if (tldr) wiggle(field.current);
    setSendingFirst(true);
    void done.then(id => {
      setText(current => current === text ? "" : current);
      setReplies(current => current.filter(quote => !replies.includes(quote)));
      setSelectedSkills(current => current.filter(skillId => !sentSkills.includes(skillId)));
      attached.forEach(a => a.preview && URL.revokeObjectURL(a.preview));
      setAttached(current => current.filter(a => !attached.includes(a)));
      const item = turnQueue.items.find(queuedItem => queuedItem.id === id);
      if (steer && item) askToSteer(item);
      if (item) void current.current.phone?.chatQueued(pane.id).catch(() => {});
      return talk && !talk.first ? onceSaid(id, talk.act) : undefined;
    }).catch(error => { setSendingFirst(false); notify(String(error), "error"); })
      .finally(() => { admittingOwn.current = false; setOwnSending(false); });
  };

  /** Put an example in the composer without sending it. */
  const insertExample = (example: string) => {
    if (!showComposer()) return;
    const next = text.trim() ? `${text.trimEnd()} ${example}` : example;
    setText(next);
    setCaret(next.length);
    wantedCaret.current = next.length;
  };
  const mention = (bot: ParticipantConfig) => {
    if (!showComposer()) return;
    const handle = mentionFor(bot);
    setText((t) => (t && !t.endsWith(" ") ? `${t} @${handle} ` : `${t}@${handle} `));
    input.current?.focus();
  };

  const set = <K extends keyof Draft>(key: K, value: Draft[K]) => setDraft((d) => ({ ...d, [key]: value }));
  /** Move the form to another address. The key and the models of the provider it leaves stay behind. */
  const setBaseUrl = (baseUrl: string) => {
    if (providerAt(baseUrl) !== providerAt(draft.baseUrl)) { listing.current++; setApiModels([]); setModelNote(""); }
    setDraft((d) => atAddress(d, baseUrl));
  };
  const keyName = (adding || quickAdd) && !byProvider && takesKey(draft.preset) && (!remoteWorker || adding || editorOpen) ? keyOf(draft) : "";
  useEffect(() => {
    setKeyState(null);
    if (!keyName || backend.demo) return;
    let current = true;
    const timer = setTimeout(() => backend.apiKeyStatus([keyName]).then(([state]) => { if (current) setKeyState(state ?? null); }, () => {}), 250);
    return () => { current = false; clearTimeout(timer); };
  }, [backend, keyName]);

  const preset = PRESETS.find((p) => p.key === draft.preset)!;

  // Ask the tool for its own model list the first time its preset is shown.
  const tool = preset.agent?.tool;
  const speedAvailable = supportsSpeed(tool
    ? { kind: "agent", tool, model: draft.model }
    : preset.api
      ? { kind: "open_ai_compatible", base_url: draft.baseUrl, model: draft.model, api_key_env: null }
      : { kind: "scripted", lines: [] });
  useEffect(() => {
    if (!adding || !tool || reported[tool]) return;
    let current = true;
    backend
      .agentModels(tool)
      .catch(() => [] as ModelChoice[])
      .then((models) => {
        if (current) setReported((r) => ({ ...r, [tool]: models }));
      });
    return () => {
      current = false;
    };
    // `reported` is read only to skip tools already asked.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [adding, tool]);

  // Another machine's thread asks for its providers only once a new agent is being set up.
  const settingUp = adding || (!!quickAdd && (!remoteWorker || editorOpen || queuedBots.length > 0));
  const apiProviders = useProviders(backend, settingUp);
  const providerFor = (d: Pick<Draft, "baseUrl" | "keyEnv">) =>
    providerOf(apiProviders.list ?? [], { kind: "open_ai_compatible", base_url: d.baseUrl, model: "", api_key_env: d.keyEnv || null });
  const draftProvider = byProvider && preset.api ? providerFor(draft) : undefined;
  /** The provider being added or given its key, over the form. */
  const [providerDialog, setProviderDialog] = useState<{ on: Backend; item?: ProviderConnection } | null>(null);
  const pickProvider = (item: ProviderConnection) => {
    if (lacksKey(item)) return setProviderDialog({ on: backend, item });
    setDraft((d) => ({ ...emptyDraft("api"), appearance: d.appearance, name: d.name, persona: d.persona, voice: d.voice, roles: d.roles, access: d.access, baseUrl: item.baseUrl, keyEnv: item.keyName ?? "" }));
    setFormError("");
  };
  // A provider's models load by themselves, for a new agent and for one being changed.
  const modelSource = byProvider && settingUp && preset.api && draft.baseUrl && apiProviders.list
    ? draftProvider ? `provider:${draftProvider.id}:${draftProvider.baseUrl}:${draftProvider.key}` : `address:${draft.baseUrl}:${draft.keyEnv}` : "";
  useEffect(() => {
    if (!modelSource) return;
    let current = true;
    setApiModels([]);
    setModelNote("Loading models…");
    (draftProvider ? backend.providerModels!(draftProvider.id) : backend.apiModels(draft.baseUrl.trim(), draft.keyEnv.trim() || null)).then(
      (found) => { if (current) { setApiModels(found); setModelNote(""); } },
      (error: unknown) => { if (current) setModelNote(`Could not list models. ${error instanceof Error ? error.message : String(error)}`); },
    );
    return () => { current = false; };
    // The source names everything the list depends on, and opening another agent clears it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backend, modelSource, editOpened]);

  /** List what the draft's provider offers, with the draft's own key and no other. */
  const loadModels = async (from: Draft) => {
    const baseUrl = from.baseUrl, mine = ++listing.current;
    if (!baseUrl.trim()) return setModelNote("Enter the base URL first.");
    setModelNote("Looking for models…");
    try {
      // Some servers only list models for a key, so save a typed one first.
      const key = (await withKey(from)).keyEnv.trim();
      if (key) setDraft((d) => d.baseUrl === baseUrl ? withKeyHome(d, key) : d);
      const found = await backend.apiModels(baseUrl.trim(), key || null);
      if (mine !== listing.current) return;
      setApiModels(found);
      setModelNote(found.length ? `Found ${found.length} model${found.length === 1 ? "" : "s"}. Pick one or type a name.` : "The server answered but listed no models.");
      if (found.length) setDraft((d) => (d.model ? d : { ...d, model: found[0].id, effort: found[0].efforts ? defaultEffortFor(found[0].efforts) : d.effort }));
    } catch (error) {
      if (mine !== listing.current) return;
      setApiModels([]);
      setModelNote(/\b401\b/.test(String(error))
        ? "The server wants an API key before it lists models. Paste one under API key, then press List models."
        : `Could not list models: ${String(error)}. You can still type a model name.`);
    }
  };

  const choosePreset = (key: PresetKey) => {
    const next = PRESETS.find((p) => p.key === key)!;
    // Only tools that enforce access themselves can stop and ask.
    const opened = emptyDraft(key);
    setDraft((d) => ({ ...opened, appearance: d.appearance, name: d.name, persona: d.persona, roles: d.roles, access: d.access === "ask" && !asksFirst(next) ? "read" : d.access }));
    // Model and effort names differ between backends, so they start empty.
    listing.current++;
    setApiModels([]);
    setModelNote("");
    setFormError("");
    if (next.api?.autoLoad) loadModels({ ...opened, name: draft.name, keyEnv: next.api.key ? keyNameFor(next.api.baseUrl) : "" });
  };

  const agentGroups = preset.agent ? modelGroups(preset.agent.tool, reported[preset.agent.tool] ?? [], preset.label) : [];
  const typedBefore = preset.agent ? (rememberedModels()[preset.key] ?? []).filter((m) => !findModel(agentGroups, m)) : [];
  const modelChoices: PickerGroup[] = [
    { label: "Typed before", options: typedBefore.map((m) => ({ value: m, text: m })) },
    ...agentGroups.map((g) => ({ label: g.label, options: g.models.map((m) => ({ value: m.id, text: m.label ? `${m.id}  ·  ${m.label}` : m.id })) })),
  ];
  const apiGroups = preset.api ? apiModelGroups(apiModels) : [];
  const chosenModel = findModel(preset.agent ? agentGroups : apiGroups, draft.model);
  const efforts = effortsFor(preset.efforts, preset.agent ? agentGroups : apiGroups, draft.model);
  const chosenApiModel = preset.api ? apiModels.find((m) => m.id === draft.model.trim()) : undefined;

  /** Pick a provider model. New picks start on Medium, or the closest level the model takes. */
  const setApiModel = (model: string) =>
    setDraft((d) => {
      const known = apiModels.find((m) => m.id === model.trim())?.efforts;
      if (!known) return { ...d, model };
      return { ...d, model, effort: d.effort && known.includes(d.effort) ? d.effort : defaultEffortFor(known) };
    });

  /** Pick a model, dropping an effort level the new model does not accept. */
  const setAgentModel = (model: string) =>
    setDraft((d) => {
      const known = findModel(agentGroups, model)?.efforts;
      return { ...d, model, effort: known && !known.includes(d.effort) ? "" : d.effort };
    });

  // For the sidebar: whether a bot has replied (Copy last reply) and when the newest message came (Recents).
  const transcriptFacts = useMemo(() => {
    const messages = messagesOf(entries);
    return { hasReply: messages.some((m) => m.speaker.kind === "bot"), lastAt: messages.reduce((latest, m) => Math.max(latest, m.at ?? 0), 0), count: messages.length };
  }, [entries]);
  const started = threadStarted(transcriptFacts.count, pane.fork?.at ?? 0, sendingFirst);
  // A fork's line sits after the history it copied: where it came from, and that nothing ran yet.
  const copiedUpTo = pane.fork?.at ?? 0;
  const forkAfter = useMemo(() => (copiedUpTo > 0 ? messagesOf(entries)[copiedUpTo - 1]?.seq ?? null : null), [entries, copiedUpTo]);
  const forkLine = pane.fork && (copiedUpTo === 0 || forkAfter !== null) ? (
    <div key="fork-line" className="fork-line" role="note">
      {forkIcon}
      <span>Forked from “{pane.fork.title}” on {pane.fork.host}.{started ? "" : " The history is copied; nothing runs until you send."}{pane.fork.crossed ? ` Attachments in it stay on ${pane.fork.host}.` : ""}</span>
    </div>
  ) : null;
  // The links between a sub-thread and its parent. A window that can't open the other thread shows none.
  const placedSubThreads = useMemo(() => roomReady && subThreads?.length ? placeSubThreads(messagesOf(entries), subThreads) : null, [entries, subThreads, roomReady]);
  const subThreadLinks = (key: string, targets: readonly SubThreadTarget[] | undefined) => targets?.length && onOpenThreadCitation
    ? [<SubThreadLinks key={key} targets={targets} onOpen={(roomId) => onOpenThreadCitation({ roomId, messageRef: null })} />] : [];
  // The pane head's words (see headLine), and who is replying, watching a background command, or stopped on a card, for App.
  const bgByBot = new Map(bgCommands.map((cmd) => [cmd.bot, cmd]));
  const headBots: BotProgress[] = [
    ...participants
      .filter((p) => working[p.id] && !asks[p.id]?.length)
      .map((p) => ({
        name: p.display_name,
        doing: doingNow(working[p.id]),
        startedAt: working[p.id].startedAt,
        heardAt: isCommandLine(p.backend) ? heard.current.get(p.id) ?? working[p.id].startedAt : null,
      })),
    ...bgCommands
      .filter((cmd) => !working[cmd.bot] && !asks[cmd.bot]?.length)
      .map((cmd) => ({
        name: agentName(cmd.bot),
        doing: backgroundCommandLabel(cmd),
        startedAt: cmd.startedMs - bgHostOffset,
        heardAt: null,
        watching: true,
      })),
  ];
  const status: ThreadStatus = { busy: busy || turnQueue.active, ...threadStatusOf(participants, Object.keys(working), Object.keys(asks).filter((id) => asks[id].length > 0), bgCommands.map((cmd) => cmd.bot)), text: headLine(participants.length, headBots, now), hasReply: transcriptFacts.hasReply, lastAt: transcriptFacts.lastAt, started };
  const statusKey = JSON.stringify(status);
  useEffect(() => { if (!profileMode) onStatus?.(pane.id, status); }, [statusKey]);
  // The title bar's + New agent opens the form here.
  useEffect(() => { if (profileMode && addRequest) openNewForm(); }, [addRequest]);

  // In the quick add menu the name follows the model until the person types one.
  useEffect(() => {
    if (!quickAdd || nameTouched.current) return;
    const tool = preset.agent?.tool ?? preset.key;
    const name = uniqueName(nameForModel(tool, preset.label, draft.model), [...participants.map(mentionFor), ...queuedBots.map((d) => slug(d.name))], slug);
    if (name !== draft.name) set("name", name);
  }, [quickAdd, draft.preset, draft.model, participants, queuedBots]);

  // Each provider balance is read on open and again shortly after a bot on it replies.
  const accounts = new Map(participants.flatMap((p) => { const a = accountOf(p); return a ? [[a.key, a] as const] : []; }));
  const accountKeys = [...accounts.keys()].sort().join("\n");
  const apiTurns = participants.reduce((n, p) => (accountOf(p) ? n + (used[p.id]?.turns ?? 0) : n), 0);
  useEffect(() => {
    if (!accountKeys) return;
    let active = true;
    const timer = setTimeout(() => {
      for (const a of accounts.values()) backend.apiBalance(a.baseUrl, a.keyEnv).then((usd) => { if (active && usd != null) setBalances((b) => ({ ...b, [a.key]: usd })); }).catch(() => {});
    }, apiTurns ? 1500 : 0);
    return () => { active = false; clearTimeout(timer); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backend, accountKeys, apiTurns]);
  /** The balance row for a custom provider bot: what is left on the account and what this chat cost. */
  const moneyRow = (p: ParticipantConfig | undefined) => {
    const account = accountOf(p);
    if (!account || !p) return undefined;
    const left = balances[account.key];
    const spent = spendLine(used[p.id], dollars);
    const parts = [left != null ? `${dollars(left)} left` : "", spent ? `this chat ${spent}` : ""].filter(Boolean);
    return parts.length ? <span key="money" className="bot-meter bot-meter-money" title={left != null ? "Prepaid balance on this provider account" : "What this chat has cost on this provider"}>{left != null ? "bal" : "cost"}<span>{parts.join(" · ")}</span></span> : null;
  };

  // Battery levels: context is each agent's own, the plan its provider's.
  const configOf = (id: string) => participants.find((p) => p.id === id);
  /** Picture and video bots keep no conversation, so a context reading from an earlier text model no longer applies. */
  const mediaOf = (p: ParticipantConfig | undefined) => {
    const b = p?.backend;
    return b?.kind === "open_ai_compatible" ? mediaKind(providerModels[sourceKey(b.base_url, b.api_key_env)]?.find((m) => m.id === b.model)) : null;
  };
  const makesMedia = (p: ParticipantConfig | undefined) => Boolean(mediaOf(p));
  // What an agent card's benchmark pills ask for: the bot's model, the levels it offers and the one it runs at.
  const metricsAsk = (p: ParticipantConfig) => {
    if (makesMedia(p)) return null;
    const b = p.backend;
    const listed = b.kind === "open_ai_compatible" ? providerModels[sourceKey(b.base_url, b.api_key_env)] ?? [] : [];
    const model = "model" in b ? b.model ?? "" : "";
    const efforts = reasoningLevels(p, botGroups(p, b.kind === "agent" ? reported[b.tool] ?? [] : [], listed), model);
    const fallback = listed.find(m => m.id === model)?.default_effort ?? (efforts.length ? defaultEffortFor(efforts) : null);
    return metricsRequest(p, efforts, fallback, backend.supports?.(METRICS_CAPABILITY) === true);
  };
  /** The heading over a reply. `model` is what the reply recorded; a reply still being written has its agent's setting. */
  const speakerLine = (id: string, model: string | null | undefined) => {
    const p = configOf(id);
    const b = p?.backend;
    const groups = !p || replyNames === "name" ? [] : botGroups(p, b?.kind === "agent" ? reported[b.tool] ?? [] : [], b?.kind === "open_ai_compatible" ? providerModels[sourceKey(b.base_url, b.api_key_env)] ?? [] : []);
    const { title, subtitle } = replyHeading(replyNames, agentName(id), modelWords(model, groups));
    return <span className="speaker">{title}{subtitle && <><span className="speaker-sep" aria-hidden="true">·</span><small className="speaker-model">{subtitle}</small></>}</span>;
  };
  /** The replies being written, each drawn by `draw`. New words redraw these alone. */
  const liveReplies = (draw: DrawReply<TurnProgress>) =>
    <LiveReplies text={liveText} drafts={drafts} working={working} onGrow={() => settle.current()} draw={draw} />;
  /** Stopping only stops Deck waiting: a picture or video the provider already started may still be billed. */
  const chargeWarning = (ids: string[]) => {
    const kinds = new Set(ids.map((id) => mediaOf(configOf(id))).filter(Boolean));
    if (!kinds.size) return null;
    const p = configOf(ids.find((id) => mediaOf(configOf(id)))!);
    const who = p?.backend.kind === "open_ai_compatible" && /venice\.ai/i.test(p.backend.base_url) ? "Venice" : "The provider";
    return `${who} may still charge for the ${kinds.has("video") ? "video" : "picture"}, since it had already started making it.`;
  };
  const resumeHostHold = (id: string, hold: ParticipantHold) => {
    void backend.roomHoldResume!(pane.id, id, hold.pauseId).catch(error => notify(String(error), "error"));
  };
  const stopBots = (id?: string) => {
    if (controlsBlocked) return notify(controlsBlocked, "error");
    const warning = chargeWarning(id ? [id] : Object.keys(working));
    if (id && hostHoldsEnabled) void backend.roomHoldPause!(pane.id, id).catch(error => notify(String(error), "error"));
    else if (id && !talkOnly && !profileMode) void turnQueue.haltParticipant(id, worker);
    else void turnQueue.halt(id);
    if (warning) notify(`Stopped. ${warning}`, "info");
  };
  const stopBackgroundCommand = (bot: string) => {
    void backend.roomStop(pane.id, bot).catch((error) => notify(String(error), "error"));
  };
  /** The plan a bot shows: its own model's group when the provider reads one
   *  apart (Gemini's Argon), otherwise the account's figure. */
  const planStateOf = (p: ParticipantConfig | undefined) => planOf(plans, planProvider(p), planModel(p));
  const levelsFor = (id: string): Levels => {
    return { context: makesMedia(configOf(id)) ? null : contextLevel(contextFill[id]), plan: planLevel(planStateOf(configOf(id))?.windows, Date.now() / 1000) };
  };
  const refillsFor = (id: string): Refills => {
    return { context: compactions, plan: planStateOf(configOf(id))?.resets ?? 0 };
  };
  /** Only each agent's newest reply shows live levels; older ones stay as they were drawn. */
  const newestReply = new Map<string, number>();
  for (const entry of entries) {
    if (entry.kind === "message" && entry.message.speaker.kind === "bot") newestReply.set(entry.message.speaker.id, entry.message.seq);
  }
  const canCompact = !chatReadOnly && ready && !busy && participants.length > 0;
  const compactedUpto = compactionOf(entries)?.upto ?? 0;
  const jumpToMessage = (seq: number) => scroller.current?.querySelector<HTMLElement>(`[data-seq="${seq}"]`)?.scrollIntoView({ behavior: "smooth", block: "center" });

  // Search Deck: land on the exact message once the saved thread has loaded.
  const revealed = useRef("");
  useEffect(() => {
    if (!reveal || reveal.id === revealed.current || !roomReady) return;
    revealed.current = reveal.id;
    const found = resolveMessage(messagesOf(entries), reveal.target, names);
    const row = "seq" in found ? scroller.current?.querySelector<HTMLElement>(`[data-seq="${found.seq}"]`) : null;
    if (!row) {
      scroller.current?.scrollTo({ top: scroller.current.scrollHeight });
      onRevealed?.(reveal.id, true);
      return;
    }
    const calm = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    row.scrollIntoView({ behavior: calm ? "auto" : "smooth", block: "center" });
    // Your own message's row also holds its actions; outline the bubble alone.
    const mark = row.querySelector<HTMLElement>(":scope > .bubble") ?? row;
    mark.classList.remove("search-found");
    void mark.offsetWidth;
    mark.classList.add("search-found");
    setTimeout(() => mark.classList.remove("search-found"), 2100);
    onRevealed?.(reveal.id, false);
  }, [reveal, roomReady, entries]); // eslint-disable-line react-hooks/exhaustive-deps

  // Linked-thread citation jump: scroll to the cited message by `seq:<n>` or `clientMessageId`.
  const citationRevealed = useRef("");
  useEffect(() => {
    if (!citationReveal || citationReveal.id === citationRevealed.current || !roomReady) return;
    citationRevealed.current = citationReveal.id;
    const ref = citationReveal.messageRef;
    if (!ref) {
      onCitationRevealed?.(citationReveal.id, false);
      return;
    }
    const { seq, isOrigin } = resolveThreadCitationSeq(messagesOf(entries), ref);
    const row = seq !== null ? scroller.current?.querySelector<HTMLElement>(`[data-seq="${seq}"]`) : null;
    if (!row) {
      // A sub-thread's link still opened its parent; the reply it came from may just be reverted away.
      onCitationRevealed?.(citationReveal.id, !isOrigin);
      return;
    }
    const calm = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    row.scrollIntoView({ behavior: calm ? "auto" : "smooth", block: "center" });
    const mark = row.querySelector<HTMLElement>(":scope > .bubble") ?? row;
    mark.classList.remove("search-found");
    void mark.offsetWidth;
    mark.classList.add("search-found");
    setTimeout(() => mark.classList.remove("search-found"), 2100);
    onCitationRevealed?.(citationReveal.id, false);
  }, [citationReveal, roomReady, entries]); // eslint-disable-line react-hooks/exhaustive-deps

  /** The quick menu's Resets row for `p`'s provider, when it has granted any. */
  const resetsFor = (p: ParticipantConfig | undefined) => {
    const provider = planProvider(p);
    const state = planStateOf(p);
    if (!provider || !state?.credits || !backend.roomPlanReset || accountOf(p) || gatewayPlan(p)) return null;
    const spend = backend.roomPlanReset;
    return <QuickResets credits={state.credits} windows={state.windows} provider={AGENT_LABEL[provider]} tool={provider} backend={backend} use={(credit, account) =>
      spendOnce(resetKeys.current, provider, credit, (key) => spend(pane.id, provider, credit?.id ?? null, key, account))} />;
  };

  /** The usage card for a chip: context, plan, session tokens, and a way to compact. */
  const usageCard = (p: ParticipantConfig, at?: { left: number; bottom: number } | null) => {
    const fill = contextFill[p.id];
    const provider = planProvider(p);
    const state = planStateOf(p);
    const windows = state?.windows;
    const plan = windows ? planLine(windows, new Date()) : null;
    const account = accountOf(p);
    const left = account ? balances[account.key] : undefined;
    const spent = spendLine(used[p.id], dollars);
    // Bots showing the same figure: one model's own group, or the account's own.
    const sharing = state ? participants.filter((other) => planStateOf(other) === state).length : 0;
    const nowSeconds = Date.now() / 1000;
    const live = windows ? liveWindows(windows, nowSeconds) : [];
    const ctx = contextLevel(fill);
    const totals = used[p.id];
    const cell = (key: string, ring: ReactNode, name: string, value: string, title: string, low = false) => (
      <span key={key} className={low ? "quick-cell usage-low" : "quick-cell"} title={title} role="img" aria-label={title}>
        <span className="quick-cell-icon" aria-hidden="true">{ring}</span>
        <span className="quick-cell-label">{name} <b>{value}</b></span>
      </span>
    );
    const shortWindow = (w: PlanWindow) => w.window_minutes === 300 ? "5h" : w.window_minutes === 10_080 ? "wk" : windowLabel(w);
    return (
      <div ref={at ? cardBox : undefined} className={at ? "usage-card above" : "usage-card"} style={at ? { left: at.left, bottom: at.bottom } : undefined} role="group" aria-label={`Usage for ${p.display_name}`}>
        <div className="quick-strip usage-strip">
          {!makesMedia(p) && cell("ctx", <UsageRing level={ctx} glyph="context" low={isLow(ctx)} />, "ctx", ctx === null ? "—" : `${percent(ctx)}%`, `Context: ${fill ? contextLine(fill) : "Not reported"}`, isLow(ctx))}
          {at === undefined && (account
            ? cell("balance", <UsageRing level={null} glyph="money" />, "", left != null ? dollars(left) : "—", `Balance: ${left != null ? `${dollars(left)} left on this account` : "Not reported"}${spent ? ` · ${spent} in this chat` : ""}`)
            : live.length
              ? live.map((w) => { const level = 1 - Math.min(100, w.used_percent) / 100; return cell(w.name, <UsageRing level={level} glyph={w.window_minutes === 300 || (w.window_minutes ?? 0) < 1440 ? "clock" : "calendar"} low={isLow(level)} />, shortWindow(w), `${percent(level)}%`, `${gatewayPlan(p) ? "Subscription" : "Plan"} · ${windowLabel(w)}: ${percent(level)}% left${w.resets_at != null ? ` · ${resetTooltip(w.resets_at, nowSeconds)}` : ""}`, isLow(level)); })
              : cell("plan", <UsageRing level={provider ? planLevel(windows, nowSeconds) : null} glyph="calendar" />, "plan", plan ? `${percent(planLevel(windows, nowSeconds) ?? 0)}%` : "—", `${gatewayPlan(p) ? "Subscription" : "Plan"}: ${plan ?? "Not reported"}`))}
          <button className="quick-cell usage-compact" onClick={() => { setCard(null); compactChat(); }} disabled={!canCompact} aria-label="Compact now" title="Compact now · Summarize earlier turns so every model starts from the summary">
            <span className="quick-cell-icon" aria-hidden="true"><CompactIcon /></span>
            <span className="quick-cell-label">Compact</span>
          </button>
        </div>
        {at === undefined && provider && sharing > 1 && <p className="usage-note">Shared by all {AGENT_LABEL[provider]} agents in this room</p>}
        <div className="usage-tokens" title={tokenLine(totals)}>
          {totals && totals.turns > 0 ? <>
            <span aria-label="Input tokens"><TokenIcon kind="in" />{totals.input_reported_turns === 0 ? "—" : shortCount(totals.input)}</span>
            <span aria-label="Output tokens"><TokenIcon kind="out" />{totals.output_reported_turns === 0 ? "—" : shortCount(totals.output)}</span>
            <span aria-label="Cached share of input"><TokenIcon kind="cached" />{totals.cached_input == null || !totals.input ? "—" : `${percent(totals.cached_input / totals.input)}%`}</span>
            <span aria-label="Turns"><TokenIcon kind="turns" />{totals.turns}</span>
          </> : <span className="usage-tokens-none">Tokens not reported</span>}
        </div>
      </div>
    );
  };

  // Said only where the choice isn't enforced, which changes what picking it means.
  const accessNote = enforcesAccess(preset) ? "" : "Stated to the model as an instruction. Not enforced.";

  /** Open the full form for a new bot or agent. */
  function openNewForm() {
    details?.show("form");
    if (!byProvider && preset.api?.autoLoad && apiModels.length === 0) loadModels(draft);
    setDraft((d) => {
      const kept = presetOn(d.preset) ? d : emptyDraft(firstPreset, defaults.current.newBotAccess);
      // Switching straight from an edit to a new agent must not carry that agent's roles over.
      const base = editing ? { ...kept, roles: undefined } : kept;
      // A new agent picks its pattern and colour as soon as the form opens, so
      // the preview is the look Save will keep rather than a second draw at save.
      return base.appearance ? base : { ...base, appearance: createAppearance([...identities.current.values()]) };
    });
    setEditing(null);
    setAdding(true);
  }
  // Any other path that opens the new-agent form gets a picker too.
  useEffect(() => {
    if (adding && !editing && !draft.appearance) setDraft((d) => (d.appearance ? d : { ...d, appearance: createAppearance([...identities.current.values()]) }));
  }, [adding, editing, draft.appearance]);
  const addButton = (<button
            className="ghost"
            onClick={() => {
              if (talkOnly) return onChatAddBot?.();
              if (adding) return closeForm(draft.preset);
              openNewForm();
            }}
            disabled={!ready || chatReadOnly || (talkOnly ? !onChatAddBot : !canAdd)}
          >
            {adding ? "Cancel" : profileMode ? "+ New agent" : "+ Add model"}
          </button>);
  // Editing previews the saved look; a new agent previews what openNewForm seeded.
  const formAppearance = draft.appearance ?? (editing ? appearance(editing) : undefined);
  const edited = editing ? participants.find((p) => p.id === editing) : undefined;
  const modelForm = (adding && (
        <form
          className="add-form"
          onSubmit={(e) => {
            e.preventDefault();
            saveParticipant();
          }}
        >
          <div className="wide form-head">
            <button type="button" className="ghost form-back" onClick={() => closeForm(draft.preset)}>← Back</button>
            <p className="form-title">{!editing ? "New agent" : edited ? `Change settings for @${mentionFor(edited)}` : "Change settings"}</p>
          </div>
          <label>
            Name
            <input name="name" value={draft.name} onChange={(e) => set("name", e.target.value)} placeholder="e.g. Opus" autoFocus />
            {draft.name && <span className="hint">{mentionable(draft.name) ? `Mention as @${slug(draft.name)}` : "A name needs a letter or a number."}</span>}
          </label>
          {formAppearance && <div className="appearance-controls">
            <Avatar seed={formAppearance.seed} color={formAppearance.color} />
            <HexColorPicker
              label="Color"
              value={formAppearance.color}
              presets={AGENT_COLORS}
              onChange={(color) => set("appearance", { ...formAppearance, color })}
            />
            <button type="button" className="ghost" onClick={() => set("appearance", { ...createAppearance([...identities.current.values()]), color: formAppearance.color })}>New pattern</button>
          </div>}
          {profileMode && <AgentRolesField variant="cards" value={draft.roles} onChange={(roles) => set("roles", roles)} />}
          <div className="wide provider-field">
            <span className="field-title" id={`provider-title-${pane.id}`}>Provider</span>
            <ProviderGrid
              value={byProvider && preset.api ? draftProvider ? `provider:${draftProvider.id}` : draft.baseUrl ? "own" : "" : draft.preset}
              onPick={(key) => { const item = apiProviders.list?.find((p) => key === `provider:${p.id}`); if (item) pickProvider(item); else if (key !== "own") choosePreset(key as PresetKey); }}
              onAdd={byProvider ? () => setProviderDialog({ on: backend }) : undefined}
              others={byProvider ? [
                ...(apiProviders.list ?? []).map((item) => ({ key: `provider:${item.id}`, label: item.name, logo: providerLogoFor(item.baseUrl) ?? "api", hint: lacksKey(item) ? "Needs a key" : providerHost(item.baseUrl), warn: lacksKey(item), installed: true, enabled: true })),
                ...(preset.api && draft.baseUrl && apiProviders.list && !draftProvider ? [{ key: "own", label: providerHost(draft.baseUrl) || draft.baseUrl, logo: providerLogoFor(draft.baseUrl) ?? "api", hint: "Only this agent", installed: true, enabled: true }] : []),
              ] : undefined}
              options={PRESETS.filter((p) => !(byProvider && p.api) && (providerEnabled(p.key, disabledProviders) || (editing && p.key === draft.preset))).map((p) => ({
                key: p.key,
                label: p.label.replace(/ \(.*\)$/, ""),
                hint: p.agent ? { claude_code: "Anthropic", codex: "OpenAI", gemini: "Google" }[p.agent.tool as "claude_code" | "codex" | "gemini"] ?? "xAI" : p.key === "deepseek" ? "DeepSeek API" : p.key === "ollama" ? "Runs on this machine" : p.key === "api" ? "Any OpenAI-style server" : p.key === "command" ? "Your own script" : "Canned replies for testing",
                installed: installed(p),
                enabled: true,
              }))}
            />
          </div>
          {preset.agent && (
            <div className="wide model-field">
              <span className="field-title">Model</span>
              <ModelSearchList
                key={`model:${draft.preset}:${editing ?? "new"}`}
                value={draft.model}
                onChange={setAgentModel}
                groups={modelChoices}
                emptyLabel={`Default (whatever ${preset.label} is set to)`}
                modelNote={chosenModel?.note || undefined}
              />
            </div>
          )}
          {byProvider && apiProviders.error && <p className="wide form-error" role="alert">Could not read the API providers. {apiProviders.error} <button type="button" className="ghost sm" onClick={apiProviders.reload}>Retry</button></p>}
          {byProvider && preset.api && draft.baseUrl && (
            <div className="wide model-field">
              <span className="field-title">Model</span>
              <ModelSearchList
                key={`model:${modelSource}:${editing ?? "new"}`}
                value={draft.model}
                onChange={setApiModel}
                groups={apiGroups.map((g) => ({ label: g.label, options: g.models.map((m) => ({ value: m.id, text: m.label && m.label !== m.id ? `${m.id}  ·  ${m.label}` : m.id })) }))}
                modelNote={modelNote || undefined}
              />
            </div>
          )}
          {!byProvider && preset.api && (
            <>
              <label>
                Base URL
                <input name="base-url" value={draft.baseUrl} onChange={(e) => setBaseUrl(e.target.value)} placeholder="e.g. https://api.example.com/v1" />
              </label>
              <label>
                Model
                <span className="row">
                  <input name="model" list={`models-${pane.id}`} value={draft.model} onChange={(e) => setApiModel(e.target.value)} placeholder="e.g. llama3" />
                  <button type="button" className="ghost" onClick={() => loadModels(draft)}>
                    List models
                  </button>
                </span>
                <datalist id={`models-${pane.id}`}>
                  {apiGroups.flatMap((g) => g.models).map((m) => (
                    <option key={m.id} value={m.id}>{m.label ?? undefined}</option>
                  ))}
                </datalist>
                {modelNote && <span className="hint">{modelNote}</span>}
              </label>
              {preset.api.key && (
                <div className="key-field">
                <label>
                  API key
                  <input name="api-key" type="password" autoComplete="off" spellCheck={false} value={draft.apiKey ?? ""} onChange={(e) => set("apiKey", e.target.value)} placeholder={keyState === "saved" ? "Saved. Paste a new key to replace it" : keyState === "environment" ? "Found in the environment. Paste one to save it" : "Paste your API key"} />
                  <span className="hint">{keyNote(keyState, keyOf(draft))}</span>
                </label>
                <details className="key-name">
                  <summary>Key name</summary>
                  <div className="key-name-body">
                  <input name="key-env" aria-label="Key name" value={draft.keyEnv} onChange={(e) => set("keyEnv", e.target.value.toUpperCase().replace(/[^A-Z0-9_]/g, ""))} placeholder={keyOf({ ...draft, keyEnv: "" }) || "e.g. MY_PROVIDER_API_KEY"} />
                  <span className="hint">Agents that share a name share one key. An environment variable with this name also works.</span>
                  </div>
                </details>
                </div>
              )}
            </>
          )}
          {draft.preset === "command" && (
            <label className="wide">
              Command
              <input name="command" value={draft.command} onChange={(e) => set("command", e.target.value)} placeholder="e.g. mytool --print" />
              <span className="hint">Runs once per turn in the workspace folder. The conversation is written to its standard input and its output becomes the reply. Deck can’t see what the command does, so it can’t ask you before a trade.</span>
            </label>
          )}
          {preset.efforts.length > 0 && (
            <div className="wide effort-field">
              <span className="field-title">Reasoning effort</span>
              {efforts.length > 0 ? (
                <Segmented
                  label="Reasoning effort"
                  name="effort"
                  value={draft.effort}
                  onChange={(level) => set("effort", level.trim().toLowerCase())}
                  options={[{ value: "", text: chosenApiModel?.default_effort ? `Default (${effortLabel(chosenApiModel.default_effort)})` : "Default" }, ...efforts.map((level) => ({ value: level, text: effortLabel(level) }))]}
                />
              ) : (
                <span className="hint">Not available for this model</span>
              )}
            </div>
          )}
          {speedAvailable && (
            <div className="wide effort-field">
              <span className="field-title">Speed</span>
              <Segmented
                label="Speed"
                name="speed"
                value={draft.speed ?? ""}
                onChange={(speed) => set("speed", speed)}
                options={SPEED_OPTIONS}
              />
            </div>
          )}
          {talkOnly ? <div className="wide access-field">Access · Talk only</div> : draft.preset !== "scripted" && (
            <div className="wide access-field">
              <span className="field-title">Access</span>
              <Segmented
                label="Access"
                name="access"
                value={draft.access}
                onChange={(v) => set("access", v as Access)}
                options={[
                  { value: "read", text: "Read only" },
                  ...(asksFirst(preset) ? [{ value: "ask", text: "Ask first" } as const] : []),
                  { value: "edits", text: "Can edit files" },
                  { value: "full", text: "Full access" },
                ]}
              />
              {accessNote && <span className="hint">{accessNote}</span>}
            </div>
          )}
          <label className="voice-field">
            Voice
            <span className="voice-pick">
              <select name="voice" value={draft.voice ?? ""} onChange={(e) => set("voice", e.target.value)}>
                <option value="">Default · {voiceLabel(defaultVoiceOf(voiceConfig))}</option>
                {[...new Set([...(draft.voice ? [draft.voice] : []), ...CALL_VOICES])].map((v) => (
                  <option key={v} value={v}>{voiceLabel(v)}</option>
                ))}
              </select>
              <VoiceSampleButton voice={draft.voice || defaultVoiceOf(voiceConfig)} />
            </span>
          </label>
          <PersonaDraft
            key={`persona:${editing ?? "new"}`}
            writers={personaWriters(
              PRESETS.flatMap((p) => p.agent ? [{ key: p.key, label: p.label.replace(/ \(.*\)$/, ""), tool: p.agent.tool, installed: installed(p) }] : []),
              profiles, disabledProviders, byProvider)}
            preset={draft.preset}
            taken={[...new Set([...profiles, ...participants].filter((p) => p.id !== editing).map((p) => p.display_name))]}
            form={{ name: draft.name, persona: draft.persona }}
            onApply={(next) => setDraft((d) => ({ ...d, name: next.name, persona: next.persona }))}
            onIdea={(persona) => setDraft((d) => ({ ...d, persona }))}
            write={(writer, idea, taken) => backend.personaDraft(writer, idea, taken)}
          />
          {formError && <p className="form-error">{formError}</p>}
          <div className="form-foot">
            <button className="primary" type="submit">
              {editing ? "Save changes" : profileMode ? "Save agent" : "Add to chat"}
            </button>
            <button type="button" className="ghost" onClick={() => closeForm(draft.preset)}>
              Cancel
            </button>
          </div>
        </form>
      ));
  const freezeDraft = async (): Promise<boolean> => {
    let ready: Draft;
    try {
      ready = await withKey(draft);
    } catch (error) {
      setFormError(error instanceof Error ? error.message : String(error));
      return false;
    }
    const built = draftToConfig(ready);
    if (typeof built === "string") {
      setFormError(built);
      return false;
    }
    const taken = [...identities.current.values(), ...queuedBots.flatMap((d) => (d.appearance ? [d.appearance] : []))];
    setQueuedBots((list) => [...list, { ...ready, apiKey: "", appearance: ready.appearance ?? createAppearance(taken) }]);
    setFormError("");
    return true;
  };

  const anotherBot = async () => {
    if (editorOpen && !(await freezeDraft())) return;
    setQuickPersonaId((id) => id + 1);
    nameTouched.current = false;
    setDraft((d) => ({ ...emptyDraft(d.preset, d.access), ...(byProvider ? { baseUrl: d.baseUrl, keyEnv: d.keyEnv } : {}) }));
    setEditorOpen(true);
  };

  const openRow = async (index: number) => {
    const row = queuedBots[index];
    if (!row) return;
    if (editorOpen && !(await freezeDraft())) return;
    setQuickPersonaId((id) => id + 1);
    setQueuedBots((list) => list.filter((d) => d !== row));
    nameTouched.current = true;
    setDraft(row);
    setEditorOpen(true);
    setFormError("");
  };

  const removeRow = (index: number) => setQueuedBots((list) => list.filter((_, i) => i !== index));

  const togglePicked = (id: string) => setPickedAgents((old) => {
    const next = new Set(old);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    return next;
  });

  const savedToAdd = availableProfiles.filter((p) => pickedAgents.has(p.id) && !participants.some((own) => own.id === p.id));
  const batchTotal = savedToAdd.length + queuedBots.length + (editorOpen ? 1 : 0);
  /** Names of the new bots in the batch: queued rows, then the open editor. */
  const newNames = [...queuedBots.map((d) => d.name), ...(editorOpen ? [draft.name] : [])];
  const submitBatch = async (): Promise<boolean> => {
    setFormError("");
    if (remoteWorker && (!workerPicker?.current(backend, pane) || membersBlocked || ownerProfiles === undefined)) return false;
    if (editorOpen && !presetOn(draft.preset)) {
      setFormError("This provider is disabled. Enable it in Providers to add an agent.");
      return false;
    }
    const saved = savedToAdd;
    let rows = queuedBots;
    const offRow = rows.find((d) => !presetOn(d.preset));
    if (offRow) {
      setFormError(`${offRow.name.trim() || "New agent"}: this provider is disabled. Enable it in Providers or remove the agent.`);
      return false;
    }
    if (editorOpen) {
      let ready: Draft;
      try {
        ready = await withKey(draft);
      } catch (error) {
        setFormError(error instanceof Error ? error.message : String(error));
        return false;
      }
      rows = [...rows, { ...ready, apiKey: "" }];
    }
    const taken = [...identities.current.values()];
    const fresh: ParticipantConfig[] = [];
    for (let i = 0; i < rows.length; i++) {
      const built = draftToConfig(rows[i]);
      if (typeof built === "string") {
        setFormError(`${rows[i].name.trim() || "New agent"}: ${built}`);
        return false;
      }
      const look = built.appearance ?? createAppearance(taken);
      taken.push(look);
      fresh.push({ ...built, appearance: look });
    }
    const items = [...saved, ...fresh].map(profile => teammate(pane, profile));
    const problem = membersBlocked ?? items.map(profile => teammateBlock(pane, profile)).find(Boolean);
    if (problem) { setFormError(problem); return false; }
    if (items.length === 0) return false;
    const checked = checkBatch(items, { others: participants, agents: workerPicker ? saved : profiles });
    if ("error" in checked) {
      if (checked.index < saved.length) {
        notify(checked.error, "error");
      } else {
        setFormError(checked.error);
      }
      return false;
    }
    if (workerPicker && !(await workerPicker.verify(ownerProfiles ?? null, saved))) {
      if (workerPicker.current()) setFormError("The saved agents changed or couldn’t be checked. Reopen Add agent to try again.");
      return false;
    }
    const result = await addInOrder(checked.ok, workerPicker?.add ?? ((config) => backend.roomAddParticipant(pane.id, config)));
    if (workerPicker && !workerPicker.current()) return false;
    setParticipants((list) => [...list, ...result.added.filter((c) => !list.some((p) => p.id === c.id))]);
    for (const c of result.added) {
      if (c.backend.kind === "agent" && c.backend.model && !ownerProfiles?.profiles.some(p => p.id === c.id)) {
        rememberModel(c.backend.tool, c.backend.model);
      }
    }
    if (result.failed) {
      const split = splitAdded(result.added.length, saved.length);
      setPickedAgents((old) => {
        const next = new Set(old);
        for (const c of result.added) next.delete(c.id);
        return next;
      });
      setQueuedBots(rows.slice(split.rows));
      setEditorOpen(false);
      setFormError(`Added ${result.added.length}. Could not add ${checked.ok[result.failed.index].display_name}: ${result.failed.error}`);
      return false;
    }
    return true;
  };
  /** Saved agents not already in this thread, offered as tiles in the add menu. */
  const pickableAgents = availableProfiles.filter((p) => !participants.some((own) => own.id === p.id));
  const profileGroups = remoteWorker ? [
    { label: hostConnection.name, rows: pickableAgents.filter(p => ownerProfiles?.profiles.includes(p)) },
    { label: LOCAL_HOST_NAME, rows: pickableAgents.filter(p => !ownerProfiles?.profiles.includes(p)) },
  ] : [{ label: "Saved agents", rows: pickableAgents }];
  const openQuickAdd = (where: "dock" | "details", opener?: HTMLElement) => {
    if (talkOnly) return onChatAddBot?.();
    if (quickAdd === where) return setQuickAdd(null);
    const picker = remoteWorker ? openWorkerPicker(backend, pane) : null;
    if (remoteWorker && (!picker || membersBlocked)) return;
    setWorkerPicker(picker);
    setOwnerProfiles(undefined);
    setAddingCrew(false);
    quickAddOpener.current = opener ?? null;
    nameTouched.current = false;
    setPickedAgents(new Set());
    setQueuedBots([]);
    setQuickPersonaId((id) => id + 1);
    // Saved agents to pick: start with no new bot. None: start with one open.
    if (picker) setEditorOpen(false);
    else setEditorOpen(pickableAgents.length === 0);
    setEditing(null);
    setAdding(false);
    setFormError("");
    const start = providerEnabled(draft.preset, disabledProviders) && installed(preset) && !(byProvider && preset.api) ? draft.preset : firstPreset;
    setDraft({ ...emptyDraft(start), access: pane.assistantTaskMode === "read_only" ? "read" : draft.access });
    const startPreset = PRESETS.find((p) => p.key === start);
    if (!picker && startPreset?.api?.autoLoad) loadModels({ ...emptyDraft(start), keyEnv: startPreset.api.key ? keyNameFor(startPreset.api.baseUrl) : "" });
    setQuickAdd(where);
  };
  /** The quick menu's tools: every installed coding agent beside the machine's providers, or three with local models last. */
  const quickTools = availablePresets.filter((p) => (p.agent && installed(p)) || p.key === "ollama").slice(0, byProvider ? undefined : 3);
  const quickAddMenu = (
    <form ref={quickAddForm} className="quick-add" role="dialog" aria-label="Add an agent" onSubmit={async (e) => {
      e.preventDefault();
      if (addingCrew) return;
      if (workerPicker) setAddingCrew(true);
      try {
        if (await submitBatch()) { closeForm(draft.preset); setQuickAdd(null); }
      } finally {
        if (workerPicker?.current()) setAddingCrew(false);
      }
    }}>
      <header className="quick-add-head">
        <h3>Who's in this thread?</h3>
        <p>{worker ? teammateHint(pane) : "Pick saved agents, or set up new ones below."}</p>
        <button type="button" className="quick-add-close" aria-label="Close menu" onClick={() => setQuickAdd(null)}>×</button>
      </header>
      <div className="quick-add-scroll">
      {workerPicker && !ownerProfiles && <p role="status" className="muted">{ownerProfiles === undefined
        ? `Loading agents from ${hostConnection.name}…`
        : `Couldn’t load agents from ${hostConnection.name}. Reopen Add agent to try again.`}</p>}
      {profileGroups.map(({ label, rows }, index) => rows.length > 0 && <Fragment key={index}>
        <div className="quick-add-section"><span className="quick-add-label">{label}</span><span className="quick-add-count">{rows.filter(p => pickedAgents.has(p.id)).length} picked</span></div>
        <div className="quick-add-saved">
          {rows.map((p) => {
            const look = p.appearance ?? legacyAppearance(p.id);
            return (
              <AgentTile key={p.id} name={p.display_name} seed={look.seed} color={look.color} picked={pickedAgents.has(p.id)} onToggle={() => togglePicked(p.id)} />
            );
          })}
        </div>
      </Fragment>)}
      <div className="quick-add-section"><span className="quick-add-label">New agents</span><span className="quick-add-count">Up to {MAX_NEW_BOTS}</span></div>
      {queuedBots.map((d, i) => (
        <div className="quick-add-row" key={`${d.name}-${i}`}>
          <button type="button" className="quick-add-row-open" title="Edit this agent" onClick={() => openRow(i)}>
            <span className="quick-add-face" aria-hidden="true">{(d.name.trim()[0] ?? "?").toUpperCase()}</span>
            <span className="quick-add-row-text">{(byProvider && d.baseUrl ? providerFor(d)?.name : undefined) ?? PRESETS.find((p) => p.key === d.preset)?.label.replace(/\s*\(.*\)$/, "") ?? d.preset} · {d.name} · {d.effort ? effortLabel(d.effort) : "Default"} · {accessLabel(d.access)}</span>
          </button>
          <button type="button" className="quick-add-row-x" aria-label={`Remove ${d.name}`} onClick={() => removeRow(i)}>×</button>
        </div>
      ))}
      {editorOpen && (<div className="quick-add-editor">
        <button type="button" className="quick-add-row-x quick-add-editor-x" aria-label="Remove this agent" onClick={() => { setEditorOpen(false); setFormError(""); }}>×</button>
      <div className="quick-add-tools" role="radiogroup" aria-label="Tool">
        {quickTools.map((p) => (
          <button type="button" role="radio" aria-checked={draft.preset === p.key} key={p.key} className={draft.preset === p.key ? "qa-tool on" : "qa-tool"} title={p.label} onClick={() => choosePreset(p.key)}>
            <ProviderLogo preset={p.key} label={`${p.label} logo`} />
            <span>{p.label.replace(/\s*\(.*\)$/, "")}</span>
          </button>
        ))}
        {byProvider && apiProviders.list?.map((item) => {
          const on = draftProvider?.id === item.id;
          return (
            <button type="button" role="radio" aria-checked={on} key={item.id} className={on ? "qa-tool on" : "qa-tool"} title={lacksKey(item) ? `${item.name} needs a key` : item.name} onClick={() => pickProvider(item)}>
              <ProviderLogo preset={providerLogoFor(item.baseUrl) ?? "api"} label={`${item.name} logo`} />
              <span>{item.name}</span>
            </button>
          );
        })}
        <button type="button" className="qa-more" title="Open the full new-agent form" onClick={() => { setQuickAdd(null); openNewForm(); }}>More…</button>
      </div>
      <div className="quick-add-grid">
        <label>Model
          {preset.agent ? (
            <select name="quick-model" value={modelChoices.some((g) => g.options.some((o) => o.value === draft.model)) || draft.model === "" ? draft.model : "__custom__"} onChange={(e) => setAgentModel(e.target.value === "__custom__" ? draft.model : e.target.value)} title={draft.model || "Default"}>
              <option value="">Default</option>
              {draft.model !== "" && !modelChoices.some((g) => g.options.some((o) => o.value === draft.model)) && (
                <option value="__custom__">{draft.model} · typed</option>
              )}
              {modelChoices.filter((g) => g.options.length > 0).map((g) => (
                <optgroup key={g.label || "ungrouped"} label={g.label || undefined}>
                  {g.options.map((o) => (
                    <option key={o.value} value={o.value}>{o.text} · {versionBadge(o.value) === "pins version" ? "pins" : "live"}</option>
                  ))}
                </optgroup>
              ))}
            </select>
          ) : (
            <><input name="quick-model" list={`quick-models-${pane.id}`} value={draft.model} onChange={(e) => setApiModel(e.target.value)} placeholder="e.g. llama3" />
              <datalist id={`quick-models-${pane.id}`}>{apiGroups.flatMap((g) => g.models).map((m) => <option key={m.id} value={m.id}>{m.label ?? undefined}</option>)}</datalist></>
          )}
        </label>
        <label>Access
          <select name="quick-access" value={draft.access} onChange={(e) => set("access", e.target.value as Access)}>
            <option value="read">Read only</option>
            {asksFirst(preset) && <option value="ask">Ask first</option>}
            <option value="edits">Can edit files</option>
            <option value="full">Full access</option>
          </select>
        </label>
      </div>
      <div className="quick-add-grid">
        <label>Effort
          {efforts.length > 0 ? (
            <select name="quick-effort" value={draft.effort} onChange={(e) => set("effort", e.target.value)}>
              <option value="">
                {chosenApiModel?.default_effort
                  ? `Default (${effortLabel(chosenApiModel.default_effort)})`
                  : "Default"}
              </option>
              {efforts.map((level) => (
                <option key={level} value={level}>
                  {effortLabel(level)}
                </option>
              ))}
            </select>
          ) : (
            <span className="hint">This model has no effort setting.</span>
          )}
        </label>
        <label>Name
          <input name="quick-name" value={draft.name} onChange={(e) => { nameTouched.current = true; set("name", e.target.value); }} placeholder="e.g. Opus" />
          {draft.name && <span className="hint">{mentionable(draft.name) ? `Mention as @${slug(draft.name)}` : "A name needs a letter or a number."}</span>}
        </label>
      </div>
      {byProvider && preset.api && modelNote && <span className="hint" role="status">{modelNote}</span>}
      {!byProvider && preset.api && (
        <>
          <label>Base URL
            <input name="quick-base-url" value={draft.baseUrl} onChange={(e) => setBaseUrl(e.target.value)} placeholder="e.g. https://api.example.com/v1" />
          </label>
          {preset.api.key && (
            <label>API key
              <input name="quick-api-key" type="password" autoComplete="off" spellCheck={false} value={draft.apiKey ?? ""} onChange={(e) => set("apiKey", e.target.value)} placeholder="Paste your API key" />
              <span className="hint">{keyNote(keyState, keyOf(draft))}</span>
            </label>
          )}
          <label>Key name
            <input name="quick-key-env" value={draft.keyEnv} onChange={(e) => set("keyEnv", e.target.value.toUpperCase().replace(/[^A-Z0-9_]/g, ""))} placeholder={keyOf({ ...draft, keyEnv: "" }) || "e.g. MY_PROVIDER_API_KEY"} />
          </label>
        </>
      )}
      <PersonaDraft
        key={`quick-persona:${quickPersonaId}`}
        writers={personaWriters(
          PRESETS.flatMap((p) => p.agent ? [{ key: p.key, label: p.label.replace(/ \(.*\)$/, ""), tool: p.agent.tool, installed: installed(p) }] : []),
          profiles, disabledProviders, byProvider)}
        preset={draft.preset}
        taken={[...new Set([...profiles.map((p) => p.display_name), ...participants.map((p) => p.display_name), ...queuedBots.map((d) => d.name)])]}
        form={{ name: draft.name, persona: draft.persona }}
        onApply={(next) => { nameTouched.current = true; setDraft((d) => ({ ...d, name: next.name, persona: next.persona })); }}
        onIdea={(persona) => setDraft((d) => ({ ...d, persona }))}
        write={(writer, idea, taken) => backend.personaDraft(writer, idea, taken)}
      />
      </div>)}
        <button type="button" className="ghost quick-add-another" disabled={queuedBots.length + (editorOpen ? 1 : 0) >= MAX_NEW_BOTS} title={`Up to ${MAX_NEW_BOTS} new agents at a time`} onClick={anotherBot}>+ Another agent</button>
      </div>{/* end quick-add-scroll */}
      <div className="quick-add-foot">
        <span className="quick-add-faces" aria-hidden="true">
          {savedToAdd.map((p) => { const look = p.appearance ?? legacyAppearance(p.id); return <Avatar key={p.id} seed={look.seed} color={look.color} size="sm" />; })}
          {newNames.map((name, i) => <span key={`new-${i}`} className="quick-add-face">{(name.trim()[0] ?? "?").toUpperCase()}</span>)}
        </span>
        <span className="quick-add-say">{!formError && lineupText([...savedToAdd.map((p) => p.display_name), ...newNames])}<span role="status">{formError && <span className="form-error">{formError}</span>}</span></span>
        <button type="button" className="ghost" onClick={() => { setQuickAdd(null); openNewForm(); }}>More options</button>
        <button className="primary" type="submit" disabled={batchTotal === 0 || addingCrew || (remoteWorker && ownerProfiles === undefined)}>{batchLabel(batchTotal)}</button>
      </div>
    </form>
  );
  const quickAddButton = (where: "details", primary: boolean) => (
    <span className={`quick-add-wrap ${where}`}>
      <button className={primary ? "primary" : "ghost"} disabled={!ready || !!membersBlocked || noAddChoices} title={membersBlocked} aria-haspopup="dialog" aria-expanded={quickAdd === where} onClick={(e) => openQuickAdd(where, e.currentTarget)}>+ Add agent</button>
      {quickAdd === where && quickAddMenu}
    </span>
  );
  const roomControls = (<div className="chat-options">
          <label>
            Who answers
            <select disabled={!ready || busy} value={options.policy} onChange={(e) => changeOptions({ ...options, policy: e.target.value as TurnPolicy })}>
              {REPLY_POLICIES.map(choice => <option key={choice.value} value={choice.value}>{choice.label}</option>)}
            </select>
          </label>
          <div className="stepper-field" title="How many rounds of models answering each other are allowed after one of your messages. Step past 10 for unlimited (∞), which runs until you press Stop.">
            <span id={`rounds-${pane.id}`}>Agent-to-agent rounds</span>
            <span className="stepper">
              <button type="button" aria-label="Fewer rounds" disabled={!ready || busy || (options.max_bot_hops !== null && options.max_bot_hops <= 0)} onClick={() => changeOptions({ ...options, max_bot_hops: options.max_bot_hops === null ? 10 : Math.max(0, options.max_bot_hops - 1) })}>−</button>
              {options.max_bot_hops === null
                ? <output aria-labelledby={`rounds-${pane.id}`}>∞</output>
                : <input
                  type="number"
                  min={0}
                  max={10}
                  aria-labelledby={`rounds-${pane.id}`}
                  value={options.max_bot_hops}
                  disabled={!ready || busy}
                  onChange={(e) => changeOptions({ ...options, max_bot_hops: Math.max(0, Math.min(10, Number(e.target.value) || 0)) })}
                />}
              <button type="button" aria-label="More rounds" disabled={!ready || busy || options.max_bot_hops === null} onClick={() => changeOptions({ ...options, max_bot_hops: options.max_bot_hops !== null && options.max_bot_hops >= 10 ? null : (options.max_bot_hops ?? 0) + 1 })}>+</button>
            </span>
          </div>
          <label>
            Ask before interrupting
            <select value={steerChoice} onChange={(e) => chooseSteer(e.target.value as ThreadSteer)}>
              <option value="global">Use Settings ({confirmSteer ? "ask" : "don't ask"})</option>
              <option value="ask">Always ask</option>
              <option value="never">Never ask</option>
            </select>
          </label>
        </div>);
  const pinControls = (pins.length > 0 ? <details className="pins" aria-label="Pinned for every model">
        <summary className="pins-label">Pinned <span>({pins.length})</span></summary>
        <div className="pins-list">
        {pins.map((pin, index) => <div className="pin" key={pin}>
          {pinSource(pin) !== null ? <button className="pin-text pin-jump" title={pinText(pin)} onClick={() => jumpToMessage(pinSource(pin)!)}>{pinText(pin)}</button> : <span className="pin-text" title={pin}>{pin}</span>}
          <button className="icon small" aria-label={`Unpin ${pin}`} disabled={unpinning || chatReadOnly} onClick={() => changePin({ kind: "unpin", index })}>×</button>
        </div>)}
        </div>
      </details> : <p className="muted">No pinned responses. Use the pin icon on a model response.</p>);
  /** A small labelled bar for a context or plan reading. */
  const meter = (name: string, level: number | null) => level === null ? null : <span className="bot-meter" title={name === "ctx" ? "Context left" : "Plan left"}>
    {name}<span className="bot-meter-track" aria-hidden="true"><span style={{ width: `${percent(level)}%` }} className={isLow(level) ? "low" : undefined} /></span>
    {percent(level)}%{isLow(level) && <span className="usage-low"> low</span>}
  </span>;
  const botControls = <>{copiesUnderOriginals(participants).map(p => {
    const levels = levelsFor(p.id);
    // A copy sits under its original with one ✕: it has no settings of its own to edit or save.
    const copyOf = copyOriginalId(p.id);
    const watchingBg = !working[p.id] && bgByBot.has(p.id);
    if (!worker && copyOf && participants.some(o => o.id === copyOf)) return <article className="details-bot details-bot-child" key={p.id}>
      <div className="details-bot-row">
        <Avatar seed={appearance(p.id).seed} color={color(p.id)} levels={levels} refills={refillsFor(p.id)} working={(Boolean(working[p.id]) || watchingBg) && !asks[p.id]?.length} />
        <div className="details-bot-copy">
          <strong style={{ "--agent-color": color(p.id) } as CSSProperties}>{p.display_name}</strong>
          <span className="muted">{working[p.id] ? "working" : watchingBg ? "watching" : "idle"} · copy of {agentName(copyOf)}</span>
        </div>
        <button className="icon small" disabled={dismissing === p.id || chatReadOnly} aria-label={`Dismiss ${p.display_name}`} title={working[p.id] || watchingBg ? `Stop ${p.display_name} and dismiss it. Its branch and folder stay.` : `Dismiss ${p.display_name}. Its branch and folder stay.`} onClick={() => void dismissCopy(p)}>✕</button>
      </div>
    </article>;
    return <article className="details-bot" key={p.id}>
      <div className="details-bot-row">
        <Avatar seed={appearance(p.id).seed} color={color(p.id)} levels={levels} refills={refillsFor(p.id)} working={(Boolean(working[p.id]) || watchingBg) && !asks[p.id]?.length} />
        <div className="details-bot-copy">
          <strong style={{ "--agent-color": color(p.id) } as CSSProperties}>{p.display_name}</strong>
          <span className="muted">{chipDescription(p, ALL_PARTS).replace(" · asks first", "")} · {accessLabel(p.access)}</span>
          {(levels.context !== null || levels.plan !== null) && <span className="bot-meters">{meter("ctx", levels.context)}{meter("plan", levels.plan)}</span>}
        </div>
        <span className="pane-menu-wrap">
          <button className="icon small" aria-label={`Actions for ${p.display_name}`} aria-haspopup="menu" aria-expanded={botMenu === p.id} onClick={() => setBotMenu(open => open === p.id ? null : p.id)}>⋯</button>
          {botMenu === p.id && <span className="pane-menu" role="menu">
            <button role="menuitem" disabled={busy} aria-label={`Change settings for ${p.display_name}`} onClick={() => { setBotMenu(null); details?.show("form"); startEditing(p); }}>Edit</button>
            <button role="menuitem" disabled={busy} aria-label={`Save ${p.display_name} to Agents`} onClick={() => { setBotMenu(null); const saved = savedToAgents(profiles, p); if ("error" in saved) notify(saved.error, "error"); else onProfilesChange(saved.profiles); }}>Save to Agents</button>
            <span className="pane-menu-sep" role="separator" />
            <button role="menuitem" className="danger-text" disabled={!!removalBlock(p.id) || Boolean(working[p.id])} title={removalBlock(p.id) ?? (working[p.id] ? "Stop this agent before removing it." : undefined)} aria-label={`Remove ${p.display_name}`} onClick={() => { setBotMenu(null); removeParticipant(p.id); }}>Remove</button>
          </span>}
        </span>
      </div>
      <details className="details-bot-usage"><summary>Usage</summary>{usageCard(p)}</details>
    </article>;
  })}{adding && !editing ? addButton : quickAddButton("details", false)}</>;
  /** Take an Always allow back. The bot asks again next time. */
  const forgetRule = (rule: AllowedRule) => backend.roomForgetAllowed(pane.id, rule)
    .then(() => setRemovedNote(removedLine(agentName(rule.by))))
    .catch((error) => notify(`Could not remove it: ${String(error)}`, "error"));
  const allowedList = <>
    {allowed.length === 0
      ? <p className="muted allowed-empty">Nothing yet. Choose Always allow on an approval card and it shows here, so you can take it back.</p>
      : <ul className="allowed-list" aria-label="Always allowed">
        {allowed.map((rule) => <li key={`${rule.by}\u001f${rule.kind}\u001f${rule.what}`}>
          <span className="allowed-copy">
            <strong style={{ "--agent-color": color(rule.by) } as CSSProperties}>{agentName(rule.by)}</strong>
            <span className={`allowed-what${rule.kind === "command" || rule.kind === "tool" ? " mono" : ""}`} title={rule.what}>{describeRule(rule)}</span>
            <span className="allowed-when">{allowedLine(rule, new Date())}</span>
          </span>
          <button className="ghost small" aria-label={`Stop always allowing ${describeRule(rule)} for ${agentName(rule.by)}`} onClick={() => void forgetRule(rule)}>Remove</button>
        </li>)}
      </ul>}
    {removedNote && <p className="allowed-removed" role="status"><span aria-hidden="true">✓</span>{removedNote}</p>}
  </>;
  const newArtifacts = unseenArtifacts > 0 && !liveView;
  const runnerPill = profileMode || talkOnly || !onOpenRunnerControls ? null : runnerHeaderPill(runner);
  // Labels hide on a crowded top line, so each button names itself for screen readers.
  const threadCounts = (
    <div className="thread-counts">
      {runnerPill && <button type="button" className={`ghost small runner-pill ${runnerPill.tone}`} title={`Open this thread's ${runner!.kind}`} onClick={() => onOpenRunnerControls?.(runner!.kind)}>{runnerPill.label}</button>}
      {artifacts.artifacts.length > 0 && <button key={artifactGlow || undefined} className={`ghost small${liveView ? " on" : ""}${artifactGlow ? " artifact-glow" : ""}`} aria-pressed={liveView !== null} aria-label={`Artifacts · ${artifacts.artifacts.length}${newArtifacts ? `, ${unseenArtifacts} new` : ""}`} title="Artifacts" onClick={toggleArtifacts}>
        <ArtifactsIcon /><span className="count-label">Artifacts · </span>{artifacts.artifacts.length}{newArtifacts && <span className="new-dot" aria-hidden="true" />}
      </button>}
      {!profileMode && cwd && <GitChangesMenu key={`${pane.id}:${cwd}:${backend.host?.id ?? "local"}`} backend={backend} room={pane.id} cwd={cwd} active={focused} ready={ready} revision={changes.length + messagesOf(entries).length} request={gitMenuRequest} target={gitCardTarget} canOpen={true} onOpen={() => { if (latestGitSeq !== null) openGitCard(latestGitSeq, null); else openStandaloneGitCard(); }} onClose={closeGitCard} onWorktrees={onWorktrees} onChanged={() => { if (showChangesRef.current) loadDiff(); }} onReceipt={setReceiptSeq} branchActions={gitCardBranchActions(gitCardSeq, latestGitSeq)} onReview={() => { setTurnPaths(null); setFocusPath(null); details?.show("changes"); loadDiff(); }} />}
    </div>
  );
  // The bots sit in their own row under the message box.
  /** The bots the message goes to, as the room last answered. */
  const lit = new Set(serverTargets);
  const botChips = (
    <div ref={chipRow} data-chip-style={chipParts.style ?? "classic"} className={`chips composer-bots${folded ? " folded" : ""}`}>
      {participants.map((p) => {
        const levels = levelsFor(p.id);
        const shown = levelsShown(levels, chipParts, isLow);
        const hold = hostHoldsEnabled ? hostHolds[p.id] : undefined;
        const queueCount = queued.filter(item => item.to.includes(p.id)).length + (hold?.queue.length ?? 0);
        const chipAccess = talkOnly ? "Talk only" : { read: 'Read-only', ask: 'Ask', edits: 'Edit', full: 'Full' }[p.access];
        const hasAccess = p.backend.kind === 'agent' || p.backend.kind === 'open_ai_compatible';
        const accessSummary = hasAccess ? ` · Access: ${chipAccess}${pendingSettings[p.id] ? ' · after this reply' : ''}` : '';
        const paused = !!hold || turnQueue.isParticipantHalted(p.id);
        const turn = working[p.id];
        const watchingBg = !turn && bgByBot.has(p.id);
        const phase = paused ? "paused" : turn ? turn.phase : watchingBg ? "tool" : "idle";
        const phaseWord = paused ? "paused" : turn ? turn.phase : watchingBg ? "watching" : "idle";
        const stateLabel = `${p.display_name}: ${phaseWord}${isLow(levels.context) ? ", context low" : ""}${isLow(levels.plan) ? ", plan low" : ""}${queueCount ? `, ${queueCount} queued` : ""}${editor === p.id ? ", editing" : ""}${lit.has(p.id) ? ", gets your message" : ""}`;
        return (
        <span
          className="chip-wrap"
          key={p.id}
          onMouseEnter={(e) => hoverCard(p.id, e.currentTarget)}
          onMouseLeave={() => leaveCard(p.id)}
          onFocus={(e) => hoverCard(p.id, e.currentTarget)}
          onBlur={(e) => { const to = e.relatedTarget as Node | null; if (!e.currentTarget.contains(to) && !cardBox.current?.contains(to)) setCard((open) => (open === p.id ? null : open)); }}
          onKeyDown={(e) => { if (e.key === "Escape") setCard(null); }}
        >
            <span data-editing={editor === p.id} className={lit.has(p.id) ? "chip to" : "chip"} style={{ "--who": color(p.id) } as CSSProperties}>
              <button className="chip-name" aria-label={`${stateLabel}${accessSummary} · ${chipDescription(p, chipParts)} · ${p.backend.kind === "agent" || p.backend.kind === "open_ai_compatible" ? "open agent settings" : "mention agent"}`} onPointerDown={(event) => event.preventDefault()} aria-haspopup={p.backend.kind === "agent" || p.backend.kind === "open_ai_compatible" ? "dialog" : undefined} aria-expanded={quickSettings?.id === p.id} onClick={(event) => {
                if (p.backend.kind === "agent" || p.backend.kind === "open_ai_compatible") {
                  setCard(null);
                  setQuickSettings(quickSettings?.id === p.id ? null : { id: p.id, anchor: event.currentTarget });
                } else mention(p);
              }} title={`${stateLabel}${accessSummary} · ${chipDescription(p, chipParts)}`}>
                <Avatar seed={appearance(p.id).seed} color={color(p.id)} size="sm" working={!paused && (Boolean(working[p.id]) || watchingBg) && !asks[p.id]?.length} levels={levels} refills={refillsFor(p.id)} />
                <span className={`participant-status ${phase}`} aria-hidden="true" />
                {(chipParts.style === "stack" || chipParts.style === "tiles") && (isLow(levels.context) || isLow(levels.plan)) && <span className="chip-low" title="Usage running low">low</span>}
                <span className="chip-copy">
                <span className="chip-label">{p.display_name}</span>
                <span className="chip-details">
                {!paused && (chipParts.style === "ledger" || chipParts.style === "two-line") && <span className="chip-phase">{phase === "idle" ? "Idle" : watchingBg ? "Watching" : "Working"}</span>}
                {pendingSettings[p.id] && <span className="settings-pending" role="status" aria-label="Settings pending for next reply" title="Settings apply to the next reply" />}
                {queueCount > 0 && <span className="chip-meta chip-queued" title="Messages waiting for this agent">{queueCount}<span className="chip-queued-word"> queued</span></span>}
                {editor === p.id && <span className="editor-badge">editing</span>}
                <span className="chip-meta chip-description">{chipDescription(p, chipParts)}</span>
                {hasAccess && <span className="chip-meta chip-access" title={`Access: ${chipAccess}${pendingSettings[p.id] ? ' · after this reply' : ''}`}>
                  <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2" /><path d="M8 11V7a4 4 0 0 1 8 0v4" /></svg>
                  {chipAccess}{pendingSettings[p.id] && <span>· after this reply</span>}
                </span>}
                {(shown.context !== null || shown.plan !== null) && (
                  <span className="chip-meta chip-levels">
                    {shown.context !== null && <span title="Context left">ctx {percent(shown.context)}%{isLow(shown.context) && <span className="usage-low"> low</span>}</span>}
                    {shown.context !== null && shown.plan !== null && <span className="chip-sep" aria-hidden="true">·</span>}
                    {shown.plan !== null && <span title="Plan left">plan {percent(shown.plan)}%{isLow(shown.plan) && <span className="usage-low"> low</span>}</span>}
                  </span>
                )}
                </span>
                </span>
              </button>
              {hold ? <span className="chip-pause"><span>{hold.draining ? "Resuming" : "Paused"}</span>
                <button type="button" aria-label={`Resume ${p.display_name}`} disabled={!ready || chatReadOnly || hold.draining} onClick={() => resumeHostHold(p.id, hold)}>Resume</button>
              </span> : paused && <ParticipantPause id={p.id} name={p.display_name} queue={turnQueue} disabled={!ready || chatReadOnly} />}
              {worker && turn ? <button type="button" className="chip-stop" disabled={!!controlsBlocked} aria-label={`Stop ${p.display_name}`} title={controlsBlocked ?? `Stop ${p.display_name}`} onClick={() => stopBots(p.id)}>Stop</button>
                : !profileMode && <button type="button" className="chip-kick" disabled={!ready || !!removalBlock(p.id)} aria-label={`Kick ${p.display_name}`} title={removalBlock(p.id) ?? `Kick ${p.display_name}`} onPointerDown={(event) => event.preventDefault()} onClick={() => kick(p)}>×</button>}
            </span>
        {card === p.id && !quickSettings && createPortal(usageCard(p, cardAt), document.body)}
        </span>
        );
      })}
      {worker && busy && <button type="button" className="chip-stop" disabled={!!controlsBlocked} title={controlsBlocked} onClick={() => stopBots()}>Stop all</button>}
      {/* The chip row keeps the add button when the last bot is gone too: a notice
          (a kick, a load error) hides the empty state's own button, so without
          this seat an empty thread would have no way to add a bot back. */}
      {(participants.length > 0 || entries.length > 0) && (
        <span className="quick-add-wrap roster">
          <button className="chip-add" onPointerDown={(event) => event.preventDefault()} disabled={!ready || chatReadOnly || !!membersBlocked || (talkOnly && !onChatAddBot)} aria-label="Add agent" title={membersBlocked ?? "Add agent"} aria-haspopup="dialog" aria-expanded={quickAdd === "dock"} onClick={(e) => { if (talkOnly) return onChatAddBot?.(); if (noAddChoices) openNewForm(); else openQuickAdd("dock", e.currentTarget); }}>
            <PersonPlus /><span className="chip-add-label">Add agent</span>
          </button>
        </span>
      )}
      {participants.length > 0 && !profileMode && (
        <button type="button" className="chips-fold" aria-pressed={folded} aria-label={folded ? "Show agent details" : "Fold agents to avatars"} title={folded ? "Show agent details" : "Fold agents to avatars"}
          onPointerDown={(event) => event.preventDefault()} onClick={toggleFolded}>{folded ? "›" : "‹"}</button>
      )}
    </div>
  );

  const inlineNotices = (inlineNoticeEntries.length > 0 || accessNotes.length > 0) ? (
    <div className="composer-notices" data-dock-extra aria-label="Thread alerts">
      {inlineNoticeEntries.map((entry) => entry.kind === "notice" ? (
        <p key={`n${entry.notice.key}`} role={entry.notice.tone === "error" ? "alert" : "status"} className={`notice ${entry.notice.tone}${entry.notice.action ? " with-action" : ""}`}>
          <span>{entry.notice.text}</span>
          {entry.notice.action && noticeButton(entry.notice.key, entry.notice.action)}
          <button type="button" className="notice-dismiss" aria-label="Dismiss alert" title="Dismiss" onClick={() => dismissInlineNotice(entry.notice.key)}>×</button>
        </p>
      ) : (
        <p key={`l${entry.low.key}`} role="status" className="notice low-context">
          <span>{agentName(entry.low.id)} is down to {entry.low.left}% context. Compacting summarizes earlier turns and refills it.</span>
          <button type="button" className="ghost small" onClick={() => { dismissInlineNotice(entry.low.key); compactChat(); }} disabled={!canCompact}>Compact</button>
          <button type="button" className="notice-dismiss" aria-label="Dismiss alert" title="Dismiss" onClick={() => dismissInlineNotice(entry.low.key)}>×</button>
        </p>
      ))}
      {accessNotes.map((note) => (
        <div key={`a${note.key}`} className="access-note muted" role="status">
          <span>{note.text}</span>
          <button type="button" className="notice-dismiss" aria-label="Dismiss alert" title="Dismiss" onClick={() => setAccessNotes((notes) => notes.filter((n) => n.key !== note.key))}>×</button>
        </div>
      ))}
    </div>
  ) : null;

  const landing = !entries.some((entry) => entry.kind !== "notice" && entry.kind !== "low") && Object.keys(drafts).length === 0;

  const threadTrigger = findTrigger(text, caret);
  const threadBlock = multiBlocked ? "Retry or discard the failed batch first. Your own draft is kept."
    : multiWaiting ? "A multi-thread message is waiting. Open it to add this thread there."
      : attached.length || replies.length ? "Send or remove this thread's pictures and quotes first, or ⌘-click panes to start a multi-thread message." : null;
  const threadItems = tagThreads?.filter(thread => `${thread.title} ${thread.project}`.toLowerCase().includes(threadTrigger?.query ?? "")).map(thread => ({
    kind: "thread" as const, paneId: thread.paneId, hostId: thread.hostId, label: thread.title, detail: thread.project,
    disabledReason: thread.outside ? "In its own window" : threadBlock ?? undefined,
  }));
  const offerable = !runnerMode && !runnerUnfinished && !planOn && !profileMode && !talkOnly && !chatReadOnly && !dock?.multi
    && participants.length > 0 && !attached.length && !replies.length && !selectedSkills.length && !text.trimStart().startsWith("/")
    && !!backend.roomRunnerStart && backend.supports?.('room_runner_v1') !== false;
  const runnerOffer = useRunnerOffer(pane.id, text, offerable);
  const startBar: RunnerOffer | null = runnerMode && !runnerUnfinished ? { kind: runnerMode, objective: text, interval: runnerInterval } : runnerOffer.offer;
  const runnerSlot = runner?.kind === "loop" ? loopSlot : goalSlot;
  /** What this thread's run is asking, held back while its agent is mid-reply. */
  const runnerQuestion = runner && !working[runner.workers[0]] ? runnerAsk(runner) : null;
  const reviewRunnerChanges = () => { setTurnPaths(runner?.changedPaths ?? []); setFocusPath(null); details?.show("changes"); loadDiff(); };
  const renderComposer = (content: React.ReactNode) => dock ? (dock.slot ? createPortal(content, dock.slot) : null) : content;
  // What the finished messages show besides their text. When one of these changes together
  // with a key, they are drawn at once. Each must stay the same object while nothing changed.
  const shownWithMessages = [
    entries, dividerAt, busy, working, stepsIndex, turnFiles, mountHistory, codeRuns.runs,
    offer, questionState[pane.id], gitCardSeq, gitMenuRequest, interruptedReplies, runner, usedKeys,
    participants, profiles, plans, contextFill, compactions, mySkills, placedSubThreads, subThreads, subThreadBlocked,
    copied, messageMenu, goingBack, pins, unpinning, answers, artifacts, artifactsLoaded, panel, artifactsHost,
    pane, cwd, backend, hostConnection.revision, goneBack, ready, focused, visible, chatReadOnly, codeRunButtons, today,
  ];
  return (
    <div ref={root} data-bot-chip-style={chipParts.style ?? "classic"} className={`chat ${profileMode ? "" : `thread-chat${landing ? " thread-landing" : ""}`}`}>
      {providerDialog && <ProviderDialog backend={providerDialog.on} provider={providerDialog.item} onSaved={(item) => { if (providerDialog.on === backend && !lacksKey(item)) pickProvider(item); }} onClose={() => { setProviderDialog(null); apiProviders.reload(); }} />}
      {!profileMode && <ConnectionBanner backend={backend} />}
      {!profileMode && <LegacyImportPanel backend={backend} />}
      {!profileMode && legacy && <div className="legacy-room-marker"><LegacyBadge scope="room" /></div>}
      {!profileMode && !talkOnly && headSlot && createPortal(threadCounts, headSlot)}

      {quickSettings && participants.find(p => p.id === quickSettings.id) && <BotSettings textOnly={talkOnly} talkOnly={talkOnly} disabledReason={chatReadOnly ? "This chat moved to a Work thread." : undefined} accessPending={Boolean(pendingSettings[quickSettings.id])} key={quickSettings.id} roomId={pane.id} config={participants.find(p => p.id === quickSettings.id)!} anchor={quickSettings.anchor} backend={backend} close={closeQuickSettings} resets={resetsFor(configOf(quickSettings.id))} avatar={<Avatar seed={appearance(quickSettings.id).seed} color={color(quickSettings.id)} working={(Boolean(working[quickSettings.id]) || bgByBot.has(quickSettings.id)) && !asks[quickSettings.id]?.length} levels={levelsFor(quickSettings.id)} refills={refillsFor(quickSettings.id)} />} meters={(() => { const levels = levelsFor(quickSettings.id); const now = Date.now() / 1000; const row = (name: string, level: number | null, title: string, resetsAt?: number | null, used = false) => { const shown = level === null ? null : used ? 1 - level : level; return <span key={title} className="bot-meter" title={shown === null ? `${title}: Not reported` : resetsAt != null ? `${title} · ${resetTooltip(resetsAt, now)}` : title}>{name}<span className="bot-meter-track" aria-hidden="true">{shown !== null && <span style={{ width: `${percent(shown)}%` }} className={isLow(level!) ? "low" : undefined} />}</span>{shown === null ? "—" : `${percent(shown)}%`}<span className="bot-meter-when">{resetsAt != null && <><span>in <b>{countdown(resetsAt, now)}</b></span><span>· {resetLabel(resetsAt, new Date(now * 1000))}</span></>}</span></span>; }; const windows = liveWindows(planStateOf(configOf(quickSettings.id))?.windows ?? [], now)
          .sort((a, b) => (a.window_minutes ?? Infinity) - (b.window_minutes ?? Infinity)); return <span className={windows.length ? "bot-meters bot-meters-rows" : "bot-meters"}>{!makesMedia(configOf(quickSettings.id)) && row("ctx", levels.context, "Context used", null, true)}{windows.length ? windows.map(w => row(w.window_minutes === 10_080 ? "wk" : w.window_minutes === 300 ? "5h" : windowLabel(w), 1 - Math.min(100, w.used_percent) / 100, `${windowLabel(w)} limit left`, w.resets_at)) : moneyRow(configOf(quickSettings.id)) ?? (accountOf(configOf(quickSettings.id)) ? null : row("plan", levels.plan, "Plan left"))}</span>; })()} save={async (config, base) => {
        const saved = await backend.roomUpdateParticipant(pane.id, config, base, cwd);
        // Attach mode never creates the room: a popped view edits only while the owner has it open.
        if (!saved && attach) throw new Error("This chat isn't open in Deck right now. Return it to Deck and try again.");
        const actual = saved || (await backend.roomCreate(pane.id, [], { policy: "mention", max_bot_hops: 0, status_emojis: false }, "")).participants.find(p => p.id === config.id) || config;
        if (!saved) setParticipants(list => list.map(p => p.id === config.id ? actual : p));
        // A change made mid-reply, Access included, takes effect from the next reply.
        if (turnQueue.state[config.id] === "working") setPendingSettings(all => ({ ...all, [config.id]: true }));
      }} /> }
      {!profileMode && !talkOnly && details?.target === pane.id && details.open && details.slot && createPortal(<ThreadDetails host={details} title={pane.title} cwd={cwd} subtitle={[workspaceName, participants.length === 1 ? "1 agent" : `${participants.length} agents`].filter(Boolean).join(" · ")} bots={botControls} form={modelForm} room={roomControls} allowed={allowedList} changes={<DiffPanel diff={diff} loading={diffLoading} order={participants.map(p => p.id)} onRefresh={loadDiff} nameOf={id => agentName(id)} colorOf={color} appearanceOf={appearance} onReveal={path => openTarget(path, true)} reviewers={reviewerRows(participants)} onReview={askForReview} paths={turnPaths} focusPath={focusPath} onClearScope={() => { setTurnPaths(null); setFocusPath(null); }} cwd={cwd} />} />, details.slot)}
      {profileMode && !adding && participants.length > 0 && <div className="chat-bar"><div className="chips">{addButton}</div></div>}

      {!profileMode && pins.length > 0 && pinControls}

      {profileMode && adding && modelForm}

      {profileMode && !adding && <div className="agent-library">
        {participants.length === 0 && <div className="empty agents-empty">
          <LandingTexture settings={landingTexture} visible={visible} />
          <h3>No agents yet</h3>
          <p>Build one from scratch — give it a name, a model, and a brief.</p>
          <div className="starters-foot">
            <span className="muted">Or save an agent from a thread with Save to Agents.</span>
            <button className="primary" onClick={openNewForm} disabled={!canAdd}>+ New agent</button>
          </div>
        </div>}
        {participants.map((p) => <article className="agent-card" key={p.id}>
          <Avatar seed={appearance(p.id).seed} color={color(p.id)} size="lg" />
          <div className="agent-card-copy"><h2>{p.display_name}</h2><div className="agent-model-line"><span className="muted">{chipDescription(p, ALL_PARTS)}</span>{(() => { const ask = metricsAsk(p); return ask && <ModelMetricPills backend={backend} {...ask} open={url => openTarget(url)} />; })()}</div><p>{p.persona || "No brief added yet."}</p><span className="hint">@{mentionFor(p)} · {p.access === "read" ? "Read only" : p.access === "ask" ? "Asks first" : p.access === "edits" ? "Can edit files" : "Full access"}</span></div>
          <div className="agent-card-actions"><button onClick={() => startEditing(p)}>Edit</button><button className="ghost" onClick={() => removeParticipant(p.id)} aria-label={`Delete agent ${p.display_name}`}>Delete</button></div>
        </article>)}
      </div>}

      {!profileMode && <div className="chat-body" ref={chatBody}>
      <MediaPinContext.Provider value={mediaPins.pin}>
      <div className="transcript" ref={scroller} onScroll={() => { setPicked(null); onTranscriptScroll(); }} onWheel={onTranscriptWheel}
        onMouseUp={() => requestAnimationFrame(pickSelection)} onKeyUp={(e) => e.shiftKey && pickSelection()}
        onMouseDown={(e) => { if (!(e.target as Element).closest(".selection-actions")) setPicked(null); }}>
        {picked && <SelectionActions x={picked.x} y={picked.y} canExplain={ready && participants.length > 0} onAdd={addPicked} onExplain={explainPicked} onSubThread={onSubThread && !chatReadOnly ? subThreadPicked : undefined} subThreadBlocked={subThreadBlocked} />}
        {subThreadPick && onSubThread && visible && createPortal(<MenuList id={`sub-thread:${pane.id}`} label="Add to sub-thread" anchor={{ x: subThreadPick.x, y: subThreadPick.y }} onClose={() => setSubThreadPick(null)} entries={[
          { key: "new", label: START_NEW_SUB_THREAD, onSelect: () => void askSubThread({ anchor: subThreadPick.anchor, quote: subThreadPick.quote }) },
          ...(subThreads ?? []).map((target, index) => ({ key: `into:${target.id}`, label: `↳ ${target.title}`, side: subThreadUsed(target) || undefined, separated: index === 0, onSelect: () => void askSubThread({ quote: subThreadPick.quote, into: target.id }) })),
        ]} />, document.body)}
        <div className="transcript-content" ref={transcriptContent}>
        {parentThread && roomReady && onOpenThreadCitation && <ParentThreadLink parent={parentThread} seed={startedFrom} onQuote={onStartedFrom}
          onOpen={() => onOpenThreadCitation({ roomId: parentThread.id, messageRef: startedFrom?.parentId === parentThread.id ? originRef(startedFrom.branchOriginSeq) : null })} />}
        {subThreadLinks("sub-links-first", placedSubThreads?.first)}
        {landing && (
          <div className={`empty${quickAdd === "dock" ? " away" : ""}`}>
            <LandingTexture settings={landingTexture} visible={visible} />
            <div className="empty-copy">
              <div className="empty-emblem"><DeckIcon name="chat" size={26} /></div>
              <span className="eyebrow">A fresh perspective starts here</span>
              {work ? <>
                {/* Codex's opening question: the project's name opens the picker. */}
                <h3 className="ask">What should we work on in <button type="button" className="pick-name" onClick={() => setAskPicker((n) => n + 1)}>{work.project.name}</button>?</h3>
                <p className="where">{!work.project.path ? "No project: the agents work without a project folder."
                  : work.project.hostId === "local" ? `On ${LOCAL_HOST_NAME} · ${work.project.path}`
                  : `On ${work.project.hostName} · ${work.project.path}${work.workRows.some((r) => r.hostId === "local" && r.workspaceId) ? " · a separate copy from your Mac's" : ""}`}</p>
              </> : <h3>{participants.length === 0 ? "Build your thinking team." : "The room is yours."}</h3>}
              <p>
                {participants.length === 0
                  ? "Add two or more models, then ask them something. Each one sees the whole conversation."
                  : "Type a message below. Use @name to pick who answers, or @all for everyone."}
              </p>
              {participants.length === 0 && <button className="primary" disabled={!ready || !!membersBlocked || noAddChoices} title={membersBlocked} aria-haspopup="dialog" aria-expanded={quickAdd === "dock"} onClick={(e) => openQuickAdd("dock", e.currentTarget)}>+ Add agents</button>}
              {participants.length > 0 && <div className="example-rows" aria-label="Examples">
                {exampleRows(participants).map((row) => (
                  <button key={row.text} type="button" className="example-row" onClick={() => insertExample(row.text)}>{row.label}</button>
                ))}
              </div>}
            </div>
          </div>
        )}
        {pane.fork && pane.fork.at === 0 && forkLine}
        {transcriptMounted.current && <StillWhileTyping typing={typing} now={shownWithMessages} draw={() => entries.flatMap((entry) => {
          if (entry.kind === "notice" || entry.kind === "low") return [];
          const note = entry.kind === "message" ? runnerNote(entry.message, participants) : null;
          const renderEntry = () => {
            // The words that started a goal or loop are the person's own, so they read as theirs.
            if (entry.kind === "message" && note) return note.event === "started" ? (
            <div key={`m${entry.message.seq}`} className="message-row human-row" data-seq={entry.message.seq}>
              <div className="bubble human"><RichText text={note.words} onOpen={openTarget} /><RunnerStartedLabel note={note} /></div>
            </div>
          ) : (
            <div key={`m${entry.message.seq}`} data-seq={entry.message.seq}>
              <RunnerNoteLine note={note} onReviewChanges={note.event !== "checked_in" && runner?.id === note.id && runner.changedPaths?.length && details ? reviewRunnerChanges : undefined} />
            </div>
          );
            return entry.kind === "summary" ? (
            <details key={`s${entry.summary.upto}`} className="compacted">
              <summary>
                {entry.summary.by ? `Summarized by ${agentName(entry.summary.by)}` : "Summarized"} · the models see this instead of the messages above
              </summary>
              <Markdown text={entry.summary.summary} onOpen={openTarget} pathExists={pathExists} />
            </details>
          ) : entry.kind === "curation" ? (
            <details key={`c${entry.curation.at}-${entry.curation.when}`} className="compacted">
              <summary>{noteTitle(entry.curation, agentName(entry.curation.by))}</summary>
              <div className="md">
                {noteLines(entry.curation, agentName(entry.curation.by), isSealed(entry.curation, compactedUpto), noteTime).map(noteLine)}
                <p className="curation-actions">
                  <button type="button" className="ghost" onClick={() => jumpToMessage(entry.curation.hidden[0][0])}>Show in chat</button>
                  {entry.curation.undone == null && !isSealed(entry.curation, compactedUpto) && <button type="button" className="ghost" onClick={undoCuration} disabled={!canCompact}>Undo</button>}
                </p>
              </div>
            </details>
          ) : entry.message.speaker.kind === "human" ? (
            <div key={`m${entry.message.seq}`} className="message-row human-row" data-seq={entry.message.seq}>
              {messageActions(entry.message)}
              <div className="bubble human">
                <RichText text={splitTldr(entry.message.text).text} onOpen={openTarget} />
                {(entry.message.skills?.length ?? 0) > 0 && <div className="msg-skills" aria-label="Attached skills">
                  {entry.message.skills!.map((skillId) => {
                    const skill = getDeckSkill(skillId, mySkills);
                    return <span key={skillId} className="msg-skill-pill" title={skill ? `${deckSkillCategory(skillId)} — ${skill.description}` : skillId}>{deckSkillTitle(skillId, mySkills)}</span>;
                  })}
                </div>}
                {(entry.message.droppedSkills?.length ?? 0) > 0 && <div className="msg-skills-dropped" role="status">
                  Skills skipped: {entry.message.droppedSkills!.map((id) => deckSkillTitle(id, mySkills)).join(", ")}
                </div>}
                {interruptedReplies[entry.message.seq] && <InterruptedReply
                  key={JSON.stringify([pane.id, backend.host?.id, entry.message.seq, entry.message.text])}
                  name={agentName(interruptedReplies[entry.message.seq].participant)}
                  disabled={!ready || chatReadOnly || !participants.some(p => p.id === interruptedReplies[entry.message.seq].participant)}
                  retry={() => {
                    const receipt = interruptedReplies[entry.message.seq];
                    return turnQueue.sendTo(entry.message.text, [receipt.participant], undefined, {
                      ...receipt,
                      ...(entry.message.skills?.length ? { skills: entry.message.skills } : {}),
                    });
                  }}
                  onError={error => notify(String(error), "error")} />}
                <AttachedMedia images={attachedImages(entry.message.text)} videos={attachedVideos(entry.message.text)} audio={attachedAudio(entry.message.text)} read={backend.readAttachment} onOpen={(path) => openTarget(path, true)} onLoad={() => settle.current()} />
                <LinkedMedia text={splitTldr(entry.message.text).text} onOpenLink={(url) => openTarget(url)} onLoad={() => settle.current()} />
              </div>
            </div>
          ) : (
            <div key={`m${entry.message.seq}`} className="bot-row message-row">
              <Avatar
                seed={appearance(entry.message.speaker.id).seed}
                color={color(entry.message.speaker.id)}
                {...(newestReply.get(entry.message.speaker.id) === entry.message.seq ? { levels: levelsFor(entry.message.speaker.id), refills: refillsFor(entry.message.speaker.id) } : {})}
              />
              <div className="bubble bot completed" data-seq={entry.message.seq} data-activity="idle" style={{ "--agent-color": color(entry.message.speaker.id) } as CSSProperties}>
                {speakerLine(entry.message.speaker.id, entry.message.model)}
                {entry.message.lateReplyFrom && <p className="late-reply-label">Late reply from {entry.message.lateReplyFrom}</p>}
                {(() => {
                  const renderText = (text: string) => <Markdown text={text} onOpen={openTarget} pathExists={pathExists} codeAction={(code) => <>{runAction(entry.message, code)}{artifactAction(entry.message, code)}{terminalOpenAction(code)}</>} codeBelow={(code) => runBelow(entry.message, code)} fence={cardIn(entry.message)} />;
                  const seq = entry.message.seq;
                  const saved = savedEntry(stepsIndex, seq);
                  const replyText = visibleReply(entry.message.text);
                  if (!saved) return renderText(replyText);
                  const load = async () => {
                    const cache = loadedSteps.current;
                    const reply = readReplySteps(await backend.roomSteps(pane.id, seq));
                    if (cache !== loadedSteps.current) return null;
                    if (reply) cache.set(seq, reply);
                    return reply;
                  };
                  return <SavedSteps key={`${pane.id}:${seq}`} count={saved.count} todoCount={saved.todo_count} todoCompleted={saved.todo_completed} cached={loadedSteps.current.get(seq) ?? null} load={load} finalText={replyText} renderText={renderText} />;
                })()}
                <AttachedMedia images={replyImages(entry.message.text)} videos={replyVideos(entry.message.text)} audio={replyAudio(entry.message.text)} by={agentName(entry.message.speaker.id)} read={readReplyImage(agentName(entry.message.speaker.id))} onOpen={(path) => openTarget(path, true)} onLoad={() => settle.current()} />
                <LinkedMedia text={visibleReply(entry.message.text)} onOpenLink={(url) => openTarget(url)} onLoad={() => settle.current()} />
                {(() => {
                  const files = turnFiles.get(entry.message.seq);
                  const slot = gitCardSeq === entry.message.seq && <div className="git-changes-slot" ref={setGitCardTarget} />;
                  if (!files?.length) return slot || null;
                  const designs = onOpenDesign ? files.filter((file) => kindForPath(file.path) === "design") : [];
                  return <>{designs.map((design) => <DesignChip key={design.path} path={design.path} onOpen={path => openTurnDesign!(path, entry.message.seq)} />)}<ChangedFilesStrip files={files} expanded={Boolean(gitMenuRequest && gitCardSeq === entry.message.seq)} onOpenTurn={() => openTurnDiff(entry.message.seq)} />{slot}</>;
                })()}
                {subThreadLinks("sub-links", placedSubThreads?.after.get(entry.message.seq))}
                {entry.message.seq === decisionSeq && decisionCard}
                {inlineSteps && !busy && lastMessage?.seq === entry.message.seq && inlineSteps.by === entry.message.speaker.id &&
                  <ReplyNextSteps offer={inlineSteps} onStep={fillStep} />}
              </div>
              {messageActions(entry.message)}
            </div>
          );
          };
          const item = renderEntry();
          // "New since you looked" goes above the first reply you have not seen.
          const after = entry.kind === "message" ? [
            // Only ordinary bot replies render their links inside the bubble.
            ...(note || entry.message.speaker.kind === "human" ? subThreadLinks(`sub-links-${entry.message.seq}`, placedSubThreads?.after.get(entry.message.seq)) : []),
            ...(entry.message.seq === forkAfter ? [forkLine] : []),
          ] : [];
          return entry.kind === "message" && entry.message.seq === dividerAt
            ? [<div key={`u${entry.message.seq}`} className="unseen-divider" role="separator" aria-label="New since you looked"><span>New since you looked</span></div>, item, ...after]
            : [item, ...after];
        })} />}
        {decisionSeq === null && decisionCard}
        {Object.entries(turnProgress).filter(([, turn]) => turn.outcome).map(([id, turn]) => <InterruptedSteps key={`ended-${id}`} name={agentName(id)} turn={turn} renderText={(text) => <Markdown text={text} onOpen={openTarget} />} />)}
        {transcriptMounted.current && liveReplies(([id, partial], turn) => {
          const steps = turn?.steps ?? [];
          // Long turns take many steps; the latest few say where it is.
          const shown = steps.slice(-MAX_STEPS_SHOWN);
          const hidden = steps.length - shown.length;
          const config = configOf(id);
          const quiet = turn && !asks[id]?.length && config && isCommandLine(config.backend) ? quietLine(heard.current.get(id) ?? turn.startedAt, now) : null;
          const curating = isCurating(steps);
          const liveActivity = turn ? currentActivityLabel(turn.work, steps, turn.phase) : null;
          const hasLiveWindow = Boolean(turn && hasLiveActivityWindow(turn.work));
          const showingLiveActivity = Boolean(hasLiveWindow && liveActivity && !asks[id]?.length && !quiet && !curating);
          const companionState = {
            running: !!turn,
            quiet: !!quiet,
            asking: !!asks[id]?.length,
            curating,
            planning: planOn,
            writing: turn?.phase === "writing",
            toolOutsideWindow: Boolean(liveActivity && turn && !hasLiveWindow),
          };
          const companion = companionModeFor(companionState);
          const companionStatus = companionStatusFor(companionState, {
            quiet,
            curatingText: CURATE_WORKING,
            toolText: liveActivity ? toolLine(liveActivity) : null,
            phaseText: phaseLabel(turn?.phase),
          });
          return (
            <div key={`d${id}`} className="bot-row">
              <Avatar seed={appearance(id).seed} color={color(id)} working={!asks[id]?.length} levels={levelsFor(id)} refills={refillsFor(id)} />
              <div className="bubble bot writing" aria-busy="true" data-activity={asks[id]?.length ? "waiting" : "working"} style={{ "--agent-color": color(id) } as CSSProperties}>
                {speakerLine(id, modelSetting(config))}
                {turn && (turn.work.structured || turn.work.todo.length > 0) ? (
                  <WorkSteps turn={turn.work} live liveWindow companion={Boolean(companion)} renderText={(text) => <Markdown text={text} onOpen={openTarget} />} />
                ) : steps.length > 0 && !curating && (
                  <ul className="steps" aria-label="Steps so far">
                    {hidden > 0 && <li className="step done">{hidden === 1 ? "1 earlier step" : `${hidden} earlier steps`}</li>}
                    {shown.map((step, i) => (
                      <li key={steps.length - shown.length + i} className={`step ${i === shown.length - 1 && turn?.phase === "tool" ? "current" : "done"}`}>
                        {step}
                      </li>
                    ))}
                  </ul>
                )}
                {partial && !(turn && (turn.work.structured || turn.work.todo.length > 0) && turn.work.timeline?.length) && (
                  <div className="draft-text">
                    <Markdown text={partial} onOpen={openTarget} fence={(code) => (code.language === CARD_LANGUAGE ? <PreparingCard author={agentName(id)} /> : undefined)} />
                  </div>
                )}
                {(asks[id] ?? []).filter((ask) => !planShowsChip(ask.action, ask.request, planRuns, planTab)).map((ask) => (
                  <ApprovalCard
                    hostName={backend.host?.name ?? LOCAL_HOST_NAME} disabled={!ready}
                    key={ask.request}
                    request={ask.request}
                    by={id}
                    action={ask.action}
                    name={agentName(id)}
                    deadline={deadlineNote(ask.action.expires_at, now)}
                    onDecide={(approve, always) => backend.roomDecide(pane.id, ask.request, approve, always)}
                  />
                ))}
                {answered[id] && <div className="qform-answered">You answered: {answered[id]}</div>}
                <div className={`working-line ${asks[id]?.length ? "asking" : quiet ? "quiet" : ""}${showingLiveActivity ? " working-line-compact" : ""}${companion ? " working-line-companion" : ""}`} role={companion ? undefined : "status"}>
                  {companion ? (
                    <ParticleActivity runKey={`${pane.id}:${id}:${turn?.startedAt}`} prefs={thinkingIndicator} mode={companion} status={companionStatus} phrases={workingPhrases} activity={liveActivity} />
                  ) : (
                    <>
                      <span className="working-dots" aria-hidden="true"><i /><i /><i /></span>
                      <span className="working-status">{companionStatus}</span>
                    </>
                  )}
                  <WorkingReplyActions name={agentName(id)} time={turn && !quiet ? elapsed(now - turn.startedAt) : undefined}
                    title={turn && chargeWarning([id]) ? `Stop ${agentName(id)}. ${chargeWarning([id])}` : undefined}
                    onStop={turn && !controlsBlocked ? () => stopBots(id) : undefined} />
                </div>
              </div>
            </div>
          );
        })}
        {transcriptMounted.current && bgCommands.filter((cmd) => !working[cmd.bot] && !asks[cmd.bot]?.length).map((cmd) => {
          const config = configOf(cmd.bot);
          const label = backgroundCommandLabel(cmd);
          const elapsedMs = Math.max(0, now + bgHostOffset - cmd.startedMs);
          return (
            <div key={`bg-${cmd.id}`} className="bot-row">
              <Avatar seed={appearance(cmd.bot).seed} color={color(cmd.bot)} working levels={levelsFor(cmd.bot)} refills={refillsFor(cmd.bot)} />
              <div className="bubble bot writing" aria-busy="true" data-activity="working" style={{ "--agent-color": color(cmd.bot) } as CSSProperties}>
                {speakerLine(cmd.bot, modelSetting(config))}
                <div className="working-line" role="status">
                  <span className="working-dots" aria-hidden="true"><i /><i /><i /></span>
                  <span className="working-status" title={cmd.command}>{label}</span>
                  <WorkingReplyActions
                    name={agentName(cmd.bot)}
                    time={cmd.status === "delivering" ? undefined : elapsed(elapsedMs)}
                    title={`Stop ${agentName(cmd.bot)}'s background command`}
                    onStop={ready && !chatReadOnly ? () => stopBackgroundCommand(cmd.bot) : undefined}
                  />
                </div>
              </div>
            </div>
          );
        })}
        {runnerQuestion && <div className="bot-row runner-asking">
          <Avatar seed={appearance(runner!.workers[0]).seed} color={color(runner!.workers[0])} />
          <div className="bubble bot completed" data-activity="waiting" style={{ "--agent-color": color(runner!.workers[0]) } as CSSProperties}>
            <span className="speaker">{agentName(runner!.workers[0])}<span className="speaker-sep" aria-hidden="true">·</span><small className="speaker-model">{runnerQuestion.state}</small></span>
            <RunnerQuestion ask={runnerQuestion} disabled={ownSending || !ready || chatReadOnly} onAnswer={answerRunner} />
          </div>
        </div>}
        {runner && !runner.dismissed && <RunnerProgressLine key={`runner-line-${runner.id}`} snapshot={runner} hostNowOffsetMs={runnerHostOffset} nameOf={agentName} onOpenControls={onOpenRunnerControls && (() => onOpenRunnerControls(runner.kind))} />}
        {transcriptMounted.current && planChipRun && <PlanChip key={planChipRun.request} run={planChipRun} onOpen={() => onOpenPlan?.(pane.id, planChipRun.request)} />}
        {hostHoldsEnabled && Object.entries(hostHolds).map(([id, hold]) => <Fragment key={id}>
          {hold.error && <div role="alert" className="access-note">{agentName(id)} · {hold.error}</div>}
          {hold.queue.map(message => <HostHeldRow key={message.id} message={message} name={agentName(id)}
            disabled={!ready || chatReadOnly || !!hold.draining} draining={!!hold.draining}
            onResume={() => resumeHostHold(id, hold)}
            onEdit={text => backend.roomHoldEdit!(pane.id, id, hold.pauseId, message.id, text)}
            onRemove={() => backend.roomHoldRemove!(pane.id, id, hold.pauseId, message.id)}
            onError={error => notify(String(error), "error")} />)}
        </Fragment>)}
        {queued.map((item) => {
          const who = item.to.map((id) => agentName(id)).join(", ");
          const steerable = turnQueue.canSteerQueued(item) && item.kind === "message" && item.to.some((id) => working[id]);
          const hold = item.failed ? null : turnQueue.holdOf(item);
          const sharedHold = item.to.length > 1 && (hold === "stopped" || hold === "failed");
          return <div key={`q${item.id}`} className="queued-inline">
            {editingQueued === item.id
              ? <textarea className="q-edit" aria-label={`Edit queued message ${item.id}`} autoFocus rows={2} defaultValue={item.parts?.typed ?? item.text}
                  onKeyDown={(e) => { if (e.key === "Escape" || (e.key === "Enter" && !e.shiftKey)) { e.preventDefault(); e.currentTarget.blur(); } }}
                  onBlur={(e) => {
                    setEditingQueued(null);
                    if (e.target.value === (item.parts?.typed ?? item.text)) return;
                    const parsed = parseQueueEdit(e.target.value);
                    if ("text" in parsed) {
                      if (item.parts) {
                        if (!parsed.text.trim() && !item.parts.paths.length) return;
                        const parts = { ...item.parts, typed: parsed.text };
                        void turnQueue.edit(item.id, composeWire(parts.typed, parts.paths, parts.tldr), "message", { routing: e.target.value.trim(), parts, servers: parseServerRequests(e.target.value).map(s => s.name) }, !!item.oneOff && !hasMention(e.target.value, participants)).catch(error => notify(String(error), "error"));
                      } else void turnQueue.edit(item.id, parsed.text).catch(error => notify(String(error), "error"));
                    }
                    else if (parsed.command.name === "compact") turnQueue.edit(item.id, "/compact", "compact");
                    else if (!talkOnly && parsed.command.name === "curate") turnQueue.edit(item.id, "/curate", "curate");
                    else if (!talkOnly && parsed.command.name === "curate_undo") turnQueue.edit(item.id, "/curate undo", "curate_undo");
                    else { turnQueue.remove(item.id); setText(e.target.value); runCommand(parsed.command); }
                  }} />
              : <button type="button" className="q-text" title="Edit" disabled={!!item.unmade || !!item.hostMessageId} onClick={() => setEditingQueued(item.id)}>{item.parts?.typed ?? splitTldr(item.text).text}</button>}
            {item.parts && (item.parts.paths.length > 0 || item.parts.tldr) && <span className="q-added">{[item.parts.paths.length ? `+ ${item.parts.paths.length} attachment${item.parts.paths.length === 1 ? "" : "s"}` : "", item.parts.tldr ? "TL;DR" : ""].filter(Boolean).join(" · ")}</span>}
            {(item.unmade || item.refused) && <span className="q-why">{item.refused ?? (turnQueue.status(item.id) === "preparing" ? "Preparing…" : item.failure ?? "Not sent")}</span>}
            <div className="q-meta">
              <span className="q-for">{item.unmade || item.refused ? "Not sent" : item.failed ? "Send unconfirmed" : hold === "connection" ? "Waiting for the connection" : hold && !sharedHold ? "Paused" : "Queued"}{who && " for"} {item.to.slice(0, 1).map((id) => <Avatar key={id} seed={appearance(id).seed} color={color(id)} size="sm" />)}<span>{who}</span>{hold && hold !== "connection" && !sharedHold && <span className="q-why"> · {HOLD_REASON[hold]}</span>}</span>
              <QueueRowResume queue={turnQueue} item={item} hold={hold} nameOf={agentName} disabled={!ready || chatReadOnly} />
              {steerable && <><i className="q-sep" /><button type="button" title={`Send to ${who} now, mid-turn (⌘↵)`} onClick={() => askToSteer(item)}>Steer <SteerArrow /></button></>}
              <i className="q-sep" />
              {item.failed && <button type="button" title={item.unmade || item.refused ? "Try sending again" : "The host may already have received this message. Check the chat before retrying."} onClick={() => turnQueue.retry(item.id)}>Retry send</button>}
              <button type="button" className="q-trash" aria-label="Remove queued message" title="Remove" onClick={() => turnQueue.remove(item.id)}><TrashIcon /></button>
              {steerable && steerAsking === item.id && <div className="steer-pop" role="dialog" aria-label="Steer now?"
                onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); answerSteer(item, "cancel"); } }}>
                <strong>Steer interrupts {who} mid-turn.</strong>
                <p>It may leave work half-done. Change this later in Thread details or Settings.</p>
                <div className="row">
                  <button type="button" className="primary small" autoFocus onClick={() => answerSteer(item, "once")}>Allow once</button>
                  <button type="button" className="ghost small" onClick={() => answerSteer(item, "thread")}>Always in this thread</button>
                  <button type="button" className="ghost small" onClick={() => answerSteer(item, "always")}>Always</button>
                  <button type="button" className="link" onClick={() => answerSteer(item, "cancel")}>Cancel</button>
                </div>
              </div>}
            </div>
          </div>;
        })}
        {gitCardSeq === -1 && <div className="git-changes-slot git-changes-slot-standalone" ref={setGitCardTarget} />}
        </div>
      </div>
      </MediaPinContext.Provider>
      {!profileMode && (unread > 0 || cardsAway.length > 0) && <div className="transcript-pills">
        {cardsAway.length > 0 && <button type="button" className="transcript-pill" onClick={() => showCard(cardsAway[0].request)}>
          <span className="pill-dot" aria-hidden="true" />
          {waitingLine(owners(cardsAway).map((id) => agentName(id)))} · Show
        </button>}
        {unread > 0 && <button type="button" className="transcript-pill" onClick={jumpToLatest}>{newPill(unread)}</button>}
      </div>}
      {!profileMode && !talkOnly && !artifactsHost && panel && narrow && !panel.full && <button type="button" className="artifacts-backdrop" aria-label="Close artifacts" onClick={() => setPanel(null)} />}
      {!profileMode && !talkOnly && !artifactsHost && panel && (
        <ArtifactsPanel
          file={artifacts}
          view={panel}
          onView={setPanel}
          onClose={() => setPanel(null)}
          overlay={narrow}
          nameOf={(id) => agentName(id)}
          colorOf={color}
          onOpenLink={openTarget}
          backend={backend}
          problem={artifactProblem}
          onOpenDesign={openTurnDesign}
          media={mediaPins.media}
        />
      )}
      {!profileMode && !talkOnly && artifactsHost && dockedHere && artifactsHost.slot && createPortal(
        <ArtifactsPanel
          file={artifacts}
          view={{ ...(panel ?? DEFAULT_VIEW), full: artifactsHost.full }}
          onView={(next) => {
            if (next.full !== artifactsHost.full) artifactsHost.setFull(next.full);
            setPanel({ ...next, full: false });
          }}
          onClose={artifactsHost.close}
          overlay={false}
          docked
          expandable={artifactsHost.expandable}
          nameOf={(id) => agentName(id)}
          colorOf={color}
          onOpenLink={openTarget}
          backend={backend}
          problem={artifactProblem}
          onOpenDesign={openTurnDesign}
          media={mediaPins.media}
        />, artifactsHost.slot)}
      {!profileMode && !talkOnly && !(panel && !artifactsHost) && modDock.length > 0 && <ModDock panes={modDock} overlay={narrow} />}
      </div>}

      {!profileMode && !composerMounted && inlineNotices}

      {!profileMode && composerMounted && renderComposer(<div data-bot-chip-style={chipParts.style ?? "classic"} data-room-ready={roomReady ? "" : undefined} className={`composer${tldr ? " tldr" : ""}${planOn ? " plan" : ""}`} ref={composer}
        onDragOver={(e) => { if (e.dataTransfer.types.includes("Files")) e.preventDefault(); }}
        onDrop={(e) => { if (dock?.multi) return; if (e.dataTransfer.files.length) { e.preventDefault(); attachFiles(e.dataTransfer.files); } }}>
        <input ref={filePicker} type="file" accept="image/*,.pdf,.txt,.md,.csv,.json,.log" multiple hidden
          onChange={(e) => { if (e.target.files) attachFiles(e.target.files); e.target.value = ""; }} />
        <div className="composer-input">
        {attached.length > 0 && <div className="attachments" aria-label="Attachments">
          {attached.map((a) => <div className="attachment" key={a.id} title={a.path ?? `${a.name} (saving…)`} aria-busy={!a.path}>
            {a.preview ? <img src={a.preview} alt={a.name} /> : <span className="attachment-name">{a.name}</span>}
            <button className="icon small" aria-label={`Remove ${a.name}`} onClick={() => unattach(a.id)}>×</button>
          </div>)}
        </div>}
        {draftImageNotice && <p className="muted" role="status">{draftImageNotice.text}</p>}
        {!profileMode && <QuestionForm view={composerForm} nameOf={(id) => agentName(id)} colorOf={color}
          highlighted={highlighted} collapsed={formFolded} notice={formNotice}
          onHighlight={setHighlighted} onExpand={() => setFormFolded(false)}
          onAnswer={answerQuestion} onStep={fillStep} onDismiss={() => dismissSteps(pane.id)} />}
        {moveAsk && <div className="move-ask" role="group" aria-label="Open it somewhere else">
          <p>{moveAsk.why
            ? <>{moveAsk.why} This thread stays where it is. Open <b>{moveAsk.project}</b> as:</>
            : <>This thread runs on <b>{moveAsk.stays}</b> and stays there. Open <b>{moveAsk.project}</b> on <b>{moveAsk.host}</b> as:</>}</p>
          <div>
            <button type="button" className="primary" data-act="ask-new" onClick={moveAsk.onNew}>New thread</button>
            {moveAsk.onFork && <button type="button" data-act="ask-fork" onClick={moveAsk.onFork}>Fork this thread</button>}
            <button type="button" className="ghost" data-act="ask-cancel" onClick={moveAsk.onCancel}>Cancel</button>
          </div>
        </div>}
        {replies.length > 0 && <div className="quote-preview">
          <div className="quote-preview-head">
            <span className="quote-count">{replies.length === 1 ? "1 quote" : `${replies.length} quotes`}</span>
            <span className="quote-head-actions">
              <span className="pane-menu-wrap hand-off">
                <button ref={handOffButton} type="button" className="ghost small" aria-haspopup="menu" aria-expanded={handOffOpen} onClick={() => setHandOffOpen((open) => !open)}>
                  {handOffLabel(quoteTo, (id) => agentName(id))} ▾
                </button>
                {handOffOpen && <span className="pane-menu hand-off-menu" role="menu">
                  {handOffChoices(quoteTo, participants.map((p) => ({ id: p.id, name: p.display_name }))).map((choice) => (
                    <button role="menuitem" key={choice.to} onClick={() => { setReplies((list) => list.map((quote) => ({ ...quote, to: choice.to }))); setHandOffOpen(false); input.current?.focus(); }}>{choice.label}</button>
                  ))}
                </span>}
              </span>
              {replies.length > 1 && <button type="button" className="quote-clear-all" onClick={() => { setReplies([]); input.current?.focus(); }}>Clear all</button>}
            </span>
          </div>
          <div className="quote-preview-list">{replies.map((item, index) => (
            <div className="quote-preview-row" key={`${item.id}:${item.name}:${index}`}><span className="quote-author" title={item.id ? item.name : "You"}>{item.id ? item.name : "You"}</span><blockquote>{item.text}</blockquote><button className="quote-cancel" aria-label={`Remove quote ${index + 1}`} onClick={() => { setReplies((list) => list.filter((_, i) => i !== index)); input.current?.focus(); }}>×</button></div>
          ))}</div>
        </div>}
        {/* One line: + on the left, the text, then TL;DR and Send. They stay by the last line as the text grows.
            A thread with no messages yet adds a row under it to pick the project and machine; after that, + has Files and Tools. */}
        {!profileMode && !talkOnly && <PaneVoicePortal countsSlot={headSlot}><VoiceCallCapsule settings={voiceConfig} candidates={voiceCandidates} who={voiceWho} /></PaneVoicePortal>}
        {!talkOnly && <VoiceCallBar settings={voiceConfig} candidates={voiceCandidates} who={voiceWho} />}
        {!profileMode && !talkOnly && details?.target === pane.id && runner && !runner.dismissed && runnerSlot && createPortal(
          <RunnerControlsView
            snapshot={runner}
            nameOf={agentName}
            hostNowOffsetMs={runnerHostOffset}
            onAction={(action) => {
              const dismiss = action === 'end' && runnerClear.current === runner.id;
              runnerClear.current = null;
              void runnerAction(backend, pane.id, runner, action, undefined, dismiss)
                .then(next => setRunner(next))
                .catch(error => notify(String(error), 'error'));
            }}
            onUpdateInterval={runner.kind === 'loop' ? (seconds) => {
              void applyIntervalUpdate(backend, pane.id, runner, seconds)
                .then(({ conflict, snapshot }) => {
                  if (snapshot) setRunner(snapshot);
                  if (conflict) notify('This loop just changed, so the schedule stayed as it was. Try again.', 'info');
                })
                .catch(error => notify(String(error), 'error'));
            } : undefined}
            disabled={ownSending}
            onAnswer={answerRunner}
            onReviewChanges={reviewRunnerChanges}
          />,
          runnerSlot,
        )}
        {startBar && (
          <RunnerStartBar
            kind={startBar.kind}
            objective={startBar.objective}
            intervalSeconds={startBar.interval}
            onInterval={runnerMode ? setRunnerInterval : runnerOffer.reschedule}
            onStart={() => {
              const body = startBar.objective.trim();
              if (!body) return;
              runCommand({ name: startBar.kind, arg: startBar.kind === 'loop' ? `${formatInterval(startBar.interval)} ${body}` : `start ${body}` });
            }}
            onCancel={() => { if (runnerMode) setRunnerMode(null); else runnerOffer.turnDown(); }}
          />
        )}
        {selectedSkills.length > 0 && <div className="skill-chips" role="list" aria-label="Selected skills for this message">
          {selectedSkills.map((skillId) => {
            const skill = getDeckSkill(skillId, mySkills);
            const label = deckSkillTitle(skillId, mySkills);
            return <span className="skill-chip" role="listitem" key={skillId} title={skill ? `${deckSkillCategory(skillId)} — ${skill.description}` : label}>
              <span className="skill-chip-name">{label}</span>
              <button type="button" className="skill-chip-remove" aria-label={`Remove ${label} skill`} onClick={() => toggleSkill(skillId)}>×</button>
            </span>;
          })}
        </div>}
        <ThreadComposerBox stacked={stacked} withTray={!!work && !work.started} adding={quickAdd === "dock" && !dock} ref={field}>
          {quickAdd === "dock" && quickAddMenu}
          <ComposerMenu threadItems={threadItems} threadNotice={threadBlock && <div role="status" className="muted">{threadBlock}{multiWaiting && !multiBlocked && <button type="button" onPointerDown={event => event.preventDefault()} onClick={onOpenMulti}>Open it</button>}</div>} talkOnly={talkOnly} disabled={chatReadOnly} ref={composerMenu} planOn={planOn} disabledCommands={runnerUnfinished?{goal:oneAtATime(runner!.kind),loop:oneAtATime(runner!.kind)}:planOn?{goal:'Turn off Plan first',loop:'Turn off Plan first'}:backend.supports?.('room_runner_v1')===false?{goal:'Update this host to use goals and loops',loop:'Update this host to use goals and loops'}:{}} participants={mentionPeople} mods={modHost.allCommands()} servers={serverTargets.flatMap(agent => (serverLists[agent] ?? []).map(entry => ({agent, ...entry})))} serverStatus={serverTargets.map(id => serverErrors[id] ?? (serverLists[id] ? "" : `Loading ${agentName(id)}’s servers, apps and plugins…`)).filter(Boolean).join(" · ")} serverMeta={[toolsLastChecked, toolsError].filter(Boolean).join(" · ")} refreshingServers={serverRefreshing} onRefreshServers={canRefreshTools ? refreshTools : undefined} selectedSkills={selectedSkills} onToggleSkill={profileMode ? undefined : toggleSkill} onClearSkills={clearSkills} mySkills={mySkills} onManageSkills={onManageSkills} onCreateSkill={onCreateSkill} trigger={threadTrigger} choose={(item, trigger) => {
            if (item.kind === "thread") {
              if (!trigger || threadBlock || item.disabledReason || !onTagThread) return;
              onTagThread(pane.id, { paneId: item.paneId, hostId: item.hostId }, { text, tldr }, trigger.start, trigger.end);
              return;
            }
            if (item.kind === "attach") return filePicker.current?.click();
            if (item.kind === "attach-folder") return void backend.pickFolder().then((path) => path && track(`${pathBase(path)}/`, undefined, () => backend.copyAttachment(pane.id, path)));
            if (item.kind === "command" && (item.key === 'goal' || item.key === 'loop') && !trigger) { armRunner(item.key); return; }
            if (item.kind === "command" && item.command) {
              const draft = text;
              runCommand(item.command);
              setText(trigger ? text.slice(trigger.end) : draft);

            } else {
              const next = insertAt(text, trigger, caret, item.kind === "tools" ? "!" : `${item.label} `);
              setText(next.text); setCaret(next.caret);
              requestAnimationFrame(() => { input.current?.focus(); input.current?.setSelectionRange(next.caret, next.caret); });
            }
            input.current?.focus();
          }} />
          <div className="composer-field">
        <span hidden ref={composerName}>Message the room</span>
        <textarea
          ref={bindComposer}
          aria-label="Message the room"
          aria-invalid={unknownServers.length > 0}
          onPaste={(e) => {
            const files = [...e.clipboardData.files];
            if (!files.length) return;
            e.preventDefault();
            attachFiles(files);
          }}
          value={text}
          onChange={(e) => { setText(e.target.value); setCaret(e.target.selectionStart); }}
          onSelect={e => setCaret(e.currentTarget.selectionStart)}
          onKeyDown={(e) => {
            if (composerMenu.current?.key(e)) return;
            if (!e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && formKeys(e.key)) { e.preventDefault(); return; }
            if (composerHistory.onKeyDown(e)) return;
            if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "t") { e.preventDefault(); toggleTldr(); return; }
            // Esc stops every bot and keeps your draft, like Claude Code and Codex.
            if (e.key === "Escape" && busy) { e.preventDefault(); stopBots(); return; }
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              send(e.metaKey || e.ctrlKey);
            }
          }}
          rows={1}
          placeholder={chatBlocked ?? (waitingForOwner ? "Waiting for Deck…" : voiceHint ?? suggestionHint(form, text, Boolean(offer?.decision)) ?? composerHint ?? copy.placeholder)}
          disabled={chatReadOnly || !roomReady || participants.length === 0}
        />
          </div>
        <ComposerModeControls planOn={planOn && !profileMode && !talkOnly} onPlan={() => void setPlan(false)} tldr={tldr} onTldr={() => { toggleTldr(); input.current?.focus(); }} />
          {/* One round button: the mic while the box is empty, Send once it has something. Each reply keeps its own Stop, and Esc stops them all. */}
          {roundButton.mic && <VoiceCallControls settings={voiceConfig} candidates={voiceCandidates} who={voiceWho} disabled={!ready || saving} />}
          {roundButton.send && pricePill && <span className="media-price-pill" title="What this message is expected to cost">Send · {pricePill}</span>}
          {roundButton.send && <button type="button" className="round-send" aria-label="Send" title={ownSending ? "Sending…" : "Send (↵)"} onClick={() => { if (Date.now() - flippedAt.current > 600) void send(); }} disabled={ownSending || draftImageNotice?.blocked || chatReadOnly || !!chatBlocked || !ready || (!text.trim() && !sendable.length) || saving || participants.length === 0}><SendArrow /></button>}
          {work && !work.started && <WorkBar work={askPicker ? { ...work, pickerRequest: (work.pickerRequest ?? 0) + askPicker } : work} attachedCount={attached.length} files={recent} tools={workTools}
            toolsWhere={`on ${backend.host?.name ?? LOCAL_HOST_NAME}`} toolsLastChecked={toolsLastChecked} toolsError={toolsError} refreshingTools={serverRefreshing} onRefreshTools={canRefreshTools ? refreshTools : undefined}
            selectedSkills={selectedSkills} onToggleSkill={profileMode ? undefined : toggleSkill} onClearSkills={clearSkills} mySkills={mySkills} onManageSkills={onManageSkills} onCreateSkill={onCreateSkill}
            canCopyFolder={!backend.host || backend.host.id === "local"}
            onAttach={attachPath} onTool={useTool}
            onCopyFolder={() => void backend.pickFolder().then((path) => path && track(`${pathBase(path)}/`, undefined, () => backend.copyAttachment(pane.id, path)))} />}
        </ThreadComposerBox>
        {unknownServers.length > 0 && <div className="server-error">{unknownServers.map(name => <u key={name}>!{name} </u>)} — unknown server, app or plugin</div>}
        {chatDelivery}
        {botChips}
        {inlineNotices}
        </div>
      </div>)}
    </div>
  );
}

function SendArrow() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M12 19V5m-6 6 6-6 6 6" /></svg>;
}

function SteerArrow() {
  return <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M5 12h14M13 6l6 6-6 6" /></svg>;
}

function TrashIcon() {
  return <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6M10 11v6M14 11v6" /></svg>;
}

function ArtifactsIcon() {
  return <svg className="count-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z" /><path d="M14 3v6h6M9 14l-2 2 2 2m6-4 2 2-2 2" /></svg>;
}


function PersonPlus() {
  return <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="9" cy="8" r="4" /><path d="M2 21v-1a6 6 0 0 1 6-6h2a6 6 0 0 1 6 6v1M19 8v6M16 11h6" /></svg>;
}
