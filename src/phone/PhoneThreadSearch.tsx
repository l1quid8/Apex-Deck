import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  createSearch, emptyView, GROUP_LABEL, machineLine, parseQuery, plainSnippetParts, searchSpeaker, showMoreLabel, shownRows,
  type GroupKind, type MergedHit,
} from "../globalSearch";
import type { HostCommandArgs } from "../daemon/requests";
import { getSpeech } from "../personalSpeech";
import type { PhoneHost } from "../phoneBackend";

interface Props {
  hosts: PhoneHost[];
  children: ReactNode;
  covered: boolean;
  voiceBusy?: boolean;
  onOpen: (hit: MergedHit) => void;
  renderSections?: (query: string) => { count: number; content: ReactNode };
}

export function PhoneThreadSearch({ hosts, children, covered, voiceBusy, onOpen, renderSections }: Props) {
  const [text, setText] = useState("");
  const [view, setView] = useState(emptyView);
  const [expanded, setExpanded] = useState<ReadonlySet<GroupKind>>(new Set());
  const sources = useRef(hosts);
  sources.current = hosts;
  const [control] = useState(() => createSearch({
    machines: () => sources.current.map(({ machine, connection }) => ({
      id: machine.id, name: machine.name, offline: connection?.get().status.kind !== "connected",
    })),
    portOf(id) {
      const host = sources.current.find(({ machine }) => machine.id === id);
      return host ? {
        supports: capability => Boolean(host.supports?.(capability)),
        call: (cmd, args) => host.backend.call(...[cmd, args] as HostCommandArgs<"search" | "search_open" | "search_cancel">),
      } : null;
    },
    settings: () => [],
    onView: setView,
  }));
  const connectionKey = JSON.stringify(hosts.map(({ machine, connection }) => [machine.id, connection?.get().status.kind ?? "connected"]));
  useEffect(() => {
    setExpanded(new Set());
    control.setQuery(text, { kinds: ["thread", "message"], settings: false });
  }, [control, connectionKey, text]);
  useEffect(() => () => control.close(), [control]);

  const [speech] = useState(getSpeech);
  const [listening, setListening] = useState(false);
  const [speechError, setSpeechError] = useState("");
  const dictation = useRef<AbortController | null>(null);
  const stopDictation = () => {
    dictation.current?.abort();
    dictation.current = null;
    setListening(false);
  };
  useEffect(() => {
    if (covered || voiceBusy) stopDictation();
    return () => { dictation.current?.abort(); dictation.current = null; };
  }, [covered, voiceBusy]);

  async function dictate() {
    if (dictation.current) { stopDictation(); return; }
    const request = new AbortController();
    dictation.current = request;
    setSpeechError("");
    setListening(true);
    try {
      const result = await speech.listen(partial => { if (!request.signal.aborted && partial.trim()) setText(partial); }, request.signal);
      if (result.trim() && !request.signal.aborted) setText(result);
    } catch (error) {
      if (!request.signal.aborted) setSpeechError(error instanceof Error ? error.message : String(error));
    } finally {
      if (dictation.current === request) { dictation.current = null; setListening(false); }
    }
  }

  const query = text.trim();
  const sections = query && renderSections ? renderSections(query) : null;
  const hasSectionMatches = (sections?.count ?? 0) > 0;
  const valid = parseQuery(query) !== null;
  const current = valid && view.query === query;
  const searching = valid && (!current || view.machines.some(machine => machine.state === "searching"));
  const noHits = current && !searching && view.groups.length === 0 && view.machines.some(machine => machine.state === "ok");
  const field = useRef<HTMLInputElement>(null);
  return <>
    <form role="search" className="ph-more-search" onSubmit={event => { event.preventDefault(); field.current?.blur(); }}>
      <label>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true"><circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/></svg>
        <input ref={field} type="search" enterKeyHint="search" maxLength={200} aria-label="Search threads and messages" placeholder={listening ? "Listening…" : "Search"}
          value={text} onChange={event => { stopDictation(); setSpeechError(""); setText(event.target.value); }} />
      </label>
      {speech.canListen && <button type="button" className="ph-more-mic" disabled={voiceBusy} aria-pressed={listening}
        aria-label={listening ? "Stop dictation" : "Dictate search"} onClick={() => void dictate()}>
        {listening
          ? <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true"><rect x="6.5" y="6.5" width="11" height="11" rx="2.5" fill="currentColor"/></svg>
          : <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/></svg>}
      </button>}
    </form>
    {speechError && <p className="ph-more-status ph-more-speech-error" role="alert">{speechError}</p>}
    <div className="ph-more-body">
      {!query ? children : <>
        {hasSectionMatches && sections?.content}
        {(!hasSectionMatches || valid) && <p className="ph-more-status" role="status">{!valid ? "Enter at least two characters to search." : !hosts.length
          ? (hasSectionMatches ? "" : "Pair a machine to search its threads and messages.") : searching ? "Searching…" : noHits && !hasSectionMatches ? `No matches for “${query}”.` : ""}</p>}
        {current && <>
          {view.groups.map(group => {
            const shown = shownRows(group, expanded);
            return <section key={group.kind} className="ph-more-results" aria-label={GROUP_LABEL[group.kind]}>
              <h2>{GROUP_LABEL[group.kind]}</h2>
              {shown.map(hit => <button type="button" className="ph-more-hit" key={hit.key} onClick={() => onOpen(hit)}>
                <strong>{plainSnippetParts(hit.snippet || hit.title, hit.ranges).map((part, index) => part.hit ? <mark key={index}>{part.text}</mark> : part.text)}</strong>
                <small>{[hit.target.type === "message" && (hit.roomTitle || "Untitled thread"), hit.target.type === "message" && searchSpeaker(hit.target.speaker), hit.machineName].filter(Boolean).join(" · ")}</small>
              </button>)}
              {!expanded.has(group.kind) && group.total > shown.length && <button type="button" className="ph-more-link" onClick={() => {
                setExpanded(previous => new Set(previous).add(group.kind)); control.expand(group.kind);
              }}>{showMoreLabel(group)}</button>}
            </section>;
          })}
          {view.machines.map(machine => {
            const line = machineLine(machine);
            return line && <p className="ph-more-status" key={machine.id}>{line} <button type="button" className="ph-more-link" onClick={() => control.retry(machine.id)}>Retry</button></p>;
          })}
          {view.notes.map(note => <p className="ph-more-status" key={note}>{note}</p>)}
        </>}
      </>}
    </div>
  </>;
}
