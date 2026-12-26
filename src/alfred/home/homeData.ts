/** What the chat home shows, read from the machine and shared by every screen of one assistant. */
import { useEffect, useSyncExternalStore } from "react";
import type { AlfredHome, AlfredHomeNeed, PersonalLane } from "../../personalAssistant.ts";
import { useAlfred } from "../useAlfred.tsx";

type Answer = { approve: boolean } | { text: string };
export type DoneNeed = { need: AlfredHomeNeed; text: string };
type Snapshot = { home: AlfredHome | null; loading: boolean; error: string; sending: ReadonlySet<string>; done: ReadonlyMap<string, DoneNeed> };
type Words = { name: string; machineName: string; say(text: string, extra?: { problem?: boolean }): void };

export const POLL_MS = 4_000;
export const DONE_MS = 5_000;
export const STUCK_MS = 20_000;

const plain = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause)).replace(/^Error: /, "");
const visible = () => typeof document === "undefined" || document.visibilityState !== "hidden";
/** Which ask this is, so a new one under an old id is never shown as already answered. */
const asked = (need: AlfredHomeNeed) => need.from === "waiting" ? need.id : need.from === "thread" ? JSON.stringify([need.threadId, need.need]) : `${need.decisionId} ${need.paramsHash}`;

export class HomeStore {
  lane: PersonalLane;
  private raw: AlfredHome | null = null;
  private snap: Snapshot = { home: null, loading: false, error: "", sending: new Set(), done: new Map() };
  private listeners = new Set<() => void>();
  private sending = new Map<string, AlfredHomeNeed>();
  private done = new Map<string, DoneNeed>();
  private leaving = new Map<string, ReturnType<typeof setTimeout>>();
  private busy: { turn: number; since: number; work: Promise<void> } | null = null;
  private again = false;
  private turn = 0;
  private seen = "";
  private shown = "";
  private stop?: () => void;

  constructor(lane: PersonalLane) { this.lane = lane; this.snap.loading = !!lane.home && !lane.offline; }
  get = () => this.snap;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    if (!this.stop) this.stop = this.watch();
    return () => { this.listeners.delete(listener); if (!this.listeners.size) { this.stop?.(); this.stop = undefined; } };
  };
  private watch() {
    const look = () => { if (visible()) void this.refresh(false); };
    const timer = setInterval(look, POLL_MS);
    const win = typeof window === "undefined" ? undefined : window, doc = typeof document === "undefined" ? undefined : document;
    win?.addEventListener("focus", look); doc?.addEventListener("visibilitychange", look);
    return () => { clearInterval(timer); win?.removeEventListener("focus", look); doc?.removeEventListener("visibilitychange", look); };
  }
  /** A screen appeared, or something changed. Only a change is worth a second look while one is on its way. */
  look(key: string) {
    const changed = key !== this.seen; this.seen = key;
    void this.refresh(changed);
  }
  /** One call at a time. `fresh` asks again afterwards, because the one on its way may be too old. */
  refresh = (fresh = true): Promise<void> => {
    const lane = this.lane, read = lane.home;
    if (lane.offline || !read) { this.publish({ loading: false }); return Promise.resolve(); }
    if (this.busy && Date.now() - this.busy.since < STUCK_MS) { if (fresh) this.again = true; return this.busy.work; }
    const turn = ++this.turn;
    this.again = false;
    if (!this.raw && !this.snap.error) this.publish({ loading: true });
    const work = Promise.resolve().then(() => read()).then(
      home => { if (turn === this.turn) this.settle(home); },
      cause => { if (turn === this.turn) this.publish({ error: plain(cause), loading: false }); },
    ).then(() => {
      if (this.busy?.turn !== turn) return;
      this.busy = null;
      if (this.again) return this.refresh();
    });
    this.busy = { turn, since: Date.now(), work };
    return work;
  };
  private settle(home: AlfredHome) {
    this.raw = home;
    this.agree();
    this.publish({ error: "", loading: false });
  }
  /** An answered need leaves a few seconds after the machine stops listing it. */
  private agree() {
    for (const [id, item] of this.done) {
      const listed = this.raw?.needs.find(need => need.id === id);
      if (listed && asked(listed) === asked(item.need)) { clearTimeout(this.leaving.get(id)); this.leaving.delete(id); }
      else if (listed) this.forget(id);
      else if (!this.leaving.has(id)) this.leaving.set(id, setTimeout(() => { this.forget(id); this.publish(); }, DONE_MS));
    }
  }
  private forget(id: string) { clearTimeout(this.leaving.get(id)); this.leaving.delete(id); this.done.delete(id); }
  /** Needs being answered stay where they were, even once the machine has dropped them. */
  private view(): AlfredHome | null {
    if (!this.raw) return null;
    const needs = [...this.raw.needs], before = this.snap.home?.needs ?? [];
    before.forEach((old, at) => { if ((this.sending.has(old.id) || this.done.has(old.id)) && !needs.some(need => need.id === old.id)) needs.splice(at, 0, old); });
    return { ...this.raw, needs };
  }
  private publish(patch: Partial<Pick<Snapshot, "loading" | "error">> = {}) {
    const home = this.view(), { loading, error } = { ...this.snap, ...patch };
    // The minute is in the key so "6 min ago" keeps moving while nothing else does.
    const key = JSON.stringify([home && { ...home, at: 0 }, loading, error, [...this.sending.keys()], [...this.done], home && Math.floor(Date.now() / 60_000)]);
    if (key === this.shown) return;
    this.shown = key;
    this.snap = { home, loading, error, sending: new Set(this.sending.keys()), done: new Map(this.done) };
    for (const listener of this.listeners) listener();
  }
  async answer(need: AlfredHomeNeed, answer: Answer, words: Words): Promise<void> {
    if (this.sending.has(need.id) || this.done.has(need.id)) return;
    const lane = this.lane, problem = (text: string) => words.say(text, { problem: true });
    if (need.from === "waiting") return problem("Open the thread to answer this one.");
    if (lane.offline) return problem(`${words.machineName} is offline. Nothing was sent.`);
    if (!lane.answerNeed) return problem(`Update Deck on ${words.machineName} to answer from here.`);
    this.sending.set(need.id, need); this.publish();
    let sent = false;
    try {
      await lane.answerNeed(need, answer);
      const who = need.from === "thread" ? need.need.who : words.name;
      const text = "text" in answer ? `You told ${who}: “${answer.text}”`
        : need.from === "thread" && need.need.kind === "question" ? `Skipped. ${who} was told you passed.`
        : need.from === "alfred" && need.decisionKind === "handOff" ? (answer.approve ? "Sent your update: I did it." : "Sent your update: Skip.")
        : answer.approve ? "Approval sent." : "Decline sent.";
      this.done.set(need.id, { need, text }); sent = true;
    } catch (cause) { problem(`Your answer was not sent. ${plain(cause)}`); }
    finally { this.sending.delete(need.id); }
    if (sent) this.agree();
    this.publish();
    void this.refresh();
  }
}

const stores = new Map<string, HomeStore>();
export function homeStore(lane: PersonalLane): HomeStore {
  const key = lane.draftKey ?? JSON.stringify([lane.ref ?? null, lane.assistant?.hostId ?? lane.routeHostId, lane.assistant?.id]);
  let store = stores.get(key);
  if (!store) stores.set(key, store = new HomeStore(lane));
  store.lane = lane;
  return store;
}

/** Inside AlfredProvider. */
export function useAlfredHome(): { home: AlfredHome | null; loading: boolean; error: string; refresh(): void } {
  const { lane, record } = useAlfred(), store = homeStore(lane), snap = useSyncExternalStore(store.subscribe, store.get);
  const key = `${record.revision} ${lane.offline} ${!!lane.home}`;
  useEffect(() => { store.look(key); }, [store, key]);
  return { home: snap.home, loading: snap.loading, error: snap.error, refresh: store.refresh };
}

export function useNeedActions(): {
  sending: ReadonlySet<string>; done: ReadonlyMap<string, DoneNeed>;
  approve(need: AlfredHomeNeed): Promise<void>; decline(need: AlfredHomeNeed): Promise<void>; answer(need: AlfredHomeNeed, text: string): Promise<void>;
} {
  const { lane, name, machineName, say } = useAlfred(), store = homeStore(lane), snap = useSyncExternalStore(store.subscribe, store.get);
  const send = (need: AlfredHomeNeed, answer: Answer) => store.answer(need, answer, { name, machineName, say });
  return {
    sending: snap.sending, done: snap.done,
    approve: need => send(need, { approve: true }),
    decline: need => send(need, { approve: false }),
    answer: (need, text) => text.trim() ? send(need, { text: text.trim() }) : Promise.resolve(),
  };
}

/** "just now", "6 min ago", "2 hr ago", "yesterday", "Dec 20". */
export function ago(at: number, now = Date.now()): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)} hr ago`;
  const then = new Date(at), today = new Date(now);
  if (then.toDateString() === new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1).toDateString()) return "yesterday";
  return then.toLocaleDateString("en-US", { month: "short", day: "numeric", ...(then.getFullYear() === today.getFullYear() ? {} : { year: "numeric" }) });
}
