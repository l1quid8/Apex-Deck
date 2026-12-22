import { formatInterval, type RunnerSnapshot } from './types.ts';
import { runnerView } from './viewModel.ts';
import { mutateRunnerDetailed } from './client.ts';

const TERMINAL_PHASES = new Set<string>(['completed', 'ended', 'failed', 'stopped']);
const MIN_INTERVAL_S = 10;
const MAX_INTERVAL_S = 24 * 3600;

export type RunnerHeaderPillTone = 'active' | 'paused' | 'waiting' | 'attention';

export interface RunnerHeaderPill {
  label: string;
  attention: boolean;
  tone: RunnerHeaderPillTone;
}

export interface RunnerPanelMeta {
  tabLabel: 'Goal' | 'Loop';
  attention: boolean;
  /** Human-readable attention details compatible with RightPanel's `runnerAttention.details`. */
  details?: string;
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

/**
 * Derive the quiet desktop thread-header status pill from the shared `runnerView` model.
 * Returns `null` when there is no active runner or once the run is terminal/dismissed.
 */
export function runnerHeaderPill(
  snapshot: RunnerSnapshot | null,
  hostNowOffsetMs = 0,
  nowMs = Date.now(),
): RunnerHeaderPill | null {
  if (!snapshot || snapshot.dismissed || TERMINAL_PHASES.has(snapshot.phase)) return null;
  const view = runnerView(snapshot, nowMs + hostNowOffsetMs);
  if (!view || view.isTerminal) return null;

  const attention = view.needsYou;
  const tone: RunnerHeaderPillTone = view.waiting
    ? 'waiting'
    : attention
      ? 'attention'
      : view.paused
        ? 'paused'
        : 'active';

  const name = view.kind === 'loop' ? 'Loop' : 'Goal';
  let label = view.headerPillLabel;
  if (view.hardLimit) {
    label = `${name} · Limit hit`;
  } else if (view.waiting || attention) {
    label = `${name} · Waiting for you`;
  } else if (view.paused) {
    label = `${name} · Paused`;
  } else if (view.kind === 'loop') {
    label = `${name} · ${view.intervalSeconds ? formatInterval(view.intervalSeconds) : 'Scheduled'}`;
  } else if (!label) {
    label = `${name} · Working`;
  }

  return { label, attention, tone };
}

/**
 * Derive desktop RightPanel tab metadata (`runnerTabLabel` and `runnerAttention` inputs)
 * from the active thread's runner snapshot. Returns `undefined` when no runner is shown.
 */
export function runnerPanelMeta(
  snapshot: RunnerSnapshot | null,
  hostNowOffsetMs = 0,
  nowMs = Date.now(),
): RunnerPanelMeta | undefined {
  if (!snapshot || snapshot.dismissed) return undefined;
  const view = runnerView(snapshot, nowMs + hostNowOffsetMs);
  if (!view) return undefined;

  const tabLabel: 'Goal' | 'Loop' = view.kind === 'loop' ? 'Loop' : 'Goal';
  const terminal = view.isTerminal || TERMINAL_PHASES.has(snapshot.phase);
  const attention = !terminal && view.needsYou;

  if (!attention) {
    return { tabLabel, attention: false };
  }

  const subject = view.kind === 'loop' ? 'This loop' : 'This goal';
  let details = `${subject} is waiting for you`;
  if (view.hardLimit) {
    details = `${subject} hit a limit: ${view.activityLine}`;
  } else if (view.isCheckIn) {
    details = `${subject} is paused for a check-in`;
  } else if (view.waiting) {
    details = `${subject} is waiting for you`;
  }

  return { tabLabel, attention: true, details };
}

/**
 * Guardrail for the desktop chat send path: ordinary human messages in a thread must
 * never automatically resume a paused runner or approve a waiting approval/question.
 *
 * Resuming, continuing past a check-in, and approving pending requests are always
 * explicit user actions. Always returns `false`.
 */
export function shouldAutoResumeOnChat(_snapshot?: RunnerSnapshot | null): false {
  return false;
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
