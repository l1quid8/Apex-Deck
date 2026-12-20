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
  parseDelegationEvent,
  sortCodecsPreferH264,
} from "../src/voice/liveClient.ts";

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

test("sortCodecsPreferH264 places H.264 video codecs first", () => {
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
});

test("parseDelegationEvent extracts client delegation requests and ignores results", () => {
  const req = parseDelegationEvent({
    type: "delegation.request",
    call_id: "call_42",
    delegation: { action: "click", params: '{"x":10,"y":20}' },
  });
  assert.ok(req);
  assert.equal(req.callId, "call_42");
  assert.equal(req.action, "click");
  assert.deepEqual(req.params, { x: 10, y: 20 });

  assert.equal(parseDelegationEvent({ type: "delegation.result", call_id: "call_42" }), null);
  assert.equal(parseDelegationEvent({ type: "response.audio.delta" }), null);
  assert.equal(parseDelegationEvent({ type: "delegation.request" }), null);
});

test("buildDelegationResultEvent never reports completion without host verification", () => {
  const unverified = buildDelegationResultEvent("call_1", { approved: true, result: "ok" });
  assert.equal(unverified.status, "rejected");
  assert.equal(unverified.verified_by_host, false);
  assert.deepEqual(unverified.delegation, { type: "client" });

  const denied = buildDelegationResultEvent("call_2", {
    approved: false,
    verifiedByHost: true,
    reason: "User declined action",
  });
  assert.equal(denied.status, "rejected");
  assert.equal(denied.error, "User declined action");

  const verified = buildDelegationResultEvent("call_3", {
    approved: true,
    verifiedByHost: true,
    result: { clicked: true },
  });
  assert.equal(verified.status, "completed");
  assert.equal(verified.verified_by_host, true);
  assert.deepEqual(verified.result, { clicked: true });
});

test("buildLiveSessionConfig enforces client delegation and defaults to gpt-live-1.2", () => {
  const cfg = buildLiveSessionConfig(readVoiceSettings({}));
  assert.equal(cfg.type, "session.update");
  assert.equal(cfg.session.model, "gpt-live-1.2");
  assert.deepEqual(cfg.session.delegation, { type: "client" });
});
