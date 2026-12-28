// Rules for the phone that the desktop doesn't share. The phone connects to
// each machine itself, so one machine being asleep or offline never pauses
// the others, and the phone never calls the Mac "This Mac".

import { contextLevel, countdown, isLow, liveWindows, percent, planLevel, shortCount, windowLabel } from "./battery.ts";
import { findTrigger, insertAt, menuItems, type Trigger } from "./composerMenu.ts";
import { namedIn } from "./recipients.ts";
import { mentionFor, type Mentionable } from "./slug.ts";
import { AGENT_EFFORTS, API_EFFORTS, apiModelGroups, effortLabel, effortsFor, findModel, modelGroups, type ModelGroup } from "./models.ts";
import { mediaKind } from "./media.ts";
import { providerForConfig } from "./providers.ts";
import { applyTurnChange, withTurnSettings } from "./participantSettings.ts";
import { supportsSpeed } from "./speed.ts";
import { normalizeRelayUrl } from "../shared/relayUrl.mjs";
import type { Access, AgentTool, ApiModel, ModelChoice, ParticipantConfig, PlanWindow, Speed, ToolServer } from "./types.ts";

export type MachineKind = "mac" | "server";
export type LinkStatus = "online" | "offline" | "connecting";

export interface DirectMachine {
  id: string;
  name: string;
  kind: MachineKind;
  /** ws:// or wss:// address of that machine's apex-daemon. */
  url: string;
  token: string;
}

/** A machine paired by QR code. The phone reaches it over iroh, by its endpoint ID. */
export interface PairedMachine {
  id: string;
  name: string;
  kind: MachineKind;
  transport: "iroh";
  /** The machine's endpoint ID, 64 hex characters. */
  hostEndpointId: string;
  /** Addresses to try directly, newest from the machine's welcome. */
  addrs: string[];
  /** Canonical relay URL for this machine (official or confirmed self-hosted). Absent on pre-v1.2.0 entries. */
  relay?: string;
  pairedAt: number;
  /** Present when SSH set this machine up. Holds no secret. */
  setup?: MachineSetup;
}

export interface MachineSetup {
  host: string;
  port: number;
  user: string;
  /** A sign-in is in the Keychain, behind Face ID. */
  kept: boolean;
  /** Host channel set up on this server ("stable" | "nightly"). */
  channel?: "stable" | "nightly";
}

export type Machine = DirectMachine | PairedMachine;

export const isPaired = (machine: Machine): machine is PairedMachine => "transport" in machine && machine.transport === "iroh";

/**
 * What reconnects a machine when it changes. A paired machine's addresses
 * aren't in it: new ones are read at the next dial. Its pairedAt is, so pairing
 * again (after the machine revoked this phone, say) opens a fresh connection
 * in place of one that stopped for good.
 */
export function connectionKey(machines: Machine[]): string {
  return machines.map((machine) => isPaired(machine)
    ? `${machine.id}\u0000iroh\u0000${machine.hostEndpointId}\u0000${machine.name}\u0000${machine.pairedAt}`
    : `${machine.id}\u0000${machine.url}\u0000${machine.token}\u0000${machine.name}`).join("\n");
}

/** The machine's welcome lists where it can be dialed now; those replace the saved ones. */
export function withHints(machine: PairedMachine, addrs: unknown, relay?: unknown): PairedMachine {
  const nextAddrs = Array.isArray(addrs) && addrs.every((addr) => typeof addr === "string") ? addrs.slice(0, 16) : null;
  const addrsChanged = nextAddrs !== null && (nextAddrs.length !== machine.addrs.length || nextAddrs.some((addr, at) => addr !== machine.addrs[at]));
  const nextRelay = typeof relay === "string" ? normalizeRelayUrl(relay) : null;
  const relayChanged = nextRelay !== null && nextRelay !== machine.relay;
  if (!addrsChanged && !relayChanged) return machine;
  return {
    ...machine,
    ...(addrsChanged ? { addrs: nextAddrs } : {}),
    ...(relayChanged ? { relay: nextRelay } : {}),
  };
}

export interface LinkView {
  id: string;
  name: string;
  kind: MachineKind;
  status: LinkStatus;
  /** Why the machine turned this phone away, when it did. It won't retry on its own. */
  problem?: string;
  /** Why its service may not match this app (a different build or version), while connected. */
  mismatch?: string;
}

const MAC_ID = "local";

/** The name a phone shows. "This Mac" would mean the phone, so it is refused. */
export function machineName(name: string): string {
  const trimmed = name.trim();
  if (!trimmed || trimmed.toLowerCase() === "this mac") throw new Error("Name the machine. A phone is not This Mac.");
  if (trimmed.length > 40) throw new Error("Keep the name to 40 characters.");
  return trimmed;
}

/** Add a paired machine. The phone has one Mac, which owns the thread list. */
export function addMachine(list: Machine[], next: Machine): Machine[] {
  const name = machineName(next.name);
  const id = next.id.trim();
  if (!id) throw new Error("The machine needs an id.");
  if (next.kind === "mac" && id !== MAC_ID) throw new Error("The Mac's id is local, matching the threads saved on it.");
  if (next.kind === "server" && id === MAC_ID) throw new Error("A server can't use the Mac's id.");
  let made: Machine;
  if (isPaired(next)) {
    if (!/^[0-9a-f]{64}$/.test(next.hostEndpointId)) throw new Error("The machine's endpoint ID is malformed.");
    if (!Array.isArray(next.addrs) || !next.addrs.every((addr) => typeof addr === "string")) throw new Error("The machine's addresses are malformed.");
    let relay: string | undefined;
    if (next.relay !== undefined) {
      const canonical = normalizeRelayUrl(next.relay);
      if (!canonical) throw new Error("The machine's relay URL is malformed.");
      relay = canonical;
    }
    made = { id, name, kind: next.kind, transport: "iroh", hostEndpointId: next.hostEndpointId, addrs: next.addrs.slice(0, 16), ...(relay ? { relay } : {}), pairedAt: next.pairedAt, ...(next.setup ? { setup: next.setup } : {}) };
  } else {
    const url = next.url.trim();
    const token = next.token.trim();
    if (!/^wss?:\/\/[^/\s]+/i.test(url)) throw new Error("The address needs to start with ws:// or wss://.");
    if (!token) throw new Error("The daemon token is missing.");
    made = { id, name, kind: next.kind, url, token };
  }
  if (next.kind === "mac" && list.some((machine) => machine.kind === "mac")) throw new Error("This phone already has a Mac. Unpair it before adding another.");
  if (list.some((machine) => machine.id === id)) throw new Error("That machine is already paired with this phone.");
  if (list.some((machine) => machine.name.toLowerCase() === name.toLowerCase())) throw new Error(`There's already a machine called ${name}.`);
  return [...list, made];
}

/**
 * Changes a paired machine in place, under the same rules as pairing it.
 * Its kind stays. An empty token keeps the one already saved, so fixing an
 * address doesn't mean pasting the token again.
 */
export function editMachine(list: Machine[], id: string, next: Machine): Machine[] {
  const index = list.findIndex((machine) => machine.id === id);
  if (index < 0) throw new Error("That machine isn't paired with this phone.");
  const old = list[index];
  // A QR-paired machine keeps how it's reached; only its name and id change.
  const merged: Machine = isPaired(old)
    ? { ...old, name: next.name, id: next.id }
    : { ...(next as DirectMachine), kind: old.kind, token: (next as DirectMachine).token.trim() || old.token };
  const changed = addMachine(list.filter((_, at) => at !== index), merged).at(-1)!;
  return list.map((machine, at) => at === index ? changed : machine);
}

/** The Mac's server-id-to-daemon table from its saved session, or nothing. */
export function readHostIds(value: unknown): Record<string, string> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const ids: Record<string, string> = {};
  for (const [id, daemon] of Object.entries(value)) if (id && id !== "local" && typeof daemon === "string" && daemon) ids[id] = daemon;
  return ids;
}

/**
 * Give each server the Mac's id for it. `macIds` is the Mac's table (its id ->
 * daemon id); `reached` is the daemon id each connected machine answered with,
 * by the phone's id. Only a daemon the phone actually reached and the Mac
 * names the same is renamed, and only when the Mac's id is free here. This
 * is the same change as editing the id by hand. Returns `list` itself when
 * nothing changes.
 */
export function withMacHostIds(list: Machine[], macIds: Record<string, string>, reached: Record<string, string>): Machine[] {
  let next = list;
  for (const machine of list) {
    if (machine.kind !== "server") continue;
    const daemon = reached[machine.id];
    if (!daemon) continue;
    const macId = Object.keys(macIds).find((id) => macIds[id] === daemon);
    if (!macId || macId === machine.id || next.some((other) => other.id === macId)) continue;
    try { next = editMachine(next, machine.id, { ...machine, id: macId }); } catch { /* left as it is */ }
  }
  return next;
}

export function removeMachine(list: Machine[], id: string): Machine[] {
  return list.filter((machine) => machine.id !== id);
}

/** Disconnection alone does not establish the machine's power state. */
export function pauseLine(machine: { name: string; kind: MachineKind }, status: LinkStatus): string | null {
  if (status !== "offline") return null;
  return `Paused while ${machine.name} reconnects`;
}

/**
 * Words for a machine that refused the phone. A bad token is the usual
 * reason, and retrying won't fix it, so it says what will.
 */
export function refusalLine(name: string, reason: string): string {
  if (/token/i.test(reason)) return `${name} turned this phone away: the token is wrong. Edit ${name} under Machines and paste its token again.`;
  return `${name} turned this phone away: ${reason.replace(/\.$/, "")}.`;
}

/** Why a machine can't be used right now: refused, paused, or still connecting. */
export function downLine(machine: LinkView): string {
  return machine.problem ?? pauseLine(machine, machine.status) ?? `Connecting to ${machine.name}`;
}

/**
 * Whether Send runs on this thread's own machine. An offline machine refuses
 * the send and nothing is queued: the caller keeps the draft. Another
 * machine's status is not consulted.
 */
export function threadSend(links: LinkView[], hostId: string, draft: string, attachments = 0): { enabled: boolean; reason: string } {
  const machine = links.find((link) => link.id === hostId);
  if (!machine || machine.status !== "online") {
    const reason = machine ? downLine(machine) : "This thread's machine isn't paired with this phone.";
    return { enabled: false, reason };
  }
  if (!draft.trim() && attachments === 0) return { enabled: false, reason: "" };
  return { enabled: true, reason: "" };
}

/** The machine's saved Status emojis choice: the top-level setting, else its per-thread copy, else off. */
export function savedStatusEmojis(saved: unknown): boolean {
  const record = (value: unknown) => value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
  const settings = record(saved);
  if (!settings) return false;
  if (typeof settings.statusEmojis === "boolean") return settings.statusEmojis;
  const thread = record(settings.newThread);
  return typeof thread?.status_emojis === "boolean" ? thread.status_emojis : false;
}

/** Admission follows the machine that owns the project's folder. */
export function newThreadGate(target: LinkView | undefined, legacySaveUnavailable = false): { ok: boolean; reason: string } {
  if (!target) return { ok: false, reason: "This thread's machine isn't paired with this phone." };
  if (target.status !== "online") return { ok: false, reason: downLine(target) };
  if (legacySaveUnavailable) return { ok: false, reason: `Update Deck on ${target.name} to start threads while your Mac is offline.` };
  return { ok: true, reason: "" };
}

/** + on a project. An empty unsaved draft is reused; one you've typed in stays put. */
export function pressNewThread(pending: { workspaceId: string; text: string; files: number } | null, workspaceId: string): "open" | "move" | "blocked" {
  if (!pending || pending.workspaceId === workspaceId) return "open";
  if (!pending.text.trim() && pending.files === 0) return "move";
  return "blocked";
}

/** A draft row appears only once something is typed or attached. */
export function draftVisible(text: string, files: number): boolean {
  return text.trim().length > 0 || files > 0;
}

export function threadCount(count: number): string {
  return count === 1 ? "1 thread" : `${count} threads`;
}

/** The first message's words, without a tool's !name, for the thread title. */
export function threadTitleFromMessage(text: string): string {
  const words = text.replace(/!\S+/g, " ").trim().split(/\s+/).filter(Boolean).slice(0, 5).join(" ");
  return words || "New thread";
}

/** The line above a fork's copied history. Once you send, the "nothing runs" sentence goes. */
export function forkLine(fork: { title: string; host: string; at: number; crossed?: true }, messages: number, approvalStays: boolean): string {
  const waiting = messages <= fork.at ? " The history is copied; nothing runs until you send." : "";
  const files = fork.crossed ? ` Files already in that history stay on ${fork.host}.` : "";
  const approval = approvalStays ? ` The approval stays with the original thread on ${fork.host}.` : "";
  return `Forked from “${fork.title}” on ${fork.host}.${waiting}${files}${approval}`;
}

/** Where an approval runs. A Mac folder is never called a server copy. */
export function approvalWhere(name: string, path: string, kind: MachineKind): string {
  const folder = path ? `, in ${path}` : "";
  return kind === "server" ? `${name}${folder} (server copy)` : `${name}${folder}`;
}

const MACHINES_KEY = "apex-deck.phone.machines.v1";

export function machinesKey(): string {
  return MACHINES_KEY;
}

const validSetup = (value: unknown): value is MachineSetup => {
  const setup = value as MachineSetup | null | undefined;
  return !!setup && typeof setup.host === "string" && typeof setup.port === "number" && typeof setup.user === "string" && typeof setup.kept === "boolean"
    && (setup.channel === undefined || setup.channel === "stable" || setup.channel === "nightly");
};

/** Saved pairs, by WebSocket or QR. A bad entry is dropped; the rest are kept. */
export function loadMachines(raw: string | null): Machine[] {
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.flatMap((item): Machine[] => {
      if (!item || typeof item !== "object") return [];
      const candidate = item as Record<string, unknown>;
      if (candidate.kind !== "mac" && candidate.kind !== "server") return [];
      if (typeof candidate.id !== "string" || typeof candidate.name !== "string") return [];
      try {
        if (candidate.transport === "iroh") {
          if (typeof candidate.hostEndpointId !== "string" || !Array.isArray(candidate.addrs)) return [];
          const pairedAt = typeof candidate.pairedAt === "number" ? candidate.pairedAt : 0;
          const relay = typeof candidate.relay === "string" ? normalizeRelayUrl(candidate.relay) ?? undefined : undefined;
          return [addMachine([], { id: candidate.id, name: candidate.name, kind: candidate.kind, transport: "iroh", hostEndpointId: candidate.hostEndpointId, addrs: candidate.addrs as string[], ...(relay ? { relay } : {}), pairedAt, ...(validSetup(candidate.setup) ? { setup: candidate.setup } : {}) })[0]];
        }
        if (typeof candidate.url !== "string" || typeof candidate.token !== "string") return [];
        return [addMachine([], { id: candidate.id, name: candidate.name, kind: candidate.kind, url: candidate.url, token: candidate.token })[0]];
      } catch {
        return [];
      }
    }).filter((machine, index, all) => all.findIndex((other) => other.id === machine.id) === index);
  } catch {
    return [];
  }
}

export function saveMachines(list: Machine[]): string {
  return JSON.stringify(list);
}

/** Who answers is the room's call, as on the desktop: the bots @named, or the last ones named when nobody is. Returns who it went to. */
export async function postRouted(
  backend: { roomTargets(id: string, text: string): Promise<string[]>; roomPostTo(id: string, text: string, targets: string[]): Promise<void> },
  id: string,
  text: string,
): Promise<string[]> {
  const targets = await backend.roomTargets(id, text);
  await backend.roomPostTo(id, text, targets);
  return targets;
}

/** The bots to offer while an @name is typed at the caret, @all first; null when no @ is being typed. `handle` is what picking one writes. */
export function mentionPicks(text: string, caret: number, people: ReadonlyArray<{ id: string; display_name: string; mention?: string }>): { trigger: Trigger; picks: { id: string; label: string; detail: string; handle: string }[] } | null {
  const trigger = findTrigger(text, caret);
  if (trigger?.kind !== "mention") return null;
  const picks = menuItems(trigger, people).flatMap((item) => item.kind === "mention" ? [{ id: item.id, label: item.label, detail: item.detail, handle: item.label.slice(1) }] : []);
  return { trigger, picks };
}

/** Put `@handle ` in place of the @name being typed, or at the end when picked from the + sheet. */
export function pickMention(text: string, caret: number, trigger: Trigger | null, handle: string): { text: string; caret: number } {
  return insertAt(text, trigger, trigger ? caret : text.length, `@${handle} `);
}

/** Tapping a bot in the thread's bar: its @mention goes in front of what's typed, unless the text already names that bot or it has left. */
export function tagFromBar(text: string, who: Mentionable | undefined, people: readonly Mentionable[]): string {
  if (!who) return text;
  // Only the agent itself: "@negron-2" in the box asks for a new copy, and tapping Negron still tags Negron.
  if (namedIn(text, people).includes(who.id)) return text;
  return `@${mentionFor(who)} ${text.replace(/^\s+/, "")}`;
}

/** The bot bar hides while the keyboard is up, whatever was chosen, and comes back as chosen when it goes down. */
export function crewOpen(collapsed: boolean, typing: boolean): boolean {
  return !collapsed && !typing;
}

/** One bar in a held bot's sheet: its context, or one window of its provider's plan. `left` is 0 to 1, null while unknown. */
export interface MeterRow {
  key: string;
  label: string;
  left: number | null;
  /** "82%", or "—" while unknown. */
  value: string;
  /** "36k of 200k tokens", "Resets in 2h14m", or why there is no figure yet. */
  detail: string;
  low: boolean;
  /** Actual reset deadline for a live, provider-reported usage window. */
  resetsAt?: number;
  /** Period shorthand for the compact phone menu; arbitrary provider names remain intact. */
  compactLabel?: string;
}

/** Whether a bot's tool reports its context window at all. */
export function reportsContext(provider: AgentTool | null): boolean {
  return provider !== null && provider !== "grok";
}

/** Context and plan as bars for the sheet a held bot opens: context first, then each plan window, shortest first, as on the desktop's meters. */
export function botMeters(
  provider: AgentTool | null,
  fill: { used: number; window: number; estimated?: boolean } | undefined,
  windows: PlanWindow[] | undefined,
  now: Date,
  /** Dollars left on an API bot's account, when its provider reports them. */
  balance: number | null = null,
): MeterRow[] {
  const nowSeconds = now.getTime() / 1000;
  const context = contextLevel(fill);
  const rows: MeterRow[] = [{
    key: "context",
    label: "Context",
    left: context,
    value: context === null ? "Not reported" : `${percent(context)}%`,
    detail: fill ? `${fill.estimated ? "Estimated · " : ""}${shortCount(Math.max(0, fill.window - fill.used))} of ${shortCount(fill.window)} tokens left` : "Not reported",
    low: isLow(context),
  }];
  if (balance !== null && Number.isFinite(balance)) {
    rows.push({ key: "balance", label: "Balance", left: null, value: `$${balance.toFixed(2)}`, detail: "Prepaid balance on this provider account", low: false });
  }
  const live = provider ? liveWindows(windows ?? [], nowSeconds) : [];
  if (live.length === 0) {
    rows.push({ key: "plan", label: "Plan", left: null, value: "Not reported", detail: "Not reported", low: false });
    return rows;
  }
  for (const w of [...live].sort((a, b) => (a.window_minutes ?? Infinity) - (b.window_minutes ?? Infinity))) {
    const left = Math.max(0, 1 - Math.min(100, w.used_percent) / 100);
    const name = windowLabel(w);
    rows.push({
      key: w.name,
      label: name.charAt(0).toUpperCase() + name.slice(1),
      left,
      value: `${percent(left)}%`,
      detail: w.resets_at != null ? `Resets in ${countdown(w.resets_at, nowSeconds)}` : "",
      low: isLow(left),
      ...(w.resets_at != null ? { resetsAt: w.resets_at } : {}),
      compactLabel: w.window_minutes != null && w.window_minutes > 0
        ? w.window_minutes % 1440 === 0 ? `${w.window_minutes / 1440}d` : w.window_minutes % 60 === 0 ? `${w.window_minutes / 60}h` : `${w.window_minutes}m`
        : name,
    });
  }
  return rows;
}

/** What a bot's pill in the bar shows: a hairline for context left, and a dot when its plan is nearly used up. */
export function pillMeter(
  provider: AgentTool | null,
  fill: { used: number; window: number; estimated?: boolean } | undefined,
  windows: PlanWindow[] | undefined,
  now: Date,
): { context: number | null; low: boolean; planLow: boolean } {
  const context = contextLevel(fill);
  return { context, low: isLow(context), planLow: provider !== null && isLow(planLevel(windows, now.getTime() / 1000)) };
}

/** "12k in · 3.1k out · 4 turns in this thread": what a bot has used here, from the totals saved with the thread. */
export function tokenWords(use: { input: number; output: number; turns: number; input_reported_turns?: number; output_reported_turns?: number; cached_input?: number } | undefined): string {
  if (!use || use.turns === 0) return "Not reported";
  return `${use.input_reported_turns === 0 ? "Not reported" : shortCount(use.input)} in · ${use.output_reported_turns === 0 ? "Not reported" : shortCount(use.output)} out · ${use.turns === 1 ? "1 turn" : `${use.turns} turns`} in this thread · cached input: ${use.cached_input == null ? "Not reported" : shortCount(use.cached_input)}${(use.input_reported_turns ?? use.turns) < use.turns || (use.output_reported_turns ?? use.turns) < use.turns ? " · partial totals" : ""}`;
}

/** What the phone calls each coding AI. */
export const TOOL_LABELS: Record<AgentTool, string> = { claude_code: "Claude Code", codex: "Codex", gemini: "Antigravity", grok: "Grok", muse: "Muse Code" };

/** The models a bot can pick on the phone, as on the desktop: Default and four first, the rest behind More models. */
export function modelChoices(tool: AgentTool, reported: ModelChoice[]): { shown: ModelChoice[]; extra: ModelChoice[]; groups: ModelGroup[] } {
  const groups = modelGroups(tool, reported, TOOL_LABELS[tool]);
  const all = groups.flatMap((group) => group.models);
  return { shown: all.slice(0, 4), extra: all.slice(4), groups };
}

/**
 * The models an API bot can switch to on the phone, from what its provider lists: models that make
 * the same kind of thing as the one it has now (text, picture or video), four first and the rest
 * behind More models. Null while nothing is listed, so the sheet offers a box to type a name.
 */
export function apiModelChoices(models: ApiModel[], current: string): { shown: ModelChoice[]; extra: ModelChoice[]; groups: ModelGroup[] } | null {
  const kind = mediaKind(models.find((m) => m.id === current));
  const same = models.filter((m) => mediaKind(m) === kind);
  if (same.length === 0) return null;
  const groups = apiModelGroups(same);
  const all = groups.flatMap((group) => group.models);
  return { shown: all.slice(0, 4), extra: all.slice(4), groups };
}

/** The model groups a bot's settings are read against: its tool's for a coding agent, its provider's list for an API bot. */
export function botGroups(config: ParticipantConfig, reported: ModelChoice[], apiModels: ApiModel[] = []): ModelGroup[] {
  const backend = config.backend;
  if (backend.kind === "agent") return modelGroups(backend.tool, reported, TOOL_LABELS[backend.tool]);
  if (backend.kind === "open_ai_compatible") return apiModelGroups(apiModels);
  return [];
}

/** Who serves an API bot, in a word: "DeepSeek", "Ollama", or null for any other server. */
export function apiProviderName(config: ParticipantConfig): string | null {
  const provider = providerForConfig(config);
  return provider === "deepseek" ? "DeepSeek" : provider === "ollama" ? "Ollama" : null;
}

/** The reasoning levels a bot's model takes, least first. Empty when it has no such setting. */
export function reasoningLevels(config: ParticipantConfig, groups: ModelGroup[], model: string): string[] {
  const backend = config.backend;
  if (backend.kind === "agent") return effortsFor(AGENT_EFFORTS[backend.tool], groups, model);
  if (backend.kind === "open_ai_compatible") return effortsFor(API_EFFORTS, groups, model);
  return [];
}

const modelOf = (config: ParticipantConfig) => "model" in config.backend ? config.backend.model ?? "" : "";

/** "Latest Opus · High reasoning": a bot's model and reasoning in a few words, then "Fast" when it's set. */
export function settingsLine(config: ParticipantConfig, reported: ModelChoice[], apiModels: ApiModel[] = []): string {
  const backend = config.backend;
  if (backend.kind === "cli") return backend.program;
  if (backend.kind !== "agent" && backend.kind !== "open_ai_compatible") return "Scripted";
  const groups = botGroups(config, reported, apiModels);
  const model = modelOf(config);
  const name = model ? findModel(groups, model)?.label ?? model : "Default model";
  const levels = reasoningLevels(config, groups, model);
  const fast = config.speed === "fast" && phoneSpeed(config) ? " · Fast" : "";
  if (levels.length === 0) return name + fast;
  return `${name} · ${config.effort && levels.includes(config.effort) ? `${effortLabel(config.effort)} reasoning` : "Default reasoning"}${fast}`;
}

/** What the phone changed in a bot's sheet. Only these fields are written; a chat never takes Access. */
export type TurnChange = { model?: string; effort?: string; speed?: Speed | ""; access?: Access };

/**
 * The bot as saved on its machine with only the phone's changes laid over it, so a change made
 * on the Mac to the other field isn't undone. Reasoning the new model can't take goes back to Default.
 */
export function withPhoneChange(saved: ParticipantConfig, change: TurnChange, reported: ModelChoice[], apiModels: ApiModel[] = []): ParticipantConfig {
  const groups = botGroups(saved, reported, apiModels);
  const model = change.model ?? modelOf(saved);
  const effort = change.effort ?? saved.effort ?? "";
  const next = withTurnSettings(saved, model, effort, reasoningLevels(saved, groups, model));
  // Empty Speed follows the tool's own setting, as on the desktop.
  const sped = "speed" in change && phoneSpeed(saved) ? applyTurnChange(next, { speed: change.speed || null }) : next;
  return change.access ? applyTurnChange(sped, { access: change.access }) : sped;
}

/** Whether the bot's backend accepts a speed override. */
export const phoneSpeed = (config: ParticipantConfig) => supportsSpeed(config.backend);

/** Short words that read as capitals in a tool's name. */
const TOOL_CAPS: Record<string, string> = { mcp: "MCP", ai: "AI", api: "API", db: "DB", sql: "SQL", pdf: "PDF", ui: "UI", aws: "AWS", lsp: "LSP", repl: "REPL", github: "GitHub", gitlab: "GitLab" };

const spaced = (raw: string) => raw.replace(/[_-]+/g, " ").replace(/\s+/g, " ").trim();
const titled = (raw: string) => spaced(raw).split(" ").map((word) => TOOL_CAPS[word.toLowerCase()] ?? (word === word.toLowerCase() ? word.charAt(0).toUpperCase() + word.slice(1) : word)).join(" ");

/**
 * "Google Calendar" from "plugin:design:google calendar": a tool server's name without the
 * plugin:, claude.ai and mcp__ namespaces Claude puts on it, plus where it came from.
 */
export function toolWords(raw: string): { name: string; source: string | null } {
  let rest = raw.trim().replace(/^mcp__/, "");
  let source: string | null = null;
  const plugin = /^plugin[:_]([^:_]+)[:_](.+)$/.exec(rest);
  const site = /^claude[._]ai[ _-](.+)$/i.exec(rest);
  if (plugin) { rest = plugin[2]; source = spaced(plugin[1]).toLowerCase() === spaced(rest).toLowerCase() ? null : `${plugin[1]} plugin`; }
  else if (site) { rest = site[1]; source = "claude.ai"; }
  return { name: titled(rest) || raw, source };
}

/** A line naming a tool call, with its server's namespaces dropped: "Using Google Drive: search files". */
export function toolLine(line: string): string {
  const call = (server: string, tool: string) => `${toolWords(server).name}: ${spaced(tool)}`;
  const named = line.replace(/mcp__([\w.-]+?)__([\w-]+)/g, (_, server: string, tool: string) => call(server, tool));
  if (named !== line) return named;
  const using = /^Using ((?:claude_ai|plugin)_\S+) (\S+)$/.exec(line);
  if (using) return `Using ${call(using[1], using[2])}`;
  const titled = /^([\w.-]+): ([\w-]+)$/.exec(line);
  return titled ? call(titled[1], titled[2]) : line;
}

/** The Tools sheet's rows: clean names in order, with the source only where two share a name. */
export function toolRows(tools: readonly ToolServer[]): Array<{ token: string; name: string; source: string | null }> {
  const rows = tools.map((tool) => ({ token: tool.token, ...toolWords(tool.label === tool.token ? tool.token : tool.label) }));
  const count = (name: string) => rows.filter((row) => row.name.toLowerCase() === name.toLowerCase()).length;
  return rows
    .map((row) => ({ ...row, source: count(row.name) > 1 ? row.source ?? toolWords(row.token).source ?? (/^app-/.test(row.token) ? "connector" : null) : null }))
    .sort((a, b) => a.name.localeCompare(b.name) || (a.source ?? "").localeCompare(b.source ?? ""));
}

/** Tools whose name, source or command has every word typed in the search box. */
export function toolSearch<T extends { token: string; name: string; source: string | null }>(rows: readonly T[], query: string): T[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((row) => words.every((word) => `${row.name} ${row.source ?? ""} ${row.token}`.toLowerCase().includes(word)));
}

/**
 * What a finger moving on a bot pill means so far, from where it went down. A short, mostly
 * straight pull down opens the bot's details; sideways or up hands the move to the bar's scroll.
 */
export function pillDrag(dx: number, dy: number): "wait" | "open" | "scroll" {
  const side = Math.abs(dx);
  if (dy < -10 || (side > 10 && side > dy * 0.8)) return "scroll";
  if (dy >= 28 && side <= dy * 0.5) return "open";
  return "wait";
}

/** How much of the menu to show while the finger is still down, in CSS pixels. */
export function pillPullReveal(dx: number, dy: number): number | null {
  return dy >= 5 && pillDrag(dx, dy) !== "scroll" ? dy * 3 : null;
}
