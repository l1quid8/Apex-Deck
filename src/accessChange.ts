import type { Access, RoomEvent } from "./types";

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

/** Where a thread stood during a reply: the agent's last message, yours, and how far the machine says the agent has read. */
interface ReplyMark { said: number; heard: number; read?: number }

/**
 * The Access a reply started with, by agent, for one changed while it runs. `turn` is when this device saw the reply
 * begin, which is a new time each time the thread loads. `mark` tells the reply from the agent's next one by then.
 */
export type HeldAccess = Map<string, { from: Access; turn: number; mark?: ReplyMark }>;

type Said = { seq: number; speaker: { kind: string; id?: string } };

/** Note that `agent`'s reply, begun at `turn`, runs on `from` until it ends. */
export function holdAccess(held: HeldAccess, agent: string, turn: number | undefined, from: Access, mark?: ReplyMark): void {
  if (turn === undefined) return;
  const entry = held.get(agent);
  held.set(agent, { from, turn, mark: entry?.turn === turn && entry.mark ? entry.mark : mark });
}

/** What `agent`'s running reply started with, or null when nothing changed during it. A later reply never matches. */
export function heldAccess(held: HeldAccess, agent: string, turn: number | undefined): Access | null {
  const entry = held.get(agent);
  return entry && entry.turn === turn ? entry.from : null;
}

/** The mark of the reply `agent` is on. `cursors` come only with a snapshot, so `read` can be filled in later. */
export function replyMark(messages: readonly Said[], agent: string, cursors?: Record<string, number>): ReplyMark {
  const last = (is: (speaker: Said["speaker"]) => boolean) => messages.reduce((seq, message) => is(message.speaker) ? message.seq : seq, -1);
  return { said: last((speaker) => speaker.kind === "bot" && speaker.id === agent), heard: last((speaker) => speaker.kind === "human"),
    ...(cursors ? { read: cursors[agent] ?? 0 } : {}) };
}

/**
 * The thread loaded again. Each reply still running keeps its note under the time it is now known by, and the notes of
 * replies that ended are dropped. `prefix` is what this thread's agents start with in `held`. One that was stopped
 * leaves nothing of its own behind, so a new message of yours since then also drops the note: better none than a wrong one.
 */
export function rejoinHeldAccess(held: HeldAccess, prefix: string, snapshot: { cursors?: Record<string, number>; transcript: readonly Said[] }, turns: Record<string, { startedAt: number }>): void {
  for (const [key, entry] of held) {
    if (!key.startsWith(prefix)) continue;
    const agent = key.slice(prefix.length), turn = turns[agent]?.startedAt, was = entry.mark;
    const now = replyMark(snapshot.transcript, agent, snapshot.cursors ?? {});
    if (turn === undefined || !was || was.said !== now.said || was.heard !== now.heard || (was.read !== undefined && was.read !== now.read)) held.delete(key);
    else { entry.turn = turn; entry.mark = now; }
  }
}

/** Follow the open thread, so a reply that ends takes its note with it, also when it is stopped and says nothing. True when a note changed. */
export function followHeldAccess(held: HeldAccess, prefix: string, event: RoomEvent): boolean {
  const here = () => [...held].filter(([key]) => key.startsWith(prefix));
  switch (event.type) {
    case "message_added": {
      if (event.message.speaker.kind === "bot") return held.delete(prefix + event.message.speaker.id);
      // Yours, said while the reply runs: it is still the same reply.
      const running = here().filter(([, entry]) => entry.turn !== -1 && entry.mark);
      for (const [, entry] of running) entry.mark = { ...entry.mark!, heard: event.message.seq };
      return running.length > 0;
    }
    case "turn_started": case "participant_idle": case "passed": case "failed": case "compacted":
      return held.delete(prefix + event.id);
    case "stopped": case "idle":
      return here().map(([key]) => held.delete(key)).length > 0;
    default:
      return false;
  }
}

/** Notes kept through a restart. Each waits for its thread to load before it shows. */
export function readHeldAccess(raw: string | null): HeldAccess {
  try {
    const saved: unknown = JSON.parse(raw ?? "[]");
    if (!Array.isArray(saved)) return new Map();
    return new Map(saved.flatMap(([agent, from, said, heard, read]) =>
      typeof agent === "string" && ["read", "ask", "edits", "full"].includes(from) && Number.isInteger(said) && Number.isInteger(heard)
        ? [[agent, { from: from as Access, turn: -1, mark: { said, heard, ...(Number.isInteger(read) ? { read } : {}) } }] as const] : []));
  } catch { return new Map(); }
}

/** The notes worth keeping through a restart: the newest ones whose reply can be told apart later. */
export function saveHeldAccess(held: HeldAccess): string {
  return JSON.stringify([...held].flatMap(([agent, { from, mark }]) => mark ? [[agent, from, mark.said, mark.heard, mark.read ?? null]] : []).slice(-50));
}
