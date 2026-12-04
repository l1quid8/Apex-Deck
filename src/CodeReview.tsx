import { memo, useEffect, useMemo, useRef, useState } from "react";
import type { Backend } from "./backend";
import { Diff } from "./ApprovalCard";
import { actOnWorkflow } from "./replyDecision";
import { ReviewActionButton } from "./ReplyDecisionCard";
import { refreshAfterReview, refreshReview, useReviewQueue } from "./reviewQueue";
import { triageDiff, triageFeedback, triageReview, type TriageDiff, type TriagePull, type TriageReviewRequest } from "./triageApi";
import { TriageReviewerPicker } from "./TriageReviewerPicker";
import { GitMergeControls } from "./ThreadGitActions";
import "./codeReview.css";

type Props = { backend: Backend; cwd: string; mobile?: boolean; onSwitchProject?(): void; onClose(): void; onOpenRoom?(room: string): void };
type ReviewEvent = "COMMENT" | "REQUEST_CHANGES" | "APPROVE";
const draftStores = new WeakMap<Backend, Map<string, string>>();
function draftsFor(backend: Backend) {
  let drafts = draftStores.get(backend);
  if (!drafts) draftStores.set(backend, drafts = new Map());
  return drafts;
}

export function CodeReview(props: Props) {
  return <ProjectReview key={JSON.stringify([props.backend.host?.id, props.cwd])} {...props} />;
}
function ProjectReview({ backend, cwd, mobile, onClose, onSwitchProject, onOpenRoom }: Props) {
  const { queue, error } = useReviewQueue(backend, cwd, 15000);
  const [selection, select] = useState<number | null>(null);
  const [picker, setPicker] = useState(false);
  const [filter, setFilter] = useState("All open");
  const trigger = useRef<HTMLButtonElement>(null);
  const header = useRef<HTMLElement>(null);
  const touch = useRef(0);
  const items = queue?.items ?? [];
  const pr = items.find(row => row.number === selection) ?? items.find(row => row.needsAttention) ?? items[0];
  const watchedRooms = [pr?.roomId, ...(pr?.reviewRequests ?? []).map(r => r.roomId)].filter((id): id is string => !!id);
  const watchedKey = watchedRooms.join("\0");
  useEffect(() => {
    if (!watchedKey) return;
    const rooms = new Set(watchedKey.split("\0"));
    let active = true;
    const subscription = backend.onRoomEvent((id, event) => {
      if (active && rooms.has(id) && event.type === "idle") void refreshAfterReview(backend, cwd);
    }).catch(() => undefined);
    return () => { active = false; void subscription.then(off => off?.()); };
  }, [backend, cwd, watchedKey]);
  const index = pr ? items.indexOf(pr) : -1;
  const filtered = items.filter(item => {
    if (filter === "Agent PRs") return !!item.roomId;
    if (filter === "Needs you") return item.needsAttention;
    if (filter === "CI failing") return item.checks === "failed";
    return true;
  });
  useEffect(() => {
    if (pr) select(pr.number);
  }, [pr?.number]);
  useEffect(() => {
    if (!picker) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setPicker(false); trigger.current?.focus(); }
    };
    const away = (e: PointerEvent) => {
      if (e.target instanceof Node && !header.current?.contains(e.target)) setPicker(false);
    };
    header.current?.querySelector<HTMLButtonElement>('[aria-current="true"]')?.focus();
    window.addEventListener("keydown", key, true);
    document.addEventListener("pointerdown", away);
    return () => { window.removeEventListener("keydown", key, true); document.removeEventListener("pointerdown", away); };
  }, [picker]);
  const pick = (number: number) => { select(number); setPicker(false); trigger.current?.focus(); };
  return <section className={'code-review' + (mobile ? ' mobile' : '')} aria-label="Code Review">
    <header className="cr-header" ref={header}
      onTouchStart={e => { touch.current = e.touches[0].clientY; }}
      onTouchEnd={e => { if (mobile && pr && e.changedTouches[0].clientY - touch.current > 40) setPicker(true); }}>
      {mobile ? <button type="button" className="cr-back" aria-label="Close Code Review" onClick={onClose}>‹ More</button> : <strong>Code Review</strong>}
      {pr && <div className="cr-step">
        <button type="button" aria-label="Previous pull request" disabled={index === 0} onClick={() => select(items[index - 1].number)}>‹</button>
        <button type="button" ref={trigger} aria-label="Choose pull request" aria-expanded={picker} onClick={() => setPicker(!picker)}>{index + 1} of {items.length}{queue?.truncated ? "+" : ""} ▾</button>
        <button type="button" aria-label="Next pull request" disabled={index === items.length - 1} onClick={() => select(items[index + 1].number)}>›</button>
      </div>}
      {(!mobile || !pr) && <button type="button" className="cr-refresh" aria-label="Refresh pull requests" onClick={() => void refreshReview(backend, cwd)}>↻</button>}
      {!mobile && <button type="button" aria-label="Close Code Review" onClick={onClose}>×</button>}
      {mobile && !pr && onSwitchProject && <button type="button" onClick={onSwitchProject}>Switch project</button>}
      {picker && pr && <div className="cr-picker" role="group" aria-label="Pull requests">
        {mobile && <div className="cr-picker-tools">
          {onSwitchProject && <button type="button" onClick={onSwitchProject}>Switch project</button>}
          <button type="button" onClick={() => void refreshReview(backend, cwd)}>Refresh pull requests</button>
        </div>}
        <div className="cr-filters" role="group" aria-label="Filter pull requests">
          {["All open", "Agent PRs", "Needs you", "CI failing"].map(label =>
            <button type="button" key={label} aria-pressed={filter === label} onClick={() => setFilter(label)}>{label}</button>)}
        </div>
        {!filtered.length && <p>No matching pull requests.</p>}
        {[true, false].map(ready => {
          const rows = filtered.filter(item => (item.mergeReady === true && !!item.roomId && item.base === "main") === ready);
          return rows.length > 0 && <section key={String(ready)}><strong>{ready ? "Ready to merge" : "Other open PRs"} · {rows.length}</strong>
            {rows.map(item => <button type="button" className="cr-pick-card" key={item.number} aria-current={item.number === pr.number} onClick={() => pick(item.number)}>
              <i className={`cr-dot cr-check-${item.checks}`} aria-label={`Checks ${item.checks}`} />
              <span className="cr-pick-body">
                <span className="cr-pick-head">{queue?.repository} #{item.number}<Stats added={item.additions} deleted={item.deletions} /></span>
                <span className="cr-pick-title">{item.title}</span>
                <small>@{item.author} {updateAge(item.updatedAt)} · {item.roomId ? "Agent" : item.viewerIsAuthor ? "Your PR" : "Collaborator"}</small>
              </span>
            </button>)}</section>;
        })}
        {queue?.truncated && <p>Showing the most recent open pull requests.</p>}
      </div>}
    </header>
    {error && <p role="alert" className="cr-refresh-error">{queue && pr && "Showing the last loaded queue. "}{error}</p>}
    {!queue ? !error && <p role="status" className="cr-empty">Loading pull requests…</p>
      : !pr ? !error && <p className="cr-empty">No open pull requests in {queue.repository}.</p>
      : <PullReview current={!error} mobile={mobile} key={JSON.stringify([queue.repository, pr.number])} backend={backend} cwd={cwd} repo={queue.repository} pr={pr} onOpenRoom={onOpenRoom} />}
  </section>;
}

function updateAge(date: string) {
  const minutes = Math.max(0, Math.floor((Date.now() - Date.parse(date)) / 60000));
  if (!Number.isFinite(minutes)) return "";
  if (minutes < 1) return "· just now";
  if (minutes < 60) return `· ${minutes}m ago`;
  if (minutes < 1440) return `· ${Math.floor(minutes / 60)}h ago`;
  return `· ${Math.floor(minutes / 1440)}d ago`;
}

function checkLabel(pr: TriagePull, mobile: boolean) {
  const details = pr.checkDetails;
  if (details && pr.checks === "passed" && details.total > 0) {
    return `Checks ${details.passed}/${details.total}`;
  }
  if (details && pr.checks === "failed" && details.failed > 0) {
    const count = `${details.failed} ${details.failed === 1 ? "check" : "checks"} failing`;
    return !mobile && details.firstFailedName ? `${count} · ${details.firstFailedName}` : count;
  }
  return `Checks ${pr.checks}`;
}

function Stats({ added, deleted }: { added: number; deleted: number }) {
  return <span className="cr-stats"><b>+{added}</b> <b>−{deleted}</b></span>;
}

// Count only lines in the unified hunks. Keep metadata-only changes readable.
const FilePatch = memo(function FilePatch({ patch, first, partial, mobile }: { patch: string; first: boolean; partial: boolean; mobile?: boolean }) {
  const [open, setOpen] = useState(first);
  const [expanded, setExpanded] = useState(false);
  const hunk = patch.search(/^@@ /m);
  const header = hunk < 0 ? patch : patch.slice(0, hunk);
  const content = hunk < 0 ? patch.replace(/^diff --git .*\n?|^index .*\n?/gm, "") : patch.slice(hunk);
  const title = header.match(/^\+\+\+ b\/(.+)$/m)?.[1] ?? header.match(/^--- a\/(.+)$/m)?.[1]
    ?? header.match(/^rename to (.+)$/m)?.[1] ?? header.match(/^diff --git .* b\/(.+)$/m)?.[1] ?? header.split("\n", 1)[0];
  const lines = content.trimEnd().split("\n");
  const previewLength = 10;
  const preview = mobile && lines.length > previewLength + 2;
  const previewEnd = lines[previewLength - 1]?.startsWith("@@ ") ? previewLength - 1 : previewLength;
  return <details className="cr-file" open={open} onToggle={event => setOpen(event.currentTarget.open)}>
    <summary><span className="cr-file-path">{title}</span>{hunk >= 0 && !partial && <Stats added={content.match(/^\+/gm)?.length ?? 0} deleted={content.match(/^-/gm)?.length ?? 0} />}</summary>
    {open && <>
      <Diff text={preview && !expanded ? lines.slice(0, previewEnd).join("\n") : content} />
      {preview && <button className="cr-expand" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        {expanded ? "Show preview" : partial ? "Show remaining preview lines" : "Show full patch"} <span>· {lines.length} lines</span>
      </button>}
    </>}
  </details>;
});

function sameReviewer(a: TriageReviewRequest, b: TriageReviewRequest) {
  return a.roomId === b.roomId && a.reviewerName === b.reviewerName;
}

function PullReview({ backend, cwd, repo, pr, mobile, onOpenRoom, current }: Pick<Props, "backend" | "cwd" | "onOpenRoom" | "mobile"> & { repo: string; pr: TriagePull; current: boolean }) {
  const [loaded, setLoaded] = useState<{ head: string; base: string; diff: TriageDiff } | null>(null);
  const diff = loaded?.head === pr.head && loaded?.base === pr.baseHead ? loaded.diff : null;
  const [readError, setReadError] = useState("");
  const [revision, retry] = useState(0);
  const [mode, edit] = useState<ReviewEvent | "FEEDBACK" | null>(null);
  const [body, setBody] = useState("");
  const [status, setStatus] = useState("");
  const revisionKey = JSON.stringify([pr.baseHead, pr.head]);
  const [accepted, setAccepted] = useState<{ revision: string; rows: TriageReviewRequest[] }>({ revision: revisionKey, rows: [] });
  const requests = pr.reviewRequests ?? [];
  const optimistic = accepted.revision === revisionKey ? accepted.rows.filter(request =>
    !requests.some(confirmed => sameReviewer(confirmed, request))) : [];
  useEffect(() => {
    const confirmed = pr.reviewRequests;
    if (!confirmed?.length) return;
    setAccepted(previous => {
      if (previous.revision !== revisionKey) return previous;
      const rows = previous.rows.filter(row => !confirmed.some(request => sameReviewer(row, request)));
      return rows.length === previous.rows.length ? previous : { revision: revisionKey, rows };
    });
  }, [revisionKey, pr.reviewRequests]);
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const drafts = draftsFor(backend);
  const draftKey = (event: ReviewEvent | "FEEDBACK") => JSON.stringify([cwd, repo, pr.number, event]);
  const noteKey = JSON.stringify([cwd, repo, pr.number, "note"]);
  const [note, setNote] = useState(() => drafts.get(noteKey) ?? "");
  useEffect(() => {
    let live = true;
    setReadError("");
    triageDiff(backend, cwd, repo, pr.number, pr.head, pr.baseHead).then(value => { if (live) setLoaded({ head: pr.head, base: pr.baseHead, diff: value }); })
      .catch(reason => { if (live) setReadError(String(reason)); });
    return () => { live = false; };
  }, [backend, cwd, repo, pr.number, pr.head, pr.baseHead, revision]);
  function compose(event: ReviewEvent | "FEEDBACK") {
    edit(event);
    const saved = drafts.get(draftKey(event));
    setBody(saved ?? note);
    if (saved === undefined && note) {
      drafts.set(draftKey(event), note);
      drafts.delete(noteKey);
      setNote("");
    }
    setStatus("");
  }
  async function run(action: () => Promise<string>) {
    if (lock.current) return;
    lock.current = true; setBusy(true); setStatus("");
    try { setStatus(await action()); }
    catch (error) { setStatus(String(error)); }
    finally {
      await refreshAfterReview(backend, cwd);
      lock.current = false; setBusy(false);
    }
  }
  const flow = pr.workflow;
  const builderName = pr.builderName?.trim();
  const builderLabel = builderName ? `@${builderName.replace(/^@/, "")}` : "agent";
  const threadLink = pr.roomId && onOpenRoom && <button className="cr-thread-link" onClick={() => onOpenRoom(pr.roomId!)}>Open thread ↗</button>;
  const linked = !!flow && !!pr.roomId && flow.head === pr.head && flow.repo.toLowerCase() === repo.toLowerCase()
    && flow.branch === pr.branch && (!flow.pr || flow.pr === pr.number);
  const showAuthor = !(mobile && threadLink && pr.viewerIsAuthor);
  const pending = flow && ["preparing", "checks", "submitting", "cancelling", "syncing"].includes(flow.phase);
  const failed = pr.checks === "failed" || (flow?.phase === "failed" && (flow.local_check_failed || pr.checks !== "passed"));
  const fixAction = flow?.phase === "failed" ? "ask_fix" : "fix_checks";
  const gitBlocked = pending ? ["syncing","cancelling"].includes(flow!.phase)
    : failed ? flow?.fix_requested : flow?.fix_requested || pr.draft || pr.checks !== "passed" || !["ready","cancelled","blocked","failed"].includes(flow?.phase ?? "") || pr.mergeState !== "CLEAN" || ["REVIEW_REQUIRED","CHANGES_REQUESTED"].includes(pr.review);
  const reviewed = current && !!diff && !readError;
  const patches = useMemo(() => diff?.text ? diff.text.split(/\n(?=diff --git )/) : [], [diff?.text]);
  const submit = (event: ReviewEvent | "FEEDBACK") => run(async () => {
    if (event === "FEEDBACK") {
      await triageFeedback(backend, cwd, repo, pr, body.trim());
      drafts.delete(draftKey(event)); edit(null); setBody("");
      return `Sent to ${builderLabel} in the linked thread.`;
    }
    await triageReview(backend, cwd, repo, pr.number, pr.head, event, event === "APPROVE" ? "" : body.trim(), pr.baseHead);
    drafts.delete(draftKey(event)); edit(null); setBody(""); retry(n => n + 1);
    return event === "COMMENT" ? "Comment posted." : event === "APPROVE" ? "Review approved." : "Changes requested.";
  });
  return <>
    <div className="cr-content" role="region" aria-label="Pull request diff">
      <div className="cr-meta cr-reference"><span className="cr-repo" title={repo}>{repo}</span> · <button title="Open pull request on GitHub" onClick={() => void backend.openTarget(`https://github.com/${repo}/pull/${pr.number}`, null, false).catch(reason => setStatus(String(reason)))}>#{pr.number} ↗</button> {showAuthor && <span className="cr-author" title={pr.author}>· @{pr.author}</span>}{mobile && threadLink}<span className="cr-state">{pr.draft ? "Draft" : pr.workflow?.fix_requested ? "Fix requested" : pr.review === "APPROVED" ? "Approved" : pr.review === "CHANGES_REQUESTED" ? "Changes requested" : pr.review === "REVIEW_REQUIRED" || pr.needsAttention ? "Needs review" : "Open"}</span></div>
      <h2>{pr.title}</h2>
      {pr.description && <p className="cr-description">{pr.description}</p>}
      <div className="cr-meta cr-revision"><span className={`cr-check cr-check-${pr.checks}`}>{checkLabel(pr, !!mobile)}</span> <code title={`${pr.branch} → ${pr.base}`}>{pr.branch} → {pr.base}</code> <Stats added={pr.additions} deleted={pr.deletions} />
        {!mobile && threadLink}
      </div>
      {readError ? <p role="alert">{readError} <button onClick={() => retry(n => n + 1)}>Retry diff</button></p> :
        !diff ? <p role="status">Reading diff…</p> : <>
          {mobile && patches.length > 0 && <h3 className="cr-files-label">Changed files · {patches.length}{diff.truncated ? "+" : ""}</h3>}
          {patches.length ? patches.map((patch, i) => <FilePatch key={i} mobile={mobile} patch={patch} first={i === 0} partial={diff.truncated && i === patches.length - 1} />) : <p>No patch for this revision.</p>}
          {diff.truncated && <p>Large diff. The preview shows part of this change.</p>}
          {!!diff.comments?.length && <section className="cr-feedback"><h3>Recent activity</h3>{diff.comments.map((comment,i) => <p key={i}><strong>{comment.author}</strong> {comment.body}</p>)}</section>}
        </>}
    </div>
    <footer className="cr-dock">
      {mode && <label>{mode === "COMMENT" ? "Comment on" : mode === "FEEDBACK" ? `Feedback for ${builderLabel} on` : "Request changes on"} {repo} #{pr.number}
        <textarea autoFocus maxLength={16000} value={body} disabled={busy} onChange={e => { setBody(e.target.value); drafts.set(draftKey(mode), e.target.value); }} />
      </label>}
      <div className="cr-actions">
        {!mode && <div className="cr-note-row"><input className="cr-note" aria-label={`Note or instructions for ${repo} #${pr.number}`} placeholder="Write a note or instructions…" maxLength={16000}
          disabled={busy} value={note} onChange={e => { setNote(e.target.value); drafts.set(noteKey, e.target.value); }} />
          {mobile && <button disabled={busy || !reviewed || !note.trim()} onClick={() => void run(async () => {
            await triageReview(backend, cwd, repo, pr.number, pr.head, "COMMENT", note.trim(), pr.baseHead);
            drafts.delete(noteKey); setNote(""); retry(n => n + 1); return "Comment posted.";
          })}>Comment</button>}
        </div>}
        {mode ? <><button disabled={busy} onClick={() => edit(null)}>Back</button><button className="primary" disabled={busy || !reviewed || !body.trim() || (mode === "FEEDBACK" && (!linked || flow?.fix_requested))} onClick={() => void submit(mode)}>{mode === "COMMENT" ? "Post comment" : mode === "FEEDBACK" ? "Send to agent" : "Request changes"}</button></> : <>
          {!mobile && <button disabled={busy} onClick={() => compose("COMMENT")}>Comment</button>}
          <TriageReviewerPicker key={revisionKey} backend={backend} cwd={cwd} repository={repo} pr={pr}
            mobile={mobile} disabled={busy || !reviewed} note={note}
            onNote={value => { setNote(value); drafts.set(noteKey, value); }}
            onAccepted={request => {
              setAccepted(previous => ({
                revision: revisionKey,
                rows: [...(previous.revision === revisionKey ? previous.rows.filter(row => !sameReviewer(row, request)) : []), request],
              }));
              drafts.delete(noteKey); setNote("");
              void refreshAfterReview(backend, cwd);
            }} />
          {!pr.viewerIsAuthor && <button disabled={busy} onClick={() => compose("REQUEST_CHANGES")}>Request changes</button>}
          {linked && !pending && (!failed || pr.base !== "main") && <button disabled={busy || pr.draft || flow!.fix_requested} onClick={() => compose("FEEDBACK")}>{flow!.fix_requested ? "Fix requested" : `Ask ${builderLabel} to fix`}</button>}
          {linked && pr.base === "main" && failed && !pending && <button disabled={busy || !reviewed || flow!.fix_requested} onClick={() => void run(() => actOnWorkflow(backend, pr.roomId!, fixAction, flow!, pr.number))}>
            {flow!.fix_requested ? "Fix requested" : `Ask ${builderLabel} to fix`}
          </button>}
          {(linked || pr.viewerIsAuthor) && <GitMergeControls phase={linked ? flow!.phase : undefined}
            label={pr.base === "main" ? "Merge to main" : "Merge to " + pr.base}
            mergeDisabled={pr.base !== "main" || !linked || busy || failed || !!gitBlocked || !reviewed} cancelDisabled={busy || !current}
            onMerge={() => void run(() => actOnWorkflow(backend, pr.roomId!, "merge_ready", flow!, pr.number))}
            onCancel={() => void run(() => actOnWorkflow(backend, pr.roomId!, "cancel_merge", flow!, pr.number))} />}
          {!pr.viewerIsAuthor && <ReviewActionButton className={linked && !gitBlocked ? "secondary" : "primary"} disabled={busy || !reviewed} onClick={() => void submit("APPROVE")}>Approve</ReviewActionButton>}
        </>}
      </div>
      {[...requests, ...optimistic].map((request, index) => <div className="cr-review-receipt" key={index}>
        <span>{request.status === "passed" ? "Review passed" : "Asked"} · {request.reviewerName}</span>
        {onOpenRoom && <button onClick={() => onOpenRoom(request.roomId)}>Open thread ↗</button>}
      </div>)}
      {linked && pr.base !== "main" && <small>Deck’s merge workflow targets main. Open this PR on GitHub to merge into {pr.base}.</small>}
      {!linked && pr.viewerIsAuthor && <small>In-app merge requires a Deck thread linked to this PR revision.</small>}
      {linked && !pending && pr.checks !== "passed" && <small>Merge requires passing checks. Current checks: {pr.checks}.</small>}
      {linked && failed && flow!.detail && <details><summary>Show workflow details</summary><pre>{flow!.detail}</pre></details>}
      {pending && <small>{flow?.detail.split("\n")[0]}</small>}
      <div role="status">{status}</div>
    </footer>
  </>;
}
