// The only place an apexdeck:// link enters the phone app. The listener is
// registered before anything is awaited, so a link that arrives while the app
// is still starting is not lost. iOS may also hand that same link back from
// getLaunchUrl; a link is only in flight once.

import { actionRoute, type PhoneLaunch } from "./phonePlan.ts";
import { parsePairingLink, scansAtLaunch } from "./pairing.ts";

export const ALREADY_PAIRING = "Already pairing; finish or cancel that first.";

/** Occupies the one slot while the camera is open and no link is known yet. Not a pairing link. */
export const CAMERA_HOLD = "\0camera";

export type LinkOutcome = "paired" | "cancelled" | "failed";

/** What `claim` decided. "same" and "paired" stay quiet; "busy" already told the person. */
export type PairSlot = "started" | "same" | "busy" | "paired";

export interface PairingGate {
  /** Take the one in-flight slot, or report why this attempt cannot. */
  claim(url: string): PairSlot;
  /**
   * Turn a hold (the open camera) into the link it read, without a gap
   * another attempt could take. Does nothing when this hold is not the one
   * in flight.
   */
  adopt(from: string, url: string): PairSlot;
  /** Remember a link that paired without touching whatever attempt is in flight now. */
  remember(url: string): void;
  /** Free the slot when this url still holds it. "paired" is remembered for the session. */
  release(url: string, outcome: LinkOutcome): void;
}

/**
 * One slot for every way pairing starts: a link, the camera, or paste.
 * Whichever arrives second is refused, and the sheet already open stays.
 */
export function createPairingGate(refuse: (message: string) => void): PairingGate {
  let inFlight: string | null = null;
  const paired = new Set<string>();
  return {
    claim(url: string): PairSlot {
      if (paired.has(url)) return "paired";
      if (inFlight === url) return "same";
      if (inFlight) {
        refuse(ALREADY_PAIRING);
        return "busy";
      }
      inFlight = url;
      return "started";
    },
    adopt(from: string, url: string): PairSlot {
      if (inFlight !== from) return "busy";
      if (paired.has(url)) {
        inFlight = null;
        return "paired";
      }
      inFlight = url;
      return "started";
    },
    remember(url: string) {
      paired.add(url);
    },
    release(url: string, outcome: LinkOutcome) {
      if (outcome === "paired") paired.add(url);
      if (inFlight === url) inFlight = null;
    },
  };
}

/** Camera and paste. True only when this call took the slot. */
export function reserveLocal(gate: PairingGate, url: string): boolean {
  return gate.claim(url) === "started";
}

/** Take the slot before the camera opens. False when something is already pairing. */
export function holdCamera(gate: PairingGate): boolean {
  return gate.claim(CAMERA_HOLD) === "started";
}

/**
 * The scan finished with `url`. The camera hold becomes that link, still one
 * slot. False when this scan no longer holds the slot, or the link already
 * paired this session (the hold is released in that case).
 */
export function takeScan(gate: PairingGate, url: string): boolean {
  return gate.adopt(CAMERA_HOLD, url) === "started";
}

/**
 * The attempt reached an outcome. The gate is released now, so a retry does
 * not wait on a promise, and a link's waiter is told when there is one.
 * Returns null so the caller can clear the waiter it passed in.
 */
export function settlePairing(
  gate: PairingGate,
  link: string,
  outcome: LinkOutcome,
  resolve: ((outcome: LinkOutcome) => void) | null,
): null {
  gate.release(link, outcome);
  if (resolve) resolve(outcome);
  return null;
}

/** Shown when the warm listener cannot be registered. */
export function listenerFailure(error: unknown): string {
  const reason = error instanceof Error ? error.message : String(error);
  return reason ? `Pairing links aren't being received: ${reason}` : "Pairing links aren't being received.";
}

export interface IncomingApp {
  addListener(event: "appUrlOpen", listener: (event: { url: string }) => void): Promise<{ remove(): Promise<void> }>;
  getLaunchUrl(): Promise<{ url?: string } | null | undefined>;
}

/** Open Add a machine; the link and saved endpoints determine its identity. */
export function routePairingLink(): { tab: "machines"; adding: true } {
  return { tab: "machines", adding: true };
}

/**
 * The camera stays shut when launch already handed us a pairing link.
 * Otherwise the usual rule applies: scan only with no machine saved.
 */
export function shouldAutoScan(launchLink: string | null, machineCount: number, canScan: boolean): boolean {
  if (launchLink) return false;
  return scansAtLaunch(machineCount, canScan);
}

/** True when an incoming URL is the iOS Action Extension handoff (e.g. apexdeck://share?batch=...). */
export function isShareLink(raw: string): boolean {
  try {
    const parsed = new URL(raw.trim());
    const scheme = parsed.protocol.replace(/:$/, "").toLowerCase();
    return (scheme === "apexdeck" || scheme === "apexdeck-nightly" || scheme === "apexdeck-dev")
      && parsed.hostname.toLowerCase() === "share";
  } catch {
    return false;
  }
}

/**
 * Start listening. `deliver` runs the existing pairing flow and resolves
 * when that attempt ends. Only "paired" is remembered for this session;
 * cancel, deny and connection failure release the link so it can be tried again.
 */
export function openIncomingLinks(
  app: IncomingApp,
  deliver: (url: string) => Promise<LinkOutcome>,
  hooks: { refuse(message: string): void; invalid(message: string): void; broken?(message: string): void; onShare?(url: string): void; onAlfred?(route: PhoneLaunch): void },
  gate: PairingGate = createPairingGate((message) => hooks.refuse(message)),
): { launch: Promise<string | null>; close(): void } {
  let closed = false;
  let generation = 0;
  let seenPairing: string | null = null;
  const seenShareUrls = new Set<string>();
  let resolveLaunch: (url: string | null) => void = () => {};
  let launchSettled = false;
  const launch = new Promise<string | null>((resolve) => { resolveLaunch = resolve; });

  const settle = (url: string | null) => {
    if (launchSettled) return;
    launchSettled = true;
    resolveLaunch(url);
  };

  const finish = (attempt: number, url: string, outcome: unknown) => {
    const kind: LinkOutcome = outcome === "paired" ? "paired" : outcome === "cancelled" ? "cancelled" : "failed";
    // A reply from an older attempt must not free the slot a newer one just took.
    if (kind === "paired") gate.remember(url);
    if (attempt !== generation) return;
    gate.release(url, kind);
  };

  const take = (raw: string) => {
    if (closed) return;
    const url = raw.trim();
    if (!url) return;
    const shortcut = actionRoute(url);
    if (shortcut) {
      if (!seenPairing) seenPairing = url;
      if (hooks.onAlfred) hooks.onAlfred(shortcut);
      else hooks.refuse("This shortcut requires iPhone actions. Open Alfred in Deck to chat.");
      return;
    }
    if (isShareLink(url)) {
      if (!seenPairing) seenPairing = url;
      if (seenShareUrls.has(url)) return;
      seenShareUrls.add(url);
      hooks.onShare?.(url);
      return;
    }
    try {
      parsePairingLink(url, undefined, { allowCustomRelay: true });
    } catch (error) {
      hooks.invalid(error instanceof Error ? error.message : String(error));
      return;
    }
    if (!seenPairing) seenPairing = url;
    const slot = gate.claim(url);
    if (slot !== "started") return;
    const attempt = ++generation;
    let pending: Promise<LinkOutcome>;
    try {
      pending = Promise.resolve(deliver(url));
    } catch {
      finish(attempt, url, "failed");
      return;
    }
    void pending.then(
      (outcome) => finish(attempt, url, outcome),
      () => finish(attempt, url, "failed"),
    );
  };

  const reportBroken = (error: unknown) => {
    hooks.broken?.(listenerFailure(error));
  };

  // Registered synchronously, before getLaunchUrl is called or awaited.
  let added: Promise<{ remove(): Promise<void> } | null>;
  try {
    added = Promise.resolve(app.addListener("appUrlOpen", (event) => {
      if (event?.url) take(event.url);
    })).then((handle) => handle, (error: unknown) => {
      reportBroken(error);
      return null;
    });
  } catch (error) {
    reportBroken(error);
    added = Promise.resolve(null);
  }

  let pendingLaunch: Promise<{ url?: string } | null | undefined>;
  try {
    pendingLaunch = Promise.resolve(app.getLaunchUrl());
  } catch {
    pendingLaunch = Promise.resolve(undefined);
  }
  void pendingLaunch.then((result) => {
    if (!closed && result?.url && !(result.url === seenPairing && actionRoute(result.url))) take(result.url);
    settle(seenPairing);
  }, () => settle(seenPairing));

  return {
    launch,
    close() {
      closed = true;
      settle(seenPairing);
      void added.then((handle) => handle?.remove());
    },
  };
}
