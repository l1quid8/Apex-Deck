import { useEffect, useRef, useState } from "react";
import type { Backend } from "./backend";
import type { Worktree, WorktreeAdd, WorktreeList } from "./types";
import { folderOverride, preferredFolder, useWorktreePreferences } from "./worktreePreferences";
import { copyText } from "./copyText";

const shorten = (path: string) => path.length > 48 ? `…${path.slice(-47)}` : path;
const initialRequest = (branch = ""): WorktreeAdd => ({ branch, newBranch: true, base: "HEAD", folder: null });
const OLD_SERVICE = "This machine's Deck service is out of date. Update Deck to manage worktrees.";
const GENERIC_ERROR = "Couldn't manage worktrees. Check the service and try again.";

// The service's own refusals that name no path or other private detail. Matched whole.
const SAFE_ERRORS = [
  "Enter a valid branch name.",
  "That folder already exists.",
  "Worktree folder must be an absolute path or start with ~/.",
  "Worktree root must be an absolute path or start with ~/.",
  "Cannot locate the project host's home folder.",
  "This folder isn't a Git repository.",
  "Git did not report a main worktree.",
  "Git added the worktree but did not report it.",
  "That folder is not a worktree for this project.",
  "The main checkout can't be removed here.",
  "ApexAgent manages this worktree.",
  "Unlock this worktree before pruning it.",
  "The worktree folder was replaced.",
  "The worktree Git pointer was replaced.",
  "Could not find the selected worktree registration.",
  "Deck manages this agent copy. Use Discard copy when it needs you.",
  "Deck manages this active agent copy. Wait until it needs you.",
  "Copy metadata is missing; the folder has been kept.",
  "The copy folder was replaced.",
];

/** Plain wording for a failure we recognise, or null. `request` is what the New worktree form sent. */
export function knownWorktreeError(reason: unknown, request?: WorktreeAdd): string | null {
  const message = String((reason as Error)?.message ?? reason);
  if (message.includes("Could not fetch before creating")) return "Couldn’t fetch from the remote. Check the connection and try again.";
  if (message.includes("worktree is mounted")) return "This worktree is mounted in a chat. Mount another worktree before removing it.";
  if (/unknown variant [`'\"]?worktree_(?:list|add|remove|forget|prune)|unknown command.*worktree_(?:list|add|remove|forget|prune)|unsupported.*worktree_(?:list|add|remove|forget|prune)/i.test(message)) return OLD_SERVICE;
  if (SAFE_ERRORS.includes(message)) return message;
  // Deck's own error for a folder it can't make; it goes on to name the path.
  if (message.startsWith("Cannot create ")) return "Deck couldn’t create that folder. Choose another folder, or check its permissions.";
  // Git's failures, matched on its "fatal:" line only.
  if (/^fatal: a branch named '.+' already exists\.?$/im.test(message)) return "That branch already exists. Choose another name, or switch to Existing branch.";
  if (/^fatal: cannot lock ref 'refs\/heads\/.+': 'refs\/heads\/.+' exists; cannot create /m.test(message)) return "That branch name clashes with an existing branch. Choose another name.";
  if (/^fatal: '.+' is already (?:checked out|used by worktree) at /m.test(message)) return "That branch is open in another worktree. Choose another branch.";
  if (/^fatal: cannot remove a locked working tree\b/m.test(message)) return "This worktree is locked. Unlock it before removing it.";
  // Git words a missing branch and a missing starting point alike, so the form says which it sent.
  if (request && /^fatal: Needed a single revision$/m.test(message)) {
    return request.newBranch
      ? "That starting point wasn’t found. Enter an existing branch, tag or commit."
      : "That branch wasn’t found. Check the name, or switch to New branch.";
  }
  return null;
}

export function worktreeErrorMessage(reason: unknown, request?: WorktreeAdd): string {
  return knownWorktreeError(reason, request) ?? GENERIC_ERROR;
}

interface MountProps {
  mounted?: string; pendingMount?: string; busyTurn?: boolean;
  onMount?: (path: string) => void; onCancelMount?: () => void;
}
export function RightWorktreesTab({ root, backend, visible, onOpen, mounted, pendingMount, busyTurn, onMount, onCancelMount }: { root: string | null; backend: Backend | null; visible: boolean; onOpen: (path: string) => void } & MountProps) {
  const prefs = useWorktreePreferences(backend, visible);
  const [listing, setListing] = useState<WorktreeList | null>(null);
  // The list's error and an action's are kept apart, so a background reread can't erase the latter.
  const [error, setError] = useState("");
  const [actionError, setActionError] = useState("");
  const [copyStatus, setCopyStatus] = useState("");
  const [busy, setBusy] = useState("");
  const [adding, setAdding] = useState(false);
  const [request, setRequest] = useState<WorktreeAdd>(initialRequest());
  const [confirm, setConfirm] = useState<{ path: string; action: "prune" | "remove" } | null>(null);
  const loadId = useRef(0);
  const pendingRead = useRef<number | null>(null);
  const copyTimer = useRef<number | undefined>(undefined);
  const load = async () => {
    if (!root || !backend) return;
    const id = ++loadId.current; pendingRead.current = id; setError("");
    try { const result = await backend.worktreeList(root); if (id === loadId.current) setListing(result); }
    catch (reason) { if (id === loadId.current) { setError(worktreeErrorMessage(reason)); setListing(null); } }
    finally { if (pendingRead.current === id) pendingRead.current = null; }
  };
  useEffect(() => { if (visible) void load(); return () => { loadId.current++; }; }, [visible, root, backend]);
  useEffect(() => {
    setListing(null); setRequest(initialRequest()); setAdding(false); setConfirm(null); setError(""); setActionError(""); setCopyStatus("");
    return () => window.clearTimeout(copyTimer.current);
  }, [root, backend]);
  useEffect(() => {
    if (!visible || !listing?.items.some(item => item.copy && item.copy.state !== "needs_you")) return;
    const timer = window.setInterval(() => { if (pendingRead.current === null) void load(); }, 10000);
    return () => window.clearInterval(timer);
  }, [visible, listing, root, backend]);
  const copyPathname = async (path: string) => {
    window.clearTimeout(copyTimer.current);
    setCopyStatus("");
    const ok = await copyText(path);
    setCopyStatus(ok ? "Pathname copied" : "Clipboard unavailable");
    copyTimer.current = window.setTimeout(() => setCopyStatus(""), 1500);
  };
  const doAdd = async () => {
    if (!root || !backend) return;
    setBusy("add"); setActionError("");
    try { await backend.worktreeAdd(root, { ...request, folder: folderOverride(prefs, rootPath, request.branch, request.folder) }); setAdding(false); setRequest(initialRequest()); await load(); }
    catch (reason) { const message = worktreeErrorMessage(reason, request); setActionError(message); if (message === OLD_SERVICE) setAdding(false); }
    finally { setBusy(""); }
  };
  const doPruneOne = async (path: string, force = false) => {
    if (!root || !backend) return;
    setBusy(path); setActionError(""); setConfirm(null);
    try { await backend.worktreeForget(root, path, force); await load(); }
    catch (reason) { const message = String((reason as Error)?.message ?? reason); if (message.startsWith("has-changes:")) setConfirm({ path, action: "prune" }); else { const safe = worktreeErrorMessage(reason); setActionError(safe); if (safe === OLD_SERVICE) setAdding(false); } }
    finally { setBusy(""); }
  };
  const doRemove = async (path: string, force = false) => {
    if (!root || !backend) return;
    if (!force && prefs.ask && !listing?.items.find(item => item.path === path)?.copy && !window.confirm("Delete this worktree?\n" + path)) return;
    setBusy(path); setActionError(""); setConfirm(null);
    try { await backend.worktreeRemove(root, path, force); await load(); }
    catch (reason) { const message = String((reason as Error)?.message ?? reason); if (message.startsWith("has-changes:")) setConfirm({ path, action: "remove" }); else { const safe = worktreeErrorMessage(reason); setActionError(safe); if (safe === OLD_SERVICE) setAdding(false); } }
    finally { setBusy(""); }
  };
  const doPrune = async () => {
    if (!root || !backend) return;
    setBusy("prune"); setActionError("");
    try { await backend.worktreePrune(root); await load(); }
    catch (reason) { const message = worktreeErrorMessage(reason); setActionError(message); if (message === OLD_SERVICE) setAdding(false); }
    finally { setBusy(""); }
  };
  if (!root) return <p className="muted right-panel-empty">This project has no folder.</p>;
  if (!backend) return <p className="muted right-panel-empty">This project machine is unavailable.</p>;
  const rootPath = worktreeHome(listing, root);
  const folder = request.folder ?? (request.branch
    ? preferredFolder(prefs, rootPath, request.branch)
    : "");
  const outdated = error === OLD_SERVICE || actionError === OLD_SERVICE;
  return <section className="right-worktrees" aria-label="Git worktrees">
    <header className="right-worktrees-toolbar">
      {!outdated && <button type="button" onClick={() => { setAdding((value) => !value); setActionError(""); }} disabled={!!busy}>{adding ? "Cancel" : "New worktree"}</button>}
      <span className="muted right-worktrees-copy-status" role="status">{copyStatus}</span>
      <button type="button" aria-label="Refresh worktrees" title="Refresh" onClick={() => { setActionError(""); void load(); }} disabled={!!busy}>↻</button>
    </header>
    {adding && !outdated && <form className="right-worktrees-form" onSubmit={(event) => { event.preventDefault(); void doAdd(); }}>
      <label>Branch<input autoFocus value={request.branch} onChange={(event) => setRequest({ ...request, branch: event.target.value })} required /></label>
      <div className="right-worktrees-switch" role="group" aria-label="Branch source">
        <button type="button" aria-pressed={request.newBranch} onClick={() => setRequest((value) => ({ ...value, newBranch: true }))}>New branch</button>
        <button type="button" aria-pressed={!request.newBranch} onClick={() => setRequest((value) => ({ ...value, newBranch: false, base: null }))}>Existing branch</button>
      </div>
      {request.newBranch && <label>New branch from<input value={request.base ?? ""} onChange={(event) => setRequest((value) => ({ ...value, base: event.target.value }))} /></label>}
      <div className="right-worktrees-field">
        <label htmlFor="right-worktrees-folder">Folder</label>
        <div className="right-worktrees-folder-row">
          <input id="right-worktrees-folder" value={folder} onChange={(event) => setRequest((value) => ({ ...value, folder: event.target.value }))} required />
          {typeof backend.pickPath === "function" && (
            <button type="button" disabled={!!busy} onClick={() => void backend.pickPath("directory", "Choose a worktree folder").then((picked) => { if (picked) setRequest((value) => ({ ...value, folder: picked })); }).catch((cause) => setActionError(worktreeErrorMessage(cause)))}>Browse…</button>
          )}
        </div>
      </div>
      <button type="submit" disabled={!!busy || !request.branch.trim()}>{busy === "add" ? "Adding…" : "Add worktree"}</button>
      {(actionError || error) && <p className="right-worktrees-error" role="alert">{actionError || error}</p>}
    </form>}
    {!listing && !error && <p className="muted right-worktrees-empty">Loading worktrees…</p>}
    {error && !adding && <p className="right-worktrees-error" role="alert">{error}</p>}
    {actionError && actionError !== error && !adding && <p className="right-worktrees-error" role="alert">{actionError}</p>}
    {listing && listing.items.length === 0 && <p className="muted right-worktrees-empty">No worktrees found.</p>}
    {listing && <ul className="right-worktrees-list">{listing.items.map((item) => <WorktreeRow key={item.path} item={item} mounted={item.path === mounted} pending={item.path === pendingMount} busyTurn={busyTurn} onMount={onMount} onCancelMount={onCancelMount} busy={busy === item.path} confirm={confirm?.path === item.path && confirm.action === "remove"} pruneConfirm={confirm?.path === item.path && confirm.action === "prune"} onOpen={onOpen} onCopy={(path) => void copyPathname(path)} onRemove={(force) => void doRemove(item.path, force)} onPrune={(force) => { void doPruneOne(item.path, force); }} onCancel={() => setConfirm(null)} />)}</ul>}
    {listing?.items.some((item) => item.prunable) && <button type="button" className="right-worktrees-prune" onClick={() => void doPrune()} disabled={!!busy}>{busy === "prune" ? "Cleaning…" : "Clean up missing"}</button>}
  </section>;
}
/** The folder new worktrees go beside: the main checkout, also from a thread in another worktree or a subfolder. */
export function worktreeHome(listing: WorktreeList | null, root: string | null | undefined): string {
  return listing?.items.find((item) => item.main)?.path || listing?.root || root || "";
}
export function WorktreeRow({ item, busy, confirm, pruneConfirm, mounted = false, pending = false, busyTurn = false, onMount, onCancelMount, onOpen, onCopy, onRemove, onPrune, onCancel }: { item: Worktree; busy: boolean; confirm: boolean; pruneConfirm?: boolean; mounted?: boolean; pending?: boolean; onOpen: (path: string) => void; onCopy: (path: string) => void; onRemove: (force: boolean) => void; onPrune?: (force: boolean) => void; onCancel: () => void } & Omit<MountProps, "mounted">) {
  const copy = item.copy;
  const needsYou = copy?.state === "needs_you";
  const copyLabel = copy ? `${copy.bot}'s copy · ${copy.threadTitle || copy.thread} · ${item.changes ?? "…"} changed ${item.changes === 1 ? "file" : "files"}` : null;
  const branch = item.branch ?? (item.head ? `detached · ${item.head.slice(0, 8)}` : "detached");
  const labels = [mounted && "Mounted", item.main && "Main", !copy && item.changes != null && item.changes > 0 && `Changes · ${item.changes}`, !copy && item.locked && "Locked", item.prunable && "Missing", item.task && "Assistant task"].filter(Boolean) as string[];
  const actionable = !item.main && !item.task && !copy;
  return <li className={`right-worktrees-row${copy ? " is-bot-copy" : ""}${mounted ? " is-mounted" : ""}`}>
    <div className="right-worktrees-heading"><strong>{copyLabel ?? branch}</strong><div className="right-worktrees-actions">
      {pending && <><span className="muted">After this turn</span><button type="button" onClick={onCancelMount}>Cancel</button></>}
      {confirm && !mounted ? <><span className="right-worktrees-confirm">{copy ? "Discard this copy and all its changes?" : "Delete folder and uncommitted changes?"}</span><button type="button" onClick={() => onRemove(true)} disabled={busy}>{copy ? "Discard copy" : "Remove anyway"}</button><button type="button" onClick={onCancel}>Cancel</button></>
      : pruneConfirm && !mounted && onPrune ? <><span className="right-worktrees-confirm">Unregister worktree; keep files and changes?</span><button type="button" onClick={() => onPrune(true)} disabled={busy}>Prune anyway</button><button type="button" onClick={onCancel}>Cancel</button></> : <>
        <details className="right-worktrees-menu" onKeyDown={(event) => { if (event.key === "Escape") { event.currentTarget.open = false; event.currentTarget.querySelector("summary")?.focus(); } }} onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) event.currentTarget.open = false; }}>
          <summary aria-label="Worktree actions" title="Worktree actions">⋯</summary>
          <div className="right-worktrees-menu-items">
            {onMount && !item.prunable && !item.task && !copy && <button type="button" disabled={busy || mounted || pending} onClick={(event) => { event.currentTarget.closest("details")?.removeAttribute("open"); onMount(item.path); }}>{mounted ? "✓ Mounted" : busyTurn ? "Mount after this turn" : "Mount"}</button>}
            <button type="button" onClick={(event) => { event.currentTarget.closest("details")?.removeAttribute("open"); onOpen(item.path); }}>Open folder</button>
            <button type="button" onClick={(event) => { event.currentTarget.closest("details")?.removeAttribute("open"); onCopy(item.path); }}>Copy pathname</button>
            {needsYou && <><hr /><button type="button" disabled={busy || mounted} onClick={event => { event.currentTarget.closest("details")?.removeAttribute("open"); onRemove(false); }}>Discard copy</button></>}
            {actionable && <>
              <hr />
            {!item.prunable && <button type="button" title={mounted ? "Mount another worktree before removing this one." : "Delete folder and unregister worktree"} disabled={busy || item.locked || mounted} onClick={(event) => { event.currentTarget.closest("details")?.removeAttribute("open"); onRemove(false); }}>Remove</button>}
            {onPrune && <button type="button" title={mounted ? "Mount another worktree before removing this one." : "Unregister worktree and keep files on disk"} disabled={busy || item.locked || mounted} onClick={(event) => { event.currentTarget.closest("details")?.removeAttribute("open"); onPrune(false); }}>Prune</button>}
            </>}
          </div>
        </details>
      </>}
    </div></div>
    {copy && <div className="right-worktrees-copy-state"><span className={`right-worktrees-label${needsYou ? " needs-you" : ""}`}>{needsYou ? "Needs you" : copy.state === "reconciling" ? "Fixing a clash" : copy.state === "folding" ? "Folding back" : copy.state === "folded" ? "Folded" : "Working"}</span>{needsYou && copy.reason && <p>{copy.reason}</p>}</div>}
    <div className="right-worktrees-meta"><span title={item.path}>{shorten(item.path)}</span>{copy && <span className="right-worktrees-label agent-copy" title="Deck made this copy for one agent turn and removes it after copying the changes back.">Temporary agent copy</span>}{labels.map((label) => <span key={label} className="right-worktrees-label">{label}</span>)}</div>
  </li>;
}
