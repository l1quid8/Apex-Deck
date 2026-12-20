import test from "node:test";
import assert from "node:assert/strict";
import { parseChatEntry } from "../src/chatCatalog.ts";
import { grouped, differentTopic } from "../src/threadTopics.ts";
import { desktopDestination, routeQuestion } from "../src/topicChat.ts";

const title = "Website to API engine";
const source = { id:"a", hostId:"mac", kind:"work", cwd:"/code", title, topicTitle:title };
const human = text => ({speaker:{kind:"human"},text});
const history = [human("Build a Website to API engine"), human("Map endpoints to REST")];

test("catalog confirmation survives parsing and combines only within boundaries", () => {
  const first = parseChatEntry("mac",source);
  assert.equal(first.topicTitle,title);
  const other = {...first,id:"b",title:"Website-to-API engine",topicTitle:"Website-to-API engine"};
  for (const mismatch of [{hostId:"linux"},{cwd:"/two"},{archived:true},{trashedAt:3},{movedTo:{}},
    {promotedFrom:"old"},{kind:"chat"},{title:"Renamed"},{topicTitle:undefined}]) {
    const third = {...first,id:"c",...mismatch};
    assert.deepEqual(grouped([first,other,third], x => x),[[first,other],[third]]);
  }
});

test("standalone questions and explicit changes split, follow-ups stay", () => {
  for (const body of ["How old is the universe?", "What is the universe?", "Unrelated question: plan a vacation", "Who wrote Pride and Prejudice?"])
    assert.equal(differentTopic(title,history,body),true,body);
  for (const body of ["Does it scale?", "How does the API work?", "How many endpoints?", "Why?", "What about authentication?", "/help", "What is the next step?", "@bot how old is the universe?", "Can we model the universe?", "What is REST architecture?"])
    assert.equal(differentTopic(title,history,body),false,body);
  assert.equal(differentTopic(title,[], "How old is the universe?"),false);
});

test("completed delivery receipts allow splitting, unresolved deliveries keep the original route", () => {
  const row = {...source, kind:"chat"};
  let pending = false;
  const chats = { online:()=>true, rooms:{mac:true}, delivery:{hasPendingDelivery:id=>{
    assert.equal(id,JSON.stringify(["mac","a"]));
    return pending;
  }}};
  assert.ok(desktopDestination(chats, "mac", row, ()=>{}));
  pending = true;
  assert.equal(desktopDestination(chats, "mac", row, ()=>{}), undefined);
});

test("only send once to the verified saved profile, clear after acceptance", async () => {
  const log = [];
  const dest = {saved:{bot:"saved"},profiles:async()=>[{ok:true,profile:{id:"saved"}}],
    create:async profile=>{log.push(profile);return {id:"new"};},
    send:(row,body)=>log.push([row.id,body]), open:row=>log.push(row.id)};
  const run = (choice, overrides={},valid=()=>true) => routeQuestion({...dest,...overrides},"bot","question",valid,()=>log.push("clear"),async()=>choice);
  assert.equal(await run("stay"),false);
  assert.equal(await run("cancel"),true);
  assert.equal(await run("split",{profiles:async()=>[]}),false);
  assert.equal(await run("split",{},()=>false),true);
  await assert.rejects(run("split",{create:async()=>{throw Error("offline");}}),/offline/);
  assert.deepEqual(log,[]);
  assert.equal(await run("split"),true);
  assert.deepEqual(log,["saved",["new","question"],"clear","new"]);
  log.length=0;
  await assert.rejects(run("split",{send:()=>{throw Error("failed");}}),/failed/);
  assert.deepEqual(log,["saved"]);
});
