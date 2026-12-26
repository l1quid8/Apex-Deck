import type { Access } from "./types";

/** How long an "Access changed to Full at 3:04 PM" line stays in the chat. */
export const ACCESS_NOTE_MS = 8000;

/** The next Access note to clear and how long until then. A note's key is the time it was added. */
export function accessNoteExpiry(notes: { key: number }[], now: number): { key: number; delay: number } | null {
  const oldest = notes[0];
  if (!oldest) return null;
  return { key: oldest.key, delay: Math.max(0, oldest.key + ACCESS_NOTE_MS - now) };
}

/** The Access choices a bot can take, least first. Grok and Muse have no Ask mode. */
export function accessOptions(tool: string | null): { value: Access; text: string; title: string }[] {
  return [
    { value: "read", text: "Read-only", title: "Read files. No edits or commands." },
    ...(tool === "grok" || tool === "muse" ? [] : [{ value: "ask" as const, text: "Ask", title: "Ask before edits and commands." }]),
    { value: "edits", text: "Edit", title: "Edit files; ask before commands where supported." },
    { value: "full", text: "Full", title: "Full access." },
  ];
}

/**
 * The Access a reply started with, by agent, for one changed while it runs. `turn` is when this device saw the reply
 * begin, which is a new time each time the thread loads. `mark` is the machine's own sign of which reply it is.
 */
export type HeldAccess = Map<string, { from: Access; turn: number; mark?: string }>;

/** Note that `agent`'s reply, begun at `turn`, runs on `from` until it ends. */
export function holdAccess(held: HeldAccess, agent: string, turn: number | undefined, from: Access): void {
  if (turn === undefined) return;
  const entry = held.get(agent);
  held.set(agent, { from, turn, ...(entry?.turn === turn && entry.mark !== undefined ? { mark: entry.mark } : {}) });
}

/** What `agent`'s running reply started with, or null when nothing changed during it. A later reply never matches. */
export function heldAccess(held: HeldAccess, agent: string, turn: number | undefined): Access | null {
  const entry = held.get(agent);
  return entry && entry.turn === turn ? entry.from : null;
}

/** Tells an agent's running reply from its next: how far it has read, and its last message, both change once a reply ends. */
export function replyMark(snapshot: { cursors?: Record<string, number>; transcript: readonly { seq: number; speaker: { kind: string; id?: string } }[] }, agent: string): string {
  const said = snapshot.transcript.reduce((last, message) => message.speaker.kind === "bot" && message.speaker.id === agent ? message.seq : last, -1);
  return `${snapshot.cursors?.[agent] ?? 0}:${said}`;
}

/**
 * The thread loaded again. Each reply still running keeps its note under the time it is now known by, and the notes of
 * replies that ended are dropped. `prefix` is what this thread's agents start with in `held`.
 */
export function rejoinHeldAccess(held: HeldAccess, prefix: string, snapshot: Parameters<typeof replyMark>[0], turns: Record<string, { startedAt: number }>): void {
  for (const [key, entry] of held) {
    if (!key.startsWith(prefix)) continue;
    const agent = key.slice(prefix.length);
    const turn = turns[agent]?.startedAt;
    if (turn === undefined || entry.mark === undefined || entry.mark !== replyMark(snapshot, agent)) held.delete(key);
    else entry.turn = turn;
  }
}

/** Notes kept through a restart. Each waits for its thread to load before it shows. */
export function readHeldAccess(raw: string | null): HeldAccess {
  try {
    const saved: unknown = JSON.parse(raw ?? "[]");
    if (!Array.isArray(saved)) return new Map();
    return new Map(saved.flatMap(([agent, from, mark]) =>
      typeof agent === "string" && typeof mark === "string" && ["read", "ask", "edits", "full"].includes(from) ? [[agent, { from: from as Access, turn: -1, mark }] as const] : []));
  } catch { return new Map(); }
}

/** The notes worth keeping through a restart: the newest ones whose reply can be told apart later. */
export function saveHeldAccess(held: HeldAccess): string {
  return JSON.stringify([...held].flatMap(([agent, { from, mark }]) => mark === undefined ? [] : [[agent, from, mark]]).slice(-50));
}
