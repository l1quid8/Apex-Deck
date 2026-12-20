import { test } from "node:test";
import assert from "node:assert/strict";
import {
  CALL_ENGINES,
  DEFAULT_LIVE_MODEL,
  LIVE_MODELS,
  LIVE_SUBSCRIPTION_NOTICE,
  readCallEngine,
  readLiveModel,
  readVoiceSettings,
} from "../src/voice/settings.ts";
import {
  buildDelegationResultEvent,
  buildLiveSessionConfig,
  connectLive,
  parseDelegationEvent,
  sdpHasH264Video,
  sortCodecsPreferH264,
} from "../src/voice/liveClient.ts";
import { joinVoiceEngines } from "../src/voice/engineController.ts";
import { createLiveVoiceController } from "../src/voice/liveController.ts";

function fakeEngine(name) {
  let state = { status: "off", muted: false, voices: [] };
  const listeners = new Set();
  const calls = [];
  const notify = () => listeners.forEach((fn) => fn());
  return {
    calls,
    getState: () => state,
    subscribe: (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    start: async (scope) => {
      calls.push({ op: "start", scope });
      state = { status: "listening", scope, muted: false, voices: [] };
      notify();
    },
    end: async (reason) => {
      calls.push({ op: "end", reason });
      state = { status: "off", muted: false, voices: [] };
      notify();
    },
    switchAgent: async (scope) => {
      calls.push({ op: "switchAgent", scope });
    },
    mute: (value) => {
      calls.push({ op: "mute", value });
      state = { ...state, muted: value };
      notify();
    },
    name,
  };
}

function fakeTrack(kind) {
  let stopped = false;
  const listeners = new Map();
  return {
    kind,
    enabled: true,
    get stopped() {
      return stopped;
    },
    stop() {
      stopped = true;
    },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      listeners.get(type)?.delete(fn);
    },
    emit(type) {
      for (const fn of [...(listeners.get(type) ?? [])]) fn();
    },
  };
}

function fakeStream(tracks) {
  return {
    getTracks: () => tracks,
    getAudioTracks: () => tracks.filter((t) => t.kind === "audio"),
    getVideoTracks: () => tracks.filter((t) => t.kind === "video"),
  };
}

test("GPT-Live-1.2 settings keep model/voice and expose subscription notice", () => {
  assert.equal(DEFAULT_LIVE_MODEL, "gpt-live-1.2");
  assert.ok(LIVE_MODELS.some((m) => m.id === "gpt-live-1.2"));
  assert.ok(CALL_ENGINES.some((e) => e.id === "live" && e.label === "GPT-Live-1.2"));
  assert.equal(readCallEngine("live"), "live");
  assert.equal(readLiveModel("gpt-live-1.2"), "gpt-live-1.2");
  assert.equal(readLiveModel("gpt-realtime"), undefined);

  const s = readVoiceSettings({
    engine: "live",
    liveModel: "gpt-live-1.2",
    liveVoice: "Marin",
  });
  assert.equal(s.engine, "live");
  assert.equal(s.liveModel, "gpt-live-1.2");
  assert.equal(s.liveVoice, "marin");

  assert.match(LIVE_SUBSCRIPTION_NOTICE, /OPENAI_API_KEY/);
  assert.match(LIVE_SUBSCRIPTION_NOTICE, /ChatGPT/i);
  assert.match(LIVE_SUBSCRIPTION_NOTICE, /Codex/i);
});

test("sortCodecsPreferH264 places H.264 video codecs first and sdpHasH264Video detects H.264", () => {
  const input = [
    { mimeType: "video/VP8" },
    { mimeType: "video/AV1" },
    { mimeType: "video/H264", sdpFmtpLine: "profile-level-id=42e01f" },
    { mimeType: "video/VP9" },
    { mimeType: "video/h264", sdpFmtpLine: "profile-level-id=42001f" },
  ];
  const ordered = sortCodecsPreferH264(input);
  assert.deepEqual(
    ordered.map((c) => c.mimeType.toLowerCase()),
    ["video/h264", "video/h264", "video/vp8", "video/av1", "video/vp9"],
  );

  assert.equal(
    sdpHasH264Video(
      "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=rtpmap:96 H264/90000\r\n",
    ),
    true,
  );
  assert.equal(
    sdpHasH264Video(
      "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=rtpmap:96 VP8/90000\r\n",
    ),
    false,
  );
});

test("parseDelegationEvent accepts only session.delegation.created for client target with nested id", () => {
  const req = parseDelegationEvent(
    {
      type: "session.delegation.created",
      delegation: {
        id: "del_42",
        target: "client",
        reason: "Check open window",
      },
    },
    { transcript: "What is on screen?", appState: "room=r1" },
  );
  assert.ok(req);
  assert.equal(req.delegationId, "del_42");
  assert.equal(req.target, "client");
  assert.match(req.context, /Check open window/);
  assert.match(req.context, /What is on screen\?/);
  assert.match(req.context, /room=r1/);

  // Reject unrelated or legacy events
  assert.equal(parseDelegationEvent({ type: "delegation.request", call_id: "call_42" }), null);
  assert.equal(parseDelegationEvent({ type: "delegation.result", call_id: "call_42" }), null);
  assert.equal(parseDelegationEvent({ type: "response.audio.delta" }), null);
  assert.equal(
    parseDelegationEvent({
      type: "session.delegation.created",
      delegation: { id: "del_43", target: "responses" },
    }),
    null,
  );
  assert.equal(
    parseDelegationEvent({
      type: "session.delegation.created",
      delegation: { target: "client" },
    }),
    null,
  );
});

test("buildDelegationResultEvent emits session.commentary.append or session.thinking.append with delegation_id", () => {
  const unverified = buildDelegationResultEvent("del_1", { approved: true, result: "ok" });
  assert.equal(unverified.type, "session.commentary.append");
  assert.equal(unverified.delegation_id, "del_1");
  assert.match(String(unverified.content), /verification required/i);

  const denied = buildDelegationResultEvent("del_2", {
    approved: false,
    verifiedByHost: true,
    reason: "User declined action",
  });
  assert.equal(denied.type, "session.commentary.append");
  assert.equal(denied.delegation_id, "del_2");
  assert.equal(denied.content, "User declined action");

  const verified = buildDelegationResultEvent(
    "del_3",
    {
      approved: true,
      verifiedByHost: true,
      result: { clicked: true },
    },
    "thinking",
  );
  assert.equal(verified.type, "session.thinking.append");
  assert.equal(verified.delegation_id, "del_3");
  assert.equal(verified.content, '{"clicked":true}');
});

test("buildLiveSessionConfig enforces client delegation and session.audio.output.voice", () => {
  const cfg = buildLiveSessionConfig(readVoiceSettings({ liveVoice: "Marin" }));
  assert.equal(cfg.type, "session.update");
  assert.equal(cfg.session.model, "gpt-live-1.2");
  assert.deepEqual(cfg.session.audio, { output: { voice: "marin" } });
  assert.deepEqual(cfg.session.delegation, { type: "client" });
});

test("joinVoiceEngines routes settings=live to live controller and never falls back to local", async () => {
  const scope = { hostId: "h1", roomId: "r1", participantId: "p1" };
  const settings = readVoiceSettings({ engine: "live" });

  // Wired Live controller receives start; Local never starts.
  const local = fakeEngine("local");
  const realtime = fakeEngine("realtime");
  const meta = fakeEngine("meta");
  const live = fakeEngine("live");
  const joined = joinVoiceEngines(local, realtime, () => settings.engine, async () => {}, meta, live);

  await joined.controller.start(scope);
  assert.equal(live.calls.filter((c) => c.op === "start").length, 1);
  assert.equal(local.calls.filter((c) => c.op === "start").length, 0);
  assert.equal(joined.engine(), "live");

  // Missing Live controller errors explicitly and never falls back to Local.
  const local2 = fakeEngine("local");
  const realtime2 = fakeEngine("realtime");
  const missingLive = joinVoiceEngines(local2, realtime2, () => settings.engine);

  await assert.rejects(() => missingLive.controller.start(scope), /not available/i);
  assert.equal(local2.calls.filter((c) => c.op === "start").length, 0);
  assert.equal(missingLive.controller.getState().status, "error");
  assert.match(String(missingLive.controller.getState().error), /live/i);
});

test("createLiveVoiceController manages screen consent, audio output, stop and track cleanup", async () => {
  const scope = { hostId: "h1", roomId: "r1", participantId: "p1" };
  const micTrack = fakeTrack("audio");
  const screenTrack = fakeTrack("video");
  let closedReason = "";
  let receivedAudio = null;
  const fakeAudio = {
    autoplay: false,
    srcObject: null,
    paused: false,
    play: async () => {},
    pause() {
      this.paused = true;
    },
  };

  const controller = createLiveVoiceController({
    candidates: () => [],
    bridge: () => ({ submit: async () => ({ requestId: "1" }), cancel: async () => {}, subscribe: () => () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({
      sdp: "v=0\r\n",
      model: "gpt-live-1.2",
      voice: "verse",
      session_id: "live_1",
      delegation: { type: "client" },
    }),
    focus: () => {},
    getUserMedia: async () => fakeStream([micTrack]),
    selectScreen: async () => fakeStream([screenTrack]),
    createAudio: () => fakeAudio,
    connect: async (_deps, _scope, events, media) => {
      assert.equal(media.stream().getAudioTracks()[0], micTrack);
      assert.equal(media.screenStream().getVideoTracks()[0], screenTrack);
      receivedAudio = fakeStream([fakeTrack("audio")]);
      events.onAudio(receivedAudio);
      return {
        send() {},
        close(reason) {
          closedReason = reason;
        },
        setMuted() {},
        setScreenTrack: async () => {},
      };
    },
  });

  await controller.start(scope);
  assert.equal(controller.getState().status, "listening");
  assert.equal(fakeAudio.srcObject, receivedAudio);

  await controller.end("user stop");
  assert.equal(controller.getState().status, "off");
  assert.equal(controller.getState().screenSharing, false);
  assert.equal(closedReason, "user stop");
  assert.equal(micTrack.stopped, true);
  assert.equal(screenTrack.stopped, true);
  assert.equal(fakeAudio.paused, true);
});

test("createLiveVoiceController handles explicit screen share start, stop, track end, cancel, and denial", async () => {
  const scope = { hostId: "h1", roomId: "r1", participantId: "p1" };
  const micTrack = fakeTrack("audio");
  const firstScreenTrack = fakeTrack("video");
  const secondScreenTrack = fakeTrack("video");
  const replacedTracks = [];
  let pickerImpl = async () => null;

  const controller = createLiveVoiceController({
    candidates: () => [],
    bridge: () => ({ submit: async () => ({ requestId: "1" }), cancel: async () => {}, subscribe: () => () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({
      sdp: "v=0\r\n",
      model: "gpt-live-1.2",
      voice: "verse",
      session_id: "live_1",
      delegation: { type: "client" },
    }),
    focus: () => {},
    getUserMedia: async () => fakeStream([micTrack]),
    selectScreen: () => pickerImpl(),
    shareScreenOnStart: false,
    connect: async (_deps, _scope, _events, media) => {
      assert.equal(media.screenStream(), null);
      return {
        send() {},
        close() {},
        setMuted() {},
        async setScreenTrack(track) {
          replacedTracks.push(track);
        },
      };
    },
  });

  await controller.start(scope);
  assert.equal(controller.getState().status, "listening");
  assert.equal(controller.getState().screenSharing, false);

  // User cancels picker (returns null): audio call stays alive.
  pickerImpl = async () => null;
  assert.equal(await controller.startScreenShare(), false);
  assert.equal(controller.getState().status, "listening");
  assert.equal(controller.getState().screenSharing, false);

  // User cancels picker (AbortError): audio call stays alive.
  pickerImpl = async () => {
    const err = new Error("canceled");
    err.name = "AbortError";
    throw err;
  };
  assert.equal(await controller.startScreenShare(), false);
  assert.equal(controller.getState().status, "listening");
  assert.equal(controller.getState().screenSharing, false);

  // Permission denied (NotAllowedError): audio call stays alive.
  pickerImpl = async () => {
    const err = new Error("denied");
    err.name = "NotAllowedError";
    throw err;
  };
  assert.equal(await controller.startScreenShare(), false);
  assert.equal(controller.getState().status, "listening");
  assert.equal(controller.getState().screenSharing, false);

  // Consented share connects track and marks active sharing.
  pickerImpl = async () => fakeStream([firstScreenTrack]);
  assert.equal(await controller.startScreenShare(), true);
  assert.equal(controller.getState().screenSharing, true);
  assert.equal(replacedTracks.at(-1), firstScreenTrack);

  // OS / browser ends the screen track -> automatically clears sharing.
  firstScreenTrack.emit("ended");
  await new Promise((r) => setImmediate(r));
  assert.equal(controller.getState().screenSharing, false);
  assert.equal(replacedTracks.at(-1), null);
  assert.equal(firstScreenTrack.stopped, true);
  assert.equal(controller.getState().status, "listening");

  // Starting a second share and ending the call stops both mic and screen tracks.
  pickerImpl = async () => fakeStream([secondScreenTrack]);
  assert.equal(await controller.startScreenShare(), true);
  assert.equal(controller.getState().screenSharing, true);
  await controller.end("done");
  assert.equal(micTrack.stopped, true);
  assert.equal(secondScreenTrack.stopped, true);
  assert.equal(controller.getState().screenSharing, false);
});

test("connectLive delegation: allowed, denied, duplicate ID, and dropped after close", async () => {
  const originalPC = globalThis.RTCPeerConnection;
  let dc;
  const sent = [];
  const emitted = [];
  const calls = [];

  globalThis.RTCPeerConnection = class {
    addTrack() {}
    addTransceiver() {
      return { sender: { replaceTrack: async () => {} } };
    }
    createDataChannel() {
      dc = {
        readyState: "open",
        send: (x) => sent.push(JSON.parse(x)),
        close() {},
      };
      return dc;
    }
    async createOffer() { return { sdp: "v=0\r\n" }; }
    async setLocalDescription() {}
    async setRemoteDescription() {}
    close() {}
  };

  try {
    let resolveLate;
    const client = await connectLive(
      {
        exchangeSdp: async () => ({
          sdp: "v=0\r\n",
          model: "gpt-live-1.2",
          voice: "verse",
          delegation: { type: "client" },
        }),
        voiceSettings: () => readVoiceSettings({ engine: "live" }),
        onDelegation: (req) => {
          calls.push(req.delegationId);
          if (req.delegationId === "d-allow") {
            return Promise.resolve({ approved: true, verifiedByHost: true, result: "window focused" });
          }
          if (req.delegationId === "d-deny") {
            return Promise.resolve({ approved: false, verifiedByHost: true, reason: "blocked by policy" });
          }
          return new Promise((resolve) => { resolveLate = resolve; });
        },
      },
      { hostId: "h1", roomId: "r1", participantId: "p1" },
      {
        onEvent: (e) => emitted.push(e),
        onAudio: () => {},
        onError: (err) => { throw err; },
        onClose: () => {},
      },
      { muted: () => false, stream: () => fakeStream([fakeTrack("audio")]) },
    );

    dc.onopen();

    // Allowed + duplicate ID (only executed and replied once).
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", delegation: { id: "d-allow", target: "client" } }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", delegation: { id: "d-allow", target: "client" } }) });
    // Denied.
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", delegation: { id: "d-deny", target: "client" } }) });
    // In-flight when call closes.
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", delegation: { id: "d-late", target: "client" } }) });

    await new Promise((r) => setImmediate(r));
    assert.deepEqual(calls, ["d-allow", "d-deny", "d-late"]);
    const allowReplies = sent.filter((e) => e.delegation_id === "d-allow");
    assert.equal(allowReplies.length, 1);
    assert.equal(allowReplies[0].type, "session.commentary.append");
    assert.equal(allowReplies[0].content, "window focused");

    const denyReplies = sent.filter((e) => e.delegation_id === "d-deny");
    assert.equal(denyReplies.length, 1);
    assert.equal(denyReplies[0].content, "blocked by policy");

    // Close call before d-late resolves -> stale reply and event must be dropped.
    client.close("ended");
    resolveLate({ approved: true, verifiedByHost: true, result: "stale" });
    await new Promise((r) => setImmediate(r));
    assert.equal(sent.filter((e) => e.delegation_id === "d-late").length, 0);
    assert.equal(emitted.filter((e) => e.type === "delegation.resolved" && e.delegationId === "d-late").length, 0);
  } finally {
    globalThis.RTCPeerConnection = originalPC;
  }
});

test("createLiveVoiceController binds delegation to original scope and drops result on switched call", async () => {
  const scopeA = { hostId: "h1", roomId: "room-a", participantId: "p1" };
  const scopeB = { hostId: "h1", roomId: "room-b", participantId: "p2" };
  const seen = [];
  const pending = [];
  const handlers = new Map();

  const controller = createLiveVoiceController({
    candidates: () => [],
    bridge: () => ({ submit: async () => ({ requestId: "1" }), cancel: async () => {}, subscribe: () => () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({
      sdp: "v=0\r\n",
      model: "gpt-live-1.2",
      voice: "verse",
      delegation: { type: "client" },
    }),
    focus: () => {},
    getUserMedia: async () => fakeStream([fakeTrack("audio")]),
    onDelegation: (req, scope, meta) => {
      seen.push({ id: req.delegationId, scope, abortedInitially: meta?.signal.aborted });
      return new Promise((resolve) => pending.push({ id: req.delegationId, resolve, signal: meta?.signal }));
    },
    connect: async (deps, scope) => {
      handlers.set(scope.roomId, deps.onDelegation);
      return {
        send() {},
        close() {},
        setMuted() {},
        setScreenTrack: async () => {},
      };
    },
  });

  await controller.start(scopeA);
  const inFlightA = handlers.get("room-a")({
    delegationId: "del-a",
    target: "client",
    context: "from room A",
    raw: {},
  });

  assert.equal(seen.length, 1);
  assert.deepEqual(seen[0].scope, scopeA);
  assert.equal(seen[0].abortedInitially, false);

  // Switch to room-b while del-a is still in flight.
  await controller.switchAgent(scopeB);
  assert.equal(pending[0].signal.aborted, true);

  // Resolve del-a after switching -> controller rejects it as stale so no reply is sent.
  pending[0].resolve({ approved: true, verifiedByHost: true, result: "stale A" });
  await assert.rejects(inFlightA, /call ended/i);

  // A new delegation on room-b sees scopeB and resolves cleanly.
  const inFlightB = handlers.get("room-b")({
    delegationId: "del-b",
    target: "client",
    context: "from room B",
    raw: {},
  });
  assert.equal(seen.length, 2);
  assert.deepEqual(seen[1].scope, scopeB);
  pending[1].resolve({ approved: true, verifiedByHost: true, result: "ok B" });
  const resB = await inFlightB;
  assert.deepEqual(resB, { approved: true, verifiedByHost: true, result: "ok B" });

  await controller.end("cleanup");
});
