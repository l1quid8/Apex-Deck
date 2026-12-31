import test from "node:test";
import assert from "node:assert/strict";
import { actionMessage, currentTitleDraft, localMinute, planFor, resultOf, titleChoices } from "../src/phone/phonePlan.ts";
import { retainedConversationMessages } from "../src/assistantConversation.ts";
import { assistantIdentityKey } from "../src/assistantIdentity.ts";

test("phone review binds a local wall-clock minute to one future instant, including DST transitions", () => {
  const original = process.env.TZ;
  try {
    process.env.TZ = "America/Los_Angeles";
    const now = Date.parse("2030-01-01T00:00:00Z");
    const spring = planFor("calendar", "  Project check-in  ", "2030-03-10T03:10", now);
    assert.deepEqual(spring, {
      title: "Project check-in", kind: "calendar", timestamp: Date.parse("2030-03-10T10:10:00Z"), utcOffsetMinutes: -420,
    });
    assert.equal(localMinute(new Date(spring.timestamp)), "2030-03-10T03:10");
    assert.match(planFor("reminder", "Morning", "2030-03-10T02:10", now), /exists/);
    assert.match(planFor("alarm", "Morning", "2030-11-03T01:50", now), /twice/);
    assert.match(planFor("alarm", "Past", "2029-01-01T00:00", now), /future/);
    for (const title of ["", "a".repeat(121), "Bad\ntitle"]) {
      assert.equal(typeof planFor("calendar", title, "2030-03-10T03:10", now), "string");
    }
    process.env.TZ = "Asia/Kolkata";
    assert.equal(planFor("calendar","Meeting","2030-03-10T03:10",now).utcOffsetMinutes,330);
  } finally {
    if (original === undefined) delete process.env.TZ;
    else process.env.TZ = original;
  }
});

test("only an explicit chat text choice can prefill the review title", () => {
  const choices = titleChoices([
    {id:"system",role:"system",kind:"chat",text:"machine note"},
    {id:"ok",role:"assistant",kind:"approval",text:"Approve something"},
    {id:"recent",role:"human",kind:"chat",text:"Project planning\n\nAttached file: /local/only"},
    {id:"file",role:"human",kind:"chat",text:"Attached file: /local/only"},
    {id:"reply",role:"assistant",kind:"chat",text:"Draft headline\nMore context"},
  ]);
  assert.deepEqual(choices,[{id:"reply",title:"Draft headline"},{id:"recent",title:"Project planning"}]);
});

test("a phone title stays with its owner and visible chat source through refreshes", () => {
  const owner = assistantIdentityKey({hostId:"mac",assistantId:"a"});
  const other = assistantIdentityKey({hostId:"vps",assistantId:"a"});
  const record = {
    hostId: "mac", id: "a", conversationFrom: 1,
    tasks: [{id:"gone", deletedAt: 4}], purgedDelegatedTaskIds: ["purged"],
    messages: [
      {id:"earlier",at:1,text:"Old chat"},
      {id:"deleted",at:2,text:"Deleted",taskId:"gone"},
      {id:"hidden",at:3,text:"Purged",taskId:"purged"},
      {id:"chosen",at:4,text:"Meeting"},
    ].map(message => ({role:"human",kind:"chat",...message})),
  };
  const visible = retainedConversationMessages(record);
  assert.deepEqual(titleChoices(visible), [{id:"chosen", title:"Meeting"}]);
  const draft = {owner, messageId:"chosen", text:"My edited meeting"};
  const later = visible.concat(Array.from({length:13}, (_,i) => ({...visible[0],id:"new"+i})));
  assert.equal(titleChoices(later).some(item => item.id === draft.messageId), false);
  assert.equal(currentTitleDraft(draft, owner, later), draft);
  assert.deepEqual(currentTitleDraft(draft, other, visible), {owner:other,text:""});
  const cleared = retainedConversationMessages({...record, conversationFrom:4});
  assert.deepEqual(currentTitleDraft(draft, owner, cleared), {owner,text:""});
  const manual = { owner, text: "Typed on iPhone" };
  assert.equal(currentTitleDraft(manual, owner, cleared), manual);
  assert.deepEqual(currentTitleDraft(manual, other, visible), {owner:other,text:""});
});

test("a denial, locked phone or ambiguous native response cannot claim success", () => {
  for (const value of [true, undefined, null, {success:true}, {state:"scheduled"}, {status:"saved"}]) {
    assert.equal(resultOf(value), "unknown");
  }
  for (const state of ["denied", "waiting", "busy", "unsupported", "invalid", "noDestination", "cancelled", "unknown"]) {
    assert.equal(resultOf({state}),state);
    assert.doesNotMatch(actionMessage(state, "alarm"),/Alarm scheduled/);
  }
  assert.match(actionMessage("waiting","calendar"), /Unlock/);
  assert.match(actionMessage("denied","reminder"), /Settings/);
  assert.match(actionMessage("unknown","calendar"), /verify/);
  assert.match(actionMessage(resultOf({state:"saved"}),"alarm"),/Alarm scheduled/);
});
