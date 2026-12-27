// What the assistant puts in the chat as a card: the brief, a watch, or a proposed change.
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { AlfredCard, AlfredHomeNeed, AlfredHomeWork, PersonalMessage } from "../../personalAssistant.ts";
import { Check, ChevronRight, X } from "../../phone/icons";
import { Button, Confirm } from "../kit.tsx";
import { ATTENTION, askLabel, useAlfred } from "../useAlfred.tsx";
import { ago, useAlfredHome, useNeedActions } from "./homeData.ts";
import "./home.css";

type Proposal = Extract<AlfredCard, { kind: "proposal" }>["proposal"];
type Question = { question: string; multi_select?: boolean; options?: { label: string; description?: string }[] };

/** Running work moves in the assistant's own pixel pattern. Always next to words. */
const Mark = ({ kind }: { kind: "done" | "run" | "failed" }) => kind === "run"
  ? <span className="al-mark" data-kind="run" aria-hidden="true">{[0, 1, 2, 7, 8, 3, 6, 5, 4].map((step, i) => <i key={i} data-on={i !== 4 || undefined} style={{ animationDelay: `${step * 0.15}s` }} />)}</span>
  : <span className={`al-mark ${kind === "done" ? "is-check" : "is-failed"}`} aria-hidden="true">{kind === "done" ? <Check size={15} /> : <X size={15} />}</span>;
/** Going somewhere changes nothing, so it still works offline. */
const Go = ({ onClick, children }: { onClick: () => void; children: ReactNode }) => <button type="button" className="al-button" data-kind="quiet" onClick={onClick}>{children}</button>;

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
      if (row.offsetHeight + top <= scroller.clientHeight) scroller.scrollTop = scroller.scrollHeight;
      else scroller.scrollTop += row.getBoundingClientRect().top - scroller.getBoundingClientRect().top - top;
    };
    const timers = [60, 250, 600].map(ms => setTimeout(() => { place(); if (ms === 600) placed.add(id); }, ms));
    return () => { timers.forEach(clearTimeout); events.forEach(name => scroller.removeEventListener(name, take)); };
  }, [id, ready]);
}
/** After a button is replaced or was briefly off, put the keyboard back, unless the reader has moved on. */
function useFocusBack(box: RefObject<HTMLElement | null>) {
  const next = useRef<string | null>(null);
  useEffect(() => {
    const target = next.current && box.current?.querySelector<HTMLElement>(next.current);
    if (!target || (target as HTMLButtonElement).disabled) return;
    next.current = null;
    const active = document.activeElement;
    if (!active || active === document.body || box.current!.contains(active)) target.focus({ preventScroll: true });
  });
  return (selector: string) => { next.current = selector; };
}

/** A thread's questions come from its agent, so check their shape. Anything odd is answered in the thread. */
function onlyQuestion(payload: unknown): Question | null {
  const questions = (payload as { questions?: unknown } | null)?.questions;
  if (!Array.isArray(questions) || questions.length !== 1) return null;
  const question = questions[0] as Question | null;
  if (typeof question?.question !== "string" || question.multi_select) return null;
  const options: unknown = question.options ?? [];
  return Array.isArray(options) && options.every(option => typeof option?.label === "string" && option.label.trim() && ["string", "undefined"].includes(typeof (option.description ?? undefined))) ? question : null;
}

function NeedCard({ need, acts }: { need: AlfredHomeNeed; acts: ReturnType<typeof useNeedActions> }) {
  const { name, offline, openThread } = useAlfred();
  const [writing, setWriting] = useState(false), [words, setWords] = useState(""), [sure, setSure] = useState(false);
  const box = useRef<HTMLDivElement>(null), focus = useFocusBack(box);
  if (need.from === "waiting") {
    const thread = need.threadId;
    return <div className="al-need" ref={box}>
      <h4>{need.threadTitle}</h4>
      <p>{need.why}</p>
      {thread && <Go onClick={() => openThread(thread)}>Open thread</Go>}
    </div>;
  }
  const ask = need.from === "thread" ? need.need : null;
  const title = need.from === "thread" ? need.need.title : need.title;
  const who = ask?.who ?? name;
  const detail = need.from === "alfred" ? need.detail : need.need.kind === "approval" ? need.need.detail : "";
  const payload = need.from === "thread" ? <code>{detail}</code> : <p style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{detail}</p>;
  const kind = need.from === "alfred" ? need.decisionKind : undefined;
  const yes = kind === "handOff" ? "I did it" : kind === "uncertain" ? "Run again" : kind === "schedule" ? "Confirm schedule" : "Approve";
  const no = kind === "handOff" ? "Skip" : "Decline";
  const risky = kind === "handOff" ? false : need.from === "alfred" ? (need.risky ?? true) : ask?.kind === "approval" && ask.risky;
  // Only one single-choice question can be answered from here.
  const question = ask?.kind === "question" ? onlyQuestion(ask.payload) : null;
  const options = question?.options ?? [], meanings = options.filter(option => option.description);
  const done = acts.done.get(need.id), sending = acts.sending.has(need.id);
  if (done) return <div className="al-need is-done" ref={box}><Mark kind="done" /><p tabIndex={-1} role="status" className="al-need-result"><strong>{title}</strong>{done.text}</p></div>;

  const send = (answer: () => Promise<void>) => () => { focus(".al-need-result"); setSure(false); void answer(); };
  const back = (selector: string, close: () => void) => { focus(selector); close(); };
  const thread = need.threadId;
  const openButton = thread ? <Go onClick={() => openThread(thread)}>Open thread</Go> : null;
  const place = [need.threadTitle, need.projectName].filter(Boolean).join(", ");
  return <div className="al-need" role="group" aria-label={title} ref={box}>
    <div className="al-need-head">
      <h4>{title}</h4>
      {thread ? <button type="button" className="al-from" onClick={() => openThread(thread)}>{who} in {place}</button> : <span className="al-need-why">{who}</span>}
    </div>
    {question && question.question !== title && <p>{question.question}</p>}
    {kind === "handOff" || (need.from === "alfred" && risky && sure) ? payload : detail && <details className="al-need-facts"><summary>What happens</summary>{payload}</details>}
    {meanings.length > 0 && <details className="al-need-facts"><summary>What these mean</summary><ul>{meanings.map(option => <li key={option.label}><strong>{option.label}:</strong> {option.description}</li>)}</ul></details>}
    {sure ? <div onKeyDown={e => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); back("[data-yes] button", () => setSure(false)); } }}>
      <Confirm danger title={kind === "uncertain" ? "Run this again?" : "Approve this?"} actions={<>
        <Button kind="danger" disabled={sending} onClick={send(() => acts.approve(need))}>{yes}</Button>
        <span className="al-slot" data-cancel><Go onClick={() => back("[data-yes] button", () => setSure(false))}>Cancel</Go></span>
      </>}>It may not be possible to undo this.</Confirm>
    </div> : ask?.kind === "question" ? !question ? <><p>Answer this one in the thread.</p><div className="al-need-actions">{openButton}</div></>
      : writing || !options.length ? <form className="al-need-change" onSubmit={e => { e.preventDefault(); if (words.trim() && !sending && !offline) send(() => acts.answer(need, words))(); }}
        onKeyDown={e => { if (e.key === "Escape" && options.length) { e.preventDefault(); e.stopPropagation(); back("[data-other] button", () => setWriting(false)); } }}>
        <label>Your answer to {who}<textarea rows={2} value={words} disabled={offline} onChange={e => setWords(e.target.value)} /></label>
        <div className="al-need-actions">
          <Button type="submit" kind="main" disabled={sending || !words.trim()}>Send to {who}</Button>
          {options.length > 0 && <Button onClick={() => back("[data-other] button", () => setWriting(false))}>Back</Button>}
        </div>
      </form> : <div className="al-need-actions">
        {options.map((option, i) => <Button key={option.label} kind={i ? undefined : "main"} disabled={sending} onClick={send(() => acts.answer(need, option.label))}>{option.label}</Button>)}
        <span className="al-slot" data-other><Button disabled={sending} onClick={() => { focus("textarea"); setWriting(true); }}>Something else</Button></span>
      </div>
      : <div className="al-need-actions">
        <span className="al-slot" data-yes><Button kind={risky ? "danger" : "main"} disabled={sending} onClick={risky ? () => { focus("[data-cancel] button"); setSure(true); } : send(() => acts.approve(need))}>{yes}</Button></span>
        <Button disabled={sending} onClick={send(() => acts.decline(need))}>{no}</Button>
        {openButton}
      </div>}
    {sending ? <small className="al-need-why" role="status">Sending your answer</small> : need.why && <small className="al-need-why">{need.why}</small>}
  </div>;
}

const list = (names: string[]) => names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : names[0] ?? "";
function Rows({ title, items, running }: { title: string; items: AlfredHomeWork[]; running?: boolean }) {
  const { openThread } = useAlfred(), [all, setAll] = useState(false), shown = all ? items : items.slice(0, 3);
  // Times tick every minute, so keep them from being read out.
  const box = useRef<HTMLElement>(null), focus = useFocusBack(box);
  return items.length === 0 ? null : <section className="al-work" aria-label={title} aria-live="off" ref={box}>
    <h4>{title}</h4>
    {shown.map(work => <button type="button" key={work.threadId} className="al-work-row" onClick={() => openThread(work.threadId)}>
      <Mark kind={work.failed ? "failed" : running ? "run" : "done"} />
      <span className="al-work-text">
        <span>{work.title}</span>
        <small>{[[list(work.who), work.projectName].filter(Boolean).join(" in "), work.failed ? "Did not finish" : work.progress ? `${work.progress[0]} of ${work.progress[1]} done` : ""].filter(Boolean).join(" · ")}</small>
        {work.now && <small>{work.now}</small>}
      </span>
      <small className="al-work-when">{ago(work.at)}</small><ChevronRight size={15} />
    </button>)}
    {items.length > shown.length && <button type="button" className="al-more" onClick={() => { focus(".al-work-row:nth-of-type(4)"); setAll(true); }}>Show {items.length - shown.length} more</button>}
  </section>;
}

const hello = () => { const hour = new Date().getHours(); return hour < 5 ? "Hello" : hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening"; };
const needing = (n: number) => n === 1 ? "One thing needs you." : n ? `${["Two", "Three"][n - 2] ?? n} things need you.` : "Nothing needs you right now.";

/** The newest brief shows how things stand now, not how they stood when it was posted. */
function Brief({ message }: { message: PersonalMessage }) {
  const { machineName, offline, open, openJob } = useAlfred(), { home, error, refresh } = useAlfredHome(), acts = useNeedActions();
  const box = useRef<HTMLDivElement>(null);
  useInView(box, message.id, !!home);
  const problem = (words: string) => <div className="al-problem" role="status"><span>{words}</span><Button kind="quiet" onClick={() => refresh()}>Try again</Button></div>;
  if (!home) return <div className="al-note-card" ref={box}><p className="al-text">{message.text}</p>{error && !offline && problem("Couldn't load the latest.")}</div>;
  const jobs = home.jobs ?? [];
  const watching = home.watches.filter(watch => watch.on).length;
  return <div className="al-brief" ref={box}>
    <h3>{hello()}. {needing(home.needs.filter(need => !acts.done.has(need.id)).length + jobs.filter(job => job.needsYou && !job.listedInNeeds).length + (home.activity?.needsYou ?? 0))}</h3>
    {offline ? <p className="al-offline" role="status">{machineName} is offline. This is from before it went offline, and you can answer when it is back.</p> : error && problem("Couldn't refresh. This may be out of date.")}
    {home.activity && <p className="al-text">{home.activity.text}</p>}
    {home.needs.length > 0 && <div className="al-needs">{home.needs.map(need => <NeedCard key={JSON.stringify([need.id, need.from === "thread" ? need.need : need.from === "alfred" ? [need.decisionId, need.paramsHash] : need.from])} need={need} acts={acts} />)}</div>}
    {!!jobs.length && <section className="al-work" aria-label="Delegated tasks">
      <h4>Delegated tasks</h4>
      {jobs.map(job => <button key={job.id} type="button" className="al-work-row" onClick={() => openJob?.(job.workspace, job.id)}>
        <span className="al-work-text"><span>{job.title}</span><small>{job.status}</small></span>
        <small className="al-work-when">{ago(job.at)}</small><ChevronRight size={15} />
      </button>)}
    </section>}
    <Rows title="Finished" items={home.finished} />
    <Rows title="Running now" items={home.running} running />
    <p className="al-brief-more">
      <button type="button" onClick={() => open("watches")}>{watching ? `Watching ${watching} ${watching === 1 ? "thing" : "things"}` : "Watches and schedules"}</button>
      <button type="button" onClick={() => open("actions")}>Recent actions</button>
    </p>
  </div>;
}

function WatchNote({ message, watchId }: { message: PersonalMessage; watchId: string }) {
  const { lane, open, run } = useAlfred(), { home, refresh } = useAlfredHome(), [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null), focus = useFocusBack(box);
  useInView(box, message.id, !!home);
  const watch = home?.watches.find(item => item.id === watchId);
  const set = async (on: boolean) => {
    setBusy(true); focus("[data-toggle] button");
    await run(() => lane.setWatch!(watchId, on), "");
    await refresh(); setBusy(false);
  };
  return <div className="al-note-card" ref={box}>
    <p className="al-text">{message.text}</p>
    {watch ? <div className="al-need" role="group" aria-label={watch.title}>
      <h4>{watch.title}</h4>
      <p>{watch.on ? watch.note : "Off. It is not being checked."}</p>
      {lane.actionLimits?.watches && <small className="al-need-why">{lane.actionLimits.watches}</small>}
      <div className="al-need-actions">
        <span className="al-slot" data-toggle><Button disabled={busy || !lane.setWatch} onClick={() => void set(!watch.on)}>{watch.on ? "Stop watching" : "Watch again"}</Button></span>
        <Go onClick={() => open("watches")}>See all watches</Go>
      </div>
    </div>
      // An answer older than the card may simply not know about the watch yet.
      : home && home.at > message.at && <p className="al-need-why">This is no longer on the watch list.</p>}
  </div>;
}

function ProposalNote({ message, proposal: { change, accepted } }: { message: PersonalMessage; proposal: Proposal }) {
  const { lane, name, machineName, policy, open, run } = useAlfred(), [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null), focus = useFocusBack(box);
  useInView(box, message.id, true);
  const rule = change.kind === "rule" ? askLabel(change.ask) : "";
  const { title, note, yes, already } = change.kind === "rule" ? {
    title: `Always ask before: ${rule.charAt(0).toLowerCase()}${rule.slice(1)}`, note: "Deck enforces this in every thread, even with Full access.", yes: "Lock it in",
    already: policy.alwaysAsk.includes(change.ask) && "Already on your Always ask list.",
  } : change.kind === "preference" ? {
    title: `Try to check before: ${change.text}`, note: `Deck has no lock this specific, so this is a preference. ${name} can miss one.`, yes: "Save as a preference",
    already: policy.preferences.some(item => item.text.toLowerCase() === change.text.toLowerCase()) && "Already saved as a preference.",
  } : {
    title: `When to write to you: ${ATTENTION.find(item => item.id === change.attention)?.label ?? change.attention}`, note: "You can change it back any time in Settings.", yes: "Change it",
    already: policy.attention === change.attention && "That is how it is set now.",
  };
  const decide = async (accept: boolean) => {
    setBusy(true); focus(".al-need-result");
    await run(() => lane.decideProposal!(message.id, accept), "");
    setBusy(false);
  };
  const off = busy || !lane.decideProposal;
  return <div className="al-note-card" ref={box}>
    <p className="al-text">{message.text}</p>
    {accepted != null ? <div className="al-need is-done">
      <Mark kind="done" />
      <p tabIndex={-1} role="status" className="al-need-result"><strong>{title}</strong>{accepted ? "Saved." : "Not saved."}</p>
      {accepted && <Go onClick={() => open("settings")}>Open Settings</Go>}
    </div> : <div className="al-need" role="group" aria-label={title}>
      <h4>{title}</h4>
      <p>{already || note}</p>
      {!already && <div className="al-need-actions">
        <Button kind="main" disabled={off} onClick={() => void decide(true)}>{yes}</Button>
        <Button disabled={off} onClick={() => void decide(false)}>Not now</Button>
      </div>}
      {!already && !lane.decideProposal && <small className="al-need-why">{lane.actionLimits?.proposal ?? "Update Deck on " + machineName + " to change this."}</small>}
    </div>}
  </div>;
}

/** Which messages are drawn as a card. Anything else is shown as its text. */
export const isRich = (message: PersonalMessage) => ["brief", "watch", "proposal"].includes(message.card?.kind ?? "");

/** `newest` marks the newest brief. Older ones fold to one line. */
export function Rich({ message, newest }: { message: PersonalMessage; newest: boolean }) {
  const card = message.card;
  return <div className="al-home">{card?.kind === "brief" ? newest ? <Brief message={message} /> : <p className="al-old-brief">A brief was here. The newest one is below.</p>
    : card?.kind === "watch" ? <WatchNote message={message} watchId={card.watchId} />
    : card?.kind === "proposal" ? <ProposalNote message={message} proposal={card.proposal} />
    : <p className="al-text">{message.text}</p>}</div>;
}
