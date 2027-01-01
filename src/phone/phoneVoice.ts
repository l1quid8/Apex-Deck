import { phoneCallContinuity, type PhoneCallEvent } from "./callContinuity.ts";
import type { Backend } from "../backend.ts";
import type { AssistantRef } from "../assistantIdentity.ts";
import type { HostConnection } from "../hostConnections.ts";
import type { PersonalAssistantRecord, PersonalLane } from "../personalAssistant.ts";
import type { ParticipantQueues } from "../turnQueue.ts";
import {
  createVoiceController,
  type VoiceDependencies,
  type VoiceController,
} from "../voice/controller.ts";
import { joinVoiceEngines } from "../voice/engineController.ts";
import { createRealtimeVoiceController } from "../voice/realtimeController.ts";
import { connectServerVoice } from "../voice/serverClient.ts";
import { openVoiceAudio, playVoiceSample } from "../voice/audio.ts";
import { defaultVoiceOf, preferenceFor, readVoiceSettings, voiceFor } from "../voice/settings.ts";
import { createThreadVoiceBridge } from "../voice/threadBridge.ts";
import { createPersonalVoiceBridge } from "../voice/personalBridge.ts";
import { isVoiceCallAvailable } from "./capabilities.ts";
import { machineVoice, type PhoneTouched } from "./machineVoice.ts";
import type { CallLook } from "../voice/callView.ts";
import type {
  CallEngine,
  CallScope,
  ServerVoiceLink,
  ServerVoiceRuntime,
  VoiceCandidate,
  VoiceSettings,
} from "../voice/types.ts";
export const PHONE_VOICE_KEY = "apex-deck.phone.voice.v1",
  PHONE_VOICE_USED_KEY = "apex-deck.phone.voice.used.v1",
  PHONE_VOICE_TOUCHED_KEY = "apex-deck.phone.voice.touched.v1";
export interface PhoneVoiceHost {
  name: string;
  connectedOwner?(): string | undefined;
  backend: Backend;
  voice: ServerVoiceLink;
  canCall(): boolean;
  whenConnected(timeoutMs: number): Promise<void>;
}
export interface PhoneVoiceDeps {
  host(hostId: string): PhoneVoiceHost | null;
  queue(hostId: string, roomId: string): ParticipantQueues;
  participants(
    hostId: string,
    roomId: string,
  ): readonly { id: string; display_name: string; media?: unknown; voice?: string | null }[];
  roomTitle?(hostId: string, roomId: string): string | undefined;
  personalAssistant?(hostId: string, roomId: string): PersonalLane | null;
  onScreen(hostId: string, roomId: string): boolean;
  storage: Pick<Storage, "getItem" | "setItem">;
  keepAwake(on: boolean, calling?: boolean): void;
  callAvailable?(): Promise<boolean>;
  restoreCapture?(): Promise<boolean>;
  openAudio?: VoiceDependencies["openAudio"];
  playSample?: VoiceDependencies["playSample"];
  connect?: typeof connectServerVoice;
  now?: () => number;
}
export interface PhoneVoice {
  controller: VoiceController<ServerVoiceRuntime>;
  canCall(hostId: string): boolean;
  candidates(hostId: string, roomId: string): VoiceCandidate[];
  /** The phone's own call settings. */
  settings(): VoiceSettings;
  /** What a call in this machine's threads uses: the phone's choices over the machine's saved ones. */
  settingsFor(hostId: string): VoiceSettings;
  /** Save from the settings sheet. Fields that differ from `settingsFor(hostId)` become the phone's own. */
  save(settings: VoiceSettings, hostId?: string): void;
  look(hostId: string): CallLook;
  /** Which engine the running call uses; "local" when no call is on. */
  engine(): CallEngine;
  /** Read the machine's saved call settings again, so a call uses its current engine. */
  refreshSettings(hostId: string): Promise<void>;
  /** Call before a wait that leads to `start`; the check turns false once the call is ended or another starts. */
  startWanted(): () => boolean;
  view(): { weak: boolean; attention: boolean; hold?: { label: string; ready: boolean } };
  subscribe(fn: () => void): () => void;
  failed(
    hostId: string,
    roomId: string,
    participantId: string,
    requestId: string,
    error: unknown,
  ): void;
  threadOpened(hostId: string, roomId: string): void;
  checkPersonalScope(): void;
  signal(event: PhoneCallEvent): void;
  resume(): Promise<void>;
  leftScreen(): void;
  /**
   * Read one reply with the machine's Kokoro voice, outside a call. Null when the machine
   * can't take calls; `done` rejects if it can't be reached quickly or has no voices.
   */
  readAloud(hostId: string, roomId: string, text: string, onPlay?: () => void): { done: Promise<void>; stop(): void } | null;
}
/** How long Read aloud waits for a sleeping or offline machine before the phone reads it instead. */
export const READ_ALOUD_CONNECT_MS = 1500;
export function personalVoiceLane(
  laneFor: (ref: AssistantRef) => PersonalLane | null,
  hostId: string, roomId: string, connection?: HostConnection["status"],
) {
  if (connection?.kind !== "connected" || !connection.hostId || !roomId.startsWith("assistant:")) return null;
  const assistantId = roomId.slice("assistant:".length);
  const lane = assistantId ? laneFor({ hostId: connection.hostId, assistantId }) : null;
  return lane?.routeHostId === hostId ? lane : null;
}
export function createPhoneVoice(deps: PhoneVoiceDeps): PhoneVoice {
  const read = (key: string) => {
    try {
      return JSON.parse(deps.storage.getItem(key) ?? "null");
    } catch {
      return null;
    }
  };
  let settings = readVoiceSettings(read(PHONE_VOICE_KEY));
  const rawTouched = read(PHONE_VOICE_TOUCHED_KEY);
  const touched: PhoneTouched = {
    silence: rawTouched?.silence === true,
    look: rawTouched?.look === true,
    realtimeVoice: rawTouched?.realtimeVoice === true,
    realtimeModel: rawTouched?.realtimeModel === true,
    metaModel: rawTouched?.metaModel === true,
  };
  const machines = new Map<string, VoiceSettings>(),
    machineLoaded = new Map<string, number>(),
    machineLoading = new Map<string, Promise<void>>();
  const settingsFor = (hostId: string) =>
    machineVoice(settings, machines.get(hostId) ?? null, touched, hostId);
  // The machine's saved call settings (pause, look, voices, engine). Reading them needs Full access; without it the phone keeps its own.
  const loadMachine = (id: string, maxAgeMs: number): Promise<void> => {
    const h = deps.host(id),
      now = (deps.now ?? Date.now)(),
      last = machineLoaded.get(id);
    if (!h?.backend.settingsLoad) return Promise.resolve();
    if (last !== undefined && now - last < maxAgeMs) return machineLoading.get(id) ?? Promise.resolve();
    machineLoaded.set(id, now);
    const loading: Promise<void> = h.backend
      .settingsLoad()
      .then((raw) => {
        const voice = raw && typeof raw === "object" ? (raw as { voice?: unknown }).voice : undefined;
        if (!voice) return;
        machines.set(id, readVoiceSettings(voice));
        changed();
      })
      .catch(() => {})
      .finally(() => {
        if (machineLoading.get(id) === loading) machineLoading.delete(id);
      });
    machineLoading.set(id, loading);
    return loading;
  };
  // Just before a call: the engine may have changed on the Mac, but a slow link mustn't hold the call up.
  const refreshSettings = (id: string) =>
    Promise.race([loadMachine(id, 1000), new Promise<void>((done) => setTimeout(done, 2000))]);
  const rawUsed = read(PHONE_VOICE_USED_KEY);
  const used = new Set<string>(
    Array.isArray(rawUsed)
      ? rawUsed.filter((x): x is string => typeof x === "string")
      : [],
  );
  const warm = new Map<string, number>(),
    bridges = new Map<string, { hostId: string; backend: Backend; bridge: ReturnType<typeof createThreadVoiceBridge> }>();
  let personalBridge: { scope: CallScope; bridge: ReturnType<typeof createPersonalVoiceBridge> } | undefined;
  const listeners = new Set<() => void>();
  let weak = false,
    attention = false,
    awake = false,
    calling = false;
  const active = new Map<ServerVoiceRuntime, ServerVoiceLink>();
  const changed = () => listeners.forEach((fn) => fn());
  const host = (id: string) => {
    const h = deps.host(id);
    if (!h) throw Error("This machine is no longer paired");
    return h;
  };
  const candidates = (hostId: string, roomId: string): VoiceCandidate[] => {
    if (deps.personalAssistant && roomId.startsWith("assistant:")) {
      const lane = deps.personalAssistant(hostId, roomId);
      const record = lane?.assistant;
      if (!lane || !record || lane.offline || !lane.sendRequest || !lane.cancelReply) return [];
      return [{
        hostId, roomId, roomTitle: lane.name, participantId: record.id,
        profileId: roomId, name: lane.name, agentVoice: record.profile?.voice,
        aliases: preferenceFor(settingsFor(hostId), hostId, roomId, roomId, record.id).aliases,
      }];
    }
    return deps
      .participants(hostId, roomId)
      .filter((p) => !p.media)
      .map((p) => ({
        hostId,
        roomId,
        roomTitle: deps.roomTitle?.(hostId, roomId),
        participantId: p.id,
        profileId: p.id,
        name: p.display_name,
        agentVoice: p.voice,
        aliases: preferenceFor(settingsFor(hostId), hostId, p.id, roomId, p.id)
          .aliases,
      }));
  };
  const bridgeKey = (hostId: string, roomId: string, participantId: string) =>
    JSON.stringify([hostId, roomId, participantId]);
  // A changed machine list replaces every connection. A link is only good on the one it was made with.
  const retireStaleBridges = () => {
    for (const [key, made] of bridges) {
      if (deps.host(made.hostId)?.backend === made.backend) continue;
      bridges.delete(key);
      made.bridge.retire();
    }
  };
  const threadBridge = (scope: CallScope) => {
    retireStaleBridges();
    const key = bridgeKey(scope.hostId, scope.roomId, scope.participantId);
    const cached = bridges.get(key);
    if (cached) return cached.bridge;
    const backend = host(scope.hostId).backend;
    const made = createThreadVoiceBridge({
      backend,
      scope,
      enqueue: (turn, canceled) =>
        deps
          .queue(scope.hostId, scope.roomId)
          .sendTo(turn.text, [scope.participantId], {
            requestId: turn.requestId,
            canceled,
          }),
      remove: (requestId) => {
        const q = deps.queue(scope.hostId, scope.roomId),
          item = q.items.find((i) => i.voice?.requestId === requestId);
        if (!item) return false;
        q.remove(item.id);
        return true;
      },
    });
    bridges.set(key, { hostId: scope.hostId, backend, bridge: made });
    return made;
  };
  const sameScope = (a: CallScope, b?: CallScope) =>
    a.hostId === b?.hostId && a.roomId === b.roomId && a.participantId === b.participantId;
  const bridge = (scope: CallScope) => {
    if (!deps.personalAssistant || !scope.roomId.startsWith("assistant:")) return threadBridge(scope);
    if (personalBridge && sameScope(personalBridge.scope, scope)) return personalBridge.bridge;
    const lane = deps.personalAssistant(scope.hostId, scope.roomId);
    const record = lane?.assistant;
    if (!lane || !record || lane.offline || record.id !== scope.participantId || !lane.sendRequest || !lane.cancelReply)
      throw Error("This assistant is unavailable.");
    const owner = record.hostId;
    const delivery = createPersonalVoiceBridge({
      scope, recordHostId: owner,
      send: lane.sendRequest,
      stop: lane.cancelReply,
      read: () => {
        if (deps.personalAssistant!(scope.hostId, scope.roomId)?.assistant?.hostId !== owner)
          throw Error("Assistant voice identity changed");
        return host(scope.hostId).backend.call<PersonalAssistantRecord>("personal_get", { assistantId: scope.participantId });
      },
    });
    personalBridge = { scope, bridge: delivery };
    return delivery;
  };
  const focus = (s: CallScope) => {
    if (!deps.onScreen(s.hostId, s.roomId)) {
      attention = true;
      changed();
    }
  };
  // Read aloud borrows the machine's helper without a call, so it has no call scope.
  let readTarget: { hostId: string; roomId: string } | undefined;
  // Opened on the Read aloud tap: iOS starts web audio only during a tap, and the voice arrives later.
  let readAudio: AudioContext | undefined;
  const runtimeScope = () => local.getState().scope ?? readTarget!;
  const local: VoiceController<ServerVoiceRuntime> =
    createVoiceController<ServerVoiceRuntime>({
      runtime: {
        status: () => host(runtimeScope().hostId).voice.status(),
        start: async () => {
          const s = runtimeScope();
          const call = local.getState().scope;
          const h = host(s.hostId);
          await h.whenConnected(10000);
          if (call && !continuity.owns(call)) throw Error("The call owner changed.");
          const runtime = await h.voice.open(s.roomId);
          if (call && !continuity.owns(call)) {
            await h.voice.close(runtime.channel, "call owner changed");
            throw Error("The call owner changed.");
          }
          active.set(runtime, h.voice);
          return runtime;
        },
        stop: async (runtime) => {
          if (!runtime) return;
          const link = active.get(runtime);
          active.delete(runtime);
          if (link) await link.close(runtime.channel, "call ended");
        },
      },
      connect: async (runtime, event, audio, error) => {
        const link = active.get(runtime);
        if (!link) throw Error("Voice disconnected");
        const connected = await (deps.connect ?? connectServerVoice)(
          link,
          runtime,
          event,
          audio,
          error,
          (value) => {
            if (active.get(runtime) !== link) return;
            weak = value;
            changed();
          },
        );
        return {
          ...connected,
          close(reason) {
            active.delete(runtime);
            connected.close(reason);
          },
        };
      },
      openAudio: deps.openAudio ?? ((...args) => openVoiceAudio(...args, undefined, () => continuity.signal("deviceChanged"))),
      playSample: deps.playSample ?? ((pcm, rate) => playVoiceSample(pcm, rate, readAudio)),
      candidates: () => {
        const s = local.getState().scope;
        return s ? candidates(s.hostId, s.roomId) : [];
      },
      bridge,
      voice: (s) => {
        const candidate = candidates(s.hostId, s.roomId).find((p) => p.participantId === s.participantId);
        return voiceFor(
          settingsFor(s.hostId),
          s.hostId,
          candidate?.profileId ?? s.participantId,
          s.roomId,
          s.participantId,
          candidate?.agentVoice,
        );
      },
      silence: () => {
        const s = local.getState().scope;
        return (s ? settingsFor(s.hostId) : settings).silenceMs;
      },
      focus,
    });
  const realtime = createRealtimeVoiceController({
    candidates: () => {
      const s = realtime.getState().scope;
      return s ? candidates(s.hostId, s.roomId) : [];
    },
    bridge,
    voiceSettings: () => {
      const s = realtime.getState().scope;
      return s ? settingsFor(s.hostId) : settings;
    },
    // The machine holds the OpenAI key; the phone only gets the short-lived pass.
    mintSession: async (args) => {
      const s = realtime.getState().scope;
      if (!s) throw Error("The call ended");
      const h = host(s.hostId);
      await h.whenConnected(10000);
      if (!continuity.owns(s)) throw Error("The call owner changed.");
      try {
        return await h.backend.call("voice_realtime_session", args);
      } catch (error) {
        if (/unknown variant/.test(String(error))) throw Error(`Update ${h.name} to use GPT-Live calls.`);
        throw error;
      }
    },
    focus,
  });
  const engines = joinVoiceEngines(
    local,
    realtime,
    (s) => settingsFor(s.hostId).engine,
    (s) => refreshSettings(s.hostId),
  );
  const continuity = phoneCallContinuity(engines.controller, {
    owner: scope => {
      const h = deps.host(scope.hostId);
      if (!h) return null;
      const connected = h.connectedOwner ? h.connectedOwner() : scope.hostId;
      if (!connected) return undefined;
      if (!deps.personalAssistant || !scope.roomId.startsWith("assistant:")) return connected;
      const lane = deps.personalAssistant(scope.hostId, scope.roomId);
      if (lane?.offline) return undefined;
      const record = lane?.assistant;
      if (!record || record.id !== scope.participantId || (h.connectedOwner && record.hostId !== connected)) return null;
      return JSON.stringify([record.hostId, lane?.voiceEpoch]);
    },
    available: deps.callAvailable,
    restoreCapture: deps.restoreCapture,
  });
  const { controller } = continuity;
  controller.subscribe(() => {
    const s = controller.getState(),
      on = !["off", "error", "setup"].includes(s.status);
    if (personalBridge && (!on || engines.controller.getState().status === "off" || !sameScope(personalBridge.scope, s.scope))) {
      personalBridge.bridge.dispose();
      personalBridge = undefined;
    }
    const keep = on && !continuity.waiting();
    if (keep !== awake || calling !== !!on) {
      awake = !!keep;
      calling = !!on;
      deps.keepAwake(awake, calling);
    }
    if (s.status === "listening" && s.scope && !used.has(s.scope.hostId)) {
      used.add(s.scope.hostId);
      try {
        deps.storage.setItem(PHONE_VOICE_USED_KEY, JSON.stringify([...used]));
      } catch {}
    }
    if (!on) {
      weak = false;
      attention = false;
    }
    changed();
  });
  return {
    controller,
    candidates,
    canCall: (id) => isVoiceCallAvailable() && (deps.host(id)?.canCall() ?? false),
    settings: () => settings,
    settingsFor,
    look: (hostId) => settingsFor(hostId).look,
    engine: engines.engine,
    startWanted: () => {
      const revision = continuity.revision();
      const wanted = engines.startWanted();
      return () => wanted() && revision === continuity.revision();
    },
    refreshSettings,
    save: (value, hostId) => {
      const before = hostId ? settingsFor(hostId) : settings;
      // The engine is only ever the machine's, so the phone's copy stays Local.
      settings = { ...readVoiceSettings(value), engine: "local" };
      if (settings.silenceMs !== before.silenceMs) touched.silence = true;
      if (settings.look !== before.look) touched.look = true;
      if (settings.realtimeVoice !== before.realtimeVoice) touched.realtimeVoice = true;
      if (settings.realtimeModel !== before.realtimeModel) touched.realtimeModel = true;
      if (settings.metaModel !== before.metaModel) touched.metaModel = true;
      try {
        deps.storage.setItem(PHONE_VOICE_KEY, JSON.stringify(settings));
        deps.storage.setItem(PHONE_VOICE_TOUCHED_KEY, JSON.stringify(touched));
      } catch {}
      changed();
    },
    view: () => ({ weak, attention, hold: continuity.waiting() }),
    subscribe: (fn) => {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
    // Only the link that sent the message knows it; a link made since ignores it.
    failed: (hostId, roomId, participantId, id, error) =>
      bridges.get(bridgeKey(hostId, roomId, participantId))?.bridge.fail(id, error),
    // The app calls this after every draw, so also after the machine list changes.
    checkPersonalScope: () => {
      retireStaleBridges();
      continuity.check();
    },
    signal: continuity.signal,
    resume: continuity.resume,
    threadOpened: (id, room) => {
      const s = controller.getState().scope;
      if (s?.hostId === id && s.roomId === room) {
        attention = false;
        changed();
      }
      const now = (deps.now ?? Date.now)();
      void loadMachine(id, 60000);
      if (settingsFor(id).engine !== "realtime" && used.has(id) && (!warm.has(id) || now - warm.get(id)! >= 60000)) {
        warm.set(id, now);
        void deps
          .host(id)
          ?.voice.warm(room)
          .catch(() => {});
      }
    },
    // Always ends: a call still waiting on the machine has no status yet.
    leftScreen: () => void controller.end("app left the screen"),
    readAloud: (hostId, roomId, text, onPlay) => {
      const h = deps.host(hostId);
      if (!h?.canCall()) return null;
      if (!["off", "error"].includes(controller.getState().status))
        throw Error("End the voice call before reading aloud.");
      if (!deps.playSample && typeof AudioContext !== "undefined") {
        try {
          readAudio ??= new AudioContext({ sampleRate: 24000 });
          void readAudio.resume().catch(() => {});
        } catch {}
      }
      let stopped = false;
      const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
      const done = (async () => {
        await h.whenConnected(READ_ALOUD_CONNECT_MS);
        // The machine's saved default voice, without holding the reply up on a slow link.
        await Promise.race([loadMachine(hostId, 60000), wait(READ_ALOUD_CONNECT_MS)]);
        if (stopped) return;
        readTarget = { hostId, roomId };
        await local.readAloud(text, defaultVoiceOf(settingsFor(hostId)), onPlay);
      })();
      return {
        done,
        stop() {
          if (stopped) return;
          stopped = true;
          void local.stopSample();
        },
      };
    },
  };
}
