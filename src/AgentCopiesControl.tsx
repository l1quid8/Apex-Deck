import { useEffect, useState } from "react";
import type { Backend } from "./backend";
import { SettingsSwitch } from "./SettingsSwitch";
import { copyPolicy, MAX_COPIES_PER_AGENT, type CopyPolicy } from "./copyNames";

/** Save the copy setting on the machine and check it confirmed exactly that. */
export async function saveCopyPolicy(backend: Pick<Backend, "call">, next: CopyPolicy): Promise<CopyPolicy> {
  const result = copyPolicy({ agentCopies: await backend.call<unknown>("settings_agent_copies_set", { enabled: next.enabled, maxPerAgent: next.maxPerAgent }) });
  if (result.enabled !== next.enabled || result.maxPerAgent !== next.maxPerAgent) throw new Error("The machine did not confirm this change.");
  return result;
}

/** Settings → General: agent copies on or off, and how many per agent per thread. */
export function AgentCopiesControl({ backend }: { backend: Backend }) {
  const [policy, setPolicy] = useState<CopyPolicy | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [reload, setReload] = useState(0);
  useEffect(() => {
    let live = true;
    let changed = false;
    let stop: (() => void) | undefined;
    void backend.onSettingsChanged?.(raw => { changed = true; if (live) { setPolicy(copyPolicy(raw)); setStatus(""); } }).then(off => { if (live) stop = off; else off(); }).catch(() => {});
    void backend.settingsLoad().then(raw => { if (live && !changed) setPolicy(copyPolicy(raw)); }).catch(error => { if (live) setStatus(`Could not load: ${String(error)}`); });
    return () => { live = false; stop?.(); };
  }, [backend, reload]);
  async function save(next: CopyPolicy) {
    setBusy(true); setStatus("Saving…");
    try {
      const saved = await saveCopyPolicy(backend, next);
      setPolicy(saved);
      setStatus(saved.enabled ? `Saved · up to ${saved.maxPerAgent} per agent` : "Saved · Off");
    } catch (error) { setStatus(`Could not confirm the save. Refresh to check. ${String(error)}`); }
    finally { setBusy(false); }
  }
  const off = !policy?.enabled;
  return <div className="agent-copies-control">
    <SettingsSwitch label="Agent copies" on={policy?.enabled ?? false} disabled={busy || policy === null} onChange={on => policy && void save({ ...policy, enabled: on })} />
    <span className="agent-copies-stepper" role="group" aria-label="Copies per agent">
      <button type="button" className="icon small" aria-label="Fewer copies per agent" disabled={busy || off || !policy || policy.maxPerAgent <= 1} onClick={() => policy && void save({ ...policy, maxPerAgent: policy.maxPerAgent - 1 })}>−</button>
      <output aria-live="polite">{policy?.maxPerAgent ?? "–"}</output>
      <button type="button" className="icon small" aria-label="More copies per agent" disabled={busy || off || !policy || policy.maxPerAgent >= MAX_COPIES_PER_AGENT} onClick={() => policy && void save({ ...policy, maxPerAgent: policy.maxPerAgent + 1 })}>+</button>
      <span className="muted">per agent</span>
    </span>
    <span role="status">{status}</span>
    {status.startsWith("Could not") && <button type="button" disabled={busy} onClick={() => { setStatus(""); setReload(value => value + 1); }}>Refresh</button>}
  </div>;
}
