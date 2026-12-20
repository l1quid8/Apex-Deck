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
  correlateTranscriptDeltas,
  hasMatchingVerificationReceipt,
  parseDelegationEvent,
  sdpHasH264Video,
  sortCodecsPreferH264,
} from "../src/voice/liveClient.ts";
import { isTrustedDisplayMediaRequest } from "../desktop/embedSecurity.mjs";
import { registerVoiceThread, scopeKey, unregisterVoiceThread, voiceController } from "../src/voice/coordinator.ts";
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

  const missingReceipt = buildDelegationResultEvent("del_1b", {
    approved: true,
    verifiedByHost: true,
    result: "ok",
  });
  assert.equal(missingReceipt.type, "session.commentary.append");
  assert.match(String(missingReceipt.content), /verification required/i);

  const wrongReceipt = buildDelegationResultEvent("del_1c", {
    approved: true,
    verifiedByHost: true,
    verificationReceipt: { delegationId: "other", hostId: "h1" },
    result: "ok",
  });
  assert.match(String(wrongReceipt.content), /verification required/i);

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
      verificationReceipt: { delegationId: "del_3", hostId: "h1", proof: "sig" },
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
            return Promise.resolve({
              approved: true,
              verifiedByHost: true,
              verificationReceipt: { delegationId: "d-allow", hostId: "h1", proof: "ok" },
              result: "window focused",
            });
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

    // Insufficient context (no transcript delta and no reason): refused without calling onDelegation.
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 100, delegation: { id: "d-empty", target: "client" } }) });
    // Allowed + duplicate ID (only executed and replied once).
    dc.onmessage({ data: JSON.stringify({ type: "session.input_transcript.delta", delta: "Focus ", start_ms: 120, end_ms: 200 }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.input_transcript.delta", delta: "the editor", start_ms: 200, end_ms: 400 }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 500, delegation: { id: "d-allow", target: "client" } }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 500, delegation: { id: "d-allow", target: "client" } }) });
    // Denied.
    dc.onmessage({ data: JSON.stringify({ type: "session.input_transcript.delta", delta: "Delete file", start_ms: 600, end_ms: 800 }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 900, delegation: { id: "d-deny", target: "client" } }) });
    // In-flight when call closes.
    dc.onmessage({ data: JSON.stringify({ type: "session.input_transcript.delta", delta: "Late task", start_ms: 950, end_ms: 1100 }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 1200, delegation: { id: "d-late", target: "client" } }) });

    await new Promise((r) => setImmediate(r));
    assert.deepEqual(calls, ["d-allow", "d-deny", "d-late"]);
    const emptyReplies = sent.filter((e) => e.delegation_id === "d-empty");
    assert.equal(emptyReplies.length, 1);
    assert.match(String(emptyReplies[0].content), /insufficient utterance context/i);
    assert.ok(emitted.some((e) => e.type === "delegation.refused" && e.delegationId === "d-empty"));

    const allowReceived = emitted.find((e) => e.type === "delegation.received" && e.delegation.delegationId === "d-allow");
    assert.match(allowReceived.delegation.context, /Transcript: Focus the editor/);

    const allowReplies = sent.filter((e) => e.delegation_id === "d-allow");
    assert.equal(allowReplies.length, 1);
    assert.equal(allowReplies[0].type, "session.commentary.append");
    assert.equal(allowReplies[0].content, "window focused");

    const denyReplies = sent.filter((e) => e.delegation_id === "d-deny");
    assert.equal(denyReplies.length, 1);
    assert.equal(denyReplies[0].content, "blocked by policy");

    // Close call before d-late resolves -> stale reply and event must be dropped.
    client.close("ended");
    resolveLate({
      approved: true,
      verifiedByHost: true,
      verificationReceipt: { delegationId: "d-late", hostId: "h1" },
      result: "stale",
    });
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

test("correlateTranscriptDeltas orders deltas by start_ms and respects offset_ms and afterSeq", () => {
  const deltas = [
    { text: "Find a ", startMs: 0, endMs: 400, seq: 1 },
    { text: "jacket", startMs: 600, endMs: 900, seq: 3 },
    { text: "blue ", startMs: 400, endMs: 600, seq: 2 },
    { text: "later speech", startMs: 1500, endMs: 2000, seq: 4 },
  ];
  const first = correlateTranscriptDeltas(deltas, 1000, 0);
  assert.equal(first.transcript, "Find a blue jacket");
  assert.equal(first.consumedSeq, 3);

  const second = correlateTranscriptDeltas(deltas, 2200, first.consumedSeq);
  assert.equal(second.transcript, "later speech");
  assert.equal(second.consumedSeq, 4);
});

test("same-room participant switch starts a new call generation and invalidates old work", async () => {
  const firstScope = { hostId: "h1", roomId: "same-room", participantId: "first" };
  const secondScope = { hostId: "h1", roomId: "same-room", participantId: "second" };
  const seen = [];
  const pending = [];
  const handlers = new Map();
  let closeCount = 0;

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
      seen.push({ id: req.delegationId, participantId: scope.participantId, gen: meta?.generation, callId: meta?.callId });
      return new Promise((resolve) => pending.push({ resolve, signal: meta?.signal }));
    },
    connect: async (deps, scope) => {
      handlers.set(scope.participantId, deps.onDelegation);
      return {
        send() {},
        close() { closeCount++; },
        setMuted() {},
        setScreenTrack: async () => {},
      };
    },
  });

  await controller.start(firstScope);
  const staleCall = handlers.get("first")({
    delegationId: "del-first",
    target: "client",
    context: "Transcript: Open notes",
    raw: {},
  });

  await controller.switchAgent(secondScope);
  assert.equal(closeCount, 1);
  assert.equal(pending[0].signal.aborted, true);
  pending[0].resolve({
    approved: true,
    verifiedByHost: true,
    verificationReceipt: { delegationId: "del-first", hostId: "h1" },
    result: "stale",
  });
  await assert.rejects(staleCall, /call ended/i);

  const nextCall = handlers.get("second")({
    delegationId: "del-second",
    target: "client",
    context: "Transcript: Check status",
    raw: {},
  });
  assert.equal(seen.length, 2);
  assert.equal(seen[1].participantId, "second");
  assert.notEqual(seen[0].gen, seen[1].gen);
  assert.notEqual(seen[0].callId, seen[1].callId);
  pending[1].resolve({
    approved: true,
    verifiedByHost: true,
    verificationReceipt: { delegationId: "del-second", hostId: "h1" },
    result: "ok",
  });
  assert.equal((await nextCall).result, "ok");

  await controller.end("cleanup");
});

test("createLiveVoiceController cleans up tracks on both stop rejection and start rejection", async () => {
  const scope = { hostId: "h1", roomId: "r1", participantId: "p1" };
  const micTrack = fakeTrack("audio");
  const firstTrack = fakeTrack("video");
  const secondTrack = fakeTrack("video");
  let failReplace = false;
  let pickerImpl = async () => fakeStream([firstTrack]);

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
    getUserMedia: async () => fakeStream([micTrack]),
    selectScreen: () => pickerImpl(),
    shareScreenOnStart: false,
    connect: async () => ({
      send() {},
      close() {},
      setMuted() {},
      async setScreenTrack() {
        if (failReplace) throw new Error("replaceTrack rejected");
      },
    }),
  });

  await controller.start(scope);
  assert.equal(await controller.startScreenShare(), true);
  assert.equal(controller.getState().screenSharing, true);

  // Start/replace rejection: failed new track is stopped, previous active share stays intact.
  failReplace = true;
  pickerImpl = async () => fakeStream([secondTrack]);
  await assert.rejects(() => controller.startScreenShare(), /replaceTrack rejected/);
  assert.equal(secondTrack.stopped, true);
  assert.equal(firstTrack.stopped, false);
  assert.equal(controller.getState().screenSharing, true);

  // Stop rejection: displaced track is still stopped and screenSharing becomes false.
  await assert.rejects(() => controller.stopScreenShare(), /replaceTrack rejected/);
  assert.equal(firstTrack.stopped, true);
  assert.equal(controller.getState().screenSharing, false);

  await controller.end("cleanup");
  assert.equal(micTrack.stopped, true);
});

test("coordinator refuses desktop delegation without explicit Host verifier or matching receipt", async () => {
  const originalPC = globalThis.RTCPeerConnection;
  const originalNav = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  let dc;
  const sent = [];
  const bridgeTasks = [];
  const scope = { hostId: "h-coord", roomId: "r-coord", participantId: "p1" };
  const mic = fakeTrack("audio");

  Object.defineProperty(globalThis, "navigator", {
    value: { mediaDevices: { getUserMedia: async () => fakeStream([mic]) } },
    configurable: true,
  });
  globalThis.RTCPeerConnection = class {
    addTrack() {}
    addTransceiver() { return { sender: { replaceTrack: async () => {} } }; }
    createDataChannel() {
      dc = { readyState: "open", send: (x) => sent.push(JSON.parse(x)), close() {} };
      return dc;
    }
    async createOffer() { return { sdp: "v=0\r\n" }; }
    async setLocalDescription() {}
    async setRemoteDescription() {}
    close() {}
  };

  try {
    // Case 1: ordinary thread bridge only (no onDelegation Host verifier).
    registerVoiceThread(scopeKey(scope), {
      settings: readVoiceSettings({ engine: "live" }),
      candidates: [],
      save() {},
      focus() {},
      liveSession: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
      bridge: (id) => ({
        subscribe: () => () => {},
        submit: async (t) => { bridgeTasks.push({ id, text: t.text }); return { requestId: t.requestId }; },
      }),
    });

    await voiceController.start(scope);
    dc.onopen();
    dc.onmessage({ data: JSON.stringify({ type: "session.input_transcript.delta", delta: "Click submit", start_ms: 0, end_ms: 500 }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 600, delegation: { id: "d-no-host", target: "client" } }) });
    await new Promise((r) => setImmediate(r));

    assert.equal(bridgeTasks.length, 0);
    const noHostReply = sent.find((e) => e.delegation_id === "d-no-host");
    assert.ok(noHostReply);
    assert.match(String(noHostReply.content), /no explicit ApexDriver Host verifier/i);

    await voiceController.end("between");

    // Case 2: explicit onDelegation returns approved+verifiedByHost without a matching receipt.
    registerVoiceThread(scopeKey(scope), {
      settings: readVoiceSettings({ engine: "live" }),
      candidates: [],
      save() {},
      focus() {},
      liveSession: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
      bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }) }),
      onDelegation: async () => ({
        approved: true,
        verifiedByHost: true,
        verificationReceipt: { delegationId: "wrong-id", hostId: "h-coord" },
        result: "claimed success",
      }),
    });

    await voiceController.start(scope);
    dc.onopen();
    dc.onmessage({ data: JSON.stringify({ type: "session.input_transcript.delta", delta: "Click cancel", start_ms: 0, end_ms: 500 }) });
    dc.onmessage({ data: JSON.stringify({ type: "session.delegation.created", offset_ms: 600, delegation: { id: "d-bad-receipt", target: "client" } }) });
    await new Promise((r) => setImmediate(r));

    const badReceiptReply = sent.find((e) => e.delegation_id === "d-bad-receipt");
    assert.ok(badReceiptReply);
    assert.match(String(badReceiptReply.content), /missing or mismatched ApexDriver Host verification receipt/i);

    assert.equal(
      hasMatchingVerificationReceipt(
        "d-good",
        { approved: true, verifiedByHost: true, verificationReceipt: { delegationId: "d-good", hostId: "h-coord" } },
        "h-coord",
      ),
      true,
    );
    await voiceController.end("done");
  } finally {
    unregisterVoiceThread(scopeKey(scope));
    globalThis.RTCPeerConnection = originalPC;
    if (originalNav) Object.defineProperty(globalThis, "navigator", originalNav);
  }
});

test("isTrustedDisplayMediaRequest gates display media to trusted Deck main-frame gestures without audio", () => {
  const uiOrigins = new Set(["app://apex-deck"]);
  const mainFrame = { parent: null, url: "app://apex-deck/index.html" };
  const subFrame = { parent: mainFrame, url: "app://apex-deck/embed.html" };

  assert.equal(
    isTrustedDisplayMediaRequest({
      isDeckWindow: true,
      contentsUrl: "app://apex-deck/index.html",
      request: { frame: mainFrame, userGesture: true, videoRequested: true, audioRequested: false },
      uiOrigins,
    }),
    true,
  );
  assert.equal(
    isTrustedDisplayMediaRequest({
      isDeckWindow: false,
      contentsUrl: "app://apex-deck/index.html",
      request: { frame: mainFrame, userGesture: true, videoRequested: true, audioRequested: false },
      uiOrigins,
    }),
    false,
  );
  assert.equal(
    isTrustedDisplayMediaRequest({
      isDeckWindow: true,
      contentsUrl: "app://apex-deck/index.html",
      request: { frame: mainFrame, userGesture: false, videoRequested: true, audioRequested: false },
      uiOrigins,
    }),
    false,
  );
  assert.equal(
    isTrustedDisplayMediaRequest({
      isDeckWindow: true,
      contentsUrl: "app://apex-deck/index.html",
      request: { frame: subFrame, userGesture: true, videoRequested: true, audioRequested: false },
      uiOrigins,
    }),
    false,
  );
  assert.equal(
    isTrustedDisplayMediaRequest({
      isDeckWindow: true,
      contentsUrl: "app://apex-deck/index.html",
      request: { frame: mainFrame, userGesture: true, videoRequested: true, audioRequested: true },
      uiOrigins,
    }),
    false,
  );
  assert.equal(
    isTrustedDisplayMediaRequest({
      isDeckWindow: true,
      contentsUrl: "https://evil.example/",
      request: { frame: { parent: null, url: "https://evil.example/" }, userGesture: true, videoRequested: true, audioRequested: false },
      uiOrigins,
    }),
    false,
  );
});

test("createLiveVoiceController serializes overlapping screen-share starts and cleans up losing/invalidated tracks", async () => {
  const scope = { hostId: "h-share", roomId: "r-share", participantId: "p-share" };
  const makeTrack = () => {
    const t = { kind: "video", stops: 0, stop() { t.stops++; }, addEventListener() {}, removeEventListener() {} };
    return t;
  };
  const makeStream = (track) => ({ getVideoTracks: () => [track], getAudioTracks: () => [], getTracks: () => [track] });
  const mic = { kind: "audio", enabled: true, stop() {} };

  let resolvePicker;
  let pickerCalls = 0;
  const pickedTracks = [];
  let resolveReplace;
  let replaceCount = 0;

  const ctrl = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => ({ getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] }),
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    selectScreen: () => {
      pickerCalls++;
      return new Promise((res) => {
        resolvePicker = () => {
          const track = makeTrack();
          pickedTracks.push(track);
          res(makeStream(track));
        };
      });
    },
    connect: async (_deps, _scope, events) => {
      void events;
      return {
        send() {},
        close() {},
        setMuted() {},
        setScreenTrack: async () => {
          replaceCount++;
          if (resolveReplace) {
            const p = new Promise((r) => { resolveReplace.done = r; });
            resolveReplace.started?.();
            await p;
          }
        },
      };
    },
  });

  await ctrl.start(scope);

  // 1) Overlapping startScreenShare: second call rejected while first picker is open.
  const firstStart = ctrl.startScreenShare();
  assert.equal(ctrl.getState().screenSharingStarting, true);
  const secondStart = ctrl.startScreenShare();
  assert.equal(await secondStart, false);
  assert.equal(pickerCalls, 1);

  resolvePicker();
  assert.equal(await firstStart, true);
  assert.equal(ctrl.getState().screenSharing, true);
  assert.equal(ctrl.getState().screenSharingStarting, false);

  await ctrl.stopScreenShare();
  assert.equal(pickedTracks[0].stops, 1);
  assert.equal(ctrl.getState().screenSharing, false);

  // 2) Overlapping direct setScreenStream with delayed replaceTrack: first track is stopped when replaced.
  const trackA = makeTrack();
  const trackB = makeTrack();
  resolveReplace = {};
  const startedA = new Promise((r) => { resolveReplace.started = r; });
  const setA = ctrl.setScreenStream(makeStream(trackA));
  await startedA;
  const setB = ctrl.setScreenStream(makeStream(trackB));
  resolveReplace.done();
  resolveReplace = null;
  await Promise.all([setA, setB]);
  assert.equal(trackA.stops, 1);
  assert.equal(trackB.stops, 0);
  assert.equal(ctrl.getState().screenSharing, true);

  await ctrl.stopScreenShare();
  assert.equal(trackB.stops, 1);
  assert.equal(ctrl.getState().screenSharing, false);

  // 3) stopScreenShare during pending picker invalidates start and stops the picked track immediately.
  const pendingStop = ctrl.startScreenShare();
  assert.equal(ctrl.getState().screenSharingStarting, true);
  await ctrl.stopScreenShare();
  assert.equal(ctrl.getState().screenSharingStarting, false);
  resolvePicker();
  assert.equal(await pendingStop, false);
  assert.equal(pickedTracks[1].stops, 1);
  assert.equal(ctrl.getState().screenSharing, false);

  // 4) end() during pending picker invalidates start and stops the picked track immediately.
  const pendingEnd = ctrl.startScreenShare();
  await ctrl.end("done");
  resolvePicker();
  assert.equal(await pendingEnd, false);
  assert.equal(pickedTracks[2].stops, 1);
  assert.ok(replaceCount >= 3);
});

test("createLiveVoiceController stops pending/queued captures synchronously during unresolved replaceTrack and isolates queues per call", async () => {
  const scope1 = { hostId: "h-stall", roomId: "r-stall", participantId: "first" };
  const scope2 = { hostId: "h-stall", roomId: "r-stall", participantId: "second" };
  const makeTrack = () => {
    const t = { kind: "video", stops: 0, stop() { t.stops++; }, addEventListener() {}, removeEventListener() {} };
    return t;
  };
  const makeStream = (track) => ({ getVideoTracks: () => [track], getAudioTracks: () => [], getTracks: () => [track] });
  const mic = { kind: "audio", enabled: true, stop() {} };

  const pickedTracks = [];
  let stallNext = true;
  let enteredFirst;
  let releaseFirst;
  const firstEntered = new Promise((r) => { enteredFirst = r; });
  const firstGate = new Promise((r) => { releaseFirst = r; });
  const secondAttached = [];

  const ctrl = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => ({ getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] }),
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    selectScreen: async () => {
      const track = makeTrack();
      pickedTracks.push(track);
      return makeStream(track);
    },
    connect: async (_deps, scope) => ({
      send() {},
      close() {},
      setMuted() {},
      async setScreenTrack(track) {
        if (scope.participantId === "first" && stallNext && track) {
          stallNext = false;
          enteredFirst();
          await firstGate;
          return;
        }
        if (scope.participantId === "second") {
          secondAttached.push(track);
        }
      },
    }),
  });

  // 1) Stalled replaceTrack on first call -> end() stops track immediately before settling.
  await ctrl.start(scope1);
  const firstShare = ctrl.startScreenShare();
  await firstEntered;
  assert.equal(pickedTracks[0].stops, 0);

  await ctrl.end("hangup");
  assert.equal(ctrl.getState().status, "off");
  assert.equal(ctrl.getState().screenSharing, false);
  assert.equal(pickedTracks[0].stops, 1);

  // 2) Second call gets a separate replacement queue and completes immediately while first is still stalled.
  await ctrl.start(scope2);
  assert.equal(await ctrl.startScreenShare(), true);
  assert.equal(ctrl.getState().screenSharing, true);
  assert.equal(secondAttached.at(-1), pickedTracks[1]);

  // 3) Settling the first call's stalled replaceTrack does not double-stop or affect the second call.
  releaseFirst();
  assert.equal(await firstShare, false);
  assert.equal(pickedTracks[0].stops, 1);
  assert.equal(pickedTracks[1].stops, 0);
  assert.equal(ctrl.getState().screenSharing, true);

  // 4) Stop + queued track during an unresolved replaceTrack stops both synchronously.
  const scope3 = { hostId: "h-stall", roomId: "r-stall", participantId: "third" };
  let enteredThird;
  let releaseThird;
  const thirdEntered = new Promise((r) => { enteredThird = r; });
  const thirdGate = new Promise((r) => { releaseThird = r; });
  const ctrl2 = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => ({ getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] }),
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    connect: async () => ({
      send() {},
      close() {},
      setMuted() {},
      async setScreenTrack(track) {
        if (track) {
          enteredThird();
          await thirdGate;
        }
      },
    }),
  });

  const tA = makeTrack();
  const tB = makeTrack();
  await ctrl2.start(scope3);
  const opA = ctrl2.setScreenStream(makeStream(tA));
  await thirdEntered;
  const opB = ctrl2.setScreenStream(makeStream(tB));
  const stopOp = ctrl2.stopScreenShare();

  // Both in-flight and queued captures are stopped synchronously before thirdGate resolves.
  assert.equal(tA.stops, 1);
  assert.equal(tB.stops, 1);
  assert.equal(ctrl2.getState().screenSharing, false);

  releaseThird();
  await Promise.all([opA, opB, stopOp]);
  assert.equal(tA.stops, 1);
  assert.equal(tB.stops, 1);

  await ctrl.end("cleanup");
  await ctrl2.end("cleanup");
});

test("startScreenShare returns false and stays off when track ends during setScreenTrack", async () => {
  const listeners = new Map();
  let stops = 0;
  const videoTrack = {
    kind: "video",
    readyState: "live",
    enabled: true,
    stop() { stops++; this.readyState = "ended"; },
    addEventListener(type, fn) {
      const set = listeners.get(type) ?? new Set();
      set.add(fn);
      listeners.set(type, set);
    },
    removeEventListener(type, fn) {
      listeners.get(type)?.delete(fn);
    },
  };
  const endByOs = () => {
    videoTrack.readyState = "ended";
    for (const fn of [...(listeners.get("ended") ?? [])]) fn();
  };
  const mic = { kind: "audio", readyState: "live", enabled: true, stop() {} };
  const attached = [];
  let entered;
  let release;
  const enteredP = new Promise((r) => { entered = r; });
  const gateP = new Promise((r) => { release = r; });

  const ctrl = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => ({ getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] }),
    selectScreen: async () => ({ getAudioTracks: () => [], getVideoTracks: () => [videoTrack], getTracks: () => [videoTrack] }),
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    connect: async () => ({
      send() {},
      close() {},
      setMuted() {},
      async setScreenTrack(track) {
        attached.push(track);
        if (track) {
          entered();
          await gateP;
        }
      },
    }),
  });

  await ctrl.start({ hostId: "h1", roomId: "r1", participantId: "p1" });
  const shareP = ctrl.startScreenShare();
  await enteredP;
  endByOs();
  release();

  assert.equal(await shareP, false);
  assert.equal(ctrl.getState().screenSharing, false);
  assert.equal(stops, 1);
  assert.equal(attached.at(-1), null);
  await ctrl.end("cleanup");
});

test("direct start while sharing clears previous screenStream and reports not sharing", async () => {
  let screenStops = 0;
  const screenTrack = {
    kind: "video",
    readyState: "live",
    enabled: true,
    stop() { screenStops++; this.readyState = "ended"; },
    addEventListener() {},
    removeEventListener() {},
  };
  const mic = { kind: "audio", readyState: "live", enabled: true, stop() {} };

  const ctrl = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => ({ getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] }),
    selectScreen: async () => ({ getAudioTracks: () => [], getVideoTracks: () => [screenTrack], getTracks: () => [screenTrack] }),
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    connect: async () => ({
      send() {},
      close() {},
      setMuted() {},
      setScreenTrack: async () => {},
    }),
  });

  await ctrl.start({ hostId: "h1", roomId: "r1", participantId: "p1" });
  assert.equal(await ctrl.startScreenShare(), true);
  assert.equal(ctrl.getState().screenSharing, true);

  await ctrl.start({ hostId: "h1", roomId: "r2", participantId: "p2" });
  assert.equal(screenStops, 1);
  assert.equal(ctrl.getState().screenSharing, false);
  await ctrl.end("cleanup");
});

test("OS stop clears screenSharing immediately even while replaceTrack(null) is stalled", async () => {
  const makeTrack = () => {
    const listeners = new Map();
    return {
      kind: "video",
      readyState: "live",
      enabled: true,
      stops: 0,
      stop() {
        this.stops++;
        this.readyState = "ended";
      },
      addEventListener(type, fn) {
        const list = listeners.get(type) ?? [];
        list.push(fn);
        listeners.set(type, list);
      },
      removeEventListener(type, fn) {
        const list = listeners.get(type) ?? [];
        listeners.set(type, list.filter((x) => x !== fn));
      },
      emit(type) {
        for (const fn of [...(listeners.get(type) ?? [])]) fn();
      },
    };
  };
  const mic = { kind: "audio", readyState: "live", enabled: true, stop() {} };
  const firstTrack = makeTrack();
  const secondTrack = makeTrack();
  let pickIdx = 0;
  let detachEntered;
  let releaseDetach;
  const detachStarted = new Promise((r) => { detachEntered = r; });
  const detachGate = new Promise((r) => { releaseDetach = r; });
  let stallDetach = true;

  const ctrl = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => ({ getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] }),
    selectScreen: async () => {
      const t = pickIdx++ === 0 ? firstTrack : secondTrack;
      return { getAudioTracks: () => [], getVideoTracks: () => [t], getTracks: () => [t] };
    },
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    connect: async () => ({
      send() {},
      close() {},
      setMuted() {},
      setScreenTrack: async (track) => {
        if (!track && stallDetach) {
          stallDetach = false;
          detachEntered();
          await detachGate;
        }
      },
    }),
  });

  await ctrl.start({ hostId: "h1", roomId: "r1", participantId: "p1" });
  assert.equal(await ctrl.startScreenShare(), true);
  assert.equal(ctrl.getState().screenSharing, true);

  firstTrack.readyState = "ended";
  firstTrack.emit("ended");
  await detachStarted;

  // Before replaceTrack(null) resolves, indicator must already be false and track retired.
  assert.equal(ctrl.getState().screenSharing, false);
  assert.equal(firstTrack.stops, 1);

  // Starting a new share while the old detach is stalled must stay active once detach resolves.
  const secondShareP = ctrl.startScreenShare();
  releaseDetach();
  assert.equal(await secondShareP, true);
  assert.equal(ctrl.getState().screenSharing, true);
  assert.equal(secondTrack.stops, 0);

  await ctrl.end("cleanup");
  assert.equal(secondTrack.stops, 1);
});

test("createLiveVoiceController lets end() cancel an in-flight switchAgent()", async () => {
  const mics = [];
  let connects = 0;

  const ctrl = createLiveVoiceController({
    candidates: [],
    bridge: () => ({ subscribe: () => () => {}, submit: async (t) => ({ requestId: t.requestId }), cancel: async () => {} }),
    voiceSettings: () => readVoiceSettings({ engine: "live" }),
    exchangeSdp: async () => ({ sdp: "v=0\r\n", model: "gpt-live-1.2", voice: "verse", delegation: { type: "client" } }),
    focus() {},
    shareScreenOnStart: false,
    getUserMedia: async () => {
      const mic = { kind: "audio", readyState: "live", enabled: true, stops: 0, stop() { this.stops++; this.readyState = "ended"; } };
      mics.push(mic);
      return { getAudioTracks: () => [mic], getVideoTracks: () => [], getTracks: () => [mic] };
    },
    createAudio: () => ({ autoplay: false, pause() {}, play: async () => {}, srcObject: null }),
    connect: async () => {
      connects++;
      return { send() {}, close() {}, setMuted() {}, setScreenTrack: async () => {} };
    },
  });

  await ctrl.start({ hostId: "h1", roomId: "r1", participantId: "p1" });
  assert.equal(connects, 1);
  assert.equal(ctrl.getState().status, "listening");

  const switching = ctrl.switchAgent({ hostId: "h1", roomId: "r1", participantId: "p2" });
  const ending = ctrl.end("user hung up");
  await Promise.all([switching, ending]);

  assert.equal(ctrl.getState().status, "off");
  assert.equal(connects, 1);
  assert.equal(mics.filter((m) => m.readyState === "live").length, 0);
});
