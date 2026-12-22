import { useEffect, useState } from "react";
import type { Backend } from "./backend";
import { autoCompactEnabled } from "./autoCompact";

import "./reply-suggestions-setting.css";

const LABEL = "Auto-compact when context fills up";
const HELP = "When on, if any model hits its context size limit mid-turn, Deck compacts older messages and retries instead of stopping with an error.";

/** Read the selected Host's auto-compact setting and keep it current across devices. */
function useAutoCompact(backend: Backend) {
  const [revision, setRevision] = useState(0);
  const [snapshot, setSnapshot] = useState<{ backend: Backend; revision: number; enabled: boolean | null; error?: string } | null>(null);
  useEffect(() => {
    let live = true;
    let changed = false;
    const subscription = backend.onSettingsChanged?.(raw => {
      changed = true;
      if (live) setSnapshot({ backend, revision, enabled: autoCompactEnabled(raw) });
    });
    const ready = subscription?.catch(() => undefined) ?? Promise.resolve();
    void ready.then(async () => {
      if (!live || changed) return;
      try {
        const raw = await backend.call("settings_load");
        if (live && !changed) setSnapshot({ backend, revision, enabled: autoCompactEnabled(raw) });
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

export function AutoCompactSetting({ backend, hostName }: { backend: Backend; hostName?: string }) {
  const { enabled, loadError, refresh, confirmEnabled } = useAutoCompact(backend);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState("");
  const error = saveError || loadError;
  async function save(next: boolean) {
    if (next === enabled) return;
    setSaving(true); setSaveError("");
    try {
      const result = await backend.call<{ enabled: boolean }>("settings_auto_compact_set", { enabled: next });
      if (result.enabled !== next) throw new Error("The Host did not confirm this change.");
      confirmEnabled(result.enabled);
    } catch (e) { setSaveError(String(e)); }
    finally { setSaving(false); }
  }
  return <>
    <div className="settings-label ph-grow"><strong>{LABEL}</strong>
      <small>{hostName && `${hostName} · `}{HELP}</small>
    </div>
    <div className="suggestion-controls">
      <div className="segmented" role="radiogroup" aria-label={LABEL} aria-busy={saving || enabled === null}>
        <button type="button" role="radio" aria-checked={enabled === false}
          className={enabled === false ? "seg on" : "seg"} disabled={saving || enabled === null}
          onClick={() => void save(false)}>Off</button>
        <button type="button" role="radio" aria-checked={enabled === true}
          className={enabled === true ? "seg on" : "seg"} disabled={saving || enabled === null}
          onClick={() => void save(true)}>On</button>
      </div>
    </div>
    {error && <span role="alert">{error} <button onClick={() => { setSaveError(""); refresh(); }}>Refresh</button></span>}
  </>;
}
