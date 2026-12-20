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

export type LiveDelegationMeta = {
  signal: AbortSignal;
  callId: string;
  generation: number;
};

export interface LiveControllerDeps {
  candidates(): VoiceCandidate[];
  bridge(scope: CallScope): ThreadVoiceBridge;
  voiceSettings(): VoiceSettings;
  exchangeSdp(args: LiveSessionExchangeArgs): Promise<LiveSessionExchangeResult>;
  focus(scope: CallScope): void;
  /** Optional consented screen-share selector (user cancellation returns null). */
  selectScreen?: () => Promise<MediaStream | null>;
  /** Whether to invoke selectScreen automatically during call start. Defaults to true when selectScreen is passed directly; production coordinator sets false so sharing is explicit. */
  shareScreenOnStart?: boolean;
  /** Optional ApexDriver Host delegation handler. */
  onDelegation?: (
    req: LiveDelegationRequest,
    scope: CallScope,
    meta?: LiveDelegationMeta,
  ) => Promise<LiveDelegationOutcome>;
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

function isScreenDeclinedError(err: unknown): boolean {
  const name = (err as { name?: string } | null)?.name;
  return name === "AbortError" || name === "NotAllowedError";
}

export function createLiveVoiceController(deps: LiveControllerDeps) {
  let state: VoiceState = { status: "off", muted: false, screenSharing: false, voices: [] };
  const listeners = new Set<() => void>();
  let callId = "";
  let callGen = 0;
  let scope: CallScope | undefined;
  let pcClient: LiveClient | undefined;
  let remoteAudio: HTMLAudioElement | undefined;
  let localStream: MediaStream | undefined;
  let screenStream: MediaStream | undefined;
  let screenEndedTrack: MediaStreamTrack | undefined;
  let screenEndedHandler: (() => void) | undefined;
  let screenStartBusy = false;
  let screenOpGen = 0;
  let screenReplaceChain: Promise<void> = Promise.resolve();
  let startedAt: number | undefined;
  let abortController: AbortController | undefined;

  const set = (patch: Partial<VoiceState>) => {
    state = { ...state, ...patch };
    listeners.forEach((fn) => fn());
  };

  const detachScreenEnded = () => {
    if (screenEndedTrack && screenEndedHandler) {
      try {
        screenEndedTrack.removeEventListener?.("ended", screenEndedHandler);
      } catch {}
    }
    screenEndedTrack = undefined;
    screenEndedHandler = undefined;
  };

  const setScreenStream = (nextStream: MediaStream | null, expectedOpGen?: number) => {
    const run = async () => {
      const gen = callGen;
      const isStale = () => gen !== callGen || (expectedOpGen !== undefined && expectedOpGen !== screenOpGen);
      if (isStale()) {
        if (nextStream && nextStream !== screenStream) {
          stopStreamTracks(nextStream);
        }
        return;
      }

      const prev = screenStream;
      const prevTrack = prev?.getVideoTracks()[0] ?? null;
      const nextTrack = nextStream?.getVideoTracks()[0] ?? null;
      const nextValid = nextTrack && nextStream ? nextStream : undefined;
      let replaced = false;

      try {
        await pcClient?.setScreenTrack(nextTrack, nextValid ?? null);
        replaced = true;
      } catch (err) {
        if (nextValid && nextValid !== prev) {
          // Start/switch failed: stop the failed new capture and restore previous share if still on this call.
          stopStreamTracks(nextValid);
          if (!isStale()) {
            screenStream = prev;
            attachInitialScreenEnded(prevTrack, gen);
            set({ screenSharing: Boolean(prevTrack) });
          } else {
            detachScreenEnded();
            stopStreamTracks(prev);
            if (screenStream === prev) screenStream = undefined;
          }
        } else {
          // Stop (nextStream === null) failed: still stop the displaced tracks so capture never leaks.
          detachScreenEnded();
          stopStreamTracks(prev);
          if (screenStream === prev) screenStream = undefined;
          if (gen === callGen) {
            set({ screenSharing: false });
          }
        }
        throw err;
      } finally {
        if (replaced && prev && prev !== nextValid) {
          stopStreamTracks(prev);
        }
      }

      if (isStale()) {
        if (nextValid) stopStreamTracks(nextValid);
        return;
      }
      screenStream = nextValid;
      attachInitialScreenEnded(nextTrack, gen);
      set({ screenSharing: Boolean(nextTrack) });
    };

    const op = screenReplaceChain.then(run, run);
    screenReplaceChain = op.catch(() => {});
    return op;
  };

  const attachInitialScreenEnded = (track: MediaStreamTrack | null, gen: number) => {
    detachScreenEnded();
    if (!track || typeof track.addEventListener !== "function") return;
    const onEnded = () => {
      if (gen !== callGen || screenEndedTrack !== track) return;
      void setScreenStream(null);
    };
    screenEndedTrack = track;
    screenEndedHandler = onEnded;
    track.addEventListener("ended", onEnded);
  };

  const cleanupMedia = () => {
    detachScreenEnded();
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
    callGen++; // invalidate any pending startup or in-flight delegation
    screenOpGen++; // invalidate any pending screen-share start
    screenStartBusy = false;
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
      screenSharing: false,
      screenSharingStarting: false,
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
    const thisCallId = typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
      ? crypto.randomUUID()
      : `live-${Date.now()}-${Math.random().toString(36).slice(2)}`;
    const callScope = nextScope;
    callId = thisCallId;
    scope = nextScope;
    startedAt = Date.now();
    set({ status: "warming", scope: nextScope, startedAt, muted: false, screenSharing: false, error: undefined });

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

      if (deps.selectScreen && deps.shareScreenOnStart !== false) {
        try {
          pickedScreen = await deps.selectScreen();
        } catch (err) {
          // User declining screen share leaves audio-only Live call intact.
          if (!isScreenDeclinedError(err)) {
            throw err;
          }
          pickedScreen = null;
        }
        if (gen !== callGen || signal.aborted) {
          stopStreamTracks(pickedScreen);
          stopStreamTracks(micStream);
          return;
        }
        const initialTrack = pickedScreen?.getVideoTracks()[0] ?? null;
        if (initialTrack && pickedScreen) {
          screenStream = pickedScreen;
          attachInitialScreenEnded(initialTrack, gen);
        } else {
          stopStreamTracks(pickedScreen);
          pickedScreen = null;
          screenStream = undefined;
        }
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
          ? async (req) => {
              if (gen !== callGen || signal.aborted) {
                throw new Error("Call ended before delegation could execute.");
              }
              const outcome = await deps.onDelegation!(req, callScope, {
                signal,
                callId: thisCallId,
                generation: gen,
              });
              if (gen !== callGen || signal.aborted) {
                throw new Error("Call ended while delegation was in flight.");
              }
              return outcome;
            }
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
        if (screenStream === pickedScreen) {
          detachScreenEnded();
          screenStream = undefined;
        }
        return;
      }

      pcClient = client;
      set({
        status: "listening",
        voices: [],
        screenSharing: Boolean(screenStream?.getVideoTracks()[0]),
      });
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

  const startScreenShare = async (): Promise<boolean> => {
    if (!callId || !pcClient || state.status === "off") return false;
    if (!deps.selectScreen) return false;
    if (screenStartBusy) return false;
    const gen = callGen;
    const opGen = ++screenOpGen;
    screenStartBusy = true;
    set({ screenSharingStarting: true });
    let picked: MediaStream | null = null;
    try {
      try {
        picked = await deps.selectScreen();
      } catch (err) {
        if (isScreenDeclinedError(err)) {
          return false;
        }
        throw err;
      }
      if (!picked) return false;
      const track = picked.getVideoTracks()[0];
      if (!track || gen !== callGen || opGen !== screenOpGen || !callId || !pcClient) {
        stopStreamTracks(picked);
        return false;
      }
      await setScreenStream(picked, opGen);
      return gen === callGen && opGen === screenOpGen && Boolean(screenStream?.getVideoTracks()[0]);
    } finally {
      if (opGen === screenOpGen) {
        screenStartBusy = false;
        if (gen === callGen && state.screenSharingStarting) {
          set({ screenSharingStarting: false });
        }
      }
    }
  };

  const stopScreenShare = async (): Promise<void> => {
    screenOpGen++; // invalidate any pending startScreenShare
    screenStartBusy = false;
    if (state.screenSharingStarting) {
      set({ screenSharingStarting: false });
    }
    await setScreenStream(null);
  };

  const switchAgent = async (next: CallScope) => {
    if (!callId) return start(next);
    if (
      scope &&
      scope.hostId === next.hostId &&
      scope.roomId === next.roomId &&
      scope.participantId === next.participantId
    ) {
      deps.focus(next);
      return;
    }
    // Always start a new call generation on host, room, or participant changes
    // so in-flight delegations and prior data-channel events are invalidated.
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
    setScreenStream,
    startScreenShare,
    stopScreenShare,
    preview(_voice: string) {},
    sample: (_voice: string) =>
      Promise.reject(new Error("Samples use local voices. Switch engine to Local.")),
    stopSample: () => Promise.resolve(),
  };
}

export type LiveVoiceController = ReturnType<typeof createLiveVoiceController>;
