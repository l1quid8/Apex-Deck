import { useEffect, useState } from "react";
import type { Backend } from "./backend";
import { copyPolicy, DEFAULT_COPY_POLICY, type CopyPolicy } from "./copyNames";

/** This machine's agent-copies setting, kept live as any client changes it.
 *  Until it loads, copies count as on: the host refuses them if they're off. */
export function useCopyPolicy(backend: Pick<Backend, "settingsLoad" | "onSettingsChanged"> | null | undefined): CopyPolicy {
  const [policy, setPolicy] = useState<CopyPolicy>(DEFAULT_COPY_POLICY);
  useEffect(() => {
    // A different machine (or none) starts from the default, never the last machine's setting.
    setPolicy(DEFAULT_COPY_POLICY);
    if (!backend) return;
    let live = true;
    let changed = false;
    let stop: (() => void) | undefined;
    void backend.onSettingsChanged?.(raw => { changed = true; if (live) setPolicy(copyPolicy(raw)); })
      .then(off => { if (live) stop = off; else off(); }).catch(() => {});
    void backend.settingsLoad().then(raw => { if (live && !changed) setPolicy(copyPolicy(raw)); }).catch(() => {});
    return () => { live = false; stop?.(); };
  }, [backend]);
  return policy;
}
