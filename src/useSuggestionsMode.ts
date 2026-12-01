import { useEffect, useState } from "react";
import type { Backend } from "./backend";
import { suggestionsMode, type SuggestionsMode } from "./replyDecision";

/** Read the selected Host's mode and keep it current across devices. */
export function useSuggestionsMode(backend?: Backend) {
  const [revision, setRevision] = useState(0);
  const [snapshot, setSnapshot] = useState<{ backend: Backend; revision: number; mode: SuggestionsMode | null; error?: string } | null>(null);
  useEffect(() => {
    if (!backend) return;
    let live = true;
    let changed = false;
    const subscription = backend.onSettingsChanged?.(raw => {
      changed = true;
      if (live) setSnapshot({ backend, revision, mode: suggestionsMode(raw) });
    });
    const ready = subscription?.catch(() => undefined) ?? Promise.resolve();
    void ready.then(async () => {
      if (!live || changed) return;
      try {
        const raw = await backend.call("settings_load");
        if (live && !changed) setSnapshot({ backend, revision, mode: suggestionsMode(raw) });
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
    confirmMode: (mode: SuggestionsMode) => {
      if (!backend) return;
      // A live update received while the save was in flight takes precedence.
      setSnapshot(latest => latest === snapshot ? { backend, revision, mode } : latest);
    },
  };
}
