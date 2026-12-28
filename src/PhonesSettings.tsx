import { useEffect, useMemo, useRef, useState } from "react";

import type { Backend, RemoteAccessApi } from "./backend";
import { ConfirmDialog, type Question } from "./ConfirmDialog";
import { PairPhoneSheet } from "./PairPhoneSheet";
import { devicesApi, lastSeenText, shortId, type PairedDevice } from "./pairedDevices";
import { pairingApi, parseAddresses, phonesStatus, type RemoteInfo } from "./pairing";
import { RELAY as DEFAULT_RELAY } from "../shared/relayUrl.mjs";
import { TrustHostSettings } from "./TrustHostSettings";

// Settings → Machines → Phones: Pair phone, whether phones can connect at all, each
// paired phone with Revoke, and under Advanced the endpoint ID, UDP port and
// advertised addresses. Turning connections on or off is live in the daemon;
// nothing restarts.

const wordsOf = (e: unknown) => String(e instanceof Error ? e.message : e);

export function PhonesSettings({ backend }: { backend: Backend }) {
  const remote = backend.remoteAccess;
  const devicesCall = useMemo(() => devicesApi(backend), [backend]);
  const pairCall = useMemo(() => pairingApi(backend), [backend]);
  const [devices, setDevices] = useState<PairedDevice[] | null>(null);
  const [on, setOn] = useState<boolean | null>(null);
  const [info, setInfo] = useState<RemoteInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [pollProblem, setPollProblem] = useState("");
  const [asking, setAsking] = useState<Question | null>(null);
  const [pairing, setPairing] = useState(false);
  const [addresses, setAddresses] = useState("");
  const [savedNote, setSavedNote] = useState("");
  const [relayDraft, setRelayDraft] = useState("");
  const [relaySavedNote, setRelaySavedNote] = useState("");
  const [relayBusy, setRelayBusy] = useState(false);
  const accessGeneration = useRef(0);
  const fail = (e: unknown) => setProblem(wordsOf(e));
  const showInfo = (next: RemoteInfo) => {
    setInfo(next);
    setAddresses(next.advertise.join(", "));
    setRelayDraft(next.custom_relay ?? "");
  };

  const loadDevices = () => devicesCall.list().then((r) => { setDevices(r.devices); setProblem(""); return r.devices; }, (e) => { fail(e); return null; });
  const loadAccess = (r: RemoteAccessApi) => Promise.all([
    r.get().then((a) => setOn(a.on), fail),
    pairCall.info().then(showInfo, fail),
  ]);
  useEffect(() => { void loadDevices(); }, [devicesCall]);
  useEffect(() => { if (remote) void loadAccess(remote); }, [remote, pairCall]);
  useEffect(() => {
    if (!on || busy) return;
    let cancelled = false;
    const generation = accessGeneration.current;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const next = await pairCall.info();
        // A reachability refresh must not replace an advertised-address draft.
        if (!cancelled && generation === accessGeneration.current) {
          setInfo(next);
          setOn(next.enabled);
          setPollProblem("");
        }
      } catch (error) {
        if (!cancelled && generation === accessGeneration.current) setPollProblem(wordsOf(error));
      }
      if (!cancelled) timer = setTimeout(poll, 3000);
    };
    timer = setTimeout(poll, 3000);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [on, pairCall, busy]);

  const turn = async (next: boolean) => {
    if (!remote) return;
    accessGeneration.current += 1;
    setProblem("");
    setPollProblem("");
    setSavedNote("");
    setRelaySavedNote("");
    setBusy(true);
    try {
      setOn((await remote.set(next)).on);
      showInfo(await pairCall.info());
    } catch (e) {
      fail(e);
      void loadAccess(remote).catch(() => {});
    } finally {
      setBusy(false);
    }
  };

  // After the last phone goes, ask once whether to close connections too.
  const askAfterLast = () => setAsking({
    title: "No phones are paired",
    body: "Turn off phone connections too?",
    action: "Turn off",
    cancel: "Keep on",
    onConfirm: () => void turn(false),
  });
  const revoke = (device: PairedDevice) => setAsking({
    title: `Revoke ${device.label}?`,
    body: "It's disconnected now and can never connect again with this pairing. Anything it already started keeps running.",
    action: "Revoke",
    onConfirm: () => {
      setAsking(null);
      void devicesCall.revoke(device.endpointId).then(loadDevices, (e) => { fail(e); return null; }).then((left) => {
        if (left?.length === 0 && on) askAfterLast();
      });
    },
  });

  const saveAddresses = () => {
    setProblem("");
    setSavedNote("");
    pairCall.advertise(parseAddresses(addresses)).then(
      ({ advertise }) => {
        setAddresses(advertise.join(", "));
        setInfo((old) => (old ? { ...old, advertise } : old));
        setSavedNote(advertise.length ? "Saved. New pairing codes carry these addresses." : "Cleared.");
      },
      // A `bad_address` refusal names the input and the expected shape.
      fail,
    );
  };

  const saveRelay = (nextValue: string | null) => {
    setProblem("");
    setRelaySavedNote("");
    setRelayBusy(true);
    pairCall.setRelay(nextValue).then(
      (updated) => {
        setInfo(updated);
        setRelayDraft(updated.custom_relay ?? "");
        setRelaySavedNote(updated.custom_relay ? `Saved. New pairing codes use ${updated.custom_relay}` : `Using the default relay (${DEFAULT_RELAY}).`);
      },
      fail,
    ).finally(() => setRelayBusy(false));
  };

  const status = on === null || devices === null ? null : phonesStatus(on, devices.length, pollProblem ? undefined : info?.relay_status);
  const changed = info ? addresses.trim() !== info.advertise.join(", ") : addresses.trim() !== "";
  const relayChanged = info ? relayDraft.trim() !== (info.custom_relay ?? "") : relayDraft.trim() !== "";
  const relayOverride = !!info?.relay && info.relay !== (info.custom_relay ?? DEFAULT_RELAY);
  return (<>
    <TrustHostSettings backend={backend} />
    <div className="settings-actions phones-status">
      <button onClick={() => setPairing(true)}>Pair phone</button>
      {remote && <div className="phones-status-text" role="status">
        <span>{status?.line ?? "…"}</span>
        {status?.note && <small>{status.note}</small>}
      </div>}
      {remote && status?.action && <button className="ghost" disabled={busy} onClick={() => void turn(status.action === "Turn on")}>{busy ? (status.action === "Turn on" ? "Turning on…" : "Turning off…") : status.action}</button>}
    </div>
    <div className="settings-card paired-devices">
      {devices?.length === 0 && <div className="settings-row"><div className="settings-label"><strong>No phones yet</strong></div></div>}
      {devices?.map((device) => (
        <div key={device.endpointId} className="settings-row">
          <div className="settings-label">
            <strong>{device.label}</strong>
            <small className="muted">Added {new Date(device.addedAt).toLocaleDateString()} · {lastSeenText(device.lastSeen)}</small>
            <small className="mono muted" title={device.endpointId}>{shortId(device.endpointId)}</small>
          </div>
          <span className="host-actions">
            <button className="ghost" onClick={() => revoke(device)}>Revoke</button>
          </span>
        </div>
      ))}
      {(problem || pollProblem) && <div className="settings-row"><span className="error" role="alert">{problem || pollProblem}</span></div>}
    </div>
    {remote && on && info && <details className="settings-card phones-advanced">
      <summary>Advanced</summary>
      <div className="settings-row">
        <div className="settings-label">
          <strong>Endpoint ID</strong>
          <small className="mono muted" title={info.endpoint_id ?? undefined}>{info.endpoint_id ?? "…"}</small>
        </div>
      </div>
      <div className="settings-row">
        <div className="settings-label">
          <strong>UDP port</strong>
        </div>
        <span className="mono">{info.port ?? "Not chosen yet"}</span>
      </div>
      <div className="settings-row remote-addresses">
        <div className="settings-label">
          <strong>Advertised addresses</strong>
          <input aria-label="Advertised addresses" placeholder="myhome.ddns.net:41641" spellCheck={false} value={addresses} onChange={(e) => { setAddresses(e.target.value); setSavedNote(""); }} onKeyDown={(e) => { if (e.key === "Enter" && changed) saveAddresses(); }} />
          {savedNote && <small className="muted" role="status">{savedNote}</small>}
        </div>
        <button disabled={!changed} onClick={saveAddresses}>Save</button>
      </div>
      <div className="settings-row remote-relay">
        <div className="settings-label">
          <strong>Relay server</strong>
          <input aria-label="Relay server" placeholder={DEFAULT_RELAY} spellCheck={false} value={relayDraft} onChange={(e) => { setRelayDraft(e.target.value); setRelaySavedNote(""); }} onKeyDown={(e) => { if (e.key === "Enter" && relayChanged && !relayBusy) saveRelay(relayDraft.trim() || null); }} />
          <small className="muted">{relayOverride ? `Active override (${info.relay}). Started with --remote-relay; save an https:// URL to persist or use default.` : info.custom_relay ? `Active: ${info.relay ?? info.custom_relay}` : `Default (${info.relay ?? DEFAULT_RELAY}). Enter an https:// URL for a self-hosted iroh-relay.`}</small>
          {relaySavedNote && <small className="muted" role="status">{relaySavedNote}</small>}
        </div>
        <span className="host-actions">
          {(info.custom_relay || relayOverride) && <button className="ghost" disabled={relayBusy} onClick={() => saveRelay(null)}>Use default</button>}
          <button disabled={!relayChanged || relayBusy} onClick={() => saveRelay(relayDraft.trim() || null)}>Save</button>
        </span>
      </div>
    </details>}
    {asking && <ConfirmDialog question={asking} onCancel={() => setAsking(null)} />}
    {pairing && <PairPhoneSheet backend={backend} onClose={() => { setPairing(false); void loadDevices(); if (remote) void loadAccess(remote); }} onPaired={() => void loadDevices()} />}
  </>);
}
