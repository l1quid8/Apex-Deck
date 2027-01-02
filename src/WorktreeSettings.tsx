import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Backend } from "./backend";
import type { AppSettings } from "./settings";
import { DEFAULT_WORKTREE_ROOT, readWorktrees, type WorktreePreferences } from "./worktreePreferences";
import { SettingsSwitch } from "./SettingsSwitch";
import { copyText } from "./copyText";
import { knownWorktreeError } from "./RightWorktrees";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return <label className="settings-row"><span className="settings-label"><strong>{label}</strong></span>{children}</label>;
}

export function WorktreeSettings({ backend, settings, onChange }: {
  backend: Backend; settings: AppSettings; onChange: (settings: AppSettings) => void;
}) {
  const prefs = readWorktrees(settings.worktrees);
  const save = (patch: Partial<WorktreePreferences>) => onChange({ ...settings, worktrees: { ...prefs, ...patch } });
  const [general, setGeneral] = useState(true);
  const [rows, setRows] = useState<Awaited<ReturnType<Backend["worktreeManaged"]>>>([]);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const sequence = useRef(0);
  async function refresh() {
    const id = ++sequence.current;
    setBusy(true);
    setMessage("");
    try {
      const result = await backend.worktreeManaged();
      if (sequence.current === id) setRows(result);
    } catch {
      if (sequence.current === id) setMessage("Couldn’t load worktrees. Check the connection and Deck service version.");
    } finally {
      if (sequence.current === id) setBusy(false);
    }
  }
  useEffect(() => {
    if (!general) return;
    setRows([]);
    void refresh();
    return () => { sequence.current++; };
  }, [backend, general]);
  const toggle = (key: "fetch" | "cleanup" | "ask", label: string) =>
    <Row label={label}><SettingsSwitch label={label} on={prefs[key]} onChange={on => save({ [key]: on })} /></Row>;
  const environments = prefs.environments;
  return <section className="wt-settings" id="worktree-creation" tabIndex={-1}>
    <div className="inline-options" role="group" aria-label="Worktree settings">
      {["General", "Environments"].map((label, i) => <button key={label} aria-pressed={general === !i}
        className={general === !i ? "active" : ""} onClick={() => setGeneral(i === 0)}>{label}</button>)}
    </div>
    {general ? <>
      <h3>Creation and cleanup</h3>
      <div className="settings-card">
        <Row label="Worktree root">
          <input type="text" aria-label="Worktree root" placeholder={DEFAULT_WORKTREE_ROOT} value={prefs.root}
            onChange={e => save({ root: e.target.value })} />
        </Row>
        {toggle("fetch", "Fetch before creating worktrees")}
        {toggle("cleanup", "Automatically delete old worktrees")}
        <Row label="Worktrees to keep">
          <input type="number" aria-label="Worktrees to keep" min={1} max={9999} disabled={!prefs.cleanup}
            key={prefs.keep} defaultValue={prefs.keep} onBlur={e => {
              if (e.target.validity.valid && e.target.value) save({ keep: e.target.valueAsNumber });
              else e.target.value = String(prefs.keep);
            }} onKeyDown={e => { if (e.key === "Enter") e.currentTarget.blur(); }} />
        </Row>
        {toggle("ask", "Ask before deleting worktrees")}
      </div>
      <h3>Worktrees on this machine <button aria-label="Refresh worktrees" disabled={busy} onClick={() => void refresh()}>↻</button></h3>
      <div className="settings-card">
        {(message || busy || !rows.length) && <div role="status" className="settings-row muted">{message || (busy ? "Loading…" : "No linked worktrees")}</div>}
        {rows.map(row => <div className="settings-row" key={row.path}>
          <div className="settings-label"><strong>{row.branch}</strong><small>{row.managed ? "Managed by Deck" : "Discovered"}</small><small className="mono">{row.path}</small></div>
          <button onClick={async () => setMessage(await copyText(row.path) ? "Path copied" : "Clipboard unavailable")}>Copy path</button>
          {row.managed && <button disabled={busy} onClick={async () => {
            if (prefs.ask && !window.confirm("Delete this worktree?\n" + row.path)) return;
            setBusy(true);
            try { await backend.worktreeRemove(row.project, row.path, false); await refresh(); }
            catch (reason) { setMessage(knownWorktreeError(reason) ?? "Couldn’t delete this worktree. Check for changes, locks or active chats in the Worktrees panel."); setBusy(false); }
          }}>Delete</button>}
        </div>)}
      </div>
    </> : <>
      <h3>Project environments</h3>
      <div className="settings-card">
        {environments.map((env, index) => <div key={index} className="settings-row">
          {(["project", "root"] as const).map(key => <input type="text" key={key} aria-label={key === "project" ? "Project path" : "Worktree root"}
            placeholder={key === "project" ? "Project path" : "Worktree root"} value={env[key]}
            onChange={e => save({ environments: environments.map((item, i) => i === index ? { ...item, [key]: e.target.value } : item) })} />)}
          <button onClick={() => save({ environments: environments.filter((_, i) => i !== index) })}>Remove</button>
        </div>)}
        <div className="settings-row"><button onClick={() => save({ environments: [...environments, { project: "", root: "" }] })}>Add environment</button></div>
      </div>
    </>}
  </section>;
}
