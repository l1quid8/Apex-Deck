import type { VoiceController } from "../voice/controller.ts";
import type { CallScope, ServerVoiceRuntime, VoiceState } from "../voice/types.ts";

export type PhoneCallEvent = "background" | "foreground" | "locked" | "interrupt" | "interruptionEnded" | "deviceChanged" | "mediaReset";
type Reason = "offline" | "locked" | "interrupt" | "deviceChanged" | "background";
type Voice = VoiceController<ServerVoiceRuntime>;
type Owner = { scope: CallScope; identity: string };
type Hold = Owner & { reason: Reason; state: VoiceState; retained: boolean };
type Options = {
  owner(scope: CallScope): string | undefined | null;
  available?(): Promise<boolean>;
  restoreCapture?(): Promise<boolean>;
};

const same = (left: CallScope, right: CallScope) => left.hostId === right.hostId
  && left.roomId === right.roomId && left.participantId === right.participantId;
const active = (state: VoiceState) => state.scope && !["off", "setup", "error"].includes(state.status);

export function phoneCallContinuity(raw: Voice, options: Options) {
  let hold: Hold | undefined;
  let current: Owner | undefined;
  let starting: Owner | undefined;
  let hidden = false;
  let interrupted = false;
  let resuming = false;
  let epoch = 0;
  let publishingEnd = false;
  const subscribers = new Set<() => void>();
  const update = () => subscribers.forEach(fn => fn());
  const end = async (reason?: string) => {
    ++epoch;
    hold = undefined;
    starting = undefined;
    current = undefined;
    resuming = false;
    if (publishingEnd) return;
    publishingEnd = true;
    const stopped = raw.end(reason);
    publishingEnd = false;
    update();
    await stopped;
  };
  const start = async (scope: CallScope) => {
    const identity = options.owner(scope);
    if (hidden || interrupted || !identity || hold || publishingEnd) throw Error("Resume or end the current call on the original machine.");
    const mine = ++epoch;
    starting = { scope, identity };
    try {
      const ready = !options.available || await options.available();
      if (epoch !== mine) return;
      if (!ready || options.owner(scope) !== identity) throw Error("Unlock the phone and reconnect the original machine.");
      await raw.start(scope);
    } finally {
      if (epoch === mine) starting = undefined;
    }
  };
  const pause = (reason: Reason) => {
    ++epoch;
    resuming = false;
    const state = raw.getState();
    const owner = hold ?? current ?? starting;
    starting = undefined;
    if (!owner) {
      void raw.end("call unavailable").catch(() => {});
      return;
    }
    if (hold && reason === "background") return;
    const retained = !hold && reason === "background" && active(state) && state.status !== "warming" && !state.reconnecting;
    hold = {
      ...owner, reason, retained: !!retained,
      state: hold?.state ?? {
        scope: owner.scope, status: "needs-attention", startedAt: state.startedAt, muted: true, voices: state.voices,
      },
    };
    if (retained) raw.mute(true);
    else void raw.end(reason).catch(() => {});
    update();
  };
  const check = () => {
    const original = hold ?? current ?? starting;
    if (!original) return;
    const identity = options.owner(original.scope);
    if (identity === undefined) {
      if (hold?.reason !== "offline") pause("offline");
    } else if (identity !== original.identity) {
      void end("assistant unavailable").catch(() => {});
    }
  };
  raw.subscribe(() => {
    const state = raw.getState();
    if (!hold) {
      if (!active(state)) current = undefined;
      else if (!current || !same(current.scope, state.scope!)) {
        const scope = state.scope!;
        const identity = starting && same(starting.scope, scope) ? starting.identity : options.owner(scope);
        if (identity) current = { scope, identity };
        else { void end("assistant unavailable").catch(() => {}); return; }
      }
    }
    update();
  });
  const waiting = () => {
    if (!hold) return undefined;
    if (resuming) return { label: "Resuming…", ready: false };
    if (hidden) return { label: "Unlock and return to Deck", ready: false };
    if (interrupted) return { label: "Audio interrupted", ready: false };
    if (options.owner(hold.scope) !== hold.identity) return { label: "Waiting for connection", ready: false };
    return { label: hold.reason === "deviceChanged" ? "Audio device changed" : "Call paused", ready: true };
  };
  const resume = async () => {
    const original = hold;
    if (!original || !waiting()?.ready) return;
    const mine = ++epoch;
    const valid = () => epoch === mine && original === hold && !hidden && !interrupted
      && options.owner(original.scope) === original.identity;
    resuming = true;
    update();
    try {
      if (options.available && !await options.available()) return;
      if (!valid()) return;
      if (original.retained && active(raw.getState()) && (!options.restoreCapture || await options.restoreCapture())) {
        if (!valid()) return;
        if (active(raw.getState())) {
          hold = undefined;
          raw.mute(false);
          return;
        }
      }
      if (!valid()) return;
      if (original.retained) {
        await raw.end("resume capture");
        if (!valid()) return;
      }
      hold = undefined;
      starting = { scope: original.scope, identity: original.identity };
      await raw.start(original.scope);
    } catch {
      if (epoch === mine && !hold) hold = original;
    } finally {
      if (epoch === mine) {
        starting = undefined;
        resuming = false;
      }
      update();
    }
  };
  const signal = (event: PhoneCallEvent) => {
    if (event === "foreground") hidden = false;
    else if (event === "interruptionEnded") interrupted = false;
    else {
      if (event === "background" || event === "locked") hidden = true;
      if (event === "interrupt") interrupted = true;
      if (event === "mediaReset") interrupted = false;
      pause(event === "mediaReset" ? "deviceChanged" : event);
    }
    check();
    update();
  };
  const controller: Voice = {
    ...raw, start, end,
    subscribe: fn => { subscribers.add(fn); return () => subscribers.delete(fn); },
    getState: () => hold?.state ?? raw.getState(),
    mute: value => { if (!hold) raw.mute(value); },
    switchAgent: async scope => {
      if (hold || hidden || interrupted) throw Error("Resume or end the paused call first.");
      if (!options.owner(scope)) throw Error("Reconnect the original machine before switching.");
      return raw.switchAgent(scope);
    },
  };
  const owns = (scope: CallScope) => {
    const saved = starting && same(starting.scope, scope) ? starting : current;
    return !!saved && !hold && same(saved.scope, scope) && options.owner(scope) === saved.identity;
  };
  return { controller, check, signal, waiting, resume, owns, revision: () => epoch };
}
