import type { VoiceController } from "./controller.ts";
import type { RealtimeVoiceController } from "./realtimeController.ts";
import type { CallEngine, CallScope } from "./types.ts";

type AnyEngineController = VoiceController<any> | RealtimeVoiceController | { getState(): any; subscribe(fn: () => void): () => void; start(scope: CallScope): Promise<void>; end(reason?: string): Promise<void>; switchAgent(scope: CallScope): Promise<void>; mute(value: boolean): void };

/**
 * One call controller over N engines. A new call picks its engine with `engineFor`;
 * everything else goes to whichever engine is running the call.
 */
export function joinVoiceEngines<R>(
  local: VoiceController<R>,
  realtime: RealtimeVoiceController,
  engineFor: (scope: CallScope) => CallEngine,
  /** Runs before a call opens. Ending the call while this waits cancels the start. */
  prepare: (scope: CallScope) => Promise<void> = async () => {},
  meta?: AnyEngineController,
  live?: AnyEngineController,
) {
  const engines = {
    local,
    realtime,
    ...(meta ? { meta } : {}),
    ...(live ? { live } : {}),
  } as Record<string, AnyEngineController>;
  // Every start and end moves this on, so a start still waiting can see it was overtaken.
  let latest = 0;
  let lastError: string | undefined;
  let lastErrorScope: CallScope | undefined;
  const errorListeners = new Set<() => void>();
  const running = (): AnyEngineController => {
    if (local.getState().status !== "off") return local;
    if (realtime.getState().status !== "off") return realtime;
    if (meta && meta.getState().status !== "off") return meta;
    if (live && live.getState().status !== "off") return live;
    return local;
  };
  const controller = {
    ...local,
    getState: () => {
      const s = running().getState();
      if (s.status === "off" && lastError) {
        return { ...s, status: "error", scope: lastErrorScope, error: lastError };
      }
      return s;
    },
    subscribe: (fn: () => void) => {
      const off1 = local.subscribe(fn);
      const off2 = realtime.subscribe(fn);
      const off3 = meta ? meta.subscribe(fn) : () => {};
      const off4 = live ? live.subscribe(fn) : () => {};
      errorListeners.add(fn);
      return () => { off1(); off2(); off3(); off4(); errorListeners.delete(fn); };
    },
    start: async (scope: CallScope) => {
      const mine = ++latest;
      lastError = undefined;
      lastErrorScope = undefined;
      await prepare(scope);
      if (mine !== latest) return;
      const target = engineFor(scope);
      // End others first
      const toEnd = Object.entries(engines).filter(([id]) => id !== target).map(([, c]) => c.end("switch engine"));
      await Promise.all(toEnd);
      if (mine !== latest) return;
      const engine = engines[target];
      if (!engine) {
        const msg = `Voice engine "${target}" is not available in this client.`;
        lastError = msg;
        lastErrorScope = scope;
        errorListeners.forEach((fn) => fn());
        throw new Error(msg);
      }
      return engine.start(scope);
    },
    end: async (reason?: string) => {
      latest++;
      lastError = undefined;
      lastErrorScope = undefined;
      await Promise.all(Object.values(engines).map((c) => c.end(reason)));
      errorListeners.forEach((fn) => fn());
    },
    switchAgent: (scope: CallScope) => running().switchAgent(scope),
    mute: (value: boolean) => {
      for (const c of Object.values(engines)) c.mute(value);
    },
    startScreenShare: () => {
      const r = running() as { startScreenShare?: () => Promise<boolean> };
      return typeof r.startScreenShare === "function" ? r.startScreenShare() : Promise.resolve(false);
    },
    stopScreenShare: () => {
      const r = running() as { stopScreenShare?: () => Promise<void> };
      return typeof r.stopScreenShare === "function" ? r.stopScreenShare() : Promise.resolve();
    },
    setScreenStream: (stream: MediaStream | null) => {
      const r = running() as { setScreenStream?: (s: MediaStream | null) => Promise<void> };
      return typeof r.setScreenStream === "function" ? r.setScreenStream(stream) : Promise.resolve();
    },
  } as VoiceController<R> & {
    startScreenShare(): Promise<boolean>;
    stopScreenShare(): Promise<void>;
    setScreenStream(stream: MediaStream | null): Promise<void>;
  };
  return {
    controller,
    /** Which engine the running call uses; "local" when no call is on. */
    engine: (): CallEngine => {
      const r = running();
      if (r === realtime) return "realtime";
      if (meta && r === meta) return "meta";
      if (live && r === live) return "live";
      return "local";
    },
    /** For a wait before `start`: the check turns false once the call is ended or another starts. */
    startWanted: () => {
      const mine = latest;
      return () => mine === latest;
    },
  };
}
