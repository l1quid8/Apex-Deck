import { useEffect, useState } from "react";
import type { Backend } from "./backend";
import { agentsOpenPullRequests } from "./gitSettings";

import { SettingsSwitch } from "./SettingsSwitch";

import "./reply-suggestions-setting.css";

const LABEL = "Let Full-access agents open pull requests";

/** Read the selected Host's setting and keep it current across devices. */
function useAgentsOpenPullRequests(backend: Backend) {
  const [revision, setRevision] = useState(0);
  const [snapshot, setSnapshot] = useState<{ backend: Backend; revision: number; enabled: boolean | null; error?: string } | null>(null);
  useEffect(() => {
    let live = true;
    let changed = false;
    const subscription = backend.onSettingsChanged?.(raw => {
      changed = true;
      if (live) setSnapshot({ backend, revision, enabled: agentsOpenPullRequests(raw) });
    });
    const ready = subscription?.catch(() => undefined) ?? Promise.resolve();
    void ready.then(async () => {
      if (!live || changed) return;
      try {
        const raw = await backend.call("settings_load");
        if (live && !changed) setSnapshot({ backend, revision, enabled: agentsOpenPullRequests(raw) });
      } catch (error) {
        if (live && !changed) setSnapshot({ backend, revision, enabled: null, error: String(error) });
      }
    });
    return () => { live = false; void ready.then(off => off?.()).catch(() => {}); };
  }, [backend, revision]);

  const current = snapshot?.backend === backend && snapshot?.revision === revision ? snapshot : null;
  return {
    enabled: current?.enabled ?? null,
    loadError: current?.error,
    refresh: () => setRevision(value => value + 1),
    confirmEnabled: (enabled: boolean) => {
      setSnapshot(latest => latest === snapshot ? { backend, revision, enabled } : latest);
    },
  };
}

export function AgentsOpenPullRequestsSetting({ backend, hostName }: { backend: Backend; hostName?: string }) {
  const { enabled, loadError, refresh, confirmEnabled } = useAgentsOpenPullRequests(backend);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState("");
  const error = saveError || loadError;
  async function save(next: boolean) {
    if (next === enabled) return;
    setSaving(true); setSaveError("");
    try {
      const result = await backend.call<{ enabled: boolean }>("settings_agents_open_pull_requests_set", { enabled: next });
      if (result.enabled !== next) throw new Error("The Host did not confirm this change.");
      confirmEnabled(result.enabled);
    } catch (e) { setSaveError(String(e)); }
    finally { setSaving(false); }
  }
  return <>
    <div className="settings-label ph-grow"><strong>{LABEL}</strong>
      {hostName && <small>{hostName}</small>}
    </div>
    <div className="suggestion-controls">
      <SettingsSwitch label={LABEL} on={enabled === true} busy={saving || enabled === null} disabled={saving || enabled === null} onChange={(on) => void save(on)} />
    </div>
    {error && <span role="alert">{error} <button onClick={() => { setSaveError(""); refresh(); }}>Refresh</button></span>}
  </>;
}
