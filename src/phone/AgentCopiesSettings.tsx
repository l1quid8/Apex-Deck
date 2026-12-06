import { useEffect, useRef, useState } from "react";
import type { PhoneHost } from "../phoneBackend";
import { copyPolicy, MAX_COPIES_PER_AGENT, type CopyPolicy } from "../copyNames";
import { COPIES_HINT, saveCopyPolicy } from "../AgentCopiesControl";

/** The machine's agent-copies setting, saved on that machine, never on the phone. */
export function AgentCopiesSettings({ host }: { host: PhoneHost | null }) {
  const target = useRef(host);
  target.current = host;
  const [policy, setPolicy] = useState<CopyPolicy | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [reload, setReload] = useState(0);
  const [, refresh] = useState(0);
  useEffect(() => host?.connection.subscribe(() => refresh(value => value + 1)), [host]);
  const connected = host?.connection.get().status.kind === "connected";
  useEffect(() => {
    let current = true;
    let changed = false;
    let stop: (() => void) | undefined;
    setPolicy(null);
    setStatus("");
    if (host && connected) {
      void host.backend.onSettingsChanged?.(raw => { changed = true; if (current) { setPolicy(copyPolicy(raw)); setStatus(""); } })
        .then(off => { if (current) stop = off; else off(); }).catch(() => {});
      void host.backend.settingsLoad().then(raw => { if (current && !changed) setPolicy(copyPolicy(raw)); })
        .catch(error => { if (current) setStatus(String(error)); });
    }
    return () => { current = false; stop?.(); };
  }, [host, connected, reload]);
  async function save(next: CopyPolicy) {
    if (!host || !connected || busy) return;
    setBusy(true);
    setStatus(`Saving on ${host.machine.name}…`);
    try {
      const saved = await saveCopyPolicy(host.backend, next);
      if (target.current !== host) return;
      setPolicy(saved);
      setStatus(`${host.machine.name} confirmed ${saved.enabled ? `up to ${saved.maxPerAgent} per agent` : "Off"}.`);
    } catch (error) {
      if (target.current !== host) return;
      setStatus(`Could not confirm the save. Refresh to check the machine. ${String(error)}`);
    } finally { setBusy(false); }
  }
  const disabled = !connected || policy === null || busy;
  return (
    <section aria-labelledby="machine-agent-copies-title">
      <div className="ph-list">
        <label className="ph-srow">
          <span className="ph-grow">
            <strong id="machine-agent-copies-title">Agent copies</strong>
            <small>{COPIES_HINT}</small>
          </span>
          <input type="checkbox" role="switch" aria-label="Agent copies" checked={policy?.enabled ?? false} disabled={disabled} onChange={event => policy && void save({ ...policy, enabled: event.target.checked })} />
        </label>
        <div className="ph-srow">
          <span className="ph-grow"><strong>Copies per agent</strong><small>In one thread at once</small></span>
          <button type="button" aria-label="Fewer copies per agent" disabled={disabled || !policy?.enabled || (policy?.maxPerAgent ?? 1) <= 1} onClick={() => policy && void save({ ...policy, maxPerAgent: policy.maxPerAgent - 1 })}>−</button>
          <output aria-live="polite">{policy?.maxPerAgent ?? "–"}</output>
          <button type="button" aria-label="More copies per agent" disabled={disabled || !policy?.enabled || (policy?.maxPerAgent ?? MAX_COPIES_PER_AGENT) >= MAX_COPIES_PER_AGENT} onClick={() => policy && void save({ ...policy, maxPerAgent: policy.maxPerAgent + 1 })}>+</button>
        </div>
      </div>
      <p className="ph-list-note">Off stops new copies only; copies already working finish or can be dismissed.</p>
      <p className="ph-list-note" role="status">{!host ? "Pair a machine first." : !connected ? `${host.machine.name} is disconnected. Nothing will be queued.` : status || (policy === null ? "Loading machine settings…" : `Saved on ${host.machine.name}, not this phone.`)}</p>
      <button type="button" className="ph-wide" disabled={!host || !connected || busy} onClick={() => setReload(value => value + 1)}>Refresh machine settings</button>
    </section>
  );
}
