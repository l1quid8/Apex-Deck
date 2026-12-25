// What Alfred puts in the chat: the brief, approvals, watches and proposed changes.
import { useEffect, useRef, useState } from "react";
import { Avatar } from "../../Avatar.tsx";
import { Check, ChevronRight } from "../../phone/icons";
import { AGENTS, MAC_NAME } from "../host.ts";
import { Button } from "../kit.tsx";
import { ASK_MENU, offline, useSettings } from "../useAlfred.tsx";
import { ATTENTION, answer, approve, decide, decline, nav, newestBrief, openThread, reopen, setWatch, useHome, type Need, type Who, type Work } from "./home.ts";
import "./home.css";

/** Running work moves in Alfred's own pixel pattern. Always next to words. */
export const Mark = ({ kind }: { kind: "done" | "run" }) => kind === "done" ? <span className="al-mark is-check" aria-hidden="true"><Check size={15} /></span> : <span className="al-mark" aria-hidden="true">{[...Array(9)].map((_, i) => <i key={i} data-on={i !== 4 || undefined} style={{ animationDelay: `${[0, 1, 2, 7, 8, 3, 6, 5, 4][i] * 0.15}s` }} />)}</span>;
const look = (who: Who) => (AGENTS as unknown as { display_name: string; look: { seed: string; color: string } }[]).find((a) => a.display_name === who)!.look;

function NeedCard({ need: n }: { need: Need }) {
  const s = useSettings(), [changing, setChanging] = useState(false), [words, setWords] = useState("");
  const box = useRef<HTMLDivElement>(null), move = useRef<string | null>(null);
  useEffect(() => { const to = move.current; move.current = null; if (to) box.current?.querySelector<HTMLElement>(to)?.focus(); });
  if (n.done) return <div className="al-need is-done" ref={box}><Mark kind="done" /><p tabIndex={-1} className="al-need-result"><strong>{n.title}</strong>{n.done.text}</p>{n.done.undo && <Button kind="quiet" onClick={() => { move.current = "button"; reopen(n); }} label={`Undo your answer: ${n.title}`}>Undo</Button>}</div>;
  const act = (fn: () => void) => () => { move.current = ".al-need-result"; fn(); };
  // Say why it is asking, so the Access setting and the list explain themselves.
  const listed = s.askBefore.find((a) => a.id === (n.id === "delete" ? "delete" : "send"));
  const why = s.access === "read" ? `${s.name} is Read only, so only you can answer.` : listed ? `“${listed.label}” is on your Always ask list.` : `Access is ${s.access === "full" ? "Full access, but this can't be undone" : "Ask first"}.`;
  return <div className="al-need" role="group" aria-label={n.title} ref={box}>
    <div className="al-need-head"><Avatar seed={look(n.who).seed} color={look(n.who).color} size="sm" /><div><h4>{n.title}</h4><button type="button" className="al-from" onClick={() => openThread(n.thread)}>{n.thread}, {n.project}</button></div></div>
    <p>{n.advice}</p>
    {n.facts && <details className="al-need-facts"><summary>What happens</summary><ul>{n.facts.map((f) => <li key={f}>{f}</li>)}</ul>{n.command && <code>{n.command}</code>}</details>}
    {changing ? <form className="al-need-change" onSubmit={(e) => { e.preventDefault(); if (words.trim()) act(() => { answer(n, words.trim()); setChanging(false); })(); }}
      onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); move.current = "[data-change]"; setChanging(false); } }}>
      <label>What should {n.who} do instead?<textarea rows={2} value={words} onChange={(e) => setWords(e.target.value)} /></label>
      <div className="al-need-actions"><Button type="submit" kind="main" disabled={!words.trim()}>Send to {n.who}</Button><Button onClick={() => { move.current = "[data-change] button"; setChanging(false); }}>Back</Button></div>
    </form> : <>
      <div className="al-need-actions">
        {n.kind === "approval" ? <><Button kind={n.id === "delete" ? "danger" : "main"} onClick={act(() => approve(n))}>{n.yes}</Button><span data-change><Button onClick={() => { move.current = "textarea"; setChanging(true); }}>Change it</Button></span><Button onClick={act(() => decline(n))}>Decline</Button></>
          : <>{n.options!.map((o, i) => <Button key={o} kind={i ? undefined : "main"} onClick={act(() => answer(n, o))}>{o}</Button>)}<span data-change><Button onClick={() => { move.current = "textarea"; setChanging(true); }}>Something else</Button></span></>}
      </div>
      {n.kind === "approval" && <small className="al-need-why">{why}</small>}
    </>}
  </div>;
}

const Rows = ({ title, items, kind }: { title: string; items: Work[]; kind: "done" | "run" }) => {
  const [all, setAll] = useState(false), shown = all ? items : items.slice(0, 3);
  return items.length > 0 && <section className="al-work" aria-label={title}>
    <h4>{title}</h4>
    {shown.map((w) => <button type="button" key={w.id} className="al-work-row" onClick={() => openThread(w.thread)}>
      <Mark kind={kind} /><span className="al-work-text"><span>{w.title}</span><small>{w.who ? `${w.who} in ${w.project}` : w.project}</small></span><small className="al-work-when">{w.when}</small><ChevronRight size={15} />
    </button>)}
    {items.length > shown.length && <button type="button" className="al-more" onClick={() => setAll(true)}>Show {items.length - shown.length} more</button>}
  </section>;
};
const hello = () => { const h = new Date().getHours(); return h < 5 ? "Hello" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening"; };
const COUNT = ["Nothing needs you right now.", "One thing needs you.", "Two things need you.", "Three things need you."];

function Brief({ id }: { id: string }) {
  const h = useHome(), open = h.needs.filter((n) => !n.done).length, watching = h.watches.filter((w) => w.on).length;
  const box = useRef<HTMLDivElement>(null);
  // Open at the top of the brief, where the things that need you are.
  useEffect(() => {
    const show = () => {
      const scroller = box.current?.closest<HTMLElement>(".apex-agent-tabpanel"), row = box.current?.closest<HTMLElement>(".apex-agent-message-row");
      if (!scroller || !row) return;
      scroller.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
      const head = document.querySelector<HTMLElement>(".alfred-dot-header")?.offsetHeight;
      scroller.scrollTop += row.getBoundingClientRect().top - scroller.getBoundingClientRect().top - (head ? head + 44 : 20);
    };
    const timers = [60, 250, 600].map((ms) => setTimeout(show, ms));
    return () => timers.forEach(clearTimeout);
  }, []);
  if (id !== newestBrief()) return <p className="al-old-brief">A brief was here. The newest one is below.</p>;
  return <div className="al-brief" ref={box}>
    <h3>{hello()}. {COUNT[open]}</h3>
    {offline && <p className="al-offline" role="status">{MAC_NAME} is offline. This is from before it went offline, and you can answer when it is back.</p>}
    <div className="al-needs">{h.needs.map((n) => <NeedCard key={n.id} need={n} />)}</div>
    <Rows title="Finished" items={h.finished} kind="done" />
    <Rows title="Running now" items={h.running} kind="run" />
    <p className="al-brief-more"><button type="button" onClick={() => nav.open("watches")}>Watching {watching} {watching === 1 ? "thing" : "things"}</button><button type="button" onClick={() => nav.open("actions")}>Recent actions</button></p>
  </div>;
}

/** A new card is taller than the line of text the chat expects, so bring all of it into view. */
function useWhole() {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => { const timers = [50, 200, 450].map((ms) => setTimeout(() => { const s = box.current?.closest<HTMLElement>(".apex-agent-tabpanel"); if (s) s.scrollTop = s.scrollHeight; }, ms)); return () => timers.forEach(clearTimeout); }, []);
  return box;
}
function WatchNote({ id }: { id: string }) {
  const box = useWhole(), w = useHome().watches.find((x) => x.id === id); if (!w) return null;
  return <div className="al-note-card" ref={box}>
    <p>{w.on ? "I'm on it. I only read while I watch, so this needs no approval." : "Stopped. I won't check this anymore."}</p>
    <div className="al-need"><h4>{w.title}</h4><p>{w.note}</p><div className="al-need-actions"><Button onClick={() => setWatch(id, !w.on)}>{w.on ? "Stop watching" : "Watch again"}</Button><Button kind="quiet" onClick={() => nav.open("watches")}>See all watches</Button></div></div>
  </div>;
}
function ProposalNote({ id }: { id: string }) {
  const s = useSettings(), p = useHome().proposals.find((x) => x.id === id), box = useWhole(), had = useRef(false);
  useEffect(() => { if (had.current) { had.current = false; box.current?.querySelector<HTMLElement>(".al-need-result")?.focus(); } });
  if (!p) return null;
  const item = ASK_MENU.find((x) => x.id === p.item), to = ATTENTION.find((a) => a.id === p.attention);
  const already = p.kind === "rule" && !p.answer && s.askBefore.some((a) => a.id === p.item);
  const pick = (yes: boolean) => () => { had.current = true; decide(p, yes); };
  const title = p.kind === "rule" ? `Always ask before: ${item!.label.toLowerCase()}` : p.kind === "preference" ? `Try to check before: ${p.words.toLowerCase()}` : `When to write to you: ${to!.label}`;
  const note = p.kind === "rule" ? "Deck enforces this in every thread, even with Full access." : p.kind === "preference" ? "Deck has no lock this specific, so this is a preference. I can miss one." : "You can change it back any time in Settings.";
  return <div className="al-note-card" ref={box}>
    <p>{already ? "That's already locked in." : p.kind === "rule" ? "I can lock that in." : p.kind === "preference" ? "I can keep that in mind, but it won't be a lock." : "I can change how often I write to you."}</p>
    {p.answer ? <div className="al-need is-done"><Mark kind="done" /><p tabIndex={-1} className="al-need-result"><strong>{title}</strong>{p.answer === "yes" ? "Saved." : "Not saved."}</p>{p.answer === "yes" && <Button kind="quiet" onClick={() => nav.open("settings")}>Open Settings</Button>}</div>
      : <div className="al-need"><h4>{title}</h4><p>{note}</p>{!already && <div className="al-need-actions"><Button kind="main" onClick={pick(true)}>{p.kind === "rule" ? "Lock it in" : p.kind === "preference" ? "Save as a preference" : "Change it"}</Button><Button onClick={pick(false)}>Not now</Button></div>}</div>}
  </div>;
}
/** Which messages Alfred draws as something richer than text. */
export const isRich = (id: string) => /^(brief|watch-|own-)/.test(id);
export const Rich = ({ id }: { id: string }) => <div className="al-home" data-offline={offline || undefined}>{id.startsWith("brief") ? <Brief id={id} /> : id.startsWith("watch-") ? <WatchNote id={id} /> : <ProposalNote id={id} />}</div>;
