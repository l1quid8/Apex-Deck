import { useEffect, useState } from "react";
import type { FormEvent } from "react";
import type { Backend } from "./backend";
import type { Access } from "./types";

interface PrintGrant {
  id: string;
  folder: string;
  agent: string;
  profileKey: string;
  profileStatus?: "ready" | "changed" | "missing" | "limited" | "unsupported";
  access: Access;
  allow: string[];
  expiresAt: number | null;
  maxRuns: number | null;
  uses: number;
  revoked: boolean;
}

interface GrantProfile {
  id: string;
  name: string;
  profileKey: string;
  access: Access;
  supported: boolean;
  supportsNarrow: boolean;
  supportsRun: boolean;
  supportsFull: boolean;
}

interface GrantList {
  grants: PrintGrant[];
  profiles: GrantProfile[];
  unavailableReason?: string | null;
}

function defaultExpiry() {
  const tomorrow = new Date();
  tomorrow.setDate(tomorrow.getDate() + 1);
  return new Date(tomorrow.getTime() - tomorrow.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

function validity(grant: PrintGrant, current: GrantProfile | undefined, unavailable: boolean) {
  if (grant.revoked) return "Revoked";
  if (grant.expiresAt !== null && grant.expiresAt <= Date.now()) return "Expired";
  if (grant.maxRuns !== null && grant.uses >= grant.maxRuns) return "Run limit reached";
  if (unavailable) return "Unavailable on this computer";
  if (!current || grant.profileStatus === "missing") return "Agent profile unavailable";
  if (grant.profileStatus === "changed") return "Agent settings changed";
  if (grant.profileStatus === "unsupported") return "Granted actions unavailable";
  if (grant.profileStatus === "limited") {
    return current.access === "read" ? "Blocked by Read access" : "Agent access limits apply";
  }
  if (grant.expiresAt === null && grant.maxRuns === null) return "Until revoked";
  return "Active";
}

export function PrintGrantSettings({ backend, highlight }: { backend: Backend; highlight: boolean }) {
  const [list, setList] = useState<GrantList | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [editing, setEditing] = useState(false);
  const [folder, setFolder] = useState("");
  const [selectedProfile, setSelectedProfile] = useState("");
  const [rules, setRules] = useState("");
  const [expiry, setExpiry] = useState(defaultExpiry);
  const [never, setNever] = useState(false);
  const [limit, setLimit] = useState("1");
  const [unlimited, setUnlimited] = useState(false);

  useEffect(() => {
    let current = true;
    setLoading(true);
    setError("");
    backend.call<GrantList>("print_grant_list").then(result => {
      if (current) setList(result);
    }).catch(cause => {
      if (current) { setError(String(cause)); setList(null); }
    }).finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [backend, refresh]);

  const profiles = list?.unavailableReason ? [] : list?.profiles.filter(p => p.supported) ?? [];
  const profile = profiles.find(item => item.profileKey === selectedProfile);
  const allow = rules.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
  const canEdit = profile?.supportsNarrow === true;
  const canRun = profile?.supportsRun === true;
  const canUseFull = profile?.supportsFull === true;
  const scopeMismatch = profile && allow.some(rule => !(
    (canEdit && rule.startsWith("edit:")) || (canRun && rule.startsWith("run:")) || (canUseFull && rule === "full" && allow.length === 1)
  ));
  const locked = busy || loading;

  async function pickFolder() {
    setBusy(true);
    setError("");
    try {
      const path = await backend.pickPath("directory", "Choose the folder for this print grant");
      if (path) setFolder(path);
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(false); }
  }

  function updateGrant(grant: PrintGrant) {
    setList(previous => previous && {
      ...previous,
      grants: [grant, ...previous.grants.filter(other => other.id !== grant.id)],
    });
  }

  async function create(event: FormEvent) {
    event.preventDefault();
    if (locked || !profile || !folder || !allow.length || scopeMismatch) return;
    const expiresAt = never ? null : new Date(expiry).getTime();
    const maxRuns = unlimited ? null : Number(limit);
    if (expiresAt !== null && (!Number.isFinite(expiresAt) || expiresAt <= Date.now())) {
      setError("Choose a future expiry or select Never expires.");
      return;
    }
    if (maxRuns !== null && (!Number.isSafeInteger(maxRuns) || maxRuns < 1)) {
      setError("Choose a positive run limit or select Unlimited runs.");
      return;
    }
    setBusy(true);
    setError("");
    try {
      const grant = await backend.call<PrintGrant>("print_grant_create", {
        folder, agent: profile.id, profileKey: profile.profileKey, allow, expiresAt, maxRuns,
      });
      updateGrant(grant);
      setEditing(false);
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(false); }
  }

  async function revoke(id: string) {
    setBusy(true);
    setError("");
    try { updateGrant(await backend.call<PrintGrant>("print_grant_revoke", { id })); }
    catch (cause) { setError(String(cause)); }
    finally { setBusy(false); }
  }

  return <section id="print-grants" aria-labelledby="print-grants-title" className={`settings-card print-grants ${highlight ? "search-highlight" : ""}`}>
    <div className="settings-row">
      <div className="settings-label"><strong id="print-grants-title">Print grants</strong>
        <small>Allow an agent to use specific tools in one folder when you run <code>apex -p</code>.</small>
      </div>
      <button type="button" disabled={locked} onClick={() => setRefresh(n => n + 1)}>Refresh</button>
      {!editing && <button type="button" disabled={locked || !profiles.length} onClick={() => {
        setFolder(""); setSelectedProfile(""); setRules(""); setError("");
        setNever(false); setUnlimited(false); setLimit("1"); setExpiry(defaultExpiry()); setEditing(true);
      }}>New grant</button>}
    </div>
    {loading && <p className="settings-row" role="status">Loading grants…</p>}
    {error && <p className="settings-row field-error" role="alert">{error}</p>}
    {list && !profiles.length && <p className="settings-row settings-note">{list.unavailableReason || "Creating a grant requires a saved agent with a supported provider and access above Read."}</p>}
    {editing && list && !list.unavailableReason && <form onSubmit={create}>
      <fieldset disabled={locked}>
        <div className="settings-row"><div className="settings-label"><strong>Folder</strong><small className="mono">{folder || "Choose a local folder."}</small></div>
          <button type="button" onClick={() => void pickFolder()}>Choose folder…</button>
        </div>
        <div className="settings-row"><label className="settings-label" htmlFor="print-agent"><strong>Agent</strong></label>
          <select required id="print-agent" value={profile?.profileKey ?? ""} onChange={e => setSelectedProfile(e.target.value)}>
            <option value="">Choose an agent</option>
            {profiles.map(p => <option key={p.id} value={p.profileKey}>{p.name} · {p.id} · {p.access}</option>)}
          </select>
        </div>
        <div className="settings-row stacked">
          <label className="settings-label" htmlFor="print-scopes"><strong>Allowed actions</strong>
            <small>{!profile ? "Choose an agent to see its available actions." : <>
              {canEdit && <>An edit scope such as <code>edit:docs/**</code> covers matching files. </>}
              {canRun && <>A run scope such as <code>run:npm test</code> covers that exact command. </>}
              {canUseFull && <>The standalone <code>full</code> scope gives this agent Full access. </>}
              {canEdit && canRun && <>Enter one scope per line.</>}
            </>}</small></label>
          <textarea id="print-scopes" required rows={3} value={rules} onChange={e => setRules(e.target.value)} spellCheck={false} />
          {scopeMismatch && <small role="alert">{canUseFull && allow.includes("full") && allow.length > 1
            ? "A full grant takes a single scope."
            : "These scopes must match the actions available for the selected agent."}</small>}
        </div>
        <div className="settings-row"><label className="settings-label" htmlFor="print-expiry"><strong>Expiry</strong></label>
          <div className="print-limit"><input id="print-expiry" type="datetime-local" disabled={never} required={!never} value={expiry} onChange={e => setExpiry(e.target.value)} />
            <label><input type="checkbox" checked={never} onChange={e => setNever(e.target.checked)} /> Never expires</label></div>
        </div>
        <div className="settings-row"><label className="settings-label" htmlFor="print-run-limit"><strong>Run limit</strong></label>
          <div className="print-limit"><input id="print-run-limit" type="number" min="1" step="1" disabled={unlimited} required={!unlimited} value={limit} onChange={e => setLimit(e.target.value)} />
            <label><input type="checkbox" checked={unlimited} onChange={e => setUnlimited(e.target.checked)} /> Unlimited runs</label></div>
        </div>
        <div className="settings-row settings-actions">
          <button className="primary" type="submit" disabled={!folder || !profile || !allow.length || scopeMismatch}>Create grant</button>
          <button type="button" onClick={() => { setEditing(false); setError(""); }}>Cancel</button>
        </div>
      </fieldset>
    </form>}
    {list && !list.grants.length && !loading && <p className="settings-row settings-note">No print grants on this computer.</p>}
    {list?.grants.map(grant => {
      const current = list.profiles.find(p => p.id === grant.agent);
      return <div className="settings-row" key={grant.id}>
        <div className="settings-label"><strong>{current?.name ?? grant.agent} · {validity(grant, current, Boolean(list.unavailableReason))}</strong>
          <small className="mono">{grant.folder}</small>
          <small className="mono">{grant.allow.join("\n")}</small>
          <small>{grant.uses} {grant.uses === 1 ? "run" : "runs"} used · {grant.maxRuns === null ? "Unlimited runs" : `Limit ${grant.maxRuns}`} · {grant.expiresAt === null ? "Never expires" : `Expires ${new Date(grant.expiresAt).toLocaleString()}`}</small>
          {current && current.access !== grant.access && <small>Signed with {grant.access} access. Current agent access is {current.access}.</small>}
          <small className="mono">{grant.id}</small>
        </div>
        {!grant.revoked && <button type="button" disabled={locked} aria-label={`Revoke grant ${grant.id}`} onClick={() => void revoke(grant.id)}>Revoke</button>}
      </div>;
    })}
  </section>;
}
