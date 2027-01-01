import type { Signal } from "./attention";
import type { BackgroundCommand, PaneStatus, ParticipantBackend, RoomEvent, ThreadStatus } from "./types";
import { currentActivityLabel, type TurnSteps } from "./workSteps.ts";

/** "Opus", "Opus and Codex", "Opus, Codex and Gemini". */
export function joinNames(names: string[]): string {
  if (names.length < 2) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** The verb after the names of bots stopped on an approval card. */
export function waitingVerb(count: number): string {
  return count === 1 ? "is waiting for you" : "are waiting for you";
}

/**
 * What the empty message box says Enter will do. `to` names who gets the
 * message (recipientName): whoever gets a message with no @.
 */
export function composerCopy(busy: boolean, empty: boolean, extra: { quoting?: boolean; to?: string | null; tldr?: boolean; plan?: boolean } = {}): { placeholder: string } {
  if (empty) return { placeholder: "Add a model to start" };
  const { to } = extra;
  // While quoting, the placeholder suggests what to ask about the quote.
  const placeholder = extra.quoting ? "e.g. Check this against the tests and say what breaks"
    : busy ? (to ? `Queue for ${to}… (⌘↵ steers)` : "Queue a message… (⌘↵ steers)")
    : extra.plan ? "Plan with the agents — nothing gets changed…"
    : extra.tldr ? (to ? `TL;DR to ${to}: short answers` : "TL;DR mode: short answers")
    : to ? `Message ${to}…` : "Message the room…";
  return { placeholder };
}

/** The phone's copy for a send that waits behind a Host turn. */
export function phoneQueueCopy(recipient: string): { placeholder: string; sendLabel: string } {
  return {
    placeholder: `Queue for ${recipient}…`,
    sendLabel: `Queue for ${recipient}. It goes when ${recipient} finishes`,
  };
}

/** Single-line label for an active `task run` background command. */
export function backgroundCommandLabel(cmd: Pick<BackgroundCommand, "command" | "status">): string {
  const oneLine = cmd.command.replace(/\s+/g, " ").trim();
  const shown = oneLine.length > 64 ? `${oneLine.slice(0, 63)}…` : oneLine;
  const prefix = cmd.status === "delivering" ? "Finishing" : "Watching";
  return shown ? `${prefix}: ${shown}` : prefix;
}

/** Tuple key for host-scoped thread state (`[hostId, roomId]`), safe for arbitrary characters in either id. */
export const hostRoomKey = (hostId: string, roomId: string): string => JSON.stringify([hostId, roomId]);

/** Extract the `hostId` from a `hostRoomKey`, or `null` if malformed. */
export function hostOfRoomKey(key: string): string | null {
  try {
    const parsed = JSON.parse(key);
    return Array.isArray(parsed) && parsed.length === 2 && typeof parsed[0] === "string" && typeof parsed[1] === "string"
      ? parsed[0]
      : null;
  } catch {
    return null;
  }
}

/** Replace one host's background-command entries while leaving every other host's entries intact. */
export function replaceHostBackgroundCommands<T extends readonly BackgroundCommand[]>(
  all: Readonly<Record<string, T>>,
  hostId: string,
  byRoom: Readonly<Record<string, T>>,
): Record<string, T> {
  const next: Record<string, T> = {};
  for (const [key, value] of Object.entries(all)) {
    if (hostOfRoomKey(key) !== hostId) next[key] = value;
  }
  for (const [roomId, commands] of Object.entries(byRoom)) {
    if (commands.length > 0) next[hostRoomKey(hostId, roomId)] = commands;
  }
  return next;
}

/**
 * What a thread tells App: the pane head's words, and who is replying,
 * watching a background command, or stopped on a card. `working` holds every
 * bot with a turn running, `asking` every bot with an open approval card.
 * Names follow the room's order.
 */
export function threadStatusOf(bots: { id: string; display_name: string }[], working: string[], asking: string[], watching: string[] = []): ThreadStatus {
  const count = bots.length === 0 ? "No agents yet" : bots.length === 1 ? "1 agent" : `${bots.length} agents`;
  const watchingOnly = bots.filter((bot) => watching.includes(bot.id) && !working.includes(bot.id) && !asking.includes(bot.id)).map((bot) => bot.display_name);
  const suffix = working.length > 0 ? " · replying" : watchingOnly.length > 0 ? " · watching" : "";
  return {
    text: `${count}${suffix}`,
    replying: bots.filter((bot) => working.includes(bot.id) && !asking.includes(bot.id)).map((bot) => bot.display_name),
    waiting: bots.filter((bot) => asking.includes(bot.id)).map((bot) => bot.display_name),
    ...(watchingOnly.length > 0 ? { watching: watchingOnly } : {}),
    who: bots.map((bot) => bot.display_name),
  };
}

/** A thread's lifecycle is explicit: silence never means its work has ended. */
export function threadPaneStatus(status: ThreadStatus | undefined, signal: Signal | undefined): PaneStatus {
  if (status?.waiting.length || signal?.blocking) return "needs_input";
  // A new turn or active background command supersedes attention left over from the previous round.
  if (status?.busy || status?.replying.length || status?.watching?.length) return "working";
  return signal?.kind ?? "idle";
}

/** Time since a turn began: 8s, 1m 05s. */
export function elapsed(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  return `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, "0")}s`;
}

/** After this long with nothing heard, a command-line bot reads as quiet. */
export const QUIET_AFTER_MS = 5 * 60_000;
/** Command-line turns stop after this many minutes of silence (TURN_TIMEOUT in crates/apex-adapters/src/cli.rs). */
export const SILENCE_LIMIT_MINUTES = 15;

/** Whether a bot runs as a command-line tool, which the silence limit applies to. */
export function isCommandLine(backend: ParticipantBackend): boolean {
  return backend.kind === "agent" || backend.kind === "cli";
}

const HEARD = new Set<RoomEvent["type"]>(["turn_started", "delta", "activity", "changed", "context_usage", "tool_servers", "approval_resolved"]);

/**
 * The bot an event shows is alive, as the silence limit counts it: any
 * update from its turn, or an answer to its card (waiting on a card never
 * counts as silence). Null for every other event.
 */
export function heardFrom(event: RoomEvent): string | null {
  if (!HEARD.has(event.type) || !("id" in event) || typeof event.id !== "string") return null;
  return event.id;
}

/** What a bot is doing now: its latest step while it uses a tool, else Thinking or Writing. A step saying it waits for approval is over once that is answered. */
export function doingNow(turn: { phase: "thinking" | "tool" | "writing"; steps: readonly string[]; work?: TurnSteps }): string {
  const active = currentActivityLabel(turn.work, turn.steps, turn.phase);
  if (active) return active;
  return turn.phase === "tool" ? "Working" : turn.phase === "writing" ? "Writing" : "Thinking";
}

/** "Quiet 6m · stops at 15m", once a command-line bot has said nothing for 5 minutes. Null before then, and for other bots (`since` null). */
export function quietLine(since: number | null, now: number): string | null {
  if (since === null || now - since < QUIET_AFTER_MS) return null;
  return `Quiet ${Math.floor((now - since) / 60_000)}m · stops at ${SILENCE_LIMIT_MINUTES}m`;
}

/** One bot producing a reply, as the pane head describes it. */
export interface BotProgress {
  name: string;
  /** From doingNow. */
  doing: string;
  /** When its turn started, in milliseconds since the epoch. */
  startedAt: number;
  /** When it was last heard from, for command-line bots; null for others. */
  heardAt: number | null;
  /** True for a background `task run` watcher rather than a live model turn. */
  watching?: boolean;
}

/**
 * The muted words in a thread's pane head when no flag shows
 * (ThreadStatus.text): "Null · Running: npm test · 1m 12s" for one bot at
 * work, "2 replying · Null: Editing src/App.tsx" for more, and the number
 * of bots otherwise. A quiet command-line bot is named first, with its
 * warning in place of its step.
 */
export function headLine(bots: number, replying: readonly BotProgress[], now: number): string {
  if (replying.length === 0) return bots === 0 ? "No agents yet" : bots === 1 ? "1 agent" : `${bots} agents`;
  if (replying.length === 1) {
    const bot = replying[0];
    return `${bot.name} · ${quietLine(bot.heardAt, now) ?? `${bot.doing} · ${elapsed(now - bot.startedAt)}`}`;
  }
  const named = replying.find((bot) => quietLine(bot.heardAt, now) !== null) ?? replying[0];
  const verb = replying.every((bot) => bot.watching) ? "watching" : "replying";
  return `${replying.length} ${verb} · ${named.name}: ${quietLine(named.heardAt, now) ?? named.doing}`;
}

/** A terminal's head while output keeps coming: "Working", then "Working 4m" once a run passes a minute. */
export function workingFor(startedAt: number, now: number): string {
  const minutes = Math.floor((now - startedAt) / 60_000);
  return minutes >= 1 ? `Working ${minutes}m` : "Working";
}
