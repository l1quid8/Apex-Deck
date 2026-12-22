import React from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { ChatPane } from "../../src/ChatPane.tsx";
import { SearchDeck } from "../../src/SearchDeck.tsx";
import { getBackend } from "../../src/backend.ts";

async function verify() {
  const root = createRoot(document.querySelector("main"),{ onUncaughtError(error) { document.body.dataset.outcome = String(error.message).slice(0,100); } });
  const sleep = () => new Promise(resolve => setTimeout(resolve, 10));
  let stage = "initial", deliveries = 0, paused = true;
  const assert = (success, message) => {
    if (!success) throw new Error(stage + "-" + message);
  };
  const until = async predicate => {
    for (let i = 0; i < 250; i++) {
      if (predicate()) return;
      await sleep();
    }
    throw new Error(stage + "-timeout-" + [!!editor(),!!editor()?.disabled,requests.length,listeners.size,!!ready()].join("-"));
  };
  const bot = { id:"helper", display_name:"Helper", persona:"", access:"read", effort:null,
    backend:{ kind:"agent",tool:"claude_code",model:"sonnet" } };
  const state = () => ({ recovery_seq:1, snapshot:{ participants:[bot],
    options:{ policy:"mention",max_bot_hops:3 },transcript:[] },active:[],approvals:[] });
  const requests = [];
  const listeners = new Set();
  const services = { ...await getBackend(), demo:false, roomCreate:async () => state().snapshot,
    roomState:async () => state(),roomClose:async () => {},roomSteps:async () => null,agentModels:async () => [],
    onPtyData:async () => () => {}, onPtyExit:async () => () => {},
    onRoomEvent:async fn => { listeners.add(fn); return () => listeners.delete(fn); },
    roomTargets:async (room,text) => paused ? new Promise(resolve => requests.push({room,text,resolve})) : ["helper"],
    roomSend:async () => { deliveries++; throw Error("unexpected-send"); } };
  const props = { pane:{ id:"one",workspaceId:"workspace",kind:"chat",title:"Shared" },cwd:"/fixture",
    backend:services,agents:[],profiles:[],disabledProviders:[],focused:true,onActivity(){},onProfilesChange(){} };
  const render = (changes = {}) => {
    Object.assign(props,changes);
    flushSync(() => root.render(React.createElement(React.Fragment,null,
      React.createElement(SearchDeck,{machines:[],portOf:()=>null,settings:()=>[],onOpen:()=>{ deliveries++; },
        storage:{getItem:()=>null,setItem(){},removeItem(){}}}),
      React.createElement(ChatPane,props))));
  };
  const editor = () => document.querySelector('textarea[aria-label="Message the room"]');
  const ready = () => editor()?.id;
  const release = async () => {
    await until(() => requests.length > 0);
    paused = false;
    for (const {resolve} of requests.splice(0)) resolve(["helper"]);
    await until(ready);
  };
  const ids = new Set();
  const check = () => {
    const id = ready();
    assert(/^[0-9a-f-]{36}$/.test(id), "missing");
    assert(!ids.has(id), "reused");
    const label = document.getElementById(editor().getAttribute("aria-labelledby"));
    assert(label && label.hidden && label.textContent === editor().getAttribute("aria-label")
      && label.parentElement === editor().parentElement && label.id !== id,"wrong-label");
    ids.add(id);
  };
  render();
  await until(() => editor() && requests.length);
  assert(!ready(), "pending");
  await release();
  check();
  stage = "typing";
  const node = editor();
  const initial = node.id;
  const type = (text) => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(editor(),text);
    editor().dispatchEvent(new InputEvent("input",{bubbles:true,inputType:"insertText",data:text}));
  };
  stage = "search";
  const query = document.querySelector('[role="search"] > input[type="search"][role="combobox"]');
  assert(query && query !== node && !node.value,"missing-peer");
  query.focus();
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(query,"spare query");
  query.dispatchEvent(new InputEvent("input",{bubbles:true,inputType:"insertText",data:"spare query"}));
  await sleep();
  assert(query.value === "spare query" && !node.value && query.getAttribute("aria-expanded") === "true","precondition");
  node.dispatchEvent(new PointerEvent("pointerdown",{bubbles:true}));
  node.focus();
  await sleep();
  assert(query.getAttribute("aria-expanded") === "false" && query.getBoundingClientRect().width > 0
    && query.value === "spare query" && !node.value && document.activeElement === node,"visible-input");
  stage = "typing";
  type("sample draft");
  await sleep();
  assert(editor() === node && node.value === "sample draft" && node.id === initial,"unstable");
  assert(query.isConnected && query.value === "spare query" && document.activeElement === node && !deliveries,"search-changed");
  // A conditional edit can touch only the room draft. Eventual bot
  // choices can depend on its contents and grant no authority to send.
  stage = "delayed-text";
  paused = true;
  type("other recipient");
  await until(() => requests.some(r => r.text === "other recipient"));
  assert(editor().id === initial && !deliveries,"draft-route");
  for (const {resolve} of requests.splice(0)) resolve(["other"]);
  await until(() => ready() && ready() !== initial);
  check();
  paused = false;
  type("sample draft");
  await until(() => ready() && !ids.has(ready()));
  check();
  stage = "hidden";
  render({ visible:false });
  assert(!ready(),"hidden");
  render({ visible:true });
  check();
  stage = "workspace";
  paused = true;
  const old = editor();
  render({pane:{...props.pane,workspaceId:"other"}});
  assert(!old.id && !ready() && !old.hasAttribute("aria-labelledby"), "stale");
  await release();
  check();
  stage = "account";
  paused = true;
  const before = editor();
  render({backend:{...services}});
  assert(!before.id && !ready(),"stale");
  await release();
  check();
  stage = "room";
  paused = true;
  const previous = editor();
  render({pane:{...props.pane,id:"two"}});
  assert(!previous.id && !ready() && !previous.hasAttribute("aria-labelledby"),"stale");
  await release();
  check();
  stage = "roster";
  paused = true;
  for (const fn of listeners) fn("two",{type:"participant_changed",participant:{...bot,display_name:"New helper"}});
  await until(() => requests.length);
  assert(!ready(),"stale");
  await release();
  check();
  stage = "dock";
  const original = editor();
  render({dock:{target:true,slot:document.querySelector("aside")}});
  assert(!original.id && editor() !== original,"old-control");
  check();
  stage = "command";
  type("/plan");
  await sleep();
  assert(!ready(),"retained");
  type("message");
  await until(ready);
  check();
  stage = "close";
  const last = editor();
  root.unmount();
  assert(!last.id && !deliveries,"delivery");
  return "passed";
}

verify().then(result => document.body.dataset.outcome ??= result,
  error => document.body.dataset.outcome ??= String(error.message).slice(0,100));
