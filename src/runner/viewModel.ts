import type { RunnerSnapshot } from './types.ts';
import { formatInterval } from './types.ts';

export interface RunnerViewModel {
  id: string;
  kind: 'goal' | 'loop';
  phase: string;
  label: string;
  objective: string;
  metric: string;
  stateLabel: string;
  needsYou: boolean;
  limitHit: boolean;
  paused: boolean;
  running: boolean;
  intervalSeconds?: number;
  nextRunAt?: number | null;
  countdown?: string;
  /** True only when the worker reported real criteria; never fabricated from usage. */
  hasChecklist: boolean;
  checklistDone: number;
  checklistTotal: number;
  /** Descriptive current activity, used when there is no checklist. */
  activityLine: string;
  /** Quiet compact transcript label; empty once the run is over. */
  headerPillLabel: string;
  isTerminal: boolean;
  isCheckIn: boolean;
  elapsedLabel: string;
  scheduleLabel: string;
}

function formatCountdown(nextRunAt: number | null | undefined, nowMs: number): string {
  if (nextRunAt == null) return '';
  const diff = Math.max(0, nextRunAt - nowMs);
  const totalSec = Math.floor(diff / 1000);
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

/** "2m 40s" for a short run, "1h 04m" past an hour. Empty before any time passed. */
export function formatElapsed(elapsedMs: number): string {
  if (!Number.isFinite(elapsedMs) || elapsedMs < 1000) return '';
  const totalSec = Math.floor(elapsedMs / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) return `${h}h ${String(m).padStart(2, '0')}m`;
  if (m > 0) return `${m}m ${String(s).padStart(2, '0')}s`;
  return `${s}s`;
}

export function runnerView(snapshot: RunnerSnapshot | null, nowMs: number): RunnerViewModel | null {
  if (!snapshot || snapshot.dismissed) return null;
  const needsYou = snapshot.phase === 'waiting' || ['blocked','stuck','provider_error','provider_usage','configuration'].includes(snapshot.reason);
  const limitHit = snapshot.reason === 'limit' || snapshot.reason === 'provider_usage';
  const obj = snapshot.objective ?? snapshot.prompt ?? '';
  const checklist = snapshot.checkpoint?.criteria;
  const hasChecklist = !!checklist && checklist.length > 0;
  const checklistDone = hasChecklist ? checklist!.filter(c => c.status === 'done').length : 0;
  const checklistTotal = hasChecklist ? checklist!.length : 0;
  let metric = '';
  if (snapshot.kind === 'goal' && hasChecklist) {
    metric = `✓ ${checklistDone}/${checklistTotal}`;
  } else if (snapshot.kind === 'loop') {
    if (snapshot.phase === 'running') metric = 'Running';
    else if (snapshot.phase === 'scheduled' && snapshot.nextRunAt) metric = `Next in ${formatCountdown(snapshot.nextRunAt, nowMs)}`;
    else metric = `${snapshot.usage.turns}/${snapshot.limits.maxTurns ?? 30} runs`;
  }

  let stateLabel: string = snapshot.phase;
  if (snapshot.phase === 'waiting') stateLabel = 'Needs you';
  else if (snapshot.phase === 'paused') stateLabel = limitHit ? 'Limit hit' : needsYou ? 'Needs you' : 'Paused';
  else if (snapshot.phase === 'running') stateLabel = 'Running';
  else if (snapshot.phase === 'scheduled') stateLabel = 'Scheduled';
  else if (snapshot.phase === 'completed') stateLabel = 'Finished';
  else if (snapshot.phase === 'ended') stateLabel = 'Ended';

  const isTerminal = snapshot.phase === 'completed' || snapshot.phase === 'ended';
  const isCheckIn = snapshot.phase === 'paused' && (snapshot.reason === 'limit' || snapshot.reason === 'stuck');

  // Descriptive activity, never a fake ratio: only the worker's own words, else a plain state word.
  let activityLine = '';
  if (snapshot.kind === 'goal') {
    activityLine = snapshot.checkpoint?.next || snapshot.checkpoint?.done || 'Working';
  } else if (snapshot.phase === 'scheduled') {
    activityLine = 'Monitoring';
  } else {
    activityLine = snapshot.checkpoint?.next || snapshot.checkpoint?.done || 'Working';
  }
  if (snapshot.phase === 'waiting') activityLine = 'Waiting for your answer';
  else if (isTerminal) activityLine = snapshot.phase === 'completed' ? 'Goal completed' : 'Ended';
  else if (snapshot.phase === 'paused') activityLine = isCheckIn ? 'Check-in' : 'Paused';

  const scheduleLabel = snapshot.kind === 'loop' && snapshot.intervalSeconds ? `Every ${formatInterval(snapshot.intervalSeconds)}` : '';

  let headerPillLabel = '';
  if (!isTerminal) {
    const name = snapshot.kind === 'goal' ? 'Goal' : 'Loop';
    const tail = snapshot.kind === 'loop'
      ? (snapshot.intervalSeconds ? formatInterval(snapshot.intervalSeconds) : 'Scheduled')
      : hasChecklist ? `${checklistDone}/${checklistTotal}` : (needsYou ? 'Needs you' : snapshot.phase === 'paused' ? 'Paused' : 'Working');
    headerPillLabel = `${name} · ${tail}`;
  }

  return {
    id: snapshot.id,
    kind: snapshot.kind,
    phase: snapshot.phase,
    label: stateLabel,
    objective: obj,
    metric: needsYou || limitHit || snapshot.phase === 'paused' || snapshot.phase === 'completed' || snapshot.phase === 'ended' ? stateLabel : metric,
    stateLabel,
    needsYou,
    limitHit,
    paused: snapshot.phase === 'paused',
    running: snapshot.phase === 'running' || snapshot.phase === 'scheduled',
    intervalSeconds: snapshot.intervalSeconds,
    nextRunAt: snapshot.nextRunAt ?? null,
    countdown: snapshot.nextRunAt ? formatCountdown(snapshot.nextRunAt, nowMs) : undefined,
    hasChecklist,
    checklistDone,
    checklistTotal,
    activityLine,
    headerPillLabel,
    isTerminal,
    isCheckIn,
    elapsedLabel: isTerminal ? formatElapsed((snapshot.deadlineAt && snapshot.deadlineAt < nowMs ? snapshot.deadlineAt : nowMs) - snapshot.startedAt) : formatElapsed(nowMs - snapshot.startedAt),
    scheduleLabel,
  };
}
