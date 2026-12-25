// What the rail's Scheduled section lists: the recurring loops that are still
// going, in the words the panel uses. Plain functions, tested on their own.

import type { RunnerSnapshot } from "./runner/types.ts";

export type ScheduledStatus = "Waiting for you" | "Running" | "Scheduled" | "Paused";

export interface ScheduledLoop {
  roomId: string;
  runnerId: string;
  title: string;
  cadence: string;
  status: ScheduledStatus;
  /** Higher sorts first: a loop that needs you, then one working, then the next check, then paused. */
  rank: number;
  nextRunAt: number | null;
}

const RANK: Record<ScheduledStatus, number> = { "Waiting for you": 3, Running: 2, Scheduled: 1, Paused: 0 };

/** A cadence the way the panel writes it: 10m, 1h, 45s. Empty when there is no usable interval. */
export function formatCadence(seconds: number | null | undefined): string {
  if (typeof seconds !== "number" || !Number.isFinite(seconds) || seconds <= 0) return "";
  if (seconds % 3600 === 0) return `${seconds / 3600}h`;
  if (seconds % 60 === 0) return `${seconds / 60}m`;
  return `${Math.round(seconds)}s`;
}

/** The one word a loop's state gets in the rail. Finished loops return null. */
export function loopStatus(
  phase: RunnerSnapshot["phase"] | undefined,
  reason?: RunnerSnapshot["reason"],
  limitKind?: RunnerSnapshot["limitKind"],
): ScheduledStatus | null {
  if (phase === "waiting") return "Waiting for you";
  if (phase === "paused") {
    const hardLimit = limitKind === "cost" || limitKind === "invocations" || (reason === "limit" && limitKind == null);
    const needsAttention = hardLimit
      || limitKind === "check_in"
      || reason === "blocked"
      || reason === "stuck"
      || reason === "provider_error"
      || reason === "provider_usage"
      || reason === "configuration"
      || reason === "storage"
      || reason === "approval"
      || reason === "question";
    return needsAttention ? "Waiting for you" : "Paused";
  }
  if (phase === "running") return "Running";
  if (phase === "scheduled") return "Scheduled";
  return null;
}

/** The loop's own words, cut to something that fits a rail row. */
export function loopTitle(snapshot: Pick<RunnerSnapshot, "objective" | "prompt">): string {
  const raw = (snapshot.objective || snapshot.prompt || "").replace(/\s+/g, " ").trim();
  return raw.length > 120 ? `${raw.slice(0, 119).trimEnd()}…` : raw;
}

/**
 * The loops the Scheduled section shows: recurring loops that are neither
 * dismissed nor finished, most urgent first. A loop only appears when the rail
 * knows its thread; an unknown room is left out rather than listed nameless.
 */
export function scheduledLoops(
  runners: Record<string, RunnerSnapshot> | null | undefined,
  titleOf: (roomId: string) => string | undefined,
): ScheduledLoop[] {
  if (!runners) return [];
  const out: ScheduledLoop[] = [];
  for (const [roomId, snapshot] of Object.entries(runners)) {
    if (!snapshot || snapshot.kind !== "loop" || snapshot.dismissed) continue;
    const status = loopStatus(snapshot.phase, snapshot.reason, snapshot.limitKind);
    if (!status) continue;
    const paneTitle = titleOf(roomId)?.trim();
    if (!paneTitle) continue;
    out.push({
      roomId,
      runnerId: snapshot.id,
      title: paneTitle,
      cadence: formatCadence(snapshot.intervalSeconds),
      status,
      rank: RANK[status],
      nextRunAt: typeof snapshot.nextRunAt === "number" && Number.isFinite(snapshot.nextRunAt) ? snapshot.nextRunAt : null,
    });
  }
  return out.sort((a, b) => b.rank - a.rank
    || (a.nextRunAt ?? Infinity) - (b.nextRunAt ?? Infinity)
    || a.title.localeCompare(b.title));
}
