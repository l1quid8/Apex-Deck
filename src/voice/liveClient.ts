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
  delegationId: string;
  target: "client";
  /** Optional task context derived from delegation metadata, transcript, or app state. */
  context: string;
  raw: Record<string, unknown>;
};

export type LiveDelegationOutcome = {
  approved: boolean;
  verifiedByHost?: boolean;
  /** Explicit ApexDriver Host verification receipt bound to the delegation and host. */
  verificationReceipt?: {
    delegationId: string;
    hostId: string;
    verifiedAt?: number;
    proof?: string;
  };
  result?: unknown;
  reason?: string;
  /** Which OpenAI Live event carries the reply back to the session. Defaults to "commentary". */
  mode?: "commentary" | "thinking";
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
 * Returns true if the SDP contains a video media section advertising H.264.
 */
export function sdpHasH264Video(sdp: string): boolean {
  const sections = sdp.split(/\r?\nm=/);
  for (let i = 1; i < sections.length; i++) {
    const section = sections[i];
    if (!section.startsWith("video ")) continue;
    if (/a=rtpmap:\d+\s+H264\/\d+/i.test(section)) return true;
  }
  return false;
}

type TranscriptDeltaEntry = {
  text: string;
  startMs?: number;
  endMs?: number;
  seq: number;
};

const MAX_TRANSCRIPT_DELTAS = 500;

function finiteNumber(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

/**
 * Extracts and orders unconsumed caller transcript deltas up to `offsetMs`.
 * Returns the combined utterance text and the highest sequence number consumed.
 */
export function correlateTranscriptDeltas(
  deltas: readonly TranscriptDeltaEntry[],
  offsetMs: number | undefined,
  afterSeq: number,
): { transcript: string; consumedSeq: number } {
  const candidates = deltas.filter((d) => {
    if (d.seq <= afterSeq) return false;
    if (offsetMs !== undefined && d.startMs !== undefined) {
      return d.startMs <= offsetMs;
    }
    return true;
  });
  if (candidates.length === 0) {
    return { transcript: "", consumedSeq: afterSeq };
  }
  candidates.sort((a, b) => {
    const aStart = a.startMs ?? Number.POSITIVE_INFINITY;
    const bStart = b.startMs ?? Number.POSITIVE_INFINITY;
    if (aStart !== bStart) return aStart - bStart;
    return a.seq - b.seq;
  });
  const transcript = candidates.map((c) => c.text).join("").trim();
  const consumedSeq = candidates.reduce((max, c) => (c.seq > max ? c.seq : max), afterSeq);
  return { transcript, consumedSeq };
}

/**
 * Parses an incoming data-channel event into a client delegation request ONLY
 * when it is the documented `session.delegation.created` event with
 * `delegation.target === "client"` and a non-empty nested `delegation.id`.
 *
 * Delegation is treated strictly as a request for work, never authorization
 * to execute desktop actions or infer commands from arbitrary event names.
 */
export function parseDelegationEvent(
  event: Record<string, unknown>,
  extraContext?: { transcript?: string; appState?: string },
): LiveDelegationRequest | null {
  if (event.type !== "session.delegation.created") return null;

  const nested = event.delegation;
  if (!nested || typeof nested !== "object" || Array.isArray(nested)) return null;
  const delegation = nested as Record<string, unknown>;

  if (delegation.target !== "client") return null;

  const delegationId = typeof delegation.id === "string" ? delegation.id.trim() : "";
  if (!delegationId) return null;

  const parts: string[] = [];
  if (typeof delegation.reason === "string" && delegation.reason.trim()) {
    parts.push(delegation.reason.trim());
  }
  if (extraContext?.transcript?.trim()) {
    parts.push(`Transcript: ${extraContext.transcript.trim()}`);
  }
  if (extraContext?.appState?.trim()) {
    parts.push(`App state: ${extraContext.appState.trim()}`);
  }

  return {
    delegationId,
    target: "client",
    context: parts.join("\n"),
    raw: event,
  };
}

/**
 * Returns true when a delegation request includes actual task context
 * (either an explicit `delegation.reason` or correlated caller transcript text),
 * never bare app-state metadata alone.
 */
export function hasDelegationTaskContext(
  event: Record<string, unknown>,
  transcript: string,
): boolean {
  const nested = event.delegation;
  const reason =
    nested && typeof nested === "object" && !Array.isArray(nested)
      ? (nested as Record<string, unknown>).reason
      : undefined;
  return (typeof reason === "string" && reason.trim().length > 0) || transcript.trim().length > 0;
}

export function hasMatchingVerificationReceipt(
  delegationId: string,
  outcome: LiveDelegationOutcome,
  expectedHostId?: string,
): boolean {
  const receipt = outcome.verificationReceipt;
  if (!receipt || typeof receipt !== "object") return false;
  if (receipt.delegationId !== delegationId) return false;
  if (typeof receipt.hostId !== "string" || !receipt.hostId.trim()) return false;
  if (expectedHostId !== undefined && receipt.hostId !== expectedHostId) return false;
  return true;
}

function formatDelegationContent(delegationId: string, outcome: LiveDelegationOutcome): string {
  const accepted =
    outcome.approved === true &&
    outcome.verifiedByHost === true &&
    hasMatchingVerificationReceipt(delegationId, outcome);
  if (!accepted) {
    return outcome.reason?.trim() || "Delegated request denied: ApexDriver Host verification required.";
  }
  if (typeof outcome.result === "string" && outcome.result.trim()) {
    return outcome.result.trim();
  }
  if (outcome.result !== undefined && outcome.result !== null) {
    try {
      return JSON.stringify(outcome.result);
    } catch {
      return String(outcome.result);
    }
  }
  return "Verified by ApexDriver Host.";
}

/**
 * Builds the `session.commentary.append` or `session.thinking.append` event
 * correlated via `delegation_id`. Never emits `delegation.result`, and never
 * reports success unless ApexDriver Host actually approved and verified it
 * with a matching verification receipt.
 */
export function buildDelegationResultEvent(
  delegationId: string,
  outcome: LiveDelegationOutcome,
  mode: "commentary" | "thinking" = outcome.mode ?? "commentary",
): Record<string, unknown> {
  const type = mode === "thinking" ? "session.thinking.append" : "session.commentary.append";
  return {
    type,
    delegation_id: delegationId,
    content: formatDelegationContent(delegationId, outcome),
  };
}

/**
 * Builds the initial `session.update` payload enforcing `delegation: { type: "client" }`
 * and OpenAI's documented `session.audio.output.voice` structure.
 */
export function buildLiveSessionConfig(settings: VoiceSettings): Record<string, unknown> {
  return {
    type: "session.update",
    session: {
      model: readLiveModel(settings.liveModel) ?? DEFAULT_LIVE_MODEL,
      audio: {
        output: {
          voice: settings.liveVoice ?? DEFAULT_REALTIME_VOICE,
        },
      },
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
  const seenDelegationIds = new Set<string>();
  const transcriptDeltas: TranscriptDeltaEntry[] = [];
  let transcriptSeq = 0;
  let lastConsumedSeq = 0;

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

    if (
      parsed.type === "session.input_transcript.delta" &&
      typeof parsed.delta === "string" &&
      parsed.delta.length > 0
    ) {
      transcriptDeltas.push({
        text: parsed.delta,
        startMs: finiteNumber(parsed.start_ms),
        endMs: finiteNumber(parsed.end_ms),
        seq: ++transcriptSeq,
      });
      if (transcriptDeltas.length > MAX_TRANSCRIPT_DELTAS) {
        transcriptDeltas.splice(0, transcriptDeltas.length - MAX_TRANSCRIPT_DELTAS);
      }
      events.onEvent({ ...parsed, type: parsed.type });
      return;
    }

    if (parsed.type === "session.delegation.created") {
      const offsetMs = finiteNumber(parsed.offset_ms);
      const { transcript, consumedSeq } = correlateTranscriptDeltas(
        transcriptDeltas,
        offsetMs,
        lastConsumedSeq,
      );
      const delegation = parseDelegationEvent(parsed, {
        transcript,
        appState: `host=${scope.hostId},room=${scope.roomId},participant=${scope.participantId}`,
      });
      if (delegation) {
        if (seenDelegationIds.has(delegation.delegationId)) {
          return;
        }
        seenDelegationIds.add(delegation.delegationId);
        lastConsumedSeq = consumedSeq;

        if (!hasDelegationTaskContext(parsed, transcript)) {
          const reason =
            "Delegated request refused: insufficient utterance context to determine the requested task.";
          sendEvent(
            buildDelegationResultEvent(delegation.delegationId, {
              approved: false,
              verifiedByHost: false,
              reason,
            }),
          );
          events.onEvent({
            type: "delegation.refused",
            delegationId: delegation.delegationId,
            reason,
          });
          return;
        }

        events.onEvent({ type: "delegation.received", delegation });
        if (!deps.onDelegation) {
          // Never auto-execute desktop actions outside ApexDriver Host verification.
          sendEvent(
            buildDelegationResultEvent(delegation.delegationId, {
              approved: false,
              verifiedByHost: false,
              reason: "No ApexDriver Host verifier attached; delegated request refused.",
            }),
          );
          return;
        }
        void deps
          .onDelegation(delegation)
          .then((outcome) => {
            if (closed) return;
            sendEvent(buildDelegationResultEvent(delegation.delegationId, outcome));
            events.onEvent({
              type: "delegation.resolved",
              delegationId: delegation.delegationId,
              outcome,
            });
          })
          .catch((err) => {
            if (closed) return;
            const reason = err instanceof Error ? err.message : String(err);
            sendEvent(
              buildDelegationResultEvent(delegation.delegationId, {
                approved: false,
                verifiedByHost: false,
                reason,
              }),
            );
          });
        return;
      }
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
