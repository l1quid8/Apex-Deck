import { useEffect, useState } from "react";
import type { Backend } from "./backend";

export interface WorktreePreferences {
  root: string;
  fetch: boolean;
  cleanup: boolean;
  keep: number;
  ask: boolean;
  environments: { project: string; root: string }[];
}

export function readWorktrees(raw: unknown): WorktreePreferences {
  const p = (raw && typeof raw === "object" ? raw : {}) as Partial<WorktreePreferences>;
  return {
    root: typeof p.root === "string" ? p.root : "",
    fetch: p.fetch === true,
    cleanup: p.cleanup !== false,
    keep: typeof p.keep === "number" && Number.isInteger(p.keep) && p.keep >= 1 && p.keep <= 9999 ? p.keep : 15,
    ask: p.ask !== false,
    environments: Array.isArray(p.environments) ? p.environments.filter(e =>
      e && typeof e.project === "string" && typeof e.root === "string") : [],
  };
}

// Read the selected machine's settings. A local Windows path must never be
// sent as a default to a project on a different host.
export function useWorktreePreferences(backend: Backend | null, visible: boolean) {
  const [prefs, setPrefs] = useState(() => readWorktrees(null));
  useEffect(() => {
    let current = true;
    setPrefs(readWorktrees(null));
    if (!visible || !backend?.settingsLoad) return;
    let updated = false;
    const apply = (raw: unknown) => {
      if (current) setPrefs(readWorktrees((raw as { worktrees?: unknown } | null)?.worktrees));
    };
    const listener = backend.onSettingsChanged?.(raw => { updated = true; apply(raw); });
    void backend.settingsLoad().then(raw => { if (!updated) apply(raw); }).catch(() => {});
    return () => {
      current = false;
      void listener?.then(unlisten => unlisten()).catch(() => {});
    };
  }, [backend, visible]);
  return prefs;
}

const normalized = (path: string) => path.trim().replaceAll("\\", "/").replace(/\/+$/, "");
export function preferredFolder(prefs: WorktreePreferences, project: string, branch: string) {
  const key = normalized(project);
  const env = prefs.environments.find(e => normalized(e.project) === key && e.root.trim());
  const root = (env?.root || prefs.root).trim();
  if (!root) return null;
  return [normalized(root), key.split("/").pop(), branch.trim().replaceAll("/", "-")].join("/");
}
