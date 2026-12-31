// Pairing with a machine by QR code.

import { useEffect, useRef, useState } from "react";

import { PairingArt } from "../PairingArt";
import { startPairing, type Paired, type PairState } from "./pairing";
import type { RemotePlugin } from "./remotePlugin";

/**
 * One pairing attempt, from dialing to the machine's Approve. The phone works
 * out the 6-digit code itself; the person checks it matches the machine's.
 * Closing the sheet cancels the attempt.
 */
export function PairSheet({ plugin, link, os, label, customRelay, nameForEndpoint, ready, onPaired, onFailed, onClose }: {
  plugin: RemotePlugin;
  link: string;
  /** Decorative hint from the preview. It confers no trust. */
  os: string;
  label: string;
  /** Non-official self-hosted relay URL carried by the link; requires explicit confirmation before dialing. */
  customRelay?: string;
  nameForEndpoint(endpoint: string): string | undefined;
  /** Settles once Automatic mode is set. Pairing waits, and shows the reason if it failed. */
  ready: Promise<void>;
  onPaired(paired: Paired): void;
  /** The attempt failed. The error stays on screen; OK only dismisses it. */
  onFailed(): void;
  /** "done" is the success button. "failed" is the error button. Anything else is a cancel. */
  onClose(why: "cancelled" | "failed" | "done"): void;
}) {
  const machine = os === "windows" || os === "linux" ? "pc" : "mac";
  const [confirmedRelay, setConfirmedRelay] = useState(!customRelay);
  const [state, setState] = useState<PairState>({ kind: "dialing" });
  const paired = useRef(onPaired);
  paired.current = onPaired;
  const failed = useRef(onFailed);
  failed.current = onFailed;
  useEffect(() => {
    if (!confirmedRelay) return;
    let attempt: { cancel(): void } | null = null;
    let live = true;
    let reported = false;
    const failedOnce = () => {
      if (reported) return;
      reported = true;
      failed.current();
    };
    ready.then(() => {
      if (!live) return;
      attempt = customRelay
        ? startPairing(plugin, link, label, (next) => {
          setState(next);
          if (next.kind === "done") paired.current(next.paired);
          if (next.kind === "failed") failedOnce();
        }, { allowCustomRelay: true })
        : startPairing(plugin, link, label, (next) => {
          setState(next);
          if (next.kind === "done") paired.current(next.paired);
          if (next.kind === "failed") failedOnce();
        });
    }, (error: unknown) => {
      if (!live) return;
      setState({ kind: "failed", message: String(error).replace(/^Error: /, "") });
      failedOnce();
    });
    return () => { live = false; attempt?.cancel(); };
  }, [plugin, link, label, customRelay, confirmedRelay, ready]);

  if (!confirmedRelay && customRelay) return (
    <>
      <p className="ph-sheet-text">This pairing code uses a custom relay instead of Apex Deck's relay:</p>
      <p className="ph-sheet-text"><code>{customRelay}</code></p>
      <p className="ph-muted">Traffic stays end-to-end encrypted, but this relay sees your IP address and connection times. Continue only if you trust it.</p>
      <button type="button" className="primary ph-wide" onClick={() => setConfirmedRelay(true)}>Use this relay</button>
      <button type="button" className="ph-plain ph-wide" onClick={() => onClose("cancelled")}>Cancel</button>
    </>
  );

  if (state.kind === "dialing") return (
    <>
      <PairingArt machine={machine} phase="dialing" caption="Connect" />
      <p className="ph-sheet-text" role="status">Reaching the machine…</p>
      <button type="button" className="ph-plain ph-wide" onClick={() => onClose("cancelled")}>Cancel</button>
    </>
  );
  if (state.kind === "code") return (
    <>
      <PairingArt machine={machine} phase="pair" caption="Device check" />
      <h3 className="ph-pair-title">Compare the numbers</h3>
      <p className="ph-sheet-text">Check that <bdi>{state.hostName}</bdi> shows this code, then press <strong>Approve</strong> there.</p>
      <p className="ph-pair-code" aria-label={`Code ${state.code.split("").join(" ")}`}>{state.code}</p>
      <p className="ph-muted">If the codes don't match, press Deny on the machine.</p>
      <button type="button" className="ph-plain ph-wide" onClick={() => onClose("cancelled")}>Cancel</button>
    </>
  );
  if (state.kind === "done") {
    const savedName = nameForEndpoint(state.paired.hostEndpointId);
    return (
      <>
        {savedName && <PairingArt machine={machine} phase="paired" caption="Connect" />}
        {savedName ? <p className="ph-sheet-text">Paired with <bdi>{savedName}</bdi>.</p>
          : <p className="ph-sheet-text ph-red" role="alert">This machine is missing from your saved list. Check Machines before pairing again.</p>}
        <button type="button" className="primary ph-wide" onClick={() => onClose("done")}>Done</button>
      </>
    );
  }
  return (
    <>
      <p className="ph-sheet-text ph-red">{state.message}</p>
      <button type="button" className="primary ph-wide" onClick={() => onClose("failed")}>OK</button>
    </>
  );
}
