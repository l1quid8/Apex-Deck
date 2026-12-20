import { createVoiceController, type VoiceController } from "./controller.ts";
import { openVoiceAudio, playVoiceSample } from "./audio.ts";
import { connectLocalVoice } from "./localClient.ts";
import { DEFAULT_SILENCE_MS, defaultVoiceOf, readVoiceSettings, voiceFor } from "./settings.ts";
import { publishPlaybackLevel } from "./playbackLevel.ts";
import type {
  BridgeEvent,
  CallEngine,
  CallScope,
  ThreadVoiceBridge,
  VoiceCandidate,
  VoiceSettings,
} from "./types.ts";
import { createRealtimeVoiceController } from "./realtimeController.ts";
import { createMetaVoiceController } from "./metaController.ts";
import { createLiveVoiceController, type LiveDelegationMeta } from "./liveController.ts";
import { joinVoiceEngines } from "./engineController.ts";
import { mintForScope } from "./realtimeMint.ts";
import { mintMetaForScope } from "./metaMint.ts";
import { exchangeLiveForScope, type LiveExchangeArgs } from "./liveMint.ts";
import type {
  LiveDelegationOutcome,
  LiveDelegationRequest,
  LiveSessionExchangeResult,
} from "./liveClient.ts";
import { getSpeech } from "../personalSpeech.ts";

export interface VoiceRegistration {
  candidates: VoiceCandidate[];
  bridge(id: string): ThreadVoiceBridge;
  settings: VoiceSettings;
  save(settings: VoiceSettings): void;
  focus(): void;
  /** Mint a realtime session (ephemeral token) via daemon. */
  realtimeSession?(args: {
    room: string;
    participant?: string;
    model?: string;
    voice?: string;
    instructions?: string;
    tools?: unknown[];
  }): Promise<{ client_secret: string; expires_at?: number; model: string; voice: string }>;
  /** Mint a Meta ASR session token via daemon. */
  metaSession?(args: {
    room: string;
    participant?: string;
    model?: string;
  }): Promise<{ token: string; model: string }>;
  /** Exchange a GPT-Live-1.2 WebRTC SDP offer via daemon (keeps OPENAI_API_KEY server-side). */
  liveSession?(args: LiveExchangeArgs): Promise<LiveSessionExchangeResult>;
  /** Optional ApexDriver Host verifier for GPT-Live-1.2 client delegation requests. */
  onDelegation?(
    req: LiveDelegationRequest,
    scope: CallScope,
    meta?: LiveDelegationMeta,
  ): Promise<LiveDelegationOutcome>;
}

const registry = new Map<string, VoiceRegistration>();
export const scopeKey = (scope: Pick<CallScope, "hostId" | "roomId">) =>
  JSON.stringify([scope.hostId, scope.roomId]);
const lookup = (scope: CallScope) => {
  const entry = registry.get(scopeKey(scope));
  if (!entry) throw Error("The call thread is no longer open");
  return entry;
};
const runtime = () => {
  const r = window.apexDeck?.voice;
  // For realtime engine, local runtime may be absent – allow calls to proceed without it.
  // Local engine will still error if missing when used.
  if (!r) throw Error("Open the desktop app to use local calls");
  return r;
};
// Mic hover: start loading Whisper + Kokoro so the call opens without the warm-up wait.
let lastWarm = 0;
export function warmVoice() {
  const now = Date.now();
  if (now - lastWarm < 30000) return;
  lastWarm = now;
  void window.apexDeck?.voice?.warm?.().catch(() => {});
}

const openCallAudio: typeof openVoiceAudio = (frame, drain, playing, error, consumed) =>
  openVoiceAudio(frame, drain, playing, error, consumed, publishPlaybackLevel);

/* ---- local engine ---- */
let localController: ReturnType<typeof createVoiceController>;
localController = createVoiceController({
  runtime: {
    status: () => runtime().status(),
    start: () => runtime().start(),
    stop: () => runtime().stop(),
  },
  openAudio: openCallAudio,
  playSample: playVoiceSample,
  connect: connectLocalVoice,
  candidates: () => [...registry.values()].flatMap((r) => r.candidates),
  bridge: (scope: CallScope) => lookup(scope).bridge(scope.participantId),
  voice: (scope: CallScope) => {
    const e = lookup(scope),
      c = e.candidates.find((c) => c.participantId === scope.participantId);
    return voiceFor(
      e.settings,
      scope.hostId,
      c?.profileId ?? scope.participantId,
      scope.roomId,
      scope.participantId,
      c?.agentVoice,
    );
  },
  silence: (): number => {
    const s = localController?.getState().scope;
    return s ? lookup(s).settings.silenceMs : DEFAULT_SILENCE_MS;
  },
  focus: (scope: CallScope) => lookup(scope).focus(),
} as any);

/* ---- realtime engine ---- */
const realtimeController = createRealtimeVoiceController({
  candidates: () => [...registry.values()].flatMap((r) => r.candidates),
  bridge: (scope) => lookup(scope).bridge(scope.participantId),
  voiceSettings: () => {
    const scope = realtimeController.getState().scope ?? localController.getState().scope;
    if (scope) {
      try {
        return lookup(scope).settings;
      } catch {}
    }
    // Fallback to any registered settings, or defaults
    const any = [...registry.values()][0]?.settings;
    return any ?? readVoiceSettings(undefined);
  },
  mintSession: (args) => mintForScope((hostId, roomId) => registry.get(scopeKey({ hostId, roomId })), args),
  focus: (scope) => lookup(scope).focus(),
});

/* ---- meta engine ---- */
const voiceSettingsForScope = () => {
  const scope = realtimeController.getState().scope ?? localController.getState().scope;
  if (scope) {
    try { return lookup(scope).settings; } catch {}
  }
  const any = [...registry.values()][0]?.settings;
  return any ?? readVoiceSettings(undefined);
};

const metaController = createMetaVoiceController({
  runtime: {
    status: () => runtime().status(),
    start: () => runtime().start(),
    stop: () => runtime().stop(),
  },
  openAudio: openCallAudio,
  connect: connectLocalVoice,
  playSample: playVoiceSample,
  candidates: () => [...registry.values()].flatMap((r) => r.candidates),
  bridge: (scope: CallScope) => lookup(scope).bridge(scope.participantId),
  voice: (scope: CallScope) => {
    const e = lookup(scope), c = e.candidates.find((c) => c.participantId === scope.participantId);
    return voiceFor(e.settings, scope.hostId, c?.profileId ?? scope.participantId, scope.roomId, scope.participantId, c?.agentVoice);
  },
  silence: (): number => {
    const s = metaController?.getState().scope ?? localController?.getState().scope;
    return s ? lookup(s).settings.silenceMs : DEFAULT_SILENCE_MS;
  },
  voiceSettings: voiceSettingsForScope,
  mintSession: (args: any) => mintMetaForScope((hostId, roomId) => registry.get(scopeKey({ hostId, roomId })), args),
  focus: (scope: CallScope) => lookup(scope).focus(),
} as any);

/* ---- live engine (GPT-Live-1.2) ---- */
async function selectDisplayScreen(): Promise<MediaStream | null> {
  if (typeof navigator === "undefined" || typeof navigator.mediaDevices?.getDisplayMedia !== "function") {
    return null;
  }
  return navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
}

function handleLiveDelegation(
  req: LiveDelegationRequest,
  scope: CallScope,
  meta?: LiveDelegationMeta,
): Promise<LiveDelegationOutcome> {
  let entry: VoiceRegistration;
  try {
    entry = lookup(scope);
  } catch (err) {
    return Promise.resolve({
      approved: false,
      verifiedByHost: false,
      reason: err instanceof Error ? err.message : "The call thread is no longer open",
    });
  }

  if (entry.onDelegation) {
    return entry.onDelegation(req, scope, meta);
  }

  const bridge = entry.bridge(scope.participantId);
  if (typeof bridge?.submit !== "function") {
    return Promise.resolve({
      approved: false,
      verifiedByHost: false,
      reason: "Thread voice bridge cannot verify delegated requests.",
    });
  }
  if (meta?.signal.aborted) {
    return Promise.resolve({
      approved: false,
      verifiedByHost: false,
      reason: "Call ended before delegation could execute.",
    });
  }

  return new Promise<LiveDelegationOutcome>((resolve) => {
    let settled = false;
    let requestId: string | undefined;
    let unsubscribe: (() => void) | undefined;
    const chunks: string[] = [];

    const finish = (outcome: LiveDelegationOutcome) => {
      if (settled) return;
      settled = true;
      meta?.signal.removeEventListener("abort", onAbort);
      try { unsubscribe?.(); } catch {}
      resolve(outcome);
    };

    const onAbort = () => {
      if (requestId && typeof bridge.cancel === "function") {
        void bridge.cancel(requestId).catch(() => {});
      }
      finish({
        approved: false,
        verifiedByHost: false,
        reason: "Call ended while delegation was in flight.",
      });
    };

    const handleEvent = (ev: BridgeEvent) => {
      if (settled) return;
      if (requestId && ev.requestId !== requestId) return;
      if (!requestId && ev.requestId !== req.delegationId) return;
      if (
        ev.scope &&
        (ev.scope.hostId !== scope.hostId ||
          ev.scope.roomId !== scope.roomId ||
          ev.scope.participantId !== scope.participantId)
      ) {
        return;
      }
      if (ev.type === "text" && ev.text) {
        chunks.push(ev.text);
      } else if (ev.type === "done") {
        finish({
          approved: true,
          verifiedByHost: true,
          result: ev.text || chunks.join("").trim() || "Verified by ApexDriver Host.",
        });
      } else if (ev.type === "failed" || ev.type === "canceled") {
        finish({
          approved: false,
          verifiedByHost: true,
          reason: ev.text || `Delegated request ${ev.type}.`,
        });
      }
    };

    meta?.signal.addEventListener("abort", onAbort, { once: true });
    if (typeof bridge.subscribe === "function") {
      unsubscribe = bridge.subscribe(handleEvent);
    }

    void bridge
      .submit({
        callId: meta?.callId ?? req.delegationId,
        generation: meta?.generation ?? 0,
        utteranceId: req.delegationId,
        requestId: req.delegationId,
        scope,
        text: req.context || "Delegated client request",
      })
      .then((res) => {
        if (settled) {
          if (res?.requestId && typeof bridge.cancel === "function") {
            void bridge.cancel(res.requestId).catch(() => {});
          }
          return;
        }
        requestId = res?.requestId;
        if (typeof bridge.subscribe !== "function") {
          finish({
            approved: false,
            verifiedByHost: false,
            reason: "Thread voice bridge has no event subscription for verification.",
          });
        }
      })
      .catch((err) => {
        finish({
          approved: false,
          verifiedByHost: false,
          reason: err instanceof Error ? err.message : String(err),
        });
      });
  });
}

const liveController = createLiveVoiceController({
  candidates: () => [...registry.values()].flatMap((r) => r.candidates),
  bridge: (scope) => lookup(scope).bridge(scope.participantId),
  voiceSettings: () => {
    const scope = liveController.getState().scope ?? realtimeController.getState().scope ?? localController.getState().scope;
    if (scope) {
      try {
        return lookup(scope).settings;
      } catch {}
    }
    const any = [...registry.values()][0]?.settings;
    return any ?? readVoiceSettings(undefined);
  },
  exchangeSdp: (args) => exchangeLiveForScope((hostId, roomId) => registry.get(scopeKey({ hostId, roomId })), args),
  focus: (scope) => lookup(scope).focus(),
  selectScreen: selectDisplayScreen,
  shareScreenOnStart: false,
  onDelegation: handleLiveDelegation,
});

export const startScreenShare = () => liveController.startScreenShare();
export const stopScreenShare = () => liveController.stopScreenShare();
export const setScreenStream = (stream: MediaStream | null) => liveController.setScreenStream(stream);

/* ---- unified controller that picks engine based on settings ---- */
function currentEngineFor(scope: CallScope): CallEngine {
  try {
    return lookup(scope).settings.engine ?? "local";
  } catch {
    return "local";
  }
}

const joined = joinVoiceEngines(
  localController as VoiceController,
  realtimeController,
  currentEngineFor,
  () => localController.stopSample(),
  metaController as any,
  liveController as any,
);
export const voiceController: VoiceController = joined.controller;
export const callEngine = joined.engine;

// A handle belongs to one message, so an old button cannot stop a newer reader.
let reading: { cut(): void } | undefined;
let deviceSpeech: ReturnType<typeof getSpeech> | undefined;
type MachineReader = (text: string, onPlay: () => void) => { done: Promise<void>; stop(): void } | null;
let machineReader: MachineReader | undefined;
/** The phone reads replies with its connected machine's Kokoro voice; null falls back to the device voice. */
export function setMachineReader(reader: MachineReader) {
  machineReader = reader;
  return () => { if (machineReader === reader) machineReader = undefined; };
}
export function readResponseAloud(text: string) {
  const previous = reading;
  // The phone and plain browsers have no local Kokoro runtime.
  if (typeof window === "undefined" || !window.apexDeck?.voice) {
    let stopped = false;
    let cut = () => {};
    const owner = { cut: () => { stopped = true; cut(); } };
    reading = owner;
    previous?.cut();
    const done = (async () => {
      let played = false;
      // Throws (a call is running) reach the button; nothing should talk over a call.
      const machine = machineReader?.(text, () => { played = true; });
      if (machine) {
        cut = () => machine.stop();
        try {
          await machine.done;
          return;
        } catch (error) {
          // Once the machine has spoken, a failure is shown; before that the phone reads it quietly.
          if (stopped) return;
          if (played) throw error;
        }
      }
      if (stopped) return;
      // One shared synth, so a newer reader cuts off the older one and its stale Stop does nothing.
      const speech = deviceSpeech ??= getSpeech();
      cut = () => speech.cancelSpeak();
      await speech.speak(text);
    })().finally(() => { if (reading === owner) reading = undefined; });
    return {
      done,
      stop() {
        if (reading !== owner) return;
        reading = undefined;
        owner.cut();
      },
    };
  }
  const owner = { cut() {} };
  reading = owner;
  const done = (async () => {
    const inCall = [localController, realtimeController, metaController, liveController]
      .some(c => !["off", "error"].includes(c.getState().status));
    if (inCall) throw Error("End the voice call before reading aloud.");
    // Read Settings at click time so changing the selection affects the next reply.
    const settings = registry.values().next().value?.settings ?? readVoiceSettings(undefined);
    await localController.readAloud(text, defaultVoiceOf(settings));
  })().finally(() => { if (reading === owner) reading = undefined; });
  return {
    done,
    stop() {
      if (reading !== owner) return;
      reading = undefined;
      // Release failures also reject done, which the message displays.
      void localController.stopSample();
    },
  };
}

// A thread view that only reloads (reconnect, new backend) registers again at
// once; the call ends only if its thread stays gone past this grace period.
const CLOSE_GRACE_MS = 3000;
const closing = new Map<string, ReturnType<typeof setTimeout>>();
export function registerVoiceThread(key: string, entry: VoiceRegistration) {
  const timer = closing.get(key);
  if (timer !== undefined) clearTimeout(timer);
  closing.delete(key);
  const registration: VoiceRegistration = {
    ...entry,
    save(settings) {
      for (const current of registry.values()) current.settings = settings;
      registration.settings = settings;
      entry.save(settings);
    },
    realtimeSession: entry.realtimeSession,
    metaSession: entry.metaSession,
    liveSession: entry.liveSession,
    onDelegation: entry.onDelegation,
  };
  registry.set(key, registration);
}
export function unregisterVoiceThread(key: string) {
  registry.delete(key);
  const scope = voiceController.getState().scope;
  if (!scope || scopeKey(scope) !== key || closing.has(key)) return;
  closing.set(
    key,
    setTimeout(() => {
      closing.delete(key);
      const now = voiceController.getState().scope;
      if (!registry.has(key) && now && scopeKey(now) === key)
        void voiceController.end("thread closed");
    }, CLOSE_GRACE_MS),
  );
}
export function voiceRegistration(scope: CallScope) {
  return lookup(scope);
}
export const defaultVoiceSettings = () => readVoiceSettings(undefined);
if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", () => {
    void localController.stopSample();
    void voiceController.end("window closed");
  });
  window.apexDeck?.voice?.onSuspend(() => void voiceController.end("This computer went to sleep"));
}
