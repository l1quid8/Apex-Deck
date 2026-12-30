// The brief in the chat: what needs you, what finished and what is running, each opening its thread.
// It never takes an answer: Alfred's own questions are answered by replying in the chat, an agent's in its thread.
import { useEffect, useRef, useState, type RefObject } from "react";
import { reviewAgain } from "../../assistantConversation.ts";
import type { AlfredHomeNeed, AlfredHomeWork, PersonalLane, PersonalMessage } from "../../personalAssistant.ts";
import { Check, ChevronRight, X } from "../../phone/icons";
import { Button } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import { ago, useAlfredHome } from "./homeData.ts";
import "./home.css";

type Kind = "needs" | "done" | "failed" | "run";
/** Running work moves in the assistant's own pixel pattern. Always next to words. */
const Mark = ({ kind }: { kind: Kind }) => kind === "run"
  ? <span className="al-mark" data-kind="run" aria-hidden="true">{[0, 1, 2, 7, 8, 3, 6, 5, 4].map((step, i) => <i key={i} data-on={i !== 4 || undefined} style={{ animationDelay: `${step * 0.15}s` }} />)}</span>
  : <span className={`al-mark is-${kind}`} aria-hidden="true">{kind === "done" ? <Check size={15} /> : kind === "failed" && <X size={15} />}</span>;

const placed = new Set<string>();
/** Brings the newest card into view, once, and never after the reader has taken over. */
function useInView(box: RefObject<HTMLDivElement | null>, id: string, ready: boolean) {
  useEffect(() => {
    const scroller = box.current?.closest<HTMLElement>(".apex-agent-tabpanel"), row = box.current?.closest<HTMLElement>(".apex-agent-message-row");
    if (!ready || !scroller || !row || placed.has(id)) return;
    let taken = false;
    const take = (event: Event) => { if (event.isTrusted) taken = true; };
    const events = ["wheel", "touchstart", "pointerdown", "keydown"];
    events.forEach(name => scroller.addEventListener(name, take, { passive: true }));
    const place = () => {
      const active = document.activeElement as (HTMLElement & { value?: string }) | null;
      const typing = !!active?.matches("textarea,input,[contenteditable=true]") && !!(active.value ?? active.textContent)?.trim();
      const newest = [...scroller.querySelectorAll(".apex-agent-message-row")].at(-1) === row;
      if (taken || typing || !newest || scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > row.offsetHeight + 60) return;
      // The phone chat stays pinned to the end unless a scroll looks like the reader's.
      scroller.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
      const head = document.querySelector<HTMLElement>(".alfred-dot-header")?.offsetHeight, top = head ? head + 44 : 20;
      // A short card can't scroll this far, so the chat just stays at its end.
      scroller.scrollTop += row.getBoundingClientRect().top - scroller.getBoundingClientRect().top - top;
    };
    const timers = [60, 250, 600].map(ms => setTimeout(() => { place(); if (ms === 600) placed.add(id); }, ms));
    return () => { timers.forEach(clearTimeout); events.forEach(name => scroller.removeEventListener(name, take)); };
  }, [id, ready]);
}

/** One line of the brief. Without a thread there is nowhere to go, so it is only words. */
type Item = { key: string; thread: string | null; kind: Kind; title: string; note: string; now?: string | null; at: number };
function Rows({ title, items, few = 3 }: { title: string; items: Item[]; few?: number }) {
  const { openThread } = useAlfred(), [all, setAll] = useState(false), shown = all ? items : items.slice(0, few);
  const box = useRef<HTMLElement>(null);
  // "Show more" goes away once tapped, so the keyboard moves on to the first row it added.
  useEffect(() => { if (all) box.current?.querySelectorAll<HTMLElement>(".al-work-row")[few]?.focus({ preventScroll: true }); }, [all]);
  // Times tick every minute, so keep them from being read out.
  return items.length === 0 ? null : <section className="al-work" aria-label={title} aria-live="off" ref={box}>
    <h4>{title}</h4>
    {shown.map(({ key, thread, kind, title, note, now, at }) => {
      const words = <>
        <Mark kind={kind} />
        <span className="al-work-text"><span>{title}</span>{note && <small>{note}</small>}{now && <small>{now}</small>}</span>
        <small className="al-work-when">{ago(at)}</small>
      </>;
      return thread ? <button type="button" key={key} className="al-work-row" onClick={() => openThread(thread)}>{words}<ChevronRight size={15} /></button>
        : <div key={key} className="al-work-row">{words}</div>;
    })}
    {items.length > shown.length && <button type="button" className="al-more" onClick={() => setAll(true)}>Show {items.length - shown.length} more</button>}
  </section>;
}

const list = (names: string[]) => names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : names[0] ?? "";
const fromWork = (work: AlfredHomeWork, kind: Kind): Item => ({
  key: work.threadId, thread: work.threadId, kind: work.failed ? "failed" : kind, title: work.title, now: work.now, at: work.at,
  note: [[list(work.who), work.projectName].filter(Boolean).join(" in "), work.failed ? "Did not finish" : work.progress ? `${work.progress[0]} of ${work.progress[1]} done` : ""].filter(Boolean).join(" · "),
});
function fromNeed(need: AlfredHomeNeed, lane: PersonalLane): Item {
  const item = { key: need.id, thread: need.threadId, kind: "needs", at: need.since } as const;
  if (need.from === "waiting") return { ...item, title: need.threadTitle, note: need.why };
  if (need.from === "thread") return { ...item, title: need.need.title, note: `${need.need.who} in ${[need.threadTitle, need.projectName].filter(Boolean).join(", ")}` };
  // Alfred's own question is answered here, so its row must not lead away to the thread it is about.
  return { ...item, thread: null, title: need.title, note: `${need.decisionKind === "handOff" ? "Only you can do this step." : "I need your OK."} ${reviewAgain(lane)}` };
}

const hello = () => { const hour = new Date().getHours(); return hour < 5 ? "Hello" : hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening"; };
const needing = (n: number) => n === 1 ? "One thing needs you." : n ? `${["Two", "Three"][n - 2] ?? n} things need you.` : "Nothing needs you right now.";

/** The newest brief shows how things stand now, not how they stood when it was posted. */
export function Brief({ message }: { message: PersonalMessage }) {
  const { lane, machineName, offline } = useAlfred(), { home, error, refresh } = useAlfredHome();
  const box = useRef<HTMLDivElement>(null);
  useInView(box, message.id, !!home);
  const problem = (words: string) => <div className="al-problem" role="status"><span>{words}</span><Button kind="quiet" onClick={() => refresh()}>Try again</Button></div>;
  if (!home) return <div className="al-home al-brief" ref={box}><p className="al-text">{message.text}</p>{error && !offline && problem("Couldn't load the latest.")}</div>;
  const needs = [
    ...home.needs.map(need => fromNeed(need, lane)),
    ...(home.jobs ?? []).filter(job => job.needsYou && !job.listedInNeeds).map((job): Item => ({ key: `job:${job.id}`, thread: job.thread, kind: "needs", title: job.title, note: job.status, at: job.at })),
  ];
  // A thread that finished and waits for your review is one thing, not two.
  const waiting = new Set(needs.map(item => item.thread)), others = (work: AlfredHomeWork[], kind: Kind) => work.filter(item => !waiting.has(item.threadId)).map(item => fromWork(item, kind));
  return <div className="al-home al-brief" ref={box}>
    <h3>{hello()}. {needing(needs.length + (home.activity?.needsYou ?? 0))}</h3>
    {offline ? <p className="al-offline" role="status">{machineName} is offline. This is from before it went offline.</p> : error && problem("Couldn't refresh. This may be out of date.")}
    {home.activity && <p className="al-text">{home.activity.text}</p>}
    <Rows title="Needs you" items={needs} few={needs.length} />
    <Rows title="Finished" items={others(home.finished, "done")} />
    <Rows title="Running now" items={others(home.running, "run")} />
  </div>;
}
