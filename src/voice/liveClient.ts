/**
 * GPT-Live-1.2 WebRTC client.
 * Distinct from the audio-only Realtime API client (realtimeClient.ts).
 *
 * Uses the daemon's `voice_live_session` command, which proxies
 * `POST /v1/live/sessions` with an OpenAI Platform API key (`OPENAI_API_KEY`).
 * ChatGPT/Codex subscriptions are rejected by OpenAI's Live API.
 *
 * Capabilities:
 * - Full-duplex audio (mic capture + remote audio stream callback)
 * - Send-only H.264 screen-share video track
 * - Client-side delegation (`delegation: { type: "client" }`): desktop actions
 *   are NEVER auto-executed; every delegation event must pass through
 *   ApexDriver Host verification via `onDelegation`.
 */

import type { CallScope, VoiceSettings } from "./types.ts";
import {
  DEFAULT_LIVE_MODEL,
  DEFAULT_REALTIME_VOICE,
  LIVE_SUBSCRIPTION_NOTICE,
  readLiveModel,
} from "./settings.ts";

export { LIVE_SUBSCRIPTION_NOTICE };
export const LIVE_MODEL_DEFAULT = DEFAULT_LIVE_MODEL;
export const CLIENT_DELEGATION = { type: "client" } as const;

export type LiveSessionExchangeArgs = {
  hostId: string;
  room: string;
  sdp: string;
  participant?: string;
  model?: string;
  voice?: string;
  instructions?: string;
  tools?: unknown[];
};

export type LiveSessionExchangeResult = {
  sdp: string;
  model: string;
  voice: string;
  session_id?: string | null;
  delegation: { type: "client" | string };
};

export type LiveDelegationRequest = {
  callId: string;
  action: string;
  params: Record<string, unknown>;
  raw: Record<string, unknown>;
};

export type LiveDelegationOutcome = {
  approved: boolean;
  verifiedByHost?: boolean;
  result?: unknown;
  reason?: string;
};

export interface LiveClient {
  send(event: Record<string, unknown>): void;
  close(reason?: string): void;
  setMuted(muted: boolean): void;
  setScreenTrack(track: MediaStreamTrack | null, stream?: MediaStream | null): Promise<void>;
}

export type LiveDependencies = {
  exchangeSdp(args: LiveSessionExchangeArgs): Promise<LiveSessionExchangeResult>;
  voiceSettings(): VoiceSettings;
  /**
   * Required verification hook for `delegation: { type: "client" }` events.
   * Actions are NEVER auto-executed outside ApexDriver Host verification.
   */
  onDelegation?: (req: LiveDelegationRequest) => Promise<LiveDelegationOutcome>;
};

export type LiveEvents = {
  onEvent: (e: { type: string; [k: string]: unknown }) => void;
  onAudio: (stream: MediaStream) => void;
  onError: (error: Error) => void;
  onClose: (reason: string) => void;
};

export type LiveMediaInput = {
  muted(): boolean;
  stream(): MediaStream | null;
  screenStream?: () => MediaStream | null;
};

type CodecCapabilityLike = { mimeType: string; sdpFmtpLine?: string };

/**
 * Reorders RTP video codec preferences so H.264 is preferred first.
 * Gracefully no-ops in environments without `setCodecPreferences`.
 */
export function sortCodecsPreferH264<T extends CodecCapabilityLike>(codecs: readonly T[]): T[] {
  const h264: T[] = [];
  const other: T[] = [];
  for (const codec of codecs) {
    if (codec.mimeType.toLowerCase() === "video/h264") h264.push(codec);
    else other.push(codec);
  }
  return [...h264, ...other];
}

export function preferH264Codec(transceiver: RTCRtpTransceiver): boolean {
  try {
    const getCaps =
      typeof RTCRtpSender !== "undefined" && typeof RTCRtpSender.getCapabilities === "function"
        ? () => RTCRtpSender.getCapabilities("video")
        : null;
    if (!getCaps || typeof transceiver.setCodecPreferences !== "function") return false;
    const caps = getCaps();
    if (!caps?.codecs?.length) return false;
    const ordered = sortCodecsPreferH264(caps.codecs);
    if (!ordered.some((c) => c.mimeType.toLowerCase() === "video/h264")) return false;
    transceiver.setCodecPreferences(ordered);
    return true;
  } catch {
    return false;
  }
}

/**
 * Parses an incoming data-channel event into a client delegation request when
 * it represents a delegated action from GPT-Live-1.2.
 */
export function parseDelegationEvent(event: Record<string, unknown>): LiveDelegationRequest | null {
  const type = typeof event.type === "string" ? event.type : "";
  const isDelegation =
    type === "delegation.request" ||
    type === "live.delegation.request" ||
    type === "response.delegation" ||
    (type.includes("delegation") && !type.endsWith(".result") && !type.endsWith(".ack"));
  if (!isDelegation) return null;

  const callId =
    (typeof event.call_id === "string" && event.call_id) ||
    (typeof event.callId === "string" && event.callId) ||
    (typeof event.id === "string" && event.id) ||
    "";
  if (!callId) return null;

  const nested =
    event.delegation && typeof event.delegation === "object"
      ? (event.delegation as Record<string, unknown>)
      : event;
  const action =
    (typeof nested.action === "string" && nested.action) ||
    (typeof nested.name === "string" && nested.name) ||
    (typeof event.name === "string" && event.name) ||
    "unknown";

  const rawParams = nested.params ?? nested.arguments ?? event.params ?? event.arguments;
  let params: Record<string, unknown> = {};
  if (rawParams && typeof rawParams === "object" && !Array.isArray(rawParams)) {
    params = rawParams as Record<string, unknown>;
  } else if (typeof rawParams === "string") {
    try {
      const parsed = JSON.parse(rawParams);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        params = parsed as Record<string, unknown>;
      }
    } catch {
      params = {};
    }
  }

  return { callId, action, params, raw: event };
}

/**
 * Builds the `delegation.result` event sent back after ApexDriver Host verification.
 * Unverified outcomes are always marked rejected so the model never assumes execution.
 */
export function buildDelegationResultEvent(
  callId: string,
  outcome: LiveDelegationOutcome,
): Record<string, unknown> {
  const accepted = outcome.approved === true && outcome.verifiedByHost === true;
  return {
    type: "delegation.result",
    call_id: callId,
    delegation: { type: "client" },
    status: accepted ? "completed" : "rejected",
    verified_by_host: outcome.verifiedByHost === true,
    ...(accepted
      ? { result: outcome.result ?? null }
      : { error: outcome.reason ?? "Delegated action denied: ApexDriver Host verification required." }),
  };
}

/**
 * Builds the initial `session.update` payload enforcing `delegation: { type: "client" }`.
 */
export function buildLiveSessionConfig(settings: VoiceSettings): Record<string, unknown> {
  return {
    type: "session.update",
    session: {
      model: readLiveModel(settings.liveModel) ?? DEFAULT_LIVE_MODEL,
      voice: settings.liveVoice ?? DEFAULT_REALTIME_VOICE,
      delegation: CLIENT_DELEGATION,
    },
  };
}

export async function connectLive(
  deps: LiveDependencies,
  scope: CallScope,
  events: LiveEvents,
  media: LiveMediaInput,
  opts: { signal?: AbortSignal; instructions?: string; tools?: unknown[] } = {},
): Promise<LiveClient> {
  const pc = new RTCPeerConnection();
  let closed = false;
  let screenTransceiver: RTCRtpTransceiver | null = null;
  let dc: RTCDataChannel | null = null;

  const micStream = media.stream();
  if (micStream) {
    for (const track of micStream.getAudioTracks()) {
      track.enabled = !media.muted();
      pc.addTrack(track, micStream);
    }
  } else {
    pc.addTransceiver("audio", { direction: "sendrecv" });
  }

  // Send-only H.264 screen-share transceiver.
  const initialScreen = media.screenStream?.() ?? null;
  const initialScreenTrack = initialScreen?.getVideoTracks()[0] ?? null;
  if (initialScreenTrack && initialScreen) {
    screenTransceiver = pc.addTransceiver(initialScreenTrack, {
      direction: "sendonly",
      streams: [initialScreen],
    });
  } else {
    screenTransceiver = pc.addTransceiver("video", { direction: "sendonly" });
  }
  preferH264Codec(screenTransceiver);

  pc.ontrack = (ev) => {
    const stream = ev.streams[0];
    if (stream && ev.track.kind === "audio") {
      events.onAudio(stream);
    }
  };

  dc = pc.createDataChannel("oai-events");
  const sendEvent = (event: Record<string, unknown>) => {
    if (closed || !dc || dc.readyState !== "open") return;
    dc.send(JSON.stringify(event));
  };

  dc.onopen = () => {
    sendEvent(buildLiveSessionConfig(deps.voiceSettings()));
  };

  dc.onmessage = (ev) => {
    if (closed) return;
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(String(ev.data)) as Record<string, unknown>;
    } catch {
      return;
    }

    const delegation = parseDelegationEvent(parsed);
    if (delegation) {
      events.onEvent({ type: "delegation.received", delegation });
      if (!deps.onDelegation) {
        // Never auto-execute desktop actions outside ApexDriver Host verification.
        sendEvent(
          buildDelegationResultEvent(delegation.callId, {
            approved: false,
            verifiedByHost: false,
            reason: "No ApexDriver Host verifier attached; delegated action refused.",
          }),
        );
        return;
      }
      void deps
        .onDelegation(delegation)
        .then((outcome) => {
          sendEvent(buildDelegationResultEvent(delegation.callId, outcome));
          events.onEvent({ type: "delegation.resolved", callId: delegation.callId, outcome });
        })
        .catch((err) => {
          const reason = err instanceof Error ? err.message : String(err);
          sendEvent(
            buildDelegationResultEvent(delegation.callId, {
              approved: false,
              verifiedByHost: false,
              reason,
            }),
          );
        });
      return;
    }

    if (typeof parsed.type === "string") {
      events.onEvent({ ...parsed, type: parsed.type });
    }
  };

  const close = (reason = "closed") => {
    if (closed) return;
    closed = true;
    try {
      dc?.close();
    } catch {}
    try {
      pc.close();
    } catch {}
    events.onClose(reason);
  };

  pc.onconnectionstatechange = () => {
    if (pc.connectionState === "failed" || pc.connectionState === "closed") {
      close(pc.connectionState);
    }
  };

  if (opts.signal) {
    if (opts.signal.aborted) {
      close("aborted");
      throw new Error("GPT-Live-1.2 connection aborted");
    }
    opts.signal.addEventListener("abort", () => close("aborted"), { once: true });
  }

  try {
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    const localSdp = pc.localDescription?.sdp ?? offer.sdp ?? "";
    const settings = deps.voiceSettings();
    const answer = await deps.exchangeSdp({
      hostId: scope.hostId,
      room: scope.roomId,
      participant: scope.participantId,
      sdp: localSdp,
      model: readLiveModel(settings.liveModel) ?? DEFAULT_LIVE_MODEL,
      voice: settings.liveVoice ?? DEFAULT_REALTIME_VOICE,
      instructions: opts.instructions,
      tools: opts.tools,
    });
    if (closed) {
      throw new Error("GPT-Live-1.2 connection closed during handshake");
    }
    await pc.setRemoteDescription({ type: "answer", sdp: answer.sdp });
  } catch (err) {
    const error = err instanceof Error ? err : new Error(String(err));
    events.onError(error);
    close(error.message);
    throw error;
  }

  return {
    send: sendEvent,
    close,
    setMuted(muted: boolean) {
      const s = media.stream();
      if (!s) return;
      for (const track of s.getAudioTracks()) {
        track.enabled = !muted;
      }
    },
    async setScreenTrack(track: MediaStreamTrack | null, _stream?: MediaStream | null) {
      if (closed || !screenTransceiver) return;
      preferH264Codec(screenTransceiver);
      await screenTransceiver.sender.replaceTrack(track);
    },
  };
}
