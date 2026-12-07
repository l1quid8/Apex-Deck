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
    host: (id) => (id === "h" ? host : null),
    queue: () => q,
    participants: () => [{ id: "null", display_name: "Null" }],
    roomTitle: options.roomTitle,
    personalAssistant: options.personalAssistant,
    onScreen: () => screen,
    storage: {
      getItem: (k) => storage.get(k) ?? null,
      setItem: (k, v) => storage.set(k, v),
    },
    keepAwake: (on) => awake.push(on),
    now: () => now,
    openAudio: async () => ({
      mute() {},
      play() {},
      segmentEnd() {},
      flush() {},
      close() {},
      echoCancellation: true,
    }),
    playSample: options.playSample,
    connect: async (_l, _r, cb, audio) => {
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
