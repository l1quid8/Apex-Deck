import { useEffect, useState } from "react";
import type { Backend } from "./backend";
import { telemetryLayerMode, type TelemetryLayerMode } from "./telemetryLayer";

import "./reply-suggestions-setting.css";

const LABEL = "Emoji Telemetry & Simplification";
const HELP = "Native deck layer that simplifies replies and adds autonomous emoji status tracking without using persona character budget.";
const OPTIONS: { value: TelemetryLayerMode; text: string }[] = [
  { value: "off", text: "Off" },
  { value: "minimal", text: "Minimal" },
  { value: "full", text: "Full" },
];

/** Read the selected Host's mode and keep it current across devices. */
function useTelemetryLayerMode(backend: Backend) {
  const [revision, setRevision] = useState(0);
  const [snapshot, setSnapshot] = useState<{ backend: Backend; revision: number; mode: TelemetryLayerMode | null; error?: string } | null>(null);
  useEffect(() => {
    let live = true;
    let changed = false;
    const subscription = backend.onSettingsChanged?.(raw => {
      changed = true;
      if (live) setSnapshot({ backend, revision, mode: telemetryLayerMode(raw) });
    });
    const ready = subscription?.catch(() => undefined) ?? Promise.resolve();
    void ready.then(async () => {
      if (!live || changed) return;
      try {
        const raw = await backend.call("settings_load");
        if (live && !changed) setSnapshot({ backend, revision, mode: telemetryLayerMode(raw) });
      } catch (error) {
        if (live && !changed) setSnapshot({ backend, revision, mode: null, error: String(error) });
      }
    });
    return () => { live = false; void ready.then(off => off?.()).catch(() => {}); };
  }, [backend, revision]);

  const current = snapshot?.backend === backend && snapshot?.revision === revision ? snapshot : null;
  return {
    mode: current?.mode ?? null,
    loadError: current?.error,
    refresh: () => setRevision(value => value + 1),
    confirmMode: (mode: TelemetryLayerMode) => {
      // A live update received while the save was in flight takes precedence.
      setSnapshot(latest => latest === snapshot ? { backend, revision, mode } : latest);
    },
  };
}

export function TelemetryLayerSetting({ backend, hostName }: { backend: Backend; hostName?: string }) {
  const { mode, loadError, refresh, confirmMode } = useTelemetryLayerMode(backend);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState("");
  const error = saveError || loadError;
  async function save(next: TelemetryLayerMode) {
    if (next === mode) return;
    setSaving(true); setSaveError("");
    try {
      const result = await backend.call<{ mode: TelemetryLayerMode }>("settings_telemetry_layer_set", { mode: next });
      if (result.mode !== next) throw new Error("The Host did not confirm this change.");
      confirmMode(result.mode);
    } catch (e) { setSaveError(String(e)); }
    finally { setSaving(false); }
  }
  return <>
    <div className="settings-label ph-grow"><strong>{LABEL}</strong>
      <small>{hostName && `${hostName} · `}{HELP}</small>
    </div>
    <div className="suggestion-controls telemetry-layer-controls">
      <div className="segmented" role="radiogroup" aria-label={LABEL} aria-busy={saving || mode === null}>
        {OPTIONS.map(o => (
          <button key={o.value} type="button" role="radio" aria-checked={mode === o.value}
            className={mode === o.value ? "seg on" : "seg"} disabled={saving || mode === null}
            onClick={() => void save(o.value)}>{o.text}</button>
        ))}
      </div>
    </div>
    {error && <span role="alert">{error} <button onClick={() => { setSaveError(""); refresh(); }}>Refresh</button></span>}
  </>;
}
