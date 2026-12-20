import type { Backend } from '../backend.ts';
import { parseRunnerCommand } from './commands.ts';
import { validateLimits, type RunnerSnapshot, type RunnerKind, type RunnerLimits, type RunnerActionTag, type RunnerConfig } from './types.ts';

type Transport = Pick<Backend, 'roomRunnerState' | 'roomRunnerStart' | 'roomRunnerAction'> & Partial<Pick<Backend,'roomState'>>;

/** What actually happened: an applied snapshot, or the authoritative one that beat us. */
export interface RunnerMutation {
  applied: RunnerSnapshot | null;
  conflict: RunnerSnapshot | null;
}

/**
 * Send one action and report honestly. A revision conflict is not a success: the caller
 * gets the authoritative snapshot back so the panel can refresh instead of claiming the edit.
 */
export async function mutateRunnerDetailed(backend: Transport, room: string, snapshot: RunnerSnapshot, action: RunnerActionTag, limits?: RunnerLimits, intervalSeconds?: number): Promise<RunnerMutation> {
  if (!backend.roomRunnerAction) throw Error('This host does not support goals and loops. Update the host.');
  const result = await backend.roomRunnerAction(room, snapshot.id, snapshot.revision, crypto.randomUUID(), {action, limits, intervalSeconds});
  return { applied: result.applied ?? null, conflict: result.conflict ?? null };
}

export async function mutateRunner(backend: Transport, room: string, snapshot: RunnerSnapshot, action: RunnerActionTag, limits?: RunnerLimits, intervalSeconds?: number): Promise<RunnerSnapshot | null> {
  const { applied, conflict } = await mutateRunnerDetailed(backend, room, snapshot, action, limits, intervalSeconds);
  return applied ?? conflict ?? null;
}

export async function runnerCommand(backend: Transport, room: string, kind: RunnerKind, arg: string, workers: string[], limits: RunnerLimits, config: RunnerConfig = {}) {
  if ((backend as Backend).supports?.('room_runner_v1')===false || !backend.roomRunnerState) throw Error('This host does not support goals and loops. Update the host.');
  const command = parseRunnerCommand(kind, arg);
  if (command.kind === 'error') throw Error(command.message);
  const snapshot = await backend.roomRunnerState(room);
  if (command.kind === 'start') {
    if (snapshot && !['completed','ended'].includes(snapshot.phase)) throw Error(`A ${snapshot.kind} already owns this thread. End it first.`);
    if (!backend.roomRunnerStart) throw Error('This host does not support goals and loops.');
    validateLimits(limits, kind);
    workers=config.workers??workers;
    if (!workers.length) throw Error('Select at least one worker.');
    const roomRevision=backend.roomState?(await backend.roomState(room)).roomRevision:0;
    const result = await backend.roomRunnerStart(room, '', roomRevision??0, crypto.randomUUID(), {schemaVersion:1, kind, objective:command.objective, prompt:command.prompt, intervalSeconds:command.intervalSeconds, workers, limits, checker:config.checker, checks:config.checks});
    if (!result.applied) throw Error('Another client changed this thread. Review the current runner before starting.');
    return {snapshot:result.applied as RunnerSnapshot};
  }
  if (snapshot && snapshot.kind !== kind) throw Error(`This thread has a ${snapshot.kind}. Use /${snapshot.kind} controls.`);
  if (command.kind === 'show') return {snapshot, show:true, message: snapshot ? undefined : `Use /${kind} ${kind === 'goal' ? '<objective>' : '10m <prompt>'} to start.`};
  if (!snapshot) throw Error(`There is no ${kind} in this thread.`);
  if (command.kind === 'clear') return ['completed','ended'].includes(snapshot.phase)?{snapshot:await mutateRunner(backend,room,snapshot,'dismiss')}:{snapshot, confirmEnd:true};
  return {snapshot:await mutateRunner(backend,room,snapshot,command.kind)};
}

/**
 * Apply an action from a button. A schedule or limit edit does NOT quietly resume a paused
 * run any more: if we lost the revision race we hand back the fresh snapshot and let the
 * panel redraw, and if the run is paused the Resume button is the only thing that restarts it.
 */
export async function runnerAction(backend:Transport,room:string,snapshot:RunnerSnapshot,action:RunnerActionTag,limits?:RunnerLimits,dismissAfterEnd=false,intervalSeconds?:number){
 const {applied,conflict}=await mutateRunnerDetailed(backend,room,snapshot,action,limits,intervalSeconds);
 if(conflict)return conflict;
 let next=applied;
 if(next&&action==='end'&&dismissAfterEnd&&next.id===snapshot.id&&next.phase==='ended'){
  const dismissed=await mutateRunnerDetailed(backend,room,next,'dismiss');
  next=dismissed.applied??dismissed.conflict??next;
 }
 return next;
}
