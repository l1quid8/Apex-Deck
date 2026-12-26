import { Capacitor, registerPlugin, type PluginListenerHandle } from "@capacitor/core";
import type { PhoneCallEvent } from "./callContinuity.ts";

const CallScreen = registerPlugin<{
  keepAwake(options: { on: boolean; calling: boolean }): Promise<void>;
  available(): Promise<{ available: boolean }>;
  restoreCapture(): Promise<{ restored: boolean }>;
  addListener(name: "callEvent", callback: (event: {event: PhoneCallEvent}) => void): Promise<PluginListenerHandle>;
}>("CallScreen");

const native = () => Capacitor.getPlatform() === "ios" && Capacitor.isPluginAvailable("CallScreen");
export function keepAwake(on: boolean, calling = on): void {
  if (Capacitor.isPluginAvailable("CallScreen"))
    void CallScreen.keepAwake({ on, calling }).catch(() => {});
}
export async function callAvailable() {
  return !document.hidden && (!native() || await CallScreen.available().then(result => result.available === true, () => false));
}
export async function restoreCapture() {
  return !document.hidden && (!native() || await CallScreen.restoreCapture().then(result => result.restored === true, () => false));
}
export function observeCalls(signal: (event: PhoneCallEvent) => void) {
  let closed = false;
  const visibility = () => signal(document.hidden ? "background" : "foreground");
  document.addEventListener("visibilitychange", visibility);
  const listener = native() ? CallScreen.addListener("callEvent", ({event}) => {
    if (!closed) signal(event);
  }).catch(() => undefined) : undefined;
  if (document.hidden) visibility();
  return () => {
    closed = true;
    document.removeEventListener("visibilitychange", visibility);
    void listener?.then(handle => handle?.remove()).catch(() => {});
  };
}
