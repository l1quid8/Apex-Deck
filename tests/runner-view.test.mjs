import {test} from 'node:test';import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {stripRunnerReport} from '../src/runner/report.ts';
import {runnerView} from '../src/runner/viewModel.ts';
import {runnerStatus} from '../src/runner/ask.ts';
import {formatInterval} from '../src/runner/types.ts';
const report=JSON.stringify({version:1,disposition:'done',done:'Result',next:'',blocker:null,criteria:[]});
test('hide only a valid final top-level control report; retain quotes, examples and malformed replies',()=>{
 const fence='```apex-runner\n'+report+'\n```';
 assert.equal(stripRunnerReport('Work\n'+fence),'Work');
 for(const text of ['> '+fence,'````markdown\n'+fence+'\n````',fence+'\nExplanation after fence','```apex-runner\n{}\n```'])assert.equal(stripRunnerReport(text),text);
});
test('attention status overrides progress on narrow displays; paused loop has no ticking next run',()=>{
 const s={id:'r',kind:'loop',phase:'paused',reason:'stuck',limits:{},usage:{},nextRunAt:15000};
 assert.equal(runnerView(s,1000).metric,'Waiting for you');
 assert.equal(runnerView({...s,reason:'human'},1000).metric,'Paused');
 assert.equal(runnerView({...s,dismissed:true},1000),null);
});

const base={id:'g',kind:'goal',phase:'running',reason:'none',objective:'Ship the retry fix',workers:['w'],limits:{},usage:{turns:2,invocations:3},startedAt:0,deadlineAt:7200000,checkpoint:{done:'Read the failing test',next:'Run checkout-api tests',blocker:null,criteria:[]}};

test('formatInterval writes a cadence in the shortest human unit',()=>{
 assert.equal(formatInterval(45),'45s');
 assert.equal(formatInterval(600),'10m');
 assert.equal(formatInterval(3600),'1h');
 assert.equal(formatInterval(5400),'90m');
 assert.equal(formatInterval(0),'');
});

test('an empty checklist is never shown as a made-up ratio',()=>{
 const v=runnerView(base,30000);
 assert.equal(v.hasChecklist,false);
 assert.equal(v.activityLine,'Run checkout-api tests');
 assert.deepEqual(runnerStatus(base),{text:'Working',tone:'active'});
 assert.equal(runnerView({...base,checkpoint:{done:'',next:'',blocker:null,criteria:[]}},30000).activityLine,'Working');
 assert.equal(runnerView({...base,checkpoint:null},30000).activityLine,'Working');
});

test('real criteria drive the count and the quiet pill',()=>{
 const criteria=[{id:'a',status:'done',evidence:[]},{id:'b',status:'pending',evidence:[]},{id:'c',status:'pending',evidence:[]}];
 const v=runnerView({...base,checkpoint:{...base.checkpoint,criteria}},30000);
 assert.equal(v.hasChecklist,true);
 assert.equal(v.checklistDone,1);
 assert.equal(v.checklistTotal,3);
 assert.deepEqual(runnerStatus({...base,checkpoint:{...base.checkpoint,criteria}}),{text:'1/3',tone:'active'});
});

test('runs that are over leave the header and say what happened',()=>{
 const done=runnerView({...base,phase:'completed'},30000);
 assert.equal(done.isTerminal,true);
 assert.equal(runnerStatus({...base,phase:'completed'}),null);
 assert.equal(done.activityLine,'Goal completed');
 const ended=runnerView({...base,phase:'ended'},30000);
 assert.equal(ended.isTerminal,true);
 assert.equal(runnerStatus({...base,phase:'ended'}),null);
 assert.equal(ended.activityLine,'Ended');
});

test('a soft check-in or stuck pause is resumable and needs you; a limit without limitKind is hard',()=>{
 const checkIn=runnerView({...base,phase:'paused',reason:'limit',limitKind:'check_in'},30000);
 assert.equal(checkIn.isCheckIn,true);
 assert.equal(checkIn.hardLimit,false);
 assert.equal(checkIn.canResume,true);
 assert.equal(checkIn.needsYou,true);
 assert.equal(checkIn.activityLine,'Check-in');
 const unknownLimit=runnerView({...base,phase:'paused',reason:'limit'},30000);
 assert.equal(unknownLimit.isCheckIn,false);
 assert.equal(unknownLimit.hardLimit,true);
 assert.equal(unknownLimit.canResume,false);
 assert.equal(unknownLimit.needsYou,true);
 assert.equal(unknownLimit.activityLine,'Limit reached');
 const cost=runnerView({...base,phase:'paused',reason:'limit',limitKind:'cost'},30000);
 assert.equal(cost.hardLimit,true);
 assert.equal(cost.canResume,false);
 assert.equal(cost.activityLine,'Cost cap reached');
 const calls=runnerView({...base,phase:'paused',reason:'limit',limitKind:'invocations'},30000);
 assert.equal(calls.hardLimit,true);
 assert.equal(calls.canResume,false);
 assert.equal(calls.activityLine,'Call cap reached');
 assert.equal(runnerView({...base,phase:'paused',reason:'stuck'},30000).isCheckIn,true);
 assert.equal(runnerView({...base,phase:'paused',reason:'human'},30000).isCheckIn,false);
 assert.equal(runnerView({...base,phase:'paused',reason:'human'},30000).activityLine,'Paused');
});

test('every reason a run stops for by itself needs you, in the header and in the lists',()=>{
 for(const reason of ['approval','question','blocked','stuck','provider_error','provider_usage','configuration','storage'])assert.equal(runnerView({...base,phase:'paused',reason},30000).needsYou,true,reason);
 for(const reason of ['human','none'])assert.equal(runnerView({...base,phase:'paused',reason},30000).needsYou,false,reason);
});

test('loops carry a schedule label and say what they wait for between runs',()=>{
 const loop=runnerView({...base,kind:'loop',objective:undefined,prompt:'Check CI',phase:'scheduled',intervalSeconds:600,nextRunAt:90000},30000);
 assert.equal(loop.scheduleLabel,'Every 10m');
 assert.equal(loop.activityLine,'Waiting for the next run');
});

test('an uncapped loop never invents a run denominator',()=>{
 const paused=runnerView({...base,kind:'loop',objective:undefined,prompt:'Check CI',phase:'paused',reason:'human',usage:{turns:3,invocations:3}},30000);
 assert.equal(paused.metric,'Paused');
 const loop=runnerView({...base,kind:'loop',objective:undefined,prompt:'Check CI',phase:'scheduled',intervalSeconds:600},30000);
 assert.equal(loop.metric,'2 runs');
 assert.equal(runnerView({...base,kind:'loop',objective:undefined,prompt:'x',phase:'scheduled',intervalSeconds:600,usage:{turns:1,invocations:1},limits:{maxTurns:5}},30000).metric,'1/5 runs');
});

test('elapsed wording grows with the run and stays readable',()=>{
 assert.equal(runnerView(base,30000).elapsedLabel,'30s');
 assert.equal(runnerView(base,160000).elapsedLabel,'2m 40s');
 assert.equal(runnerView(base,3700000).elapsedLabel,'1h 01m');
 assert.equal(runnerView(base,500).elapsedLabel,'');
});

test('the transcript line holds no controls',()=>{
 const source=readFileSync('src/runner/RunnerProgressLine.tsx','utf8');
 assert.ok(source.includes('Open the {snapshot.kind}'),'links to the tab or sheet');
 assert.ok(!/onAction/.test(source),'no Pause or End buttons in the line');
 assert.ok(!/textarea|input/.test(source),'no nested reply input in the line');
});

test('the shared controls body has no limit form inputs',()=>{
 for(const file of ['src/runner/RunnerControlsView.tsx','src/runner/RunnerStartBar.tsx']){
  const source=readFileSync(file,'utf8');
  assert.ok(!source.includes('RunnerLimitEditor'),`${file} does not mount the limit editor`);
  assert.ok(!/type="number"/.test(source),`${file} has no numeric limit fields`);
 }
 const controls=readFileSync('src/runner/RunnerControlsView.tsx','utf8');
 assert.ok(controls.includes('parseIntervalSeconds'),'schedule edits use the real parser');
 assert.ok(controls.includes("'update_interval'")||controls.includes('onUpdateInterval'),'schedule edits go through update_interval');
});
