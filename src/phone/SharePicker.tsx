// "Send to": chooses where content shared from another iOS app lands in Apex Deck.
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { ComposerAttachment } from "./ComposerPanel";
import { isImage } from "../attachments.ts";
import { ageWords } from "../sidebarModel";
import type { Pane, Workspace } from "../types";
import { ChevronRight, Paperclip, Plus, SectionThread } from "./icons";
import { DOT_WORDS, recentFirst, type ThreadState } from "./threadListRules";
import type { SharedNote } from "./shareInbox";
import "./share-picker.css";

export { joinNote, type SharedNote } from "./shareInbox";

/** A picture's object URL for an <img>, revoked when it leaves the screen. */
function usePicture(file: ComposerAttachment | undefined) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    if (!file || !isImage(file.name)) { setUrl(""); return; }
    const made = URL.createObjectURL(new Blob([file.bytes as BlobPart], { type: file.type || "image/png" }));
    setUrl(made);
    return () => URL.revokeObjectURL(made);
  }, [file]);
  return url;
}

/** Files waiting in a thread's composer box: pictures as thumbnails, anything else by name. */
export function DraftFiles({ files, onRemove }: { files: ComposerAttachment[]; onRemove(id: string): void }) {
  return <div className="attachments ph-draft-files">{files.map((file) => <DraftFile key={file.id} file={file} onRemove={onRemove} />)}</div>;
}

function DraftFile({ file, onRemove }: { file: ComposerAttachment; onRemove(id: string): void }) {
  const url = usePicture(file);
  return (
    <div className="attachment">
      {url ? <img src={url} alt={file.name} /> : <span className="attachment-name">{file.name}</span>}
      <button type="button" className="attachment-remove" aria-label={`Remove ${file.name}`} onClick={() => onRemove(file.id)}>×</button>
    </div>
  );
}

/** Scrolls the sheet so what a row just opened is on screen. The row itself never leaves the top. */
function reveal(row: HTMLElement | null, opened: HTMLElement | null, smooth: boolean) {
  const body = row?.closest(".ph-sheet-body");
  if (!row || !body || !opened) return;
  const view = body.getBoundingClientRect();
  const down = Math.min(row.getBoundingClientRect().top - view.top, opened.getBoundingClientRect().bottom - view.bottom);
  if (down > 0) body.scrollBy({ top: down, behavior: smooth && !matchMedia("(prefers-reduced-motion: reduce)").matches ? "smooth" : "auto" });
}

const OPEN_KEY = "apex-deck.phone.share-threads.v1";
const readOpen = () => { try { return localStorage.getItem(OPEN_KEY) === "1"; } catch { return false; } };

export function SharePicker(props: {
  note: SharedNote;
  alfred: { name: string; avatar: ReactNode; detail: string; ready: boolean };
  /** Where a new thread starts, or the reason it can't. */
  fresh: { detail: string; ready: boolean };
  threads: Pane[];
  workspaceOf(pane: Pane): Workspace | undefined;
  hostOf(pane: Pane): string;
  hostName(id: string): string;
  stateOf(pane: Pane): ThreadState;
  machineIcon(hostId: string, size?: number): ReactNode;
  now: number;
  onAlfred(): void;
  onNew(): void;
  onThread(pane: Pane): void;
}) {
  const [open, setOpen] = useState(readOpen);
  const [more, setMore] = useState(false);
  const [query, setQuery] = useState("");
  const recent = useMemo(() => recentFirst(props.threads, props.stateOf, (pane) => pane.activeAt ?? 0), [props.threads, props.stateOf]);
  const idle = useMemo(
    () => props.threads.filter((pane) => !recent.includes(pane)).sort((a, b) => (b.activeAt ?? 0) - (a.activeAt ?? 0)),
    [props.threads, recent],
  );
  const words = query.trim().toLowerCase();
  const found = !words
    ? idle
    : [...recent, ...idle].filter((pane) => `${pane.title} ${props.workspaceOf(pane)?.name ?? ""} ${props.hostName(props.hostOf(pane))}`.toLowerCase().includes(words));
  const picture = usePicture(props.note.files.find((file) => isImage(file.name)));
  const extra = props.note.files.length - 1;
  const foldRow = useRef<HTMLButtonElement>(null);
  const moreRow = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const show = (row: typeof foldRow, smooth = true) => requestAnimationFrame(() => reveal(row.current, list.current, smooth));
  const toggle = () => {
    setOpen((now) => {
      try { localStorage.setItem(OPEN_KEY, now ? "0" : "1"); } catch { /* Lasts for this session. */ }
      return !now;
    });
    show(foldRow);
  };
  // The keyboard shrinks the sheet; keep the search box above it.
  useEffect(() => {
    const body = more && open ? moreRow.current?.closest(".ph-sheet-body") : null;
    if (!body || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(() => {
      if (document.activeElement === search.current) reveal(moreRow.current, list.current, false);
    });
    watch.observe(body);
    return () => watch.disconnect();
  }, [more, open]);

  const row = (pane: Pane) => {
    const state = props.stateOf(pane);
    const hostId = props.hostOf(pane);
    return (
      <button key={`${hostId}:${pane.id}`} type="button" className="ph-tl-thread" onClick={() => props.onThread(pane)}>
        {state.dot && <i className={`ph-tl-dot ${state.dot}`} {...(state.words ? { "aria-hidden": true } : { role: "img", "aria-label": DOT_WORDS[state.dot] })} />}
        <span className="ph-tl-l1"><span className={`ph-tl-name${pane.unread ? " unread" : ""}`}>{pane.title}</span><span className="ph-tl-age">{pane.activeAt ? ageWords(props.now - pane.activeAt) : "New"}</span></span>
        <span className="ph-tl-l2">
          {state.words && <><span className={`ph-tl-${state.tone}`}>{state.words}</span><span>in</span></>}
          {hostId !== "local" && props.machineIcon(hostId, 12)}
          <span className="ph-tl-where">{props.workspaceOf(pane)?.name ?? ""}</span>
        </span>
      </button>
    );
  };

  return (
    <>
      <div className="ph-share-note">
        {picture && <span className="ph-share-picture"><img src={picture} alt="Shared picture" />{extra > 0 && <b>+{extra}</b>}</span>}
        {!picture && props.note.files.length > 0 && <span className="ph-share-file"><Paperclip size={18} /></span>}
        <p>{props.note.text || (props.note.files.length === 1 ? props.note.files[0].name : `${props.note.files.length} files`)}</p>
      </div>
      {props.note.warnings && props.note.warnings.length > 0 && (
        <p className="ph-share-warn" role="status">{props.note.warnings.join(" ")}</p>
      )}
      <div className="ph-list ph-share">
        <button type="button" className="ph-srow" disabled={!props.alfred.ready} onClick={props.onAlfred}>
          <span className="ph-srow-icon">{props.alfred.avatar}</span>
          <span className="ph-grow"><strong>{props.alfred.name}</strong><small>{props.alfred.detail}</small></span>
        </button>
        <button type="button" className="ph-srow" disabled={!props.fresh.ready} onClick={props.onNew}>
          <span className="ph-srow-icon"><Plus size={22} /></span>
          <span className="ph-grow"><strong>New thread</strong><small>{props.fresh.detail}</small></span>
        </button>
        {props.threads.length > 0 && <>
          <button ref={foldRow} type="button" className="ph-srow ph-share-fold" aria-expanded={open} onClick={toggle}>
            <span className="ph-srow-icon"><SectionThread size={20} /></span>
            <span className="ph-grow"><strong>Existing thread</strong></span><ChevronRight size={15} />
          </button>
          {open && <div ref={list} className="ph-share-threads">
            {recent.map(row)}
            {idle.length > 0 && <>
              <button ref={moreRow} type="button" className="ph-tl-p ph-tl-section" aria-expanded={more} onClick={() => { setMore((now) => !now); show(moreRow); }}>
                <span className="ph-tl-pname">More</span>
                <span className="ph-tl-count" aria-label={`${idle.length} idle ${idle.length === 1 ? "thread" : "threads"}`}>{idle.length}</span>
                <span className="ph-tl-chev"><ChevronRight size={15} /></span>
              </button>
              {more && <>
                <input ref={search} className="ph-search" type="search" placeholder="Search threads…" aria-label="Search threads" value={query} onChange={(event) => { setQuery(event.target.value); show(moreRow, false); }} />
                <div className={`ph-share-found${words ? " searching" : ""}`}>
                  {found.map(row)}
                  {found.length === 0 && <p className="ph-share-none">No threads match.</p>}
                </div>
              </>}
            </>}
          </div>}
        </>}
      </div>
    </>
  );
}
