import test from 'node:test';
import assert from 'node:assert/strict';
import { createPersonalVoiceBridge } from '../src/voice/personalBridge.ts';
const scope={hostId:'host',roomId:'assistant:a',participantId:'a'};
const turn={scope,requestId:'voice-1',callId:'call',utteranceId:'u',generation:1,text:'Hello'};
function fixture(){let sends=0,stops=0,tick;const events=[];let record={id:'a',hostId:'host',messages:[],events:[]};const b=createPersonalVoiceBridge({scope,send:async()=>{sends++;return {eventId:'pe-1'};},stop:async id=>{assert.equal(id,'pe-1');stops++;record={...record,events:[{id,state:'failed',error:'Reply stopped by you.'}]};},read:async()=>record,schedule:fn=>{tick=fn;return()=>{};}});b.subscribe(e=>events.push(e));return{b,events,set:r=>record=r,tick:async()=>tick?.(),sends:()=>sends,stops:()=>stops};}
test('assistant voice submits once and speaks only its exact event; replay and old history stay silent',async()=>{const f=fixture();await f.b.submit(turn);await f.b.submit(turn);assert.equal(f.sends(),1);f.set({id:'a',hostId:'host',messages:[{id:'old',eventId:'old',role:'assistant',kind:'chat',text:'old'},{id:'r',eventId:'pe-1',role:'assistant',kind:'chat',text:'Hi'}],events:[{id:'pe-1',state:'done'}]});await f.tick();await f.tick();assert.deepEqual(f.events.filter(e=>e.type==='text').map(e=>e.text),['Hi']);assert.equal(f.events.filter(e=>e.type==='done').length,1);});
test('cancel waits for host cancellation and ignores a late response',async()=>{const f=fixture();await f.b.submit(turn);await f.b.cancel(turn.requestId);assert.equal(f.stops(),1);f.set({id:'a',hostId:'host',messages:[{id:'r',eventId:'pe-1',role:'assistant',kind:'chat',text:'late'}],events:[{id:'pe-1',state:'done'}]});await f.tick();assert.equal(f.events.filter(e=>e.type==='text').length,0);assert.ok(f.events.some(e=>e.type==='canceled'));});
test('approval events bring attention and are never spoken as assistant replies',async()=>{const f=fixture();await f.b.submit(turn);f.set({id:'a',hostId:'host',messages:[{id:'d',eventId:'pe-1',role:'system',kind:'approval',text:'Run dangerous command?'}],events:[{id:'pe-1',state:'held'}]});await f.tick();assert.ok(f.events.some(e=>e.type==='approval'));assert.equal(f.events.filter(e=>e.type==='text').length,0);});
test('wrong host/assistant records and recipient changes cannot leak into a call',async()=>{const f=fixture();await assert.rejects(f.b.submit({...turn,scope:{...scope,participantId:'b'}}),/recipient/i);await f.b.submit(turn);f.set({id:'b',hostId:'host',messages:[],events:[]});await f.tick();assert.ok(f.events.some(e=>e.type==='failed'&&/identity/i.test(e.text)));});
test('failed cancellation never permits a replacement generation',async()=>{const b=createPersonalVoiceBridge({scope,send:async()=>({eventId:'pe-1'}),stop:async()=>{throw Error('offline');},read:async()=>({id:'a',hostId:'host',messages:[],events:[]}),schedule:()=>()=>{}});await b.submit(turn);await assert.rejects(b.cancel(turn.requestId),/offline/);});

test('the Host receives a voice request ID while the bridge keeps the call request ID', async () => {
  const hostRequests = [];
  const bridge = createPersonalVoiceBridge({
    scope,
    send: async (text, requestId) => {
      hostRequests.push({ text, requestId });
      return { eventId: 'pe-1' };
    },
    stop: async () => {},
    read: async () => ({ id: 'a', hostId: 'host', messages: [], events: [] }),
    schedule: () => () => {},
  });
  try {
    assert.deepEqual(await bridge.submit(turn), { requestId: turn.requestId });
    assert.deepEqual(hostRequests, [{ text: turn.text, requestId: `voice:${turn.requestId}` }]);
  } finally {
    bridge.dispose();
  }
});
