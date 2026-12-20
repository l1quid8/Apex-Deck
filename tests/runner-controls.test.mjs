import { test } from 'node:test';
import assert from 'node:assert/strict';
import { runnerCommand, mutateRunner, runnerAction } from '../src/runner/client.ts';
import { mutateRunnerDetailed } from '../src/runner/client.ts';
import { defaultLimits, defaultLimitsForKind, formatInterval, parseIntervalSeconds, validateLimits } from '../src/runner/types.ts';

test('start uses captured recipients, limits and parsed interval, never roomPost', async () => {
  let started;
  const backend = { roomRunnerState: async () => null, roomRunnerStart: async (...args) => { started = args; return {applied:{id:'r',kind:'loop',phase:'scheduled'}}; } };
  const result = await runnerCommand(backend, 'room', 'loop', '1m check build', ['b','a'], defaultLimits());
  assert.equal(result.snapshot.kind, 'loop');
  assert.deepEqual(started[4].workers, ['b','a']);
  assert.equal(started[4].intervalSeconds, 60);
});
test('wrong-kind controls refuse without mutating; clear requires inline confirmation', async () => {
  let calls=0;
  const snapshot = {id:'r',revision:5,kind:'goal',phase:'waiting'};
  const backend = {roomRunnerState: async () => snapshot, roomRunnerAction: async () => {calls++;}};
  await assert.rejects(runnerCommand(backend,'room','loop','pause',[],defaultLimits()), /goal/);
  assert.equal((await runnerCommand(backend,'room','goal','clear',[],defaultLimits())).confirmEnd,true);
  assert.equal(calls,0);
});
test('conflicting mutation returns authoritative snapshot; unsupported hosts explain failure', async () => {
  const fresh={id:'r',revision:9,kind:'goal'};
  assert.deepEqual(await mutateRunner({roomRunnerAction:async()=>({conflict:fresh})},'room',{id:'r',revision:8},'pause'),fresh);
  await assert.rejects(runnerCommand({},'room','goal','fix',[],defaultLimits()),/support/);
});

test('start binds room revision and explicit worker, checker and argv-check configuration', async()=>{
 let sent;
 const backend={roomRunnerState:async()=>null,roomState:async()=>({roomRevision:17}),roomRunnerStart:async(...args)=>{sent=args;return{applied:{id:'r',kind:'goal',phase:'running'}};}};
 const config={workers:['worker'],checker:'checker',checks:[{id:'types',argv:['npx','tsc','--noEmit'],timeoutMs:30000}]};
 await runnerCommand(backend,'room','goal','start pause',['other'],defaultLimits(),config);
 assert.equal(sent[2],17);assert.equal(sent[4].objective,'pause');assert.deepEqual(sent[4].workers,['worker']);assert.equal(sent[4].checker,'checker');assert.deepEqual(sent[4].checks,config.checks);
});

test('update_interval carries the new cadence with the current revision', async()=>{
 let sent;
 const backend={roomRunnerAction:async(...args)=>{sent=args;return{applied:{id:'r',revision:9,kind:'loop',intervalSeconds:600}};}};
 const next=await mutateRunner(backend,'room',{id:'r',revision:8,kind:'loop',phase:'scheduled'},'update_interval',undefined,600);
 assert.equal(sent[1],'r');assert.equal(sent[2],8);assert.equal(sent[4].action,'update_interval');assert.equal(sent[4].intervalSeconds,600);assert.equal(sent[4].limits,undefined);
 assert.equal(next.intervalSeconds,600);
});

test('a schedule edit passes the cadence through and does not resume by itself', async()=>{
 const tags=[];const sent=[];
 const backend={roomRunnerAction:async(_room,_id,_rev,_req,action)=>{tags.push(action.action);sent.push(action.intervalSeconds);return{applied:{id:'r',revision:9,kind:'loop',phase:'paused',reason:'limit'}};}};
 await runnerAction(backend,'room',{id:'r',revision:8,kind:'loop'},'update_interval',undefined,false,900);
 assert.deepEqual(tags,['update_interval']);assert.deepEqual(sent,[900]);
 tags.length=0;
 await runnerAction(backend,'room',{id:'r',revision:9,kind:'loop',phase:'paused',reason:'limit',limitKind:'check_in'},'update_interval',undefined,false,1200);
 assert.deepEqual(tags,['update_interval']);
});

test('a stale revision reports the conflict instead of claiming the edit applied', async()=>{
 const tags=[];
 const fresh={id:'r',revision:9,kind:'loop',phase:'paused',reason:'human',intervalSeconds:600};
 const backend={roomRunnerAction:async(_r,_i,_rev,_req,action)=>{tags.push(action.action);return{conflict:fresh};}};
 const next=await runnerAction(backend,'room',{id:'r',revision:8,kind:'loop',phase:'paused',reason:'human'},'update_interval',undefined,false,900);
 assert.deepEqual(tags,['update_interval']);
 assert.equal(next,fresh);
});

test('mutateRunnerDetailed separates applied from conflict', async()=>{
 const applied={id:'r',revision:9,kind:'loop'};
 const conflict={id:'r',revision:10,kind:'loop'};
 const a=await mutateRunnerDetailed({roomRunnerAction:async()=>({applied})},'room',{id:'r',revision:8},'pause');
 assert.deepEqual(a,{applied,conflict:null});
 const c=await mutateRunnerDetailed({roomRunnerAction:async()=>({conflict})},'room',{id:'r',revision:8},'pause');
 assert.deepEqual(c,{applied:null,conflict});
});

test('kind defaults: a loop gets a week and no turn or call cap, a goal keeps 2h and 30 turns', async()=>{
 const goal=defaultLimitsForKind('goal');
 assert.equal(goal.lifetimeMs,2*3600*1000);assert.equal(goal.maxTurns,30);assert.equal(goal.maxInvocations,120);
 const loop=defaultLimitsForKind('loop');
 assert.equal(loop.lifetimeMs,7*24*3600*1000);assert.equal(loop.maxTurns,undefined);assert.equal(loop.maxInvocations,undefined);
 assert.equal(loop.maxCostMicros,5_000_000);
 assert.doesNotThrow(()=>validateLimits(loop,'loop'));
 assert.throws(()=>validateLimits({...loop,lifetimeMs:31*24*3600*1000},'loop'),/30d/);
 assert.doesNotThrow(()=>validateLimits({...goal,lifetimeMs:24*3600*1000},'goal'));
 assert.throws(()=>validateLimits({...goal,lifetimeMs:25*3600*1000},'goal'),/24h/);
});

test('a cadence keeps its exact duration through format and parse', async()=>{
 for(const [seconds,text] of [[90,'90s'],[600,'10m'],[3600,'1h'],[45,'45s'],[7200,'2h']]){
  assert.equal(formatInterval(seconds),text);
  assert.equal(parseIntervalSeconds(formatInterval(seconds)),seconds);
 }
});

test('a cadence update on a running goal sends no interval-less resume', async()=>{
 const tags=[];
 const backend={roomRunnerAction:async(_a,_b,_c,_d,action)=>{tags.push(action.action);return{applied:{id:'r',revision:2,kind:'goal',phase:'running'}};}};
 await runnerAction(backend,'room',{id:'r',revision:1,kind:'goal',phase:'running'},'update_interval',undefined,false,60);
 assert.deepEqual(tags,['update_interval']);
});
