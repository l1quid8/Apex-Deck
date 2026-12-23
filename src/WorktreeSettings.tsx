import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Backend } from "./backend";
import type { AppSettings } from "./settings";
import { DEFAULT_WORKTREE_ROOT, readWorktrees, type WorktreePreferences } from "./worktreePreferences";
import { copyText } from "./copyText";

function Row({ label, note, children }: { label: string; note: string; children: ReactNode }) {
  return <label className="settings-row">
    <span className="settings-label"><strong>{label}</strong><small>{note}</small></span>
    {children}
  </label>;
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
  const toggle = (key: "fetch" | "cleanup" | "ask", label: string, note: string) =>
    <Row label={label} note={note}><input type="checkbox" role="switch" aria-label={label} checked={prefs[key]}
      onChange={e => save({ [key]: e.target.checked })} /></Row>;
  const environments = prefs.environments;
  return <section className="wt-settings" id="worktree-creation" tabIndex={-1}>
    <div className="inline-options" role="group" aria-label="Worktree settings">
      {["General", "Environments"].map((label, i) => <button key={label} aria-pressed={general === !i}
        className={general === !i ? "active" : ""} onClick={() => setGeneral(i === 0)}>{label}</button>)}
    </div>
    {general ? <>
      <h3>Creation and cleanup</h3>
      <div className="settings-card">
        <Row label="Worktree root" note="Leave blank to use the default location on this machine.">
          <input type="text" aria-label="Worktree root" placeholder={DEFAULT_WORKTREE_ROOT} value={prefs.root}
            onChange={e => save({ root: e.target.value })} />
        </Row>
        {toggle("fetch", "Fetch before creating worktrees", "Check the remote for newer commits before creating a worktree.")}
        {toggle("cleanup", "Automatically delete old worktrees", "Save a recovery snapshot in Git before removing a clean worktree.")}
        <Row label="Worktrees to keep" note="When you create a worktree, Deck removes the oldest idle copies above this limit. Mounted or changed copies count toward the limit and stay on disk.">
          <input type="number" aria-label="Worktrees to keep" min={1} max={9999} disabled={!prefs.cleanup}
            key={prefs.keep} defaultValue={prefs.keep} onBlur={e => {
              if (e.target.validity.valid && e.target.value) save({ keep: e.target.valueAsNumber });
              else e.target.value = String(prefs.keep);
            }} onKeyDown={e => { if (e.key === "Enter") e.currentTarget.blur(); }} />
        </Row>
        {toggle("ask", "Ask before deleting worktrees", "Applies to worktrees you delete yourself. Deck always asks before discarding changes.")}
      </div>
      <h3>Worktrees on this machine <button aria-label="Refresh worktrees" disabled={busy} onClick={() => void refresh()}>↻</button></h3>
      <p className="muted">Deck finds worktrees in known projects. Discovered copies stay in place and are excluded from automatic cleanup.</p>
      <div className="settings-card">
        {(message || busy || !rows.length) && <div role="status" className="settings-row muted">{message || (busy ? "Loading…" : "No linked worktrees found. Add a project in the sidebar or enter its path in Environments.")}</div>}
        {rows.map(row => <div className="settings-row" key={row.path}>
          <div className="settings-label"><strong>{row.branch}</strong><small>{row.managed ? "Managed by Deck" : "Discovered"}</small><small className="mono">{row.path}</small></div>
          <button onClick={async () => setMessage(await copyText(row.path) ? "Path copied" : "Clipboard unavailable")}>Copy path</button>
          {row.managed && <button disabled={busy} onClick={async () => {
            if (prefs.ask && !window.confirm("Delete this worktree?\n" + row.path)) return;
            setBusy(true);
            try { await backend.worktreeRemove(row.project, row.path, false); await refresh(); }
            catch { setMessage("Couldn’t delete this worktree. Check for changes, locks or active chats in the Worktrees panel."); setBusy(false); }
          }}>Delete</button>}
        </div>)}
      </div>
    </> : <>
      <h3>Project environments</h3>
      <p className="muted">Set a separate worktree root for a project on this machine. Use the full path to its main checkout.</p>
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
