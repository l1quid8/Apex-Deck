// Closing and deleting panes.
//
// × on a pane head only ever closes it. A thread that is closed stays saved
// and listed in the rail; deleting one is a separate, confirmed action with
// a short time to undo it. These rules are plain functions so they can be
// tested on their own.

import type { LayoutNode } from "./layout";
import { normalize, validate } from "./layout.ts";
import { normalizeAddress } from "./previewAddress.ts";
import { discardQuestion } from "./unsavedEdits.ts";
import type { Pane, PaneStatus, ThreadStatus } from "./types";
import type { Ask } from "./ConfirmDialog";
import { validArrangement, type Arrangement } from "./paneArrangement.ts";

/** How long a deleted thread can still be brought back. */
export const UNDO_MS = 8000;

/**
 * Whether closing a pane should ask first. Only a terminal can lose work by
 * closing, and only while it is busy or waiting on the person: an idle or
 * exited terminal, and every thread, close at once.
 */
export function closeNeedsConfirm(kind: Pane["kind"], status: PaneStatus): boolean {
  return kind === "terminal" && (status === "working" || status === "needs_input");
}

/**
 * The question before closing one terminal whose machine isn't connected. The
 * order to end its program can't reach it, so closing only takes the pane away.
 */
export function unreachableCloseQuestion(title: string): { title: string; body: string; action: string } {
  return {
    title: `${title}'s machine isn't connected.`,
    body: "Closing the pane now leaves its program running there.",
    action: "Close anyway",
  };
}

/** Asked in its place when that machine connected before the answer: now closing does end the program. */
export function reconnectedCloseQuestion(title: string): { title: string; body: string; action: string } {
  return {
    title: `${title}'s machine is connected again.`,
    body: "Closing the pane now ends it and anything it's running.",
    action: "End and close",
  };
}

/** The words of the question asked before closing a busy terminal. */
export function closeQuestion(title: string, status: PaneStatus): { title: string; body: string; action: string } {
  return {
    title: status === "needs_input" ? `${title} is waiting for you.` : `${title} is still working.`,
    body: "Closing the pane ends it and anything it's running.",
    action: "End and close",
  };
}

/** Panes that are on the deck: not closed, and not on their way to being deleted. */
export function openPanes(panes: Pane[], deleting: ReadonlySet<string>): Pane[] {
  return panes.filter((p) => !p.closed && !deleting.has(p.id));
}

/** The deck a pane sits on: threads on Threads, terminals on Code, a preview wherever it was added. */
export function paneSection(pane: Pick<Pane, "kind" | "deck">): "code" | "threads" {
  if (pane.kind === "chat") return "threads";
  if (pane.kind === "preview") return pane.deck === "threads" ? "threads" : "code";
  return "code";
}

/**
 * What is written to the session file: every thread, and each terminal and
 * preview as a descriptor (its id, workspace, name, and its tool or address;
 * never a terminal's output or its process). A thread waiting out its undo
 * time is still written, so quitting before the time is up keeps it: the
 * delete only happens when the time runs out.
 */
/** Only a real pin is written. `false`, missing, and junk are left off. */
function withPin(pane: Pane, pinned: unknown): Pane {
  if (pinned === true) pane.pinned = true;
  return pane;
}

export function savedPanes(panes: Pane[]): Pane[] {
  return panes.map((p) => {
    if (p.kind === "chat") {
      if (p.pinned === true) return p;
      if (!("pinned" in p)) return p;
      const { pinned: _drop, ...rest } = p;
      return rest;
    }
    if (p.kind === "preview") {
      const preview: Pane = { ...(p.closed ? { closed: true } : {}), id: p.id, workspaceId: p.workspaceId, kind: "preview", title: p.title, url: p.url ?? "" };
      if (p.servedBy) preview.servedBy = p.servedBy;
      if (p.deck === "threads") preview.deck = "threads";
      return withPin(preview, p.pinned);
    }
    const terminal: Pane = { ...(p.closed ? { closed: true } : {}), id: p.id, workspaceId: p.workspaceId, kind: "terminal", title: p.title };
    if (p.agent) terminal.agent = p.agent;
    return withPin(terminal, p.pinned);
  });
}

/**
 * Panes read back from a session file. Older files have no `closed` field,
 * and their threads open as before; they have no terminals either. A
 * terminal comes back as its descriptor only, and the deck shows it Stopped
 * until you start it. A preview comes back with its address, if it is a web
 * address. Anything malformed, repeated, or in a workspace that is gone is
 * left out.
 */
export function loadedPanes(saved: unknown[], workspaceIds: string[]): Pane[] {
  const seen = new Set<string>();
  return saved.flatMap((value): Pane[] => {
    if (!value || typeof value !== "object") return [];
    const p = value as Partial<Pane>;
    if (typeof p.id !== "string" || !p.id || seen.has(p.id)) return [];
    if (typeof p.workspaceId !== "string" || !workspaceIds.includes(p.workspaceId)) return [];
    if (p.kind === "chat") {
      seen.add(p.id);
      const chat: Pane = p.closed ? { ...(p as Pane) } : { ...(p as Pane), closed: false };
      delete chat.pinned;
      return [withPin(chat, p.pinned)];
    }
    if (p.kind === "preview") {
      if (typeof p.title !== "string" || !p.title.trim()) return [];
      seen.add(p.id);
      const preview: Pane = { ...(p.closed ? { closed: true } : {}), id: p.id, workspaceId: p.workspaceId, kind: "preview", title: p.title, url: typeof p.url === "string" ? normalizeAddress(p.url) ?? "" : "" };
      if (typeof p.servedBy === "string" && p.servedBy) preview.servedBy = p.servedBy;
      if (p.deck === "threads") preview.deck = "threads";
      return [withPin(preview, p.pinned)];
    }
    if (p.kind !== "terminal" || typeof p.title !== "string" || !p.title.trim()) return [];
    if (p.agent != null && typeof p.agent !== "string") return [];
    seen.add(p.id);
    const terminal: Pane = { ...(p.closed ? { closed: true } : {}), id: p.id, workspaceId: p.workspaceId, kind: "terminal", title: p.title };
    if (p.agent) terminal.agent = p.agent;
    return [withPin(terminal, p.pinned)];
  });
}

/**
 * Layouts read back from a session file, for the panes that loaded. A layout
 * that can't be read is dropped; a pane that didn't load, or that belongs to
 * the other section, is taken out and its space goes to its neighbours; and
 * a layout with no panes left is dropped.
 */
export function restoredLayouts(saved: unknown, panes: Pane[]): Record<string, LayoutNode> {
  const out: Record<string, LayoutNode> = {};
  if (!saved || typeof saved !== "object" || Array.isArray(saved)) return out;
  for (const [key, value] of Object.entries(saved)) {
    const cut = key.lastIndexOf(":");
    const section = key.slice(cut + 1);
    if (cut < 0 || (section !== "threads" && section !== "code")) continue;
    const workspace = key.slice(0, cut);
    const loaded = new Set(panes.filter((p) => (!workspace || p.workspaceId === workspace) && !p.closed && paneSection(p) === section).map((p) => p.id));
    // Prune only during migration; live layouts no longer edit split trees.
    const prune = (node: LayoutNode | null): LayoutNode | null => {
      if (!node) return null;
      if (node.kind === "leaf") return loaded.has(node.id) ? node : null;
      const kept = node.children.map(prune);
      return normalize({
        ...node,
        children: kept.filter((child): child is LayoutNode => child !== null),
        sizes: node.sizes.filter((_, index) => kept[index] !== null),
      });
    };
    const tree = prune(validate(value));
    if (tree) out[key] = tree;
  }
  return out;
}

/** Save arrangements only for sections belonging to projects still listed. */
export function savedArrangements(arrangements: Record<string, Arrangement>, workspaceIds: string[]): Record<string, Arrangement> {
  const keep = new Set([":threads", ":code", ...workspaceIds.flatMap((id) => [`${id}:threads`, `${id}:code`])]);
  return Object.fromEntries(Object.entries(arrangements).filter(([key]) => keep.has(key)));
}

/** Validate saved order against the live panes in each section. */
export function restoredArrangements(saved: unknown, panes: Pane[]): Record<string, Arrangement> {
  const out: Record<string, Arrangement> = {};
  if (!saved || typeof saved !== "object" || Array.isArray(saved)) return out;
  for (const [key, value] of Object.entries(saved)) {
    const cut = key.lastIndexOf(":"), section = key.slice(cut + 1), workspace = key.slice(0, cut);
    if (cut < 0 || (section !== "threads" && section !== "code")) continue;
    const ids = panes.filter(p => (!workspace || p.workspaceId === workspace) && !p.closed && !p.archived && paneSection(p) === section).map(p => p.id);
    out[key] = validArrangement(value, ids);
  }
  return out;
}

// ------------------------------------------------- removing a workspace

/** What is going on in a workspace about to be removed from the list. */
export interface RemoveCounts {
  /** Terminals that are working, and terminals waiting for you: the two states closeNeedsConfirm asks about. */
  working: number;
  waiting: number;
  /** Threads with a bot replying and none on a card, and threads with a bot stopped on a card. */
  replying: number;
  asking: number;
  /** Every thread of the workspace. They all stay saved. */
  threads: number;
}

export function removeCounts(terminals: PaneStatus[], threads: (ThreadStatus | undefined)[]): RemoveCounts {
  return {
    working: terminals.filter((s) => closeNeedsConfirm("terminal", s) && s === "working").length,
    waiting: terminals.filter((s) => closeNeedsConfirm("terminal", s) && s === "needs_input").length,
    replying: threads.filter((t) => t !== undefined && t.waiting.length === 0 && t.replying.length > 0).length,
    asking: threads.filter((t) => t !== undefined && t.waiting.length > 0).length,
    threads: threads.length,
  };
}

const many = (n: number, noun: string) => `${n} ${noun}${n === 1 ? "" : "s"}`;
const isAre = (n: number) => (n === 1 ? "is" : "are");

/** "2 terminals are working and 1 is waiting for you." Empty when both counts are 0. */
function busySentence(noun: string, doing: string, active: number, waiting: number): string {
  if (active > 0 && waiting > 0) return `${many(active, noun)} ${isAre(active)} ${doing} and ${waiting} ${isAre(waiting)} waiting for you.`;
  if (active > 0) return `${many(active, noun)} ${isAre(active)} ${doing}.`;
  if (waiting > 0) return `${many(waiting, noun)} ${isAre(waiting)} waiting for you.`;
  return "";
}

/**
 * The question asked before removing a workspace from the list, or `null`
 * to remove it at once because nothing in it is running. Clauses whose
 * count is 0 are left out.
 */
/** What removing a workspace ends now; "" when nothing in it runs. */
function endingNow(counts: RemoveCounts): string {
  const terminals = counts.working + counts.waiting;
  const threads = counts.replying + counts.asking;
  return [
    busySentence("terminal", "working", counts.working, counts.waiting),
    terminals === 0 ? "" : terminals === 1 ? "It ends now." : "They end now.",
    busySentence("thread", "replying", counts.replying, counts.asking),
    threads === 0 ? "" : threads === 1 ? "It stops now." : "They stop now.",
  ].filter(Boolean).join(" ");
}

export function removeQuestion(name: string, counts: RemoveCounts): { title: string; body: string; action: string } | null {
  const ending = endingNow(counts);
  if (!ending) return null;
  const body = [
    ending,
    counts.threads === 0 ? "" : counts.threads === 1
      ? "Its thread stays saved and comes back if you add the folder again."
      : `Its ${counts.threads} threads stay saved and come back if you add the folder again.`,
  ].filter(Boolean).join(" ");
  return { title: `Remove ${name} from the list?`, body, action: "Remove from list" };
}

/** The sidebar's Remove project… always asks: what ends now, if anything, and that nothing is deleted. */
export function removeProjectQuestion(name: string, counts: RemoveCounts): { title: string; body: string; action: string } {
  const kept = counts.threads === 0 ? "Its folder on disk isn't deleted."
    : `Its folder on disk isn't deleted. Its ${counts.threads === 1 ? "thread leaves" : `${counts.threads} threads leave`} the app with it; Undo brings them back for a few seconds.`;
  return { title: `Remove ${name} from the list?`, body: [endingNow(counts), kept].filter(Boolean).join(" "), action: "Remove project" };
}

// ------------------------------------------------------------- quitting

/** A terminal pane when the app is asked to quit. */
export interface TerminalNow {
  title: string;
  workspace: string;
  /** Runs a coding agent rather than a plain shell. */
  agent: boolean;
  /** Its program has ended. Read this, not `status`: a failed exit shows as "failed". */
  exited: boolean;
  status: PaneStatus;
}

/** A thread when the app is asked to quit. `status` is missing until it has reported. */
export interface ThreadNow {
  title: string;
  workspace: string;
  status: ThreadStatus | undefined;
}

/** Something still running when the app is asked to quit. */
export interface Running {
  /** The bare name: "Codex", "Null". */
  name: string;
  /** The thread a bot is in; empty for a terminal. */
  thread: string;
  workspace: string;
  state: "working" | "replying" | "waiting" | "idle";
}

/** How many running things the quit question lists before "and n more". */
export const QUIT_ROWS = 5;

/**
 * What quitting would end: every agent terminal that hasn't exited, a plain
 * shell only while it is working or waiting, and every bot replying or
 * stopped on a card.
 */
export function stillRunning(terminals: TerminalNow[], threads: ThreadNow[]): Running[] {
  const out: Running[] = [];
  for (const t of terminals) {
    if (t.exited) continue;
    const state = t.status === "needs_input" ? "waiting" : t.status === "working" ? "working" : "idle";
    // A shell sitting at its prompt has nothing to lose.
    if (!t.agent && state === "idle") continue;
    out.push({ name: t.title, thread: "", workspace: t.workspace, state });
  }
  for (const t of threads) {
    for (const name of t.status?.waiting ?? []) out.push({ name, thread: t.title, workspace: t.workspace, state: "waiting" });
    for (const name of t.status?.replying ?? []) out.push({ name, thread: t.title, workspace: t.workspace, state: "replying" });
  }
  return out;
}

/** A personal Assistant, as usePersonalAssistants lists it, when the app is asked to quit. */
export interface AssistantNow {
  name: string;
  /** Its service is this Mac's. */
  onThisMac: boolean;
  /** Its machine isn't answering. */
  offline: boolean;
  /** `operation.host` is the machine a command runs on. */
  personalTasks: readonly { goal: string; status: string; deletedAt?: number; operation?: { host: string } }[];
  /** Messages it took in; `received` or `processing` means a reply is on its way. */
  events: readonly { state: string }[];
}

/**
 * What stopping this Mac's service would end of the assistants' work: for one
 * whose service is here, a reply it is writing and each task running now; for
 * one elsewhere, a command it is running on this Mac (`thisMac`, this Mac's
 * host id). Queued, waiting and held work is saved with the assistant and
 * carries on after the service is back. An assistant here whose service isn't
 * answering has nothing running. One elsewhere whose machine isn't answering
 * still counts by its last-known tasks: a command it started here keeps
 * running, and its result is delivered once that machine reconnects.
 */
export function assistantsRunning(assistants: readonly AssistantNow[], thisMac: string | undefined): Running[] {
  const out: Running[] = [];
  for (const a of assistants) {
    if (a.onThisMac && a.offline) continue;
    if (a.onThisMac && a.events.some((e) => e.state === "received" || e.state === "processing")) out.push({ name: a.name, thread: "", workspace: "", state: "replying" });
    for (const t of a.personalTasks) {
      const here = a.onThisMac || (thisMac !== undefined && t.operation?.host === thisMac);
      if (here && t.status === "running" && t.deletedAt == null) out.push({ name: a.name, thread: "", workspace: t.goal.slice(0, 60), state: "working" });
    }
  }
  return out;
}

const STATE_WORDS: Record<Running["state"], string> ={ waiting: "Waiting for you", working: "Working", replying: "Replying", idle: "Idle" };
const STATE_ORDER: Running["state"][] = ["waiting", "working", "replying", "idle"];

/**
 * The question asked before quitting, or `null` to quit at once because
 * nothing is running or, with `stopsWork` false, because quitting ends none
 * of it. Rows are most urgent first, at most QUIT_ROWS of them,
 * then "and n more".
 */
export function quitQuestion(busy: Running[], stopsWork = true): { title: string; body: string; rows: string[]; action: string } | null {
  // On another machine, or a daemon this app didn't start, quitting ends nothing.
  if (busy.length === 0 || !stopsWork) return null;
  const sorted = [...busy].sort((a, b) => STATE_ORDER.indexOf(a.state) - STATE_ORDER.indexOf(b.state));
  const rows = sorted
    .slice(0, QUIT_ROWS)
    .map((r) => [r.thread ? `${r.name} in ${r.thread}` : r.name, r.workspace, STATE_WORDS[r.state]].filter(Boolean).join(" · "));
  if (sorted.length > QUIT_ROWS) rows.push(`and ${sorted.length - QUIT_ROWS} more`);
  const title = busy.length === 1 && busy[0].state === "waiting"
    ? `${busy[0].name} is waiting for you.`
    : busy.length === 1 ? "1 agent is still running." : `${busy.length} agents are still running.`;
  return {
    title,
    body: "Quitting ends them and anything they're running. Threads and their messages are saved; replies in progress are not.",
    rows,
    action: "Quit and end them",
  };
}

/**
 * What quitting asks, one after another; empty to quit at once. First unsaved
 * file edits in this window, which are lost whether or not the work goes on:
 * Deck exits without the editor's own warning. Then busy agents (`quitQuestion`).
 */
export function quitQuestions(unsavedFile: string | null, busy: Running[], stopsWork = true): Ask[] {
  return [unsavedFile ? discardQuestion(unsavedFile) : null, quitQuestion(busy, stopsWork)].filter((ask): ask is Ask => ask !== null);
}

// ------------------------------------------------------- closing them all

/** A pane on the deck when Close all is pressed. */
export interface PaneNow {
  id: string;
  kind: Pane["kind"];
  title: string;
  workspace: string;
  /** A terminal whose program is running. */
  running: boolean;
  /** Its machine is connected, so ending its program works. */
  reachable: boolean;
}

/**
 * What Close all does. `now` closes at once: threads, previews, and terminals
 * whose program has ended or never started. `ask` is every other terminal,
 * however quiet: Deck can't tell a shell at its prompt from a dev server or an
 * editor with unsaved work. They stay open unless `question` is confirmed. It
 * names them all, without a state that changes from second to second. `stay` is
 * every running terminal whose program can't be ended from here.
 */
export function closeAllPlan(panes: PaneNow[]): { now: string[]; ask: string[]; stay: string[]; question: Ask | null } {
  const running = panes.filter((p) => p.kind === "terminal" && p.running);
  const now = panes.filter((p) => !running.includes(p)).map((p) => p.id);
  const stay = running.filter((p) => !p.reachable).map((p) => p.id);
  const asked = running.filter((p) => p.reachable);
  const one = asked.length === 1;
  return {
    now,
    ask: asked.map((p) => p.id),
    stay,
    question: asked.length === 0 ? null : {
      title: one ? `${asked[0].title} is still running.` : `${asked.length} terminals are still running.`,
      body: one ? "Closing it ends it and anything it's running." : "Closing them ends them and anything they're running.",
      rows: asked.map((p) => [p.title, p.workspace].filter(Boolean).join(" · ")),
      action: "End and close",
      cancel: "Keep open",
    },
  };
}

/** Said when Close all leaves terminals of a disconnected machine open. */
export function stayedOpen(count: number): string {
  return count === 1
    ? "1 terminal stayed open because its machine isn't connected."
    : `${count} terminals stayed open because their machines aren't connected.`;
}
