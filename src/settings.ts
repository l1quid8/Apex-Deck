import { readWorktrees, type WorktreePreferences } from "./worktreePreferences.ts";
import { readVoiceSettings } from './voice/settings.ts';
import type { VoiceSettings } from './voice/types.ts';
// App-wide settings, saved in settings.json beside the session file.
//
// Each value is checked when the file is read, so a hand-edited or older
// file loses only the values that make no sense, never the rest.

import type { Access, ParticipantConfig, RoomOptions, TurnPolicy } from "./types";
import { isChipStyle, type ChipParts } from "./botChip.ts";
import { accentHex, readAppearance, themeMode, type AppearanceSettings, type AppearanceValues } from "./themes.ts";
import { readAppearanceDraft, type AppearanceDraft } from "./appearanceDraft.ts";
import { DEFAULT_REASONING_ICON, readReasoningIcon, type ReasoningIconStyle } from "./reasoningIcons.ts";
import { DEFAULT_REPLY_NAMES, readReplyNames, type ReplyNames } from "./replyNames.ts";
import { DEFAULT_THINKING_INDICATOR, readThinkingIndicator, type ThinkingIndicator } from "./thinkingMotion.ts";

/** The glyph field behind empty threads. Saved only after a user changes it; older files omit it. */
export interface LandingTextureSettings {
  enabled: boolean;
  mode: "rainbow" | "single";
  color: string;
  rainbowSpeed: number;
  rippleShape: "diamond" | "logo" | "circle";
}
export const DEFAULT_LANDING_TEXTURE: LandingTextureSettings = {
  enabled: true, mode: "rainbow", color: "#3def91", rainbowSpeed: 1, rippleShape: "diamond",
};

/** Read the landing texture settings, dropping each bad value on its own. */
export function readLandingTexture(raw: unknown): LandingTextureSettings {
  const saved = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  const d = DEFAULT_LANDING_TEXTURE;
  const color = typeof saved.color === "string" && /^#[0-9a-f]{6}$/i.test(saved.color.trim()) ? saved.color.trim().toLowerCase() : d.color;
  return {
    enabled: typeof saved.enabled === "boolean" ? saved.enabled : d.enabled,
    mode: saved.mode === "rainbow" || saved.mode === "single" ? saved.mode : d.mode,
    color,
    rainbowSpeed: typeof saved.rainbowSpeed === "number" && Number.isFinite(saved.rainbowSpeed)
      ? Math.min(3, Math.max(0, saved.rainbowSpeed)) : d.rainbowSpeed,
    rippleShape: saved.rippleShape === "diamond" || saved.rippleShape === "logo" || saved.rippleShape === "circle"
      ? saved.rippleShape : d.rippleShape,
  };
}

/**
 * What the empty-thread field actually draws. Under Clay, a one-color field
 * still on the mint default follows the skin accent instead; any color the
 * user picked (or rainbow mode, or another theme) is left alone. The saved
 * settings are never rewritten, so leaving Clay restores the mint.
 */
export function effectiveLandingTexture(landing: LandingTextureSettings, appearance: AppearanceValues): LandingTextureSettings {
  if (themeMode(appearance) === "clay" && landing.mode === "single" && landing.color.toLowerCase() === DEFAULT_LANDING_TEXTURE.color) {
    return { ...landing, color: accentHex(appearance) };
  }
  return landing;
}

export interface AppSettings {
  /** Host-wide tool batching policy; independent of ordinary tool access. */
  apexCodeMode: "auto" | "off";
  voice?: VoiceSettings;
  /** Saved only after a user changes Appearance; older settings files omit it. */
  appearance?: AppearanceSettings;
  /** Appearance work not applied yet. Deck paints from the keys it would replace, never from this. */
  appearanceDraft?: AppearanceDraft;
  /** Saved only after a user changes the landing texture; older settings files omit it. */
  worktrees?: WorktreePreferences;
  landingTexture?: LandingTextureSettings;
  version: 1;
  /** Tools hidden from the add menus and bot form. */
  disabledProviders: string[];
  /** What a new thread starts with. Threads already made keep their own. */
  newThread: RoomOptions;
  /** The access a bot gets when the add form opens. */
  newBotAccess: Access;
  /** Who bots are working for. Both optional; empty means "the user". */
  userName: string;
  userNickname: string;
  terminal: { fontSize: number; scrollback: number };
  /** Hosts whose pages open in your browser instead of the Preview pane. */
  preview: { openExternally: string[] };
  /** Ask before a steer interrupts a bot mid-turn. A thread can override it. */
  confirmSteer: boolean;
  /** Put one emoji at the front of status lines in new threads. Off by default. */
  statusEmojis: boolean;
  /** Show a Run button on shell code blocks in a bot's reply. */
  codeRunButtons: boolean;
  /** What the heading over each reply names: the agent, its model, or both. */
  replyNames: ReplyNames;
  /** Show a thread's pull request under its title in the sidebar. Each phone keeps its own choice. */
  threadPulls: boolean;
  /** What the bot chips under the message box show. */
  botChips: ChipParts;
  /** The shape and colour of the busy indicator beside a working bot. */
  thinkingIndicator: ThinkingIndicator;
  reasoningIcon: ReasoningIconStyle;
}

export const SCROLLBACK_CHOICES = [1000, 5000, 10000, 50000];
export const FONT_SIZES = { min: 10, max: 20 };
export const MAX_ROUNDS = 10;

export const DEFAULT_SETTINGS: AppSettings = {
  apexCodeMode: "auto",
  version: 1,
  disabledProviders: [],
  newThread: { policy: "mention", max_bot_hops: null, status_emojis: false },
  newBotAccess: "read",
  userName: "",
  userNickname: "",
  terminal: { fontSize: 13, scrollback: 5000 },
  preview: { openExternally: [] },
  confirmSteer: true,
  statusEmojis: false,
  codeRunButtons: true,
  replyNames: DEFAULT_REPLY_NAMES,
  threadPulls: true,
  botChips: { tool: true, effort: true, usage: true },
  thinkingIndicator: DEFAULT_THINKING_INDICATOR,
  reasoningIcon: DEFAULT_REASONING_ICON,
};

const POLICIES: TurnPolicy[] = ["mention", "everyone", "round_robin"];
const ACCESS: Access[] = ["read", "ask", "edits", "full"];

const record = (value: unknown): Record<string, unknown> => (value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {});
const strings = (value: unknown): string[] | null => (Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : null);
const whole = <T extends number | null>(value: unknown, min: number, max: number, fallback: T): number | T =>
  typeof value === "number" && Number.isFinite(value) ? Math.min(max, Math.max(min, Math.round(value))) : fallback;
/** Rounds of bots answering each other: a whole number clamped to the stepper, or null for unlimited. */
const hops = (value: unknown): number | null =>
  whole(value, 0, MAX_ROUNDS, null);

/** Read the bot chip settings, dropping each bad value on its own. */
export function readBotChips(raw: unknown): ChipParts {
  const chips = record(raw);
  const d = DEFAULT_SETTINGS.botChips;
  return {
    ...(isChipStyle(chips.style) ? { style: chips.style } : {}),
    tool: typeof chips.tool === "boolean" ? chips.tool : d.tool,
    effort: typeof chips.effort === "boolean" ? chips.effort : d.effort,
    usage: typeof chips.usage === "boolean" ? chips.usage : d.usage,
  };
}

/** Read a saved settings file. `legacyDisabled` is the provider list older
 *  versions kept in the session file; it is used only when this file has none. */
export function readSettings(raw: unknown, legacyDisabled?: unknown): AppSettings {
  const saved = record(raw);
  const thread = record(saved.newThread);
  const terminal = record(saved.terminal);
  const d = DEFAULT_SETTINGS;
  const appearance = saved.appearance !== null && typeof saved.appearance === "object" && !Array.isArray(saved.appearance) ? readAppearance(saved.appearance) : undefined;
  const reasoningIcon = readReasoningIcon(saved.reasoningIcon);
  const appearanceDraft = readAppearanceDraft(saved.appearanceDraft, appearance?.saved ?? [], reasoningIcon);
  // The top-level switch is the default for new threads. Older files may only
  // carry the per-thread copy; accept either and keep the two in step.
  const statusEmojis = typeof saved.statusEmojis === "boolean"
    ? saved.statusEmojis
    : typeof thread.status_emojis === "boolean" ? thread.status_emojis : d.statusEmojis;
  return {
    ...(saved.voice ? {voice: readVoiceSettings(saved.voice)} : {}),
    apexCodeMode: saved.apexCodeMode === "off" ? "off" : "auto",
    version: 1,
    disabledProviders: strings(saved.disabledProviders) ?? strings(legacyDisabled) ?? [],
    newThread: {
      policy: POLICIES.includes(thread.policy as TurnPolicy) ? thread.policy as TurnPolicy : d.newThread.policy,
      max_bot_hops: hops(thread.max_bot_hops),
      status_emojis: statusEmojis,
    },
    newBotAccess: ACCESS.includes(saved.newBotAccess as Access) ? saved.newBotAccess as Access : d.newBotAccess,
    userName: typeof saved.userName === "string" ? saved.userName : d.userName,
    userNickname: typeof saved.userNickname === "string" ? saved.userNickname : d.userNickname,
    terminal: {
      fontSize: whole(terminal.fontSize, FONT_SIZES.min, FONT_SIZES.max, d.terminal.fontSize),
      scrollback: SCROLLBACK_CHOICES.includes(terminal.scrollback as number) ? terminal.scrollback as number : d.terminal.scrollback,
    },
    preview: {
      openExternally: [...new Set((strings(record(saved.preview).openExternally) ?? []).map((host) => host.trim().toLowerCase()).filter(Boolean))],
    },
    confirmSteer: typeof saved.confirmSteer === "boolean" ? saved.confirmSteer : d.confirmSteer,
    statusEmojis,
    codeRunButtons: typeof saved.codeRunButtons === "boolean" ? saved.codeRunButtons : d.codeRunButtons,
    replyNames: readReplyNames(saved.replyNames),
    threadPulls: typeof saved.threadPulls === "boolean" ? saved.threadPulls : d.threadPulls,
    botChips: readBotChips(saved.botChips),
    thinkingIndicator: readThinkingIndicator(saved.thinkingIndicator),
    reasoningIcon,
    ...(appearance ? { appearance } : {}),
    ...(appearanceDraft ? { appearanceDraft } : {}),
    ...(saved.worktrees ? { worktrees: readWorktrees(saved.worktrees) } : {}),
    ...(saved.landingTexture !== null && typeof saved.landingTexture === "object" && !Array.isArray(saved.landingTexture) ? { landingTexture: readLandingTexture(saved.landingTexture) } : {}),
  };
}

/** The environment variable names saved agents read their keys from, with how many use each. */
export function keyNamesIn(profiles: Pick<ParticipantConfig, "backend">[]): { name: string; uses: number }[] {
  const uses = new Map<string, number>();
  for (const p of profiles) {
    const name = p.backend.kind === "open_ai_compatible" ? p.backend.api_key_env?.trim() : "";
    if (name) uses.set(name, (uses.get(name) ?? 0) + 1);
  }
  return [...uses].sort(([a], [b]) => a.localeCompare(b)).map(([name, n]) => ({ name, uses: n }));
}

/** The name Deck files a provider's API key under, from its base URL: `https://api.venice.ai/api/v1` gives `VENICE_API_KEY`. Empty for local servers and addresses it can't read. */
export function keyNameFor(baseUrl: string): string {
  let host: string;
  try { host = new URL(baseUrl.trim()).hostname.toLowerCase(); } catch { return ""; }
  if (!host || host === "localhost" || /^[\d.]+$/.test(host) || host.includes(":") || host.endsWith(".local")) return "";
  const labels = host.split(".");
  const site = labels.length >= 2 ? labels[labels.length - 2] : labels[0];
  const known: Record<string, string> = { x: "XAI" };
  const word = known[site] ?? site.toUpperCase().replace(/[^A-Z0-9]+/g, "_").replace(/^_+|_+$/g, "");
  return word && /^[A-Z_]/.test(word) ? `${word}_API_KEY` : "";
}
