import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { ChatEntry } from "./chatCatalog";
import type { Message, RoomState } from "./types";
import { grouped } from "./threadTopics";

export type HistoryLoader = (hostId: string, id: string) => Promise<RoomState>;

export function topicRows<T extends { id: string; title: string }>(
  rows: T[], lookup: (item: T) => ChatEntry | null | undefined, load: HistoryLoader,
  render: (item: T) => ReactNode, open: (item: T) => void,
) {
  return grouped(rows, lookup).map(group => {
    const first = group[0];
    if (group.length === 1) return render(first);
    const sources = group.map(item => lookup(item)!);
    return <TopicHistory key={JSON.stringify([sources[0].hostId, first.id])} sources={sources}
      load={load} open={row => open(group.find(item => item.id === row.id)!)} />;
  });
}

function TopicHistory({sources, load, open}: {sources: ChatEntry[]; load: HistoryLoader; open(row: ChatEntry): void}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [shown, show] = useState(false);
  const [results, setResults] = useState<Map<string, Message[] | null>>(new Map());
  const identity = JSON.stringify(sources.map(s => [s.hostId, s.id, s.updatedAt]));
  useEffect(() => {
    if (!shown) return;
    dialog.current?.showModal();
    let cancelled = false;
    setResults(new Map());
    void (async () => {
      for (const row of sources) {
        let messages = null;
        try { messages = (await load(row.hostId, row.id)).snapshot.transcript; }
        catch { /* Keep each original available even when one read fails. */ }
        if (cancelled) return;
        const data = messages;
        setResults(previous => new Map(previous).set(row.id, data));
      }
    })();
    return () => { cancelled = true; };
  }, [shown, identity]);

  const title = sources[0].title;
  return <>
    <button type="button" onClick={() => show(true)} style={{display:"flex", alignItems:"center", gap:8, width:"100%", padding:"9px 12px", color:"inherit", background:"transparent", border:0, cursor:"pointer", font:"inherit"}}>
      <span style={{whiteSpace:"nowrap", overflow:"hidden", textOverflow:"ellipsis"}}>{title}</span>
      <small style={{marginLeft:"auto", whiteSpace:"nowrap"}}>{sources.length} histories ?</small>
    </button>
    {shown && createPortal(<dialog ref={dialog} aria-label={title} onClose={() => show(false)}
      style={{width:"min(680px,92vw)", maxHeight:"82dvh", border:"1px solid #8886", borderRadius:16, padding:18, background:"Canvas", color:"CanvasText", colorScheme:"light dark"}}>
      <button style={{float:"right"}} onClick={() => dialog.current?.close()}>Close</button>
      <strong>{title}</strong>
      <p>Combined history ? Choose an original to reply or rename it to separate it.</p>
      {sources.map((row, i) => <div key={row.id} style={{marginBottom:8}}>
        <button onClick={() => { dialog.current?.close(); open(row); }}>Open #{i+1} ? {row.bots.map(b => b.name).join(", ")} ? {row.updatedAt ? new Date(row.updatedAt).toLocaleString() : row.id}</button>
        {!results.has(row.id) ? " Loading?" : !results.get(row.id) ? " History unavailable" : ""}
      </div>)}
      {sources.flatMap((row,i) => (results.get(row.id) ?? []).map(message => ({message,i})))
        .sort((a,b) => (a.message.at ?? 0) - (b.message.at ?? 0))
        .map(({message:m, i}) => <article key={i+"-"+m.seq} style={{borderTop:"1px solid #8885", paddingBlock:12, overflowWrap:"anywhere"}}>
          <small>#{i+1} ? {m.speaker.kind === "human" ? "You" : m.speaker.id} {m.at && new Date(m.at).toLocaleString()}</small>
          <div style={{whiteSpace:"pre-wrap", userSelect:"text"}}>{m.text}</div>
        </article>)}
    </dialog>, document.body)}
  </>;
}
