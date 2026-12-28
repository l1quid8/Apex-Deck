// Pairing this phone with a machine from its QR code. The native plugin does
// the cryptography; this reads the link for a preview and tracks one attempt
// from dialing to the machine's Approve or Deny.

import { addMachine, isPaired, withHints, type Machine, type MachineKind, type PairedMachine } from "../phoneRules.ts";
import { isOfficialRelay, LEGACY_RELAY, normalizeRelayUrl, OFFICIAL_RELAYS, RELAY } from "../../shared/relayUrl.mjs";
import { CLOSE, type RemotePlugin } from "./remotePlugin.ts";

/** Built-in official relays (crates/apex-pairing/src/link.rs). */
export { isOfficialRelay, LEGACY_RELAY, normalizeRelayUrl, OFFICIAL_RELAYS, RELAY };
const PREFIXES = ["apexdeck://pair?p=", "apexdeck-nightly://pair?p="] as const;
/** Clock skew allowed past a link's expiry, as on the native side. */
const SKEW_S = 120;
const NOT_OURS = "This code isn't from Apex Deck.";

export interface PairingPreview {
  /** The machine's name as the link gives it. */
  name: string;
  /** Its endpoint ID, 64 hex characters. */
  host: string;
  /** Canonical relay URL carried by the link. */
  relay: string;
  /** True when `relay` is a self-hosted relay outside Apex Deck's official relays. */
  customRelay: boolean;
  addrs: string[];
  /** Seconds since 1970 when the code stops working. */
  exp: number;
  /** `linux`, `macos` or `windows`. Blank from a machine older than 0.9.8. */
  os: string;
}

// The dev scheme selects the iOS app. Native pairing reads the original invitation format.
function invitationLink(text: string): string {
  return text.trim().replace(/^apexdeck-dev:\/\/pair\?p=/, PREFIXES[0]);
}

function base64url(text: string): string {
  const padded = text.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(text.length / 4) * 4, "=");
  const binary = atob(padded);
  return new TextDecoder().decode(Uint8Array.from(binary, (c) => c.charCodeAt(0)));
}

/**
 * Read a pairing link from the camera or from paste; both come here. Throws
 * a sentence for the person when it isn't one of ours or has expired.
 */
export function parsePairingLink(text: string, nowS = Date.now() / 1000, options?: { allowCustomRelay?: boolean }): PairingPreview {
  const trimmed = invitationLink(text);
  const prefix = PREFIXES.find((candidate) => trimmed.startsWith(candidate));
  if (!prefix) throw new Error(NOT_OURS);
  let wire: Record<string, unknown>;
  try {
    wire = JSON.parse(base64url(trimmed.slice(prefix.length)));
  } catch {
    throw new Error(NOT_OURS);
  }
  if (!wire || typeof wire !== "object" || wire.v !== 1) throw new Error(NOT_OURS);
  const relay = normalizeRelayUrl(wire.relay);
  if (!relay) throw new Error(NOT_OURS);
  const official = isOfficialRelay(relay);
  if (!official && !options?.allowCustomRelay) throw new Error(NOT_OURS);
  const { name, host, addrs, exp, inv, secret, os } = wire;
  if (typeof host !== "string" || !/^[0-9a-f]{64}$/.test(host)) throw new Error(NOT_OURS);
  if (typeof name !== "string" || typeof exp !== "number" || typeof inv !== "string" || typeof secret !== "string") throw new Error(NOT_OURS);
  if (!Array.isArray(addrs) || !addrs.every((addr) => typeof addr === "string")) throw new Error(NOT_OURS);
  if (nowS > exp + SKEW_S) throw new Error("This code has expired. Press Pair phone on the machine for a new one.");
  return { name, host, relay, customRelay: !official, addrs, exp, os: typeof os === "string" ? os : "" };
}

/** What the machine sent once you pressed Approve on it. */
export interface Paired {
  hostEndpointId: string;
  addrs: string[];
  name: string;
  relay?: string;
}

export type PairState =
  | { kind: "dialing" }
  | { kind: "code"; code: string; hostName: string }
  | { kind: "done"; paired: Paired }
  | { kind: "failed"; message: string };

/** Why pairing ended, in words for the person. */
export function pairFailure(code: number, reason: string): string {
  switch (code) {
    case CLOSE.PAIR_EXPIRED: return "The code expired. Press Pair phone on the machine and scan the new one.";
    case CLOSE.PAIR_USED: return "That code was already used. Press Pair phone on the machine for a new one.";
    case CLOSE.PAIR_UNKNOWN: return "The machine isn't showing a pairing code any more. Start again.";
    case CLOSE.PAIR_DENIED: return "Pairing was denied on the machine.";
    case CLOSE.PAIR_BAD_PROOF: return "The machine didn't accept this phone's answer. Scan the code again.";
    case CLOSE.WRONG_HOST: return "A different machine answered. Nothing was sent to it.";
    case CLOSE.TIMEOUT: return "Pairing took too long. Check that both are online and try again.";
    case CLOSE.UNREACHABLE: return `Couldn't reach the machine (${reason}).`;
    default: return reason ? `Pairing didn't finish: ${reason}.` : "Pairing didn't finish.";
  }
}

/** Display name sent to the host during pairing approval. */
export function pairingDeviceLabel(platform: string = "ios"): string {
  return platform === "android" ? "Android phone" : "iPhone";
}

/**
 * Start one pairing attempt. `onState` hears every step; after "done" or
 * "failed" it hears nothing more. `cancel` stops the attempt at any point,
 * including before the native call has answered.
 */
export function startPairing(
  plugin: RemotePlugin,
  link: string,
  label: string,
  onState: (state: PairState) => void,
  options?: { allowCustomRelay?: boolean },
): { cancel(): void } {
  let over = false;
  let cancelled = false;
  let handle: number | null = null;
  let done: Paired | null = null;
  let stop = () => {};
  const finish = (state: PairState) => {
    if (over) return;
    over = true;
    stop();
    onState(state);
  };
  onState({ kind: "dialing" });
  const call = options?.allowCustomRelay
    ? plugin.pair(invitationLink(link), label, { allowCustomRelay: true })
    : plugin.pair(invitationLink(link), label);
  call.then((h) => {
    handle = h;
    if (cancelled) {
      void plugin.pairCancel(h).catch(() => {});
      return;
    }
    stop = plugin.listen(h, (event) => {
      if (over) return;
      if (event.type === "pairCode") onState({ kind: "code", code: event.code, hostName: event.hostName });
      else if (event.type === "pairDone") {
        const relay = typeof event.relay === "string" ? normalizeRelayUrl(event.relay) ?? undefined : undefined;
        done = { hostEndpointId: event.hostEndpointId, addrs: event.addrs, name: event.hostName || event.name, ...(relay ? { relay } : {}) };
      } else if (event.type === "closed") {
        // The machine closes with BYE after its ok; any other close means it didn't finish.
        finish(done ? { kind: "done", paired: done } : { kind: "failed", message: pairFailure(event.code, event.reason) });
      }
    });
    if (over) stop();
  }, (error: unknown) => {
    const message = error instanceof Error ? error.message : String(error);
    finish({ kind: "failed", message: /expired/i.test(message) ? pairFailure(CLOSE.PAIR_EXPIRED, "") : pairFailure(-1, message) });
  });
  return {
    cancel() {
      if (over) return;
      cancelled = true;
      over = true;
      stop();
      if (handle !== null) void plugin.pairCancel(handle).catch(() => {});
    },
  };
}

/**
 * Whether the camera opens by itself at launch: only with no machine saved,
 * and only when the phone can pair by QR code. The caller opens it once.
 */
export function scansAtLaunch(machineCount: number, canScan: boolean): boolean {
  return machineCount === 0 && canScan;
}

/**
 * Who a machine is when it's added from a code. A Linux machine is always a
 * server with an id from its endpoint; otherwise the first machine is the
 * phone's Mac and the rest are servers. An older machine's code gives no system. Two machines may share a name, so a later one takes a
 * number. Only this same machine's own entry doesn't count as taking the name:
 * a matching name doesn't prove another entry is this machine, so it stays.
 */
export function identityFor(list: Machine[], preview: Pick<PairingPreview, "name" | "host" | "os">): { kind: MachineKind; id: string; name: string } {
  const kind: MachineKind = preview.os === "linux" || list.some((machine) => machine.kind === "mac") ? "server" : "mac";
  const saved = list.find(machine => isPaired(machine) && machine.hostEndpointId === preview.host);
  let name = saved?.name ?? preview.name;
  const taken = (candidate: string) => list.some(machine => machine.name.trim().toLowerCase() === candidate.trim().toLowerCase());
  for (let at = list.length + 1; !saved && taken(name); at += 1) name = `${preview.name} ${at}`;
  return { kind, id: kind === "mac" ? "local" : `h-${preview.host.slice(0, 12)}`, name };
}

/**
 * Put a machine just paired into the saved list. The same endpoint ID is the
 * same machine: its entry keeps its place, id, name and settings, and takes
 * the addresses the machine sent and the new pairedAt, which reconnects it.
 * Otherwise the entry it takes the place of is replaced where it stands,
 * keeping its id and kind: the phone's Mac when a Mac is paired (a phone has
 * one), or an address-and-token machine with the same id. Otherwise the machine
 * is added; a name alone never replaces anything.
 * Throws as addMachine does.
 */
export function withPairedMachine(list: Machine[], made: PairedMachine): Machine[] {
  const same = list.findIndex((machine) => isPaired(machine) && machine.hostEndpointId === made.hostEndpointId);
  if (same >= 0) return list.map((machine, at) => (at === same ? { ...withHints(machine as PairedMachine, made.addrs, made.relay), pairedAt: made.pairedAt, ...(made.setup ? { setup: made.setup } : {}) } : machine));
  const id = made.id.trim();
  const stale = list.findIndex((machine) => (made.kind === "mac" ? machine.kind === "mac" : !isPaired(machine) && machine.id === id));
  if (stale < 0) return addMachine(list, made);
  const old = list[stale];
  const replaced = addMachine(list.filter((_, at) => at !== stale), { ...made, id: old.id, kind: old.kind }).at(-1)!;
  return list.map((machine, at) => (at === stale ? replaced : machine));
}
