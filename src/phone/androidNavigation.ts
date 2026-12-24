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
  /** A sheet, dialog or viewer is on screen. See ../backLayers. */
  layerOpen: boolean;
  inChat: boolean;
  tab: string;
  terminalViewing: boolean;
  financePage: string;
};

export type BackAction =
  | "dismiss-keyboard"
  | "close-layer"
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
  if (state.layerOpen) return "close-layer";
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
