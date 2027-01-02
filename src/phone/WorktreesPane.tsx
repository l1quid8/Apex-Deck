// The thread's Worktrees pane: in from the right over the thread, opened from Worktrees in the thread's ⋯
// menu (a swipe from the edge already moves between open threads). Agent copies first, then the project's
// worktrees, each with the phone's bottom sheet for what you can do with it. The commands are the ones the
// Mac's Worktrees tab sends, so both always agree.
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { Check, ChevronRight, Folder, GitBranch, Plus, RefreshCw, X } from "./icons";
import type { Backend } from "../backend";
import type { RoomOptions, Worktree, WorktreeAdd, WorktreeList } from "../types";
import { worktreeErrorMessage } from "../RightWorktrees";
import { mountWorktree } from "../worktreeMount";
import { copyText } from "../copyText";
import { useBackLayer } from "../backLayers";
import { folderOverride, preferredFolder, useWorktreePreferences, type WorktreePreferences } from "../worktreePreferences";
import { hasChanges, projectTop, samePath, shortPath, startFrom, tailPath, worktreeActions, worktreeName, worktreeRow } from "./worktrees";

export interface WorktreesState {
  listing: WorktreeList | null; mounted: string; error: string; load(): Promise<void>;
  /** The pane mounted a folder: show it as this thread's until the thread loads again. */
  mountedTo(cwd: string): void;
}

/**
 * The project's worktrees and the folder this thread works in. The list is read when the thread opens and
 * again when its agents finish a reply (that is when an agent copy folds back or gets stuck), plus whatever
 * the open pane asks for; never while a reply streams in. The folder is `cwd` from the thread the phone
 * already loaded: reading it from the machine would download the whole thread again.
 */
export function useWorktrees(backend: Backend | null, root: string, thread: string, enabled: boolean, busy: boolean, cwd: string | null | undefined): WorktreesState {
  const [listing, setListing] = useState<WorktreeList | null>(null);
  const [mountedHere, setMountedHere] = useState<string | null>(null);
  const [error, setError] = useState("");
  const loadId = useRef(0);
  const wasBusy = useRef(busy);
  const load = async () => {
    if (!enabled || !backend || !root) return;
    const id = ++loadId.current;
    try {
      const list = await backend.worktreeList(root);
      if (id !== loadId.current) return;
      setListing(list); setError("");
    } catch (reason) {
      if (id === loadId.current) setError(worktreeErrorMessage(reason));
    }
  };
  // Another thread starts afresh; one that just finished elsewhere doesn't count as finishing here.
  useEffect(() => { setListing(null); setMountedHere(null); setError(""); wasBusy.current = busy; /* eslint-disable-next-line react-hooks/exhaustive-deps */ }, [backend, root, thread]);
  useEffect(() => { setMountedHere(null); }, [cwd]);
  useEffect(() => {
    void load();
    return () => { loadId.current++; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, backend, root, thread]);
  useEffect(() => {
    const finished = wasBusy.current && !busy;
    wasBusy.current = busy;
    if (finished) void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [busy]);
  return { listing, mounted: mountedHere ?? (cwd || root), error, load, mountedTo: setMountedHere };
}

/** Some agent copy of this project is stuck and needs a person: the amber dot on the title bar's icon. */
export const copyNeedsYou = (listing: WorktreeList | null) => Boolean(listing?.items.some((item) => item.copy?.state === "needs_you"));

function AddWorktreeForm({ listing, root, prefs, busy, onAdd }: {
  listing: WorktreeList | null; root: string; prefs: WorktreePreferences; busy: boolean; onAdd(request: WorktreeAdd): void;
}) {
  const items = listing?.items ?? [];
  const [request, setRequest] = useState<WorktreeAdd>(() => ({ branch: "", newBranch: true, base: startFrom(items), folder: null }));
  const top = projectTop(listing, root);
  const folderFor = (branch: string) => preferredFolder(prefs, top, branch);
  return (
    <form className="ph-wt-form" onSubmit={(event) => {
      event.preventDefault();
      const branch = request.branch.trim();
      if (!busy && branch) onAdd({ ...request, branch, base: request.newBranch ? request.base || null : null, folder: folderOverride(prefs, top, branch, request.folder) });
    }}>
      <label className="ph-label">Branch<input value={request.branch} autoCapitalize="off" autoCorrect="off" spellCheck={false} enterKeyHint="next"
        onChange={(event) => { const branch = event.target.value; setRequest((now) => ({ ...now, branch })); }} /></label>
      <div className="ph-segment" role="radiogroup" aria-label="Branch source">
        <button type="button" role="radio" aria-checked={request.newBranch} onClick={() => setRequest((now) => ({ ...now, newBranch: true, base: now.base ?? startFrom(items) }))}>New branch</button>
        <button type="button" role="radio" aria-checked={!request.newBranch} onClick={() => setRequest((now) => ({ ...now, newBranch: false }))}>Existing branch</button>
      </div>
      {request.newBranch && <label className="ph-label">Start from<input value={request.base ?? ""} autoCapitalize="off" autoCorrect="off" spellCheck={false} onChange={(event) => { const base = event.target.value; setRequest((now) => ({ ...now, base })); }} /></label>}
      <label className="ph-label">Folder<input className="ph-wt-mono" value={request.folder ?? (request.branch.trim() ? folderFor(request.branch) : "")} placeholder={folderFor("branch-name")} autoCapitalize="off" autoCorrect="off" spellCheck={false}
        onChange={(event) => { const folder = event.target.value; setRequest((now) => ({ ...now, folder: folder || null })); }} /></label>
      <p className="ph-sheet-text">The folder fills in from the branch name. Change it if you like.</p>
      <button type="submit" className="primary ph-wide" disabled={busy || !request.branch.trim()}>{busy ? "Adding…" : "Add worktree"}</button>
    </form>
  );
}

/** Choose or create the folder a new thread will use on its first send. */
export function WorktreeSheet({ backend, state, choices, current, project, query, onQuery, onPick }: {
  backend: Backend; state: WorktreesState; choices: Worktree[]; current: string;
  /** The project's own folder, which a new thread uses unless a worktree is chosen. */
  project: string;
  query: string; onQuery(value: string): void; onPick(item: Worktree): void;
}) {
  // Read again each time the sheet opens, as the pane does.
  useEffect(() => { void state.load(); /* eslint-disable-next-line react-hooks/exhaustive-deps */ }, []);
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const prefs = useWorktreePreferences(backend, adding);
  // A dismissed sheet must never select a folder in a different draft.
  const active = useRef(true);
  useEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);
  const add = async (request: WorktreeAdd) => {
    setBusy(true);
    setProblem("");
    try {
      const created = await backend.worktreeAdd(project, request);
      if (!active.current) return;
      void state.load();
      onPick(created);
    } catch (reason) {
      setProblem(worktreeErrorMessage(reason, request));
      setBusy(false);
    }
  };
  if (adding) return (
    <>
      <AddWorktreeForm listing={state.listing} root={project} prefs={prefs} busy={busy} onAdd={add} />
      {problem && <p className="ph-wt-error" role="alert">{problem}</p>}
      <button type="button" className="ph-srow" disabled={busy} onClick={() => { setAdding(false); setProblem(""); }}>Cancel</button>
    </>
  );
  const wanted = query.trim().toLowerCase();
  const shown = choices.filter((item) => `${worktreeName(item)} ${item.path}`.toLowerCase().includes(wanted));
  return (
    <>
      {choices.length > 8 && <input className="ph-search" type="search" placeholder="Search worktrees…" value={query} onChange={(event) => onQuery(event.target.value)} aria-label="Search worktrees" />}
      {state.listing && !state.error && choices.length > 0 && <button type="button" className="ph-srow" onClick={() => setAdding(true)}>
        <span className="ph-srow-icon"><Plus size={18} /></span>
        <span className="ph-grow"><strong>Add new worktree</strong></span>
      </button>}
      {state.error && <p className="ph-sheet-text ph-amber" role="status">{state.error}</p>}
      {shown.length === 0 && !state.error && <p className="ph-sheet-text">{choices.length ? "No worktrees match." : state.listing ? "No worktrees found." : "Loading worktrees…"}</p>}
      {shown.map((item) => {
        const own = samePath(item.path, project), on = samePath(item.path, current);
        return (
          <button key={item.path} type="button" className="ph-srow" aria-current={on ? "true" : undefined} onClick={() => onPick(item)}>
            <span className="ph-srow-icon">{own ? <Folder size={18} /> : <GitBranch size={18} />}</span>
            <span className="ph-grow">
              <strong>{worktreeName(item)}</strong>
              <small>{own ? `Project folder · ${shortPath(item.path)}` : tailPath(item.path)}{item.changes ? ` · ${item.changes} ${item.changes === 1 ? "change" : "changes"}` : ""}</small>
            </span>
            {on && <span className="ph-srow-icon"><Check size={18} /></span>}
          </button>
        );
      })}
    </>
  );
}

type Ask =
  | { kind: "row"; item: Worktree }
  | { kind: "add" }
  | { kind: "remove"; item: Worktree }
  | { kind: "prune"; item: Worktree }
  | { kind: "discard"; item: Worktree };

export function WorktreesPane(props: {
  backend: Backend; root: string; thread: string; threadTitle: string; project: string; machine: string;
  state: WorktreesState;
  /** Agents are mid-turn in this thread, so its folder can't change yet. */
  busyTurn: boolean;
  options: RoomOptions;
  onClose(): void;
  /** The phone's inline notice under the header, for "Pathname copied" and the like. */
  feedback?: ReactNode;
  onNotice(text: string): void;
}) {
  const { listing, mounted, error, load, mountedTo } = props.state;
  const [ask, setAsk] = useState<Ask | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  // Read again each time the pane opens, so it never shows what was true an hour ago.
  useEffect(() => { void load(); /* eslint-disable-next-line react-hooks/exhaustive-deps */ }, []);
  // While an agent copy is working, its state moves on its own; follow it as the Mac's tab does.
  const moving = Boolean(listing?.items.some((item) => item.copy && item.copy.state !== "needs_you" && item.copy.state !== "folded"));
  useEffect(() => {
    if (!moving) return;
    const timer = window.setInterval(() => void load(), 10000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [moving]);

  const close = () => { if (!busy) { setAsk(null); setProblem(""); } };
  /** Run one command; a folder with uncommitted changes asks again instead of failing. */
  const run = async (work: () => Promise<unknown>, onChanges?: () => void, request?: WorktreeAdd) => {
    setBusy(true); setProblem("");
    try { await work(); setAsk(null); await load(); }
    catch (reason) {
      if (onChanges && hasChanges(reason)) onChanges();
      else setProblem(String(reason).includes("room-busy:") ? "Agents are working in this thread. Mount it when they finish." : worktreeErrorMessage(reason, request));
    } finally { setBusy(false); }
  };
  const mount = (item: Worktree) => run(async () => {
    await mountWorktree(props.backend, props.thread, item.path, props.options, mountedTo);
    props.onNotice(`Now working in ${item.branch ?? item.path.split("/").pop()}.`);
  });
  const copyPath = async (path: string) => { setAsk(null); props.onNotice((await copyText(path)) ? "Pathname copied" : "The phone couldn't copy that path."); };
  const openAdd = () => {
    setProblem("");
    setAsk({ kind: "add" });
  };

  // ---- Swipe the pane back to the right to close it ----
  const [dragX, setDragX] = useState(0);
  const drag = useRef<{ x: number; y: number; id: number; on: boolean } | null>(null);
  const down = (event: ReactPointerEvent) => { drag.current = { x: event.clientX, y: event.clientY, id: event.pointerId, on: false }; };
  const move = (event: ReactPointerEvent<HTMLElement>) => {
    const start = drag.current;
    if (!start || start.id !== event.pointerId) return;
    const dx = event.clientX - start.x, dy = event.clientY - start.y;
    if (!start.on) {
      if (Math.abs(dx) < 12 || Math.abs(dx) < Math.abs(dy) * 1.5) return;
      if (dx < 0) { drag.current = null; return; }
      start.on = true;
      try { event.currentTarget.setPointerCapture(event.pointerId); } catch { /* older WebViews */ }
    }
    setDragX(Math.max(0, dx));
  };
  useBackLayer(props.onClose);
  const up = () => { const far = dragX > 80; drag.current = null; setDragX(0); if (far) props.onClose(); };

  const items = listing?.items ?? [];
  const prefs = useWorktreePreferences(props.backend, true);
  // This thread's copies first, then any that need you, as the Mac lists the rest.
  const rank = (item: Worktree) => item.copy?.thread === props.thread ? 0 : item.copy?.state === "needs_you" ? 1 : 2;
  const copies = items.filter((item) => item.copy).sort((a, b) => rank(a) - rank(b));
  const trees = items.filter((item) => !item.copy);
  const row = (item: Worktree) => {
    const view = worktreeRow(item, props.thread, mounted);
    return (
      <button key={item.path} type="button" className={`ph-srow ph-wt-row${ask && "item" in ask && ask.item.path === item.path ? " pressed" : ""}`}
        aria-label={`${view.name}${view.tag ? `, ${view.tag}` : ""}. ${view.line}${view.warn ? `. ${view.warn}` : ""}`}
        onClick={() => { setProblem(""); setAsk({ kind: "row", item }); }}>
        <i className={`ph-dot ph-wt-dot ${view.dot}`} aria-hidden="true" />
        <span className="ph-grow">
          <strong><span className="ph-wt-name">{view.name}</span>{view.tag && <em className={`ph-wt-tag${view.here ? " here" : ""}`}>{view.tag}</em>}</strong>
          <small>{view.line}</small>
          {view.warn && <small className="ph-wt-warn">{view.warn}</small>}
        </span>
        <ChevronRight size={16} />
      </button>
    );
  };

  return (
    <>
      <div className="ph-wt-back" aria-hidden="true" onClick={props.onClose} />
      <aside className={`ph-wt-pane${dragX ? " dragging" : ""}`} aria-label="Worktrees" style={dragX ? { transform: `translateX(${dragX}px)` } : undefined}
        inert={ask !== null} onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={() => { drag.current = null; setDragX(0); }}>
        <header className="ph-wt-head">
          <div className="ph-wt-title">
            <h3>Worktrees</h3>
            <p className="ph-context"><span className="ph-context-project">{props.project}</span><span className="ph-context-machine">· {props.machine}</span></p>
          </div>
          <button type="button" className="ph-icon" aria-label="Refresh" onClick={() => { setProblem(""); void load(); }}><RefreshCw size={18} /></button>
          <button type="button" className="ph-icon" aria-label="Close Worktrees" onClick={props.onClose}><X size={20} /></button>
        </header>
        {props.feedback}
        <div className="ph-wt-body">
          {error && <p className="ph-wt-error" role="alert">{error}</p>}
          {!listing && !error && <p className="ph-list-note ph-wt-first">Loading worktrees…</p>}
          {copies.length > 0 && <>
            <div className="ph-section"><span>Agent copies</span></div>
            <div className="ph-list">{copies.map(row)}</div>
          </>}
          {listing && <>
            <div className="ph-section">
              <span>Worktrees</span>
              <button type="button" className="ph-section-action ph-wt-add" aria-label="New worktree" onClick={openAdd}><Plus size={16} /><span>New</span></button>
            </div>
            <div className="ph-list">{trees.map(row)}</div>
            {trees.length === 0 && <p className="ph-list-note">No worktrees found.</p>}
            {items.some((item) => item.prunable) && (
              <button type="button" className="ph-list-add ph-wt-clean" disabled={busy} onClick={() => void run(() => props.backend.worktreePrune(props.root))}>Clean up missing</button>
            )}
            {!ask && problem && <p className="ph-wt-error" role="alert">{problem}</p>}
            {copies.length > 0 && <p className="ph-foot">Agent copies come and go by themselves. Deck folds each one back when its agent finishes.</p>}
          </>}
        </div>
      </aside>
      {ask && <PaneSheet title={sheetTitle(ask)} onClose={close}>
        {ask.kind === "row" && <RowSheet item={ask.item} mounted={mounted} busy={busy} busyTurn={props.busyTurn} threadTitle={props.threadTitle}
          onMount={() => void mount(ask.item)} onCopy={() => void copyPath(ask.item.path)}
          onPrune={() => void run(() => props.backend.worktreeForget(props.root, ask.item.path, false), () => setAsk({ kind: "prune", item: ask.item }))}
          onRemove={() => {
            if (!ask.item.copy && prefs.ask && !window.confirm("Delete this worktree?\n" + ask.item.path)) return;
            void run(() => props.backend.worktreeRemove(props.root, ask.item.path, false), () => setAsk({ kind: ask.item.copy ? "discard" : "remove", item: ask.item }));
          }} />}
        {ask.kind === "remove" && <>
          <p className="ph-sheet-text">{ask.item.branch ?? shortPath(ask.item.path)} has <b>{ask.item.changes ? `${ask.item.changes} ${ask.item.changes === 1 ? "change" : "changes"}` : "changes"} nobody has committed</b>. Removing deletes its folder and those changes.</p>
          <div className="ph-wt-sheet-list">
            <SheetRow danger label="Remove anyway" detail={`Delete the folder and the ${ask.item.changes && ask.item.changes !== 1 ? `${ask.item.changes} changes` : "change"}.`} disabled={busy} onClick={() => void run(() => props.backend.worktreeRemove(props.root, ask.item.path, true))} />
            <SheetRow label="Prune instead" detail="Keep the folder and changes; only forget it in git." disabled={busy} onClick={() => void run(() => props.backend.worktreeForget(props.root, ask.item.path, true))} />
          </div>
        </>}
        {ask.kind === "prune" && <>
          <p className="ph-sheet-text">{ask.item.branch ?? shortPath(ask.item.path)} has changes nobody has committed. Pruning keeps the folder and those changes on the Mac; git only forgets it.</p>
          <div className="ph-wt-sheet-list"><SheetRow label="Prune anyway" disabled={busy} onClick={() => void run(() => props.backend.worktreeForget(props.root, ask.item.path, true))} /></div>
        </>}
        {ask.kind === "discard" && <>
          <p className="ph-sheet-text">{ask.item.copy?.bot}’s copy has changes that never folded back. Discarding deletes the copy and all its changes.</p>
          <div className="ph-wt-sheet-list"><SheetRow danger label="Discard copy" disabled={busy} onClick={() => void run(() => props.backend.worktreeRemove(props.root, ask.item.path, true))} /></div>
        </>}
        {ask.kind === "add" && <AddWorktreeForm listing={listing} root={props.root} prefs={prefs} busy={busy}
          onAdd={(request) => void run(() => props.backend.worktreeAdd(props.root, request), undefined, request)} />}
        {problem && <p className="ph-wt-error" role="alert">{problem}</p>}
        {ask.kind !== "add" && <button type="button" className="ph-wide ph-wt-cancel" disabled={busy} onClick={close}>Cancel</button>}
      </PaneSheet>}
    </>
  );
}

function sheetTitle(ask: Ask): string {
  if (ask.kind === "add") return "New worktree";
  if (ask.kind === "remove") return "Remove this worktree?";
  if (ask.kind === "prune") return "Prune this worktree?";
  if (ask.kind === "discard") return "Discard this copy?";
  return ask.item.copy ? `${ask.item.copy.bot}’s copy` : ask.item.branch ?? "Detached worktree";
}

function RowSheet({ item, mounted, busy, busyTurn, threadTitle, onMount, onCopy, onPrune, onRemove }: {
  item: Worktree; mounted: string; busy: boolean; busyTurn: boolean; threadTitle: string;
  onMount(): void; onCopy(): void; onPrune(): void; onRemove(): void;
}) {
  const can = worktreeActions(item, mounted);
  const view = worktreeRow(item, "", mounted);
  const meta = item.copy
    ? [item.copy.threadTitle || item.copy.thread, view.line.split(" · ").slice(-2).join(" · ")].join(" · ")
    : [item.branch ? `Branch ${item.branch}` : "Detached", item.changes ? `${item.changes} changed ${item.changes === 1 ? "file" : "files"}` : null].filter(Boolean).join(" · ");
  return <>
    <p className="ph-sheet-text">{meta}</p>
    {item.copy?.state === "needs_you" && item.copy.reason && <p className="ph-sheet-text ph-wt-warn">{item.copy.reason}</p>}
    <p className="ph-path">{item.path}</p>
    <div className="ph-wt-sheet-list">
      {can.mount && (can.mounted
        ? <SheetRow label="Mounted in this thread" detail="Agents in this thread work in this folder." disabled onClick={() => {}} />
        : <SheetRow label="Mount in this thread" detail={busyTurn ? "Agents are working. Mount it when they finish." : `Agents in ${threadTitle} work in this folder from their next turn.`} disabled={busy || busyTurn} onClick={onMount} />)}
      <SheetRow label="Copy pathname" disabled={busy} onClick={onCopy} />
      {can.discard && <SheetRow danger label="Discard copy…" detail="Delete the copy and the changes that didn't fold back." disabled={busy} onClick={onRemove} />}
      {can.prune && <SheetRow label="Prune" detail="Forget it in git. The folder and its changes stay on the Mac." disabled={busy} onClick={onPrune} />}
      {can.remove && <SheetRow danger label="Remove…" detail="Delete the folder and forget it." disabled={busy} onClick={onRemove} />}
    </div>
  </>;
}

function SheetRow({ label, detail, danger, disabled, onClick }: { label: string; detail?: string; danger?: boolean; disabled?: boolean; onClick(): void }) {
  return (
    <button type="button" className={`ph-srow${danger ? " ph-wt-danger" : ""}`} disabled={disabled} onClick={onClick}>
      <span className="ph-grow"><strong>{label}</strong>{detail && <small>{detail}</small>}</span>
    </button>
  );
}

/** The phone's bottom sheet, over the pane rather than the thread. */
function PaneSheet({ title, onClose, children }: { title: string; onClose(): void; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.focus(); }, []);
  useBackLayer(onClose);
  return (
    <div className="ph-sheet-back ph-wt-over" onClick={onClose}>
      <div className="ph-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={ref} onClick={(event) => event.stopPropagation()} onKeyDown={(event) => { if (event.key === "Escape") onClose(); }}>
        <div className="ph-handle" />
        <div className="ph-sheet-title"><h3>{title}</h3></div>
        <div className="ph-sheet-body ph-wt-sheet-body">{children}</div>
      </div>
    </div>
  );
}
