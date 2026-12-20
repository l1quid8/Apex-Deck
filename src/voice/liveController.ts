import type { CallScope, ThreadVoiceBridge, VoiceCandidate, VoiceSettings, VoiceState } from "./types.ts";
import {
  connectLive,
  type LiveClient,
  type LiveDelegationOutcome,
  type LiveDelegationRequest,
  type LiveDependencies,
  type LiveSessionExchangeArgs,
  type LiveSessionExchangeResult,
} from "./liveClient.ts";

export interface LiveControllerDeps {
  candidates(): VoiceCandidate[];
  bridge(scope: CallScope): ThreadVoiceBridge;
  voiceSettings(): VoiceSettings;
  exchangeSdp(args: LiveSessionExchangeArgs): Promise<LiveSessionExchangeResult>;
  focus(scope: CallScope): void;
  /** Optional consented screen-share selector (only invoked when provided; user cancellation returns null). */
  selectScreen?: () => Promise<MediaStream | null>;
  /** Optional ApexDriver Host delegation handler. */
  onDelegation?: (req: LiveDelegationRequest, scope: CallScope) => Promise<LiveDelegationOutcome>;
  /** Injectable hooks for testing. */
  connect?: typeof connectLive;
  getUserMedia?: (constraints: MediaStreamConstraints) => Promise<MediaStream>;
  createAudio?: () => HTMLAudioElement;
}

function stopStreamTracks(stream: MediaStream | null | undefined) {
  if (!stream) return;
  for (const t of stream.getTracks()) {
    try { t.stop(); } catch {}
  }
}

export function createLiveVoiceController(deps: LiveControllerDeps) {
  let state: VoiceState = { status: "off", muted: false, voices: [] };
  const listeners = new Set<() => void>();
  let callId = "";
  let callGen = 0;
  let scope: CallScope | undefined;
  let pcClient: LiveClient | undefined;
  let remoteAudio: HTMLAudioElement | undefined;
  let localStream: MediaStream | undefined;
  let screenStream: MediaStream | undefined;
  let startedAt: number | undefined;
  let abortController: AbortController | undefined;

  const set = (patch: Partial<VoiceState>) => {
    state = { ...state, ...patch };
    listeners.forEach((fn) => fn());
  };

  const cleanupMedia = () => {
    try { remoteAudio?.pause(); } catch {}
    if (remoteAudio) {
      try { (remoteAudio as { srcObject?: unknown }).srcObject = null; } catch {}
    }
    remoteAudio = undefined;
    stopStreamTracks(localStream);
    localStream = undefined;
    stopStreamTracks(screenStream);
    screenStream = undefined;
  };

  const end = async (reason = "ended by user") => {
    callGen++; // invalidate any pending startup
    try { abortController?.abort(); } catch {}
    abortController = undefined;
    callId = "";
    scope = undefined;
    startedAt = undefined;
    const client = pcClient;
    pcClient = undefined;
    client?.close(reason);
    cleanupMedia();
    set({
      status: "off",
      scope: undefined,
      startedAt: undefined,
      muted: false,
      candidates: undefined,
      threadQuery: undefined,
      error: undefined,
    });
  };

  const start = async (nextScope: CallScope) => {
    const previous = end("new call started");
    const gen = callGen;
    await previous;
    if (gen !== callGen) return;

    abortController = new AbortController();
    const signal = abortController.signal;
    callId = typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
      ? crypto.randomUUID()
      : `live-${Date.now()}-${Math.random().toString(36).slice(2)}`;
    scope = nextScope;
    startedAt = Date.now();
    set({ status: "warming", scope: nextScope, startedAt, muted: false, error: undefined });

    let micStream: MediaStream | undefined;
    let pickedScreen: MediaStream | null = null;
    try {
      const acquireMic =
        deps.getUserMedia ??
        (typeof navigator !== "undefined" && navigator.mediaDevices?.getUserMedia
          ? (c: MediaStreamConstraints) => navigator.mediaDevices.getUserMedia(c)
          : null);
      if (!acquireMic) {
        throw new Error("Microphone capture is unavailable in this environment for GPT-Live-1.2 calls.");
      }

      const stream = await acquireMic({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      });
      if (gen !== callGen || signal.aborted) {
        stopStreamTracks(stream);
        return;
      }
      micStream = stream;
      localStream = stream;

      if (deps.selectScreen) {
        try {
          pickedScreen = await deps.selectScreen();
        } catch (err) {
          // User declining screen share leaves audio-only Live call intact.
          const name = (err as { name?: string } | null)?.name;
          if (name !== "AbortError" && name !== "NotAllowedError") {
            throw err;
          }
          pickedScreen = null;
        }
        if (gen !== callGen || signal.aborted) {
          stopStreamTracks(pickedScreen);
          stopStreamTracks(micStream);
          return;
        }
        screenStream = pickedScreen ?? undefined;
      }

      const audioEl =
        deps.createAudio?.() ??
        (typeof Audio !== "undefined" ? new Audio() : undefined);
      if (audioEl) {
        audioEl.autoplay = true;
        remoteAudio = audioEl;
      }

      const lDeps: LiveDependencies = {
        exchangeSdp: deps.exchangeSdp,
        voiceSettings: deps.voiceSettings,
        onDelegation: deps.onDelegation
          ? (req) => deps.onDelegation!(req, scope ?? nextScope)
          : undefined,
      };

      const thisMicStream = micStream;
      const thisScreenStream = pickedScreen;
      const connect = deps.connect ?? connectLive;

      const client = await connect(
        lDeps,
        nextScope,
        {
          onEvent: (e) => {
            if (gen !== callGen) return;
            const type = e.type as string;
            if (type === "input_audio_buffer.speech_started") {
              set({ status: "hearing" });
            } else if (type === "input_audio_buffer.speech_stopped" || type === "input_audio_buffer.committed") {
              set({ status: "waiting" });
            } else if (type === "response.audio.delta" || type === "response.output_audio.delta") {
              set({ status: "speaking" });
            } else if (type === "response.done" || type === "response.audio.done") {
              set({ status: "listening" });
            }
          },
          onAudio: (remoteStream) => {
            if (gen !== callGen) return;
            if (remoteAudio) {
              remoteAudio.srcObject = remoteStream;
              remoteAudio.play?.().catch(() => {});
              set({ status: "speaking" });
            }
          },
          onError: (error) => {
            if (gen !== callGen) return;
            if (state.status !== "off") {
              const failed = scope;
              void end("error: " + error.message).finally(() =>
                set({ status: "error", scope: failed, error: error.message }),
              );
            }
          },
          onClose: () => {
            if (gen !== callGen) return;
            if (callId && state.status !== "off") {
              void end("live closed");
            }
          },
        },
        {
          muted: () => state.muted,
          stream: () => thisMicStream,
          screenStream: () => thisScreenStream,
        },
        { signal },
      );

      if (gen !== callGen || signal.aborted) {
        try { client.close("superseded"); } catch {}
        stopStreamTracks(micStream);
        stopStreamTracks(pickedScreen);
        if (localStream === micStream) localStream = undefined;
        if (screenStream === pickedScreen) screenStream = undefined;
        return;
      }

      pcClient = client;
      set({ status: "listening", voices: [] });
      deps.focus(scope ?? nextScope);
    } catch (e) {
      if (gen !== callGen) return;
      if (e instanceof Error && e.name === "AbortError") {
        stopStreamTracks(micStream);
        stopStreamTracks(pickedScreen);
        await end("aborted");
        return;
      }
      stopStreamTracks(micStream);
      stopStreamTracks(pickedScreen);
      await end("start failed");
      const msg = e instanceof Error ? e.message : String(e);
      set({ status: "error", scope: nextScope, error: msg });
    }
  };

  const switchAgent = async (next: CallScope) => {
    if (!callId) return start(next);
    if (scope && scope.hostId === next.hostId && scope.roomId === next.roomId) {
      scope = next;
      set({ scope: next });
      deps.focus(next);
      return;
    }
    await end("switch");
    await start(next);
  };

  return {
    getState: () => state,
    subscribe: (fn: () => void) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    start,
    end,
    switchAgent,
    mute(value: boolean) {
      set({ muted: value });
      pcClient?.setMuted(value);
      if (localStream) {
        for (const t of localStream.getAudioTracks()) t.enabled = !value;
      }
    },
    async setScreenStream(nextStream: MediaStream | null) {
      const prev = screenStream;
      screenStream = nextStream ?? undefined;
      const track = nextStream?.getVideoTracks()[0] ?? null;
      await pcClient?.setScreenTrack(track, nextStream);
      if (prev && prev !== nextStream) stopStreamTracks(prev);
    },
    preview(_voice: string) {},
    sample: (_voice: string) =>
      Promise.reject(new Error("Samples use local voices. Switch engine to Local.")),
    stopSample: () => Promise.resolve(),
  };
}

export type LiveVoiceController = ReturnType<typeof createLiveVoiceController>;
