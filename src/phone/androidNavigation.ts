// Pure navigation and keyboard policy helpers shared by PhoneApp and main.tsx.
// Android uses OS WebView resizing and hardware/gesture Back; iOS keeps its
// manual keyboard sizing and accessory-bar behavior unchanged.

export type KeyboardLayoutMode = "ios-manual" | "android-resize" | "viewport";

export function keyboardLayoutMode(platform: string): KeyboardLayoutMode {
  if (platform === "ios") return "ios-manual";
  if (platform === "android") return "android-resize";
  return "viewport";
}

export type BackState = {
  keyboardOpen: boolean;
  pairingOpen: boolean;
  runnerDiffOpen: boolean;
  composerOpen: boolean;
  assistantWorkspaceOpen: boolean;
  showQuestionSheet: boolean;
  handoffDetailOpen: boolean;
  alfredEditorOpen: boolean;
  subThreadPickOpen: boolean;
  worktreesOpen: boolean;
  agentSheetOpen: boolean;
  botSheetOpen: boolean;
  botPanelOpen: boolean;
  browseOpen: boolean;
  chatSheetOpen: boolean;
  menuOpen: boolean;
  sheetOpen: boolean;
  skillsOpen: boolean;
  askOpen: boolean;
  inChat: boolean;
  tab: string;
  terminalViewing: boolean;
  financePage: string;
  hasSelectedMachine: boolean;
};

export type BackAction =
  | "dismiss-keyboard"
  | "cancel-pairing"
  | "close-runner-diff"
  | "close-composer"
  | "close-assistant-workspace"
  | "close-question-sheet"
  | "close-handoff-detail"
  | "close-alfred-editor"
  | "close-sub-thread-pick"
  | "close-worktrees"
  | "close-agent-sheet"
  | "close-bot-sheet"
  | "close-bot-panel"
  | "close-browse"
  | "close-chat-sheet"
  | "close-menu"
  | "close-sheet"
  | "close-skills"
  | "cancel-ask"
  | "close-chat"
  | "tab-computer"
  | "tab-machine-or-machines"
  | "tab-machines"
  | "tab-settings"
  | "tab-settings-return"
  | "tab-machines-return"
  | "terminal-home"
  | "tab-tasks-return"
  | "finance-home"
  | "tab-more"
  | "minimize";

/**
 * Decide what Android Back does: dismiss the keyboard, then the topmost
 * sheet/overlay, then the current detail screen, and finally background the
 * app at a root tab. Never approves or executes a confirmation.
 */
export function resolveBackAction(state: BackState): BackAction {
  if (state.keyboardOpen) return "dismiss-keyboard";
  if (state.pairingOpen) return "cancel-pairing";
  if (state.runnerDiffOpen) return "close-runner-diff";
  if (state.composerOpen) return "close-composer";
  if (state.assistantWorkspaceOpen) return "close-assistant-workspace";
  if (state.showQuestionSheet) return "close-question-sheet";
  if (state.handoffDetailOpen) return "close-handoff-detail";
  if (state.alfredEditorOpen) return "close-alfred-editor";
  if (state.subThreadPickOpen) return "close-sub-thread-pick";
  if (state.worktreesOpen) return "close-worktrees";
  if (state.agentSheetOpen) return "close-agent-sheet";
  if (state.botSheetOpen) return "close-bot-sheet";
  if (state.botPanelOpen) return "close-bot-panel";
  if (state.browseOpen) return "close-browse";
  if (state.chatSheetOpen) return "close-chat-sheet";
  if (state.menuOpen) return "close-menu";
  if (state.sheetOpen) return "close-sheet";
  if (state.skillsOpen) return "close-skills";
  if (state.askOpen) return "cancel-ask";
  if (state.inChat) return "close-chat";
  switch (state.tab) {
    case "app-permissions": return "tab-computer";
    case "computer": return "tab-machine-or-machines";
    case "machine": return "tab-machines";
    case "appearance":
    case "log": return "tab-settings";
    case "settings": return "tab-settings-return";
    case "machines": return "tab-machines-return";
    case "code": return state.terminalViewing ? "terminal-home" : "tab-more";
    case "tasks": return "tab-tasks-return";
    case "finance": return state.financePage !== "home" ? "finance-home" : "tab-more";
    case "agents":
    case "library":
    case "usage": return "tab-more";
    default: return "minimize";
  }
}
