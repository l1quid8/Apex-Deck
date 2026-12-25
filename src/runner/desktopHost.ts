import { runnerAsk, runnerStatus } from './ask.ts';
import type { RunnerKind, RunnerSnapshot } from './types.ts';
import { runnerView } from './viewModel.ts';
import { mutateRunnerDetailed } from './client.ts';

const TERMINAL_PHASES = new Set<string>(['completed', 'ended', 'failed', 'stopped']);
const MIN_INTERVAL_S = 10;
const MAX_INTERVAL_S = 24 * 3600;

export interface RunnerHeaderPill {
  label: string;
  tone: 'active' | 'paused' | 'needs';
}

export type RunnerIntervalBackend = Parameters<typeof mutateRunnerDetailed>[0];

export interface IntervalUpdateResult {
  /** True only when the host applied this update against `snapshot.revision`. */
  ok: boolean;
  /** True when the host rejected the update due to a newer revision. */
  conflict: boolean;
  /** Latest snapshot to render: applied snapshot on success, authoritative snapshot on conflict. */
  snapshot: RunnerSnapshot | null;
}

/** The quiet pill in the thread's header, which opens its Goal or Loop tab. Null once the run is over. */
export function runnerHeaderPill(snapshot: RunnerSnapshot | null): RunnerHeaderPill | null {
  const status = runnerStatus(snapshot);
  if (!snapshot || !status || TERMINAL_PHASES.has(snapshot.phase)) return null;
  // When it needs you the state is the news, so it stands alone.
  if (status.tone === 'needs') return { label: status.text, tone: 'needs' };
  const cadence = snapshot.kind === 'loop' && status.tone === 'active' && snapshot.intervalSeconds ? 'every ' : '';
  return { label: `${snapshot.kind === 'loop' ? 'Loop' : 'Goal'} · ${cadence}${status.text}`, tone: status.tone };
}

/** What the Goal or Loop tab flags while its run waits for you. Undefined when it doesn't. */
export function runnerAttention(snapshot: RunnerSnapshot | null): { kind: RunnerKind; details: string } | undefined {
  const view = runnerView(snapshot, Date.now());
  if (!snapshot || !view?.needsYou || TERMINAL_PHASES.has(snapshot.phase)) return undefined;
  return { kind: snapshot.kind, details: `${snapshot.kind === 'loop' ? 'Loop' : 'Goal'}: ${runnerAsk(snapshot)?.short ?? 'Needs your answer'}` };
}

/**
 * Apply an in-place schedule interval change for a loop via `mutateRunnerDetailed`.
 * Never chains a `resume` action. On a stale-revision conflict, returns `ok: false`,
 * `conflict: true`, and the authoritative snapshot so the panel can refresh honestly.
 */
export async function applyIntervalUpdate(
  backend: RunnerIntervalBackend,
  room: string,
  snapshot: RunnerSnapshot,
  intervalSeconds: number,
): Promise<IntervalUpdateResult> {
  if (snapshot.kind && snapshot.kind !== 'loop') {
    throw new Error('Only loops have a schedule interval.');
  }
  if (!Number.isInteger(intervalSeconds) || intervalSeconds < MIN_INTERVAL_S || intervalSeconds > MAX_INTERVAL_S) {
    throw new Error(`Invalid interval ${intervalSeconds}s: expected integer between ${MIN_INTERVAL_S}s and 24h`);
  }

  const { applied, conflict } = await mutateRunnerDetailed(
    backend,
    room,
    snapshot,
    'update_interval',
    undefined,
    intervalSeconds,
  );
  if (conflict) {
    return { ok: false, conflict: true, snapshot: conflict };
  }
  if (applied) {
    return { ok: true, conflict: false, snapshot: applied };
  }
  return { ok: false, conflict: false, snapshot: null };
}
