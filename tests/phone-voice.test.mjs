import test from "node:test";
import assert from "node:assert/strict";
import { createPhoneVoice, PHONE_VOICE_KEY } from "../src/phone/phoneVoice.ts";
import { ParticipantQueues } from "../src/turnQueue.ts";
import { voicePreferenceKey } from "../src/voice/settings.ts";
const tick = () => new Promise((r) => setImmediate(r));
function fixture(storage = new Map(), options = {}) {
  let event,
    audioIn,
    roomEvent,
    screen = true,
    now = 100000;
  const sent = [],
    posts = [],
    closed = [],
    awake = [],
    warms = [],
    stopped = [];
  const scope = { hostId: "h", roomId: "r", participantId: "null" };
  const link = {
    status: async () => ({ installed: true, supported: true }),
    open: async (room) => ({ channel: 5, protocolVersion: 1 }),
    close: async (...args) => closed.push(args),
    warm: async (room) => warms.push(room),
  };
  const backend = {
    onRoomEvent: async (cb) => {
      roomEvent = cb;
      return () => {};
    },
    voiceCapabilities: async () => ({ voice_turn_correlation_v1: true }),
    roomStopRequest: async (...a) => {
      stopped.push(a);
      return "already-ended";
    },
  };
  let paired = true;
  const q = new ParticipantQueues(
    async () => ["null"],
    async (...a) => posts.push(a),
    async () => {},
    () => {},
  );
  const host = {
    name: "Server",
    backend,
    voice: link,
    canCall: () => true,
    whenConnected: async () => {},
  };
  const voice = createPhoneVoice({
    host: (id) => (id === "h" && paired ? host : null),
    queue: () => q,
    participants: () => [{ id: "null", display_name: "Null" }],
    roomTitle: options.roomTitle,
    personalAssistant: options.personalAssistant,
    callAvailable: options.callAvailable,
    restoreCapture: options.restoreCapture,
    onScreen: () => screen,
    storage: {
      getItem: (k) => storage.get(k) ?? null,
      setItem: (k, v) => storage.set(k, v),
    },
    keepAwake: (on) => awake.push(on),
    now: () => now,
    openAudio: options.openAudio ?? (async () => ({
      mute() {},
      play() {},
      segmentEnd() {},
      flush() {},
      close() {},
      echoCancellation: true,
    })),
    playSample: options.playSample,
    connect: async (_l, _r, cb, audio, error) => {
      options.capture?.({ cb, audio, error });
      event = cb;
      audioIn = audio;
      return {
        send: (m) => sent.push(m),
        audio() {},
        close: (r) => closed.push([5, r]),
      };
    },
  });
  return {
    voice,
    scope,
    host,
    storage,
    sent,
    posts,
    closed,
    awake,
    warms,
    stopped,
    q,
    unpair: () => (paired = false),
    event: (e) => event({ ...sent.find((m) => m.type === "start"), ...e }),
    audio: (pcm) => audioIn(pcm, 0),
    room: (e) => roomEvent("r", e),
    screen: (v) => (screen = v),
    time: (v) => (now = v),
  };
}
test("canCall requires eligible host", () => {
  const f = fixture();
  assert.equal(f.voice.canCall("missing"), false);
  assert.equal(f.voice.canCall("h"), true);
  f.host.canCall = () => false;
  assert.equal(f.voice.canCall("h"), false);
});
test("phone voice candidates carry the current title for their host and thread", () => {
  let title = "Voice calls";
  const f = fixture(new Map(), {
    roomTitle: (hostId, roomId) => hostId === "h" && roomId === "r" ? title : undefined,
  });
  assert.equal(f.voice.candidates("h", "r")[0].roomTitle, "Voice calls");
  title = "Voice call fixes";
  assert.equal(f.voice.candidates("h", "r")[0].roomTitle, "Voice call fixes", "renames are read without recreating voice");
  assert.equal(f.voice.candidates("h", "other")[0].roomTitle, undefined);
  assert.equal(f.voice.candidates("other", "r")[0].roomTitle, undefined);
  assert.equal(fixture().voice.candidates("h", "r")[0].roomTitle, undefined, "existing callers can omit title lookup");
});
test("call transcripts target chosen agent; leaving preserves turn and releases awake", async () => {
  const f = fixture();
  await f.voice.controller.start(f.scope);
  f.event({ type: "ready", voices: ["am_adam", "am_michael"] });
  f.event({ type: "transcript", utteranceId: "u", text: "check the build" });
  await tick();
  await tick();
  assert.equal(f.posts[0][0], "check the build");
  assert.deepEqual(f.posts[0][1], ["null"]);
  assert.ok(f.posts[0][4].requestId);
  f.voice.leftScreen();
  await tick();
  assert.equal(f.voice.controller.getState().status, "off");
  assert.equal(f.stopped.length, 0);
  assert.deepEqual(f.awake, [true, false]);
  assert.ok(f.closed.some((x) => x[1] === "app left the screen"));
});
test("Alfred calls post to the authenticated personal conversation and end when its identity changes", async () => {
  const roomId = "assistant:alfred";
  const spoken = [];
  let record = { hostId: "authenticated-host", id: "alfred", profile: { voice: "bf_emma" }, messages: [], events: [] };
  const f = fixture(new Map(), {
    personalAssistant: (host, room) => host === "h" && room === roomId ? {
      name: "Alfred",
      assistant: record,
      offline: false,
      sendRequest: async (text, request) => {
        spoken.push([text, request]);
        record = { ...record, events: [{ id: "reply", state: "done" }],
          messages: [{ id: "message", eventId: "reply", role: "assistant", kind: "chat", text: "I can check the build." }] };
        return { eventId: "reply" };
      },
      cancelReply: async () => {},
    } : null,
  });
  f.host.backend.call = async (command, args) => {
    assert.equal(command, "personal_get");
    assert.deepEqual(args, { assistantId: "alfred" });
    return record;
  };
  assert.deepEqual(f.voice.candidates("another-machine", roomId), []);
  const [candidate] = f.voice.candidates("h", roomId);
  await f.voice.controller.start(candidate);
  try {
    assert.equal(f.sent.find((entry) => entry.type === "start").voice, "bf_emma");
    f.event({ type: "ready", voices: ["bf_emma"] });
    f.event({ type: "transcript", utteranceId: "u", text: "check the build" });
    await tick();
    assert.equal(spoken[0][0], "check the build");
    assert.ok(spoken[0][1]);
    assert.deepEqual(f.posts, []);
    assert.ok(f.sent.some((entry) => entry.type === "speak" && entry.text === "I can check the build."));

    record = { ...record, hostId: "replacement-host" };
    f.voice.checkPersonalScope();
    await tick();
    assert.equal(f.voice.controller.getState().status, "off");
    assert.ok(f.closed.some((entry) => entry[1] === "assistant unavailable"));
  } finally {
    await f.voice.controller.end();
  }
});
test("settings aliases survive recreation and warm only previously called hosts", async () => {
  const f = fixture();
  f.voice.threadOpened("h", "r");
  assert.equal(f.warms.length, 0);
  const key = voicePreferenceKey("h", "null", "r", "null");
  f.voice.save({
    ...f.voice.settings(),
    preferences: { [key]: { voice: "af_heart", aliases: ["Null bot"] } },
  });
  assert.ok(f.storage.has(PHONE_VOICE_KEY));
  assert.deepEqual(fixture(f.storage).voice.candidates("h", "r")[0].aliases, [
    "Null bot",
  ]);
  await f.voice.controller.start(f.scope);
  f.event({ type: "ready", voices: ["af_heart"] });
  f.voice.threadOpened("h", "r");
  f.voice.threadOpened("h", "r");
  assert.equal(f.warms.length, 1);
  f.time(160001);
  f.voice.threadOpened("h", "r");
  assert.equal(f.warms.length, 2);
  await f.voice.controller.end();
});
test("offscreen approval marks attention without navigating; opening clears it", async () => {
  const f = fixture();
  await f.voice.controller.start(f.scope);
  f.event({ type: "ready", voices: ["am_adam", "am_michael"] });
  f.event({
    type: "transcript",
    utteranceId: "attention",
    text: "check the build",
  });
  await tick();
  await tick();
  f.screen(false);
  f.room({
    type: "voice_event",
    id: "null",
    client_turn_id: f.posts[0][4].requestId,
    event: { type: "approval_requested" },
  });
  assert.equal(f.voice.view().attention, true);
  f.voice.threadOpened("h", "r");
  assert.equal(f.voice.view().attention, false);
  await f.voice.controller.end("test", { keepWork: true });
});
test("a failed voice post keeps the call up and says so", async () => {
  const f = fixture();
  await f.voice.controller.start(f.voice.candidates("h", "r")[0]);
  f.event({ type: "ready", voices: ["am_adam", "am_michael"] });
  f.event({ type: "transcript", utteranceId: "fail", text: "check the build" });
  await tick();
  await tick();
  f.voice.failed(
    "h",
    "r",
    "null",
    f.posts[0][4].requestId,
    Error("post failed"),
  );
  await tick();
  assert.equal(f.voice.controller.getState().status, "listening");
  assert.equal(f.stopped.length, 0);
});
test("the Mac's saved voices carry over; a settings load failure keeps phone settings", async () => {
  const f = fixture();
  f.host.backend.settingsLoad = async () => ({
    voice: { silenceMs: 900, look: "capsule", preferences: { [voicePreferenceKey("local", "null", "r", "null")]: { voice: "bf_emma", aliases: [] } } },
  });
  f.voice.threadOpened("h", "r");
  await tick();
  assert.equal(f.voice.settingsFor("h").silenceMs, 900);
  assert.equal(f.voice.settingsFor("h").look, "capsule");
  await f.voice.controller.start(f.scope);
  assert.equal(f.sent.find((m) => m.type === "start").voice, "bf_emma");
  await f.voice.controller.end();
  f.voice.save({ ...f.voice.settingsFor("h"), silenceMs: 400 }, "h");
  assert.equal(f.voice.settingsFor("h").silenceMs, 400);
  assert.equal(f.voice.settingsFor("h").look, "capsule");
  const g = fixture();
  g.host.backend.settingsLoad = async () => {
    throw Error("Full access needed");
  };
  g.voice.threadOpened("h", "r");
  await tick();
  assert.deepEqual(g.voice.settingsFor("h"), g.voice.settings());
});

test("Read aloud borrows the machine's Kokoro voice without a call, using the machine's default voice", async () => {
  const played = [];
  const f = fixture(new Map(), { playSample: (pcm, rate) => { played.push([pcm.length, rate]); return { done: Promise.resolve(), stop() {} }; } });
  const opened = [];
  f.host.voice.open = async (room) => { opened.push(room); return { channel: 5, protocolVersion: 1 }; };
  f.host.backend.settingsLoad = async () => ({ voice: { defaultVoice: "bm_george" } });
  let began = 0;
  const reading = f.voice.readAloud("h", "r", "Hello from the Mac.", () => began++);
  for (let i = 0; i < 5 && !f.sent.some((m) => m.type === "start"); i++) await tick();
  assert.deepEqual(opened, ["r"], "the machine's voice opens for the thread on screen, with no call running");
  assert.equal(f.sent.find((m) => m.type === "start").voice, "bm_george");
  f.event({ type: "ready", voices: ["am_adam", "bm_george"] });
  assert.equal(f.sent.find((m) => m.type === "speak").text, "Hello from the Mac.");
  f.audio(new Int16Array(240));
  f.event({ type: "audioEnd", segmentId: 1 });
  await reading.done;
  assert.equal(began, 1);
  assert.deepEqual(played, [[240, 24000]]);
  assert.equal(f.voice.controller.getState().status, "off", "reading aloud never starts a call");
});
test("Read aloud skips a machine that can't take calls and fails fast when it can't be reached", async () => {
  const f = fixture();
  f.host.canCall = () => false;
  assert.equal(f.voice.readAloud("h", "r", "Hi"), null);
  assert.equal(f.voice.readAloud("missing", "r", "Hi"), null);
  f.host.canCall = () => true;
  let waited;
  f.host.whenConnected = async (ms) => { waited = ms; throw Error("Can't reach Server right now."); };
  await assert.rejects(f.voice.readAloud("h", "r", "Hi").done, /Can't reach/);
  assert.ok(waited <= 2000, "a sleeping machine must not hold the button for long");
});
test("Read aloud refuses during a call instead of talking over it", async () => {
  const f = fixture();
  await f.voice.controller.start(f.scope);
  assert.throws(() => f.voice.readAloud("h", "r", "Hi"), /End the voice call/);
});

test("backgrounding keeps the connected call muted and only a fresh resume can restore capture", async () => {
  const media = [], muted = [];
  let captures = 0;
  const f = fixture(new Map(), {
    restoreCapture: async () => { captures++; return true; },
    openAudio: async () => ({
      mute: on => muted.push(on), play() {}, flush() {}, segmentEnd() {}, close: () => media.push("closed"),
      echoCancellation: true,
    }),
  });
  await f.voice.controller.start(f.scope);
  f.event({ type: "ready", voices: ["am_adam", "am_michael"] });
  const initial = f.voice.controller.getState().startedAt;
  f.voice.signal("background");
  assert.equal(f.voice.view().hold.ready, false);
  assert.equal(muted.at(-1), true);
  assert.equal(f.awake.at(-1), false);
  assert.deepEqual(media, []);
  f.event({ type: "transcript", utteranceId: "late", text: "late frame" });
  await tick();
  assert.deepEqual(f.posts, []);
  await f.voice.resume();
  assert.equal(captures, 0);
  f.voice.signal("foreground");
  assert.equal(f.voice.view().hold.ready, true);
  assert.equal(f.voice.controller.getState().muted, true);
  await Promise.all([f.voice.resume(), f.voice.resume()]);
  assert.equal(captures, 1);
  assert.equal(f.voice.view().hold, undefined);
  assert.equal(muted.at(-1), false);
  assert.equal(f.voice.controller.getState().startedAt, initial);
  assert.equal(f.sent.filter(e => e.type === "start").length, 1);
  await f.voice.controller.end();
  assert.deepEqual(media, ["closed"]);
});

test("lock, interruption and an audio device change stop input and reject late callbacks from the old session", async () => {
  for (const signal of ["locked", "interrupt", "deviceChanged"]) {
    const peers = [];
    let input = 0, closed = 0;
    const f = fixture(new Map(), {
      capture: peer => peers.push(peer),
      openAudio: async () => {
        input++;
        return {mute() {},play() {},flush() {},segmentEnd() {},close: () => closed++,echoCancellation:true};
      },
    });
    await f.voice.controller.start(f.scope);
    f.event({ type: "ready", voices: ["am_adam", "am_michael"] });
    const first = f.sent.find(e => e.type === "start");
    f.voice.signal(signal);
    assert.equal(closed, 1);
    assert.deepEqual(f.voice.controller.getState().scope, f.scope);
    assert.equal(f.voice.controller.getState().muted, true);
    if (signal !== "deviceChanged") {
      await f.voice.resume();
      assert.equal(input, 1);
      f.voice.signal(signal === "interrupt" ? "interruptionEnded" : "foreground");
    }
    assert.equal(input, 1);
    await f.voice.resume();
    assert.equal(input, 2);
    const next = f.sent.filter(e => e.type === "start").at(-1);
    assert.notEqual(next.callId, first.callId);
    peers[0].cb({...first,type:"transcript",utteranceId:"old",text:"should not send"});
    peers[0].error(Error("old disconnect"));
    peers[1].cb({...next,type:"ready",voices:["am_adam","am_michael"]});
    await tick();
    assert.equal(f.voice.controller.getState().status, "listening");
    assert.deepEqual(f.posts, []);
    await f.voice.controller.end();
    f.voice.signal("foreground");
    await f.voice.resume();
    assert.equal(input, 2);
    assert.equal(f.voice.controller.getState().status, "off");
  }
});

test("an offline Alfred call waits for the same owner and never resumes on an unrelated host", async () => {
  let owner = "server";
  const f = fixture(new Map(), {
    personalAssistant: () => ({
      name: "Alfred", offline: !owner,
      assistant: { id:"alfred", hostId:owner, profile:{voice:"am_adam"}, messages:[], events:[] },
      sendRequest: async () => { throw Error("unexpected send"); },
      cancelReply: async () => {},
    }),
  });
  f.host.connectedOwner = () => owner;
  const [candidate] = f.voice.candidates("h","assistant:alfred");
  await f.voice.controller.start(candidate);
  owner = undefined;
  f.voice.checkPersonalScope();
  assert.equal(f.voice.view().hold.ready,false);
  await f.voice.resume();
  assert.equal(f.sent.filter(e=>e.type==="start").length,1);
  owner = "server";
  f.voice.checkPersonalScope();
  assert.equal(f.voice.view().hold.ready,true);
  await f.voice.resume();
  assert.equal(f.sent.filter(e=>e.type==="start").length,2);
  owner = undefined;
  f.voice.checkPersonalScope();
  owner = "other-server";
  f.voice.checkPersonalScope();
  await tick();
  assert.equal(f.voice.controller.getState().status,"off");
  await f.voice.resume();
  assert.equal(f.sent.filter(e=>e.type==="start").length,2);
});

test("Stop wins over both an in-flight permission check and a late foreground capture callback", async () => {
  let resolve;
  const permission = new Promise(done => { resolve = done; });
  const f = fixture(new Map(), { callAvailable: () => permission });
  const pending = f.voice.controller.start(f.scope);
  await f.voice.controller.end();
  resolve(true);
  await pending;
  assert.equal(f.sent.length,0);
  let release;
  const restore = new Promise(done => { release = done; });
  const g = fixture(new Map(), { restoreCapture: () => restore });
  await g.voice.controller.start(g.scope);
  g.event({type:"ready",voices:["am_adam","am_michael"]});
  g.voice.signal("background");
  g.voice.signal("foreground");
  const resume = g.voice.resume();
  await g.voice.controller.end();
  release(true);
  await resume;
  assert.equal(g.voice.controller.getState().status, "off");
  assert.equal(g.sent.filter(e=>e.type==="start").length,1);
});

test("an expired foreground capture closes the old session before a replacement starts", async () => {
  const sequence = [];
  const f = fixture(new Map(), {
    restoreCapture: async () => false,
    openAudio: async () => {
      sequence.push("open");
      return { mute() {}, play() {}, flush() {}, segmentEnd() {}, echoCancellation:true, close:()=>sequence.push("closed") };
    },
  });
  await f.voice.controller.start(f.scope);
  f.event({ type:"ready", voices:["am_adam","am_michael"] });
  f.voice.signal("background");
  f.voice.signal("foreground");
  await f.voice.resume();
  assert.deepEqual(sequence,["open","closed","open"]);
  await f.voice.controller.end();
});

test("a different authenticated owner during startup cannot acquire the mic or a voice transport",async () => {
  let owner = "first";
  const f = fixture(new Map(), { openAudio: async () => assert.fail("must not open microphone") });
  f.host.connectedOwner = () => owner;
  f.host.whenConnected = async () => { owner="second"; };
  let opens=0;
  f.host.voice.open = async () => { opens++; throw Error("unexpected"); };
  await f.voice.controller.start(f.scope);
  await tick();
  assert.equal(opens,0);
  assert.deepEqual(f.sent,[]);
  await f.voice.controller.end();
});

test("an iOS media reset clears an interrupted call only for an explicit, unlocked resume", async () => {
  let unlocked = true;
  const f = fixture(new Map(), { callAvailable: async () => unlocked });
  await f.voice.controller.start(f.scope);
  f.event({ type: "ready", voices: ["am_adam", "am_michael"] });
  const starts = () => f.sent.filter(e => e.type === "start").length;
  f.voice.signal("interrupt");
  f.voice.signal("deviceChanged");
  assert.equal(f.voice.view().hold.ready, false, "a normal route change cannot end an interruption");
  unlocked = false;
  f.voice.signal("locked");
  f.voice.signal("mediaReset");
  assert.equal(f.voice.view().hold.ready, false);
  f.voice.signal("foreground");
  assert.equal(f.voice.view().hold.ready, true);
  await f.voice.resume();
  assert.equal(starts(), 1);
  unlocked = true;
  assert.equal(f.voice.controller.getState().muted, true);
  await f.voice.resume();
  assert.equal(starts(), 2);
  await f.voice.controller.end();
  f.voice.signal("interrupt");
  f.voice.signal("mediaReset");
  await f.voice.controller.start(f.scope);
  assert.equal(starts(), 3);
  await f.voice.controller.end();
});

test("reconnecting a paired Alfred waits for its fresh roster and the original assistant", async () => {
  const { PersonalAssistantsCollection } = await import("../src/usePersonalAssistants.ts");
  const { personalVoiceLane } = await import("../src/phone/phoneVoice.ts");
  let status = {kind:"connected", hostId:"server"};
  const original = {id:"alfred", hostId:"server", revision:1, name:"Alfred", tasks:[], messages:[], timezone:"UTC", utcOffsetMinutes:-new Date().getTimezoneOffset()};
  const listeners = new Set();
  let list = [original];
  const route = {
    host:{connection:{get: () => ({status}), subscribe: fn => {listeners.add(fn); return () => listeners.delete(fn);}}},
    supports: cap => cap === "assistant_voice_v1",
    call: async command => { assert.equal(command,"personal_list"); return list; },
  };
  const collection = new PersonalAssistantsCollection({
    hosts:[{id:"h",name:"Laptop",remote:true,transport:"paired",tier:"full"}],
    hostBackend: () => route, offlineHost: () => status.kind !== "connected", device:"phone",
  });
  const f = fixture(new Map(), {
    personalAssistant: (host,room) => personalVoiceLane(collection.lane,host,room,status),
  });
  f.host.connectedOwner = () => status.hostId;
  const reconnect = next => {
    status = next;
    f.voice.checkPersonalScope();
    for (const fn of listeners) fn();
  };
  const stop = collection.watch();
  const off = collection.subscribe(f.voice.checkPersonalScope);
  try {
    await tick();
    const [candidate] = f.voice.candidates("h","assistant:alfred");
    assert.equal(personalVoiceLane(collection.lane,"different-route","assistant:alfred",status), null);
    assert.equal(personalVoiceLane(collection.lane,"h","assistant:alfred",{...status,hostId:"other"}), null);
    await f.voice.controller.start(candidate);
    for (const removed of [false,true]) {
      reconnect({kind:"reconnecting"});
      assert.equal(f.voice.view().hold.ready,false);
      let resolve;
      list = new Promise(done => { resolve = done; });
      reconnect({kind:"connected",hostId:"server"});
      assert.equal(f.voice.view().hold?.ready,false);
      assert.deepEqual(f.voice.candidates("h","assistant:alfred"),[]);
      await f.voice.resume();
      assert.equal(f.sent.filter(e=>e.type==="start").length,removed ? 2 : 1);
      resolve(removed ? [] : [original]);
      await tick();
      if (!removed) {
        assert.equal(f.voice.view().hold.ready,true);
        await f.voice.resume();
      }
    }
    assert.equal(f.voice.controller.getState().status,"off");
    assert.equal(f.sent.filter(e=>e.type==="start").length,2);
    list = [original];
    await collection.refresh();
    await f.voice.controller.start(candidate);
    const call = f.sent.filter(entry=>entry.type==="start").at(-1);
    f.event({...call,type:"ready",voices:[call.voice]});
    list = [{...original,revision:2}];
    await collection.refresh();
    assert.equal(f.voice.controller.getState().status,"listening");
    list = [{...original,revision:3,ownerTransfer:{phase:"restored",attempt:"move-1",peer:{hostId:"second",assistantId:"other"}}}];
    await collection.refresh();
    assert.equal(f.voice.controller.getState().status,"off","a transfer and rollback between snapshots ends the old call");
  } finally { off(); stop(); await f.voice.controller.end(); }
});

/** A machine connection that counts its room listeners. A closed one rejects calls, as the real client does. */
function connection() {
  const heard = new Set();
  let closed = false;
  const made = {
    listened: 0,
    live: () => heard.size,
    close: () => (closed = true),
    room: (e) => heard.forEach((cb) => cb("r", e)),
    backend: {
      onRoomEvent: async (cb) => {
        made.listened++;
        heard.add(cb);
        return () => heard.delete(cb);
      },
      voiceCapabilities: async () => {
        if (closed) throw Error("Not connected to the host.");
        return { voice_turn_correlation_v1: true };
      },
    },
  };
  return made;
}
async function say(f, text) {
  await f.voice.controller.start(f.scope);
  const start = f.sent.filter((m) => m.type === "start").at(-1);
  f.event({ ...start, type: "ready", voices: ["am_adam", "am_michael"] });
  f.event({ ...start, type: "transcript", utteranceId: text, text });
  await tick();
  await tick();
}
const reply = (conn, requestId, event) =>
  conn.room({ type: "voice_event", id: "null", client_turn_id: requestId, event: { id: "null", ...event } });
const spoke = (f, text) => f.sent.some((m) => m.type === "speak" && m.text.includes(text));

test("after the machine's connection is replaced, the next call is sent and its reply is heard", async () => {
  const f = fixture();
  const old = connection(), next = connection();
  f.host.backend = old.backend;
  await say(f, "first");
  await f.voice.controller.end();
  old.close();
  f.q.idle("null");
  f.host.backend = next.backend;
  await say(f, "second");
  assert.deepEqual(f.posts.map((p) => p[0]), ["first", "second"]);
  assert.equal(old.live(), 0, "the old listener stops");
  reply(next, f.posts[1][4].requestId, { type: "delta", text: "It passed. " });
  reply(next, f.posts[1][4].requestId, { type: "participant_idle" });
  assert.ok(spoke(f, "It passed."));
  await f.voice.controller.end();
});

test("an unchanged connection keeps one link across calls", async () => {
  const f = fixture();
  const only = connection();
  f.host.backend = only.backend;
  await say(f, "first");
  await f.voice.controller.end();
  f.voice.checkPersonalScope();
  await say(f, "second");
  assert.equal(only.listened, 1);
  assert.equal(only.live(), 1);
  await f.voice.controller.end();
});

test("removing a machine stops its listener without another call", async () => {
  const f = fixture();
  const only = connection();
  f.host.backend = only.backend;
  await say(f, "first");
  await f.voice.controller.end();
  f.unpair();
  f.voice.checkPersonalScope();
  assert.equal(only.live(), 0);
});

test("a late failure from a replaced link leaves the new call alone and makes no link", async () => {
  const f = fixture();
  const old = connection(), next = connection();
  f.host.backend = old.backend;
  await say(f, "first");
  await f.voice.controller.end();
  f.host.backend = next.backend;
  f.voice.checkPersonalScope();
  f.voice.failed("h", "r", "null", f.posts[0][4].requestId, Error("post failed"));
  await tick();
  assert.equal(next.listened, 0, "a failure report never makes a link");
  f.q.idle("null");
  await say(f, "second");
  f.voice.failed("h", "r", "null", f.posts[0][4].requestId, Error("post failed"));
  reply(next, f.posts[1][4].requestId, { type: "delta", text: "Still here. " });
  assert.ok(spoke(f, "Still here."));
  await f.voice.controller.end();
});

test("a spoken message waiting when the connection is replaced is sent once", async () => {
  const f = fixture();
  const old = connection(), next = connection();
  f.host.backend = old.backend;
  f.q.started("null");
  await say(f, "waiting");
  assert.deepEqual(f.posts, []);
  await f.voice.controller.end();
  f.host.backend = next.backend;
  f.voice.checkPersonalScope();
  f.q.idle("null");
  await tick();
  assert.deepEqual(f.posts.map((p) => p[0]), ["waiting"]);
  assert.equal(f.q.items.length, 0);
});
