// Two pages behind the chat: what Alfred is watching, and what it did.
import { useEffect, useRef, useState } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { ArrowLeft } from "../../phone/icons";
import type { AlfredHome, AlfredHomeWatch } from "../../personalAssistant.ts";
import { Button, Group, Note, Row, Switch } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import { ago, useAlfredHome } from "./homeData.ts";
import Toast from "../parts/Toast.tsx";
import "./home.css";

export const PAGE_TITLE = { watches: "Watches and schedules", actions: "Recent actions" };

/** One change per row at a time. The row stays busy until the fresh list is in. */
function useRowWork(refresh: () => void) {
  const { run } = useAlfred(), [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const going = useRef(new Set<string>());
  const work = async (id: string, call: () => Promise<unknown>, text: string) => {
    if (going.current.has(id)) return;
    going.current.add(id); setBusy(new Set(going.current));
    try {
      await run(call, text);
      // Also after a failure: the machine may have changed before the answer was lost.
      await refresh();
    } finally { going.current.delete(id); setBusy(new Set(going.current)); }
  };
  return { busy, work };
}

function Watches({ home, refresh }: { home: AlfredHome; refresh(): void }) {
  const { lane, record, name, machineName } = useAlfred(), { busy, work } = useRowWork(refresh);
  const schedules = home.watches.filter(w => w.repeats);
  // Unconfirmed proposals have no pause switch, but also block removal.
  const pending = record.schedules?.filter(s => s.status === "proposed" && !schedules.some(w => w.id === s.id));
  const cancel = (id: string, title: string) => <Button kind="danger" label={`Cancel schedule: ${title}`}
    disabled={busy.has(id) || !lane.cancelSchedule}
    onClick={() => void work(id, () => lane.cancelSchedule!(id), "Cancellation requested")}>Cancel</Button>;
  const group = (title: string, list: AlfredHomeWatch[]) => <Group title={title}>{list.length ? list.map((w) => <Row key={w.id} label={w.title} note={w.on || w.repeats ? w.note : "Off"}>
    {w.repeats && cancel(w.id, w.title)}
    <Switch label={w.title} on={w.on} disabled={busy.has(w.id) || !lane.setWatch} onChange={(on) => void work(w.id, () => lane.setWatch!(w.id, on), "")} />
  </Row>) : <div className="settings-row al-row"><Note>Nothing yet.</Note></div>}</Group>;
  return <>
    {!lane.setWatch && <Note>{lane.actionLimits?.watches ?? "Update Deck on " + machineName + " to change these."}</Note>}
    {group("Watching", home.watches.filter((w) => !w.repeats))}
    {group("On a schedule", schedules)}
    {!!pending?.length && <Group title="Unconfirmed schedules">{pending.map(s =>
      <Row key={s.id} label={s.goal}>{cancel(s.id, s.goal)}</Row>)}</Group>}
    <Note>To add one, tell {name} in the chat. For example: “Watch the release thread, only ping me if it's blocked.”</Note>
  </>;
}

function Actions({ home, refresh }: { home: AlfredHome; refresh(): void }) {
  const { lane, name, access, machineName } = useAlfred(), { busy, work } = useRowWork(refresh);
  const { actions } = home;
  if (!actions.length) return <Note>{access === "read" ? `Nothing yet. ${name} is Read only, so it can't change anything.` : `Nothing yet. What ${name} does or approves shows up here.`}</Note>;
  return <>
    <Note>What {name} did or approved for you.</Note>
    {!lane.undoAdmin && actions.some((a) => a.undo && !a.undone) && <Note>Update Deck on {machineName} to undo from here.</Note>}
    <Group>{actions.map((a) => <Row key={a.id} label={a.text} note={`${a.place}, ${ago(a.at)}`}>
      {a.undone ? <span className="al-value">Undone</span>
        : a.undo ? <Button label={`Undo: ${a.text}`} disabled={busy.has(a.id) || !lane.undoAdmin} onClick={() => void work(a.id, () => lane.undoAdmin!(a.undo!), "Undone")}>{busy.has(a.id) ? "Undoing…" : "Undo"}</Button>
        : <span className="al-value">{a.fixed}</span>}
    </Row>)}</Group>
  </>;
}

export type HomePage = keyof typeof PAGE_TITLE;

function Body({ page }: { page: HomePage }) {
  const { lane, machineName, offline } = useAlfred(), { home, loading, error, refresh } = useAlfredHome();
  const problem = (words: string) => <div className="al-problem" role="status"><span>{words}</span><Button kind="quiet" onClick={() => refresh()}>Try again</Button></div>;
  const status = !home
    ? offline ? <p className="al-offline" role="status">{machineName} is offline. This will load when it is back.</p>
      : !lane.home ? <Note>Update Deck on {machineName} to see this.</Note>
      : error ? problem(`Couldn't load this. ${error}`)
      : <p className="al-note" role="status">{loading ? "Loading…" : "Waiting for the latest…"}</p>
    : offline ? <p className="al-offline" role="status">{machineName} is offline. This is from before it went offline, and you can change it when it is back.</p>
    : error ? problem("Couldn't refresh. This may be out of date.") : null;
  return <div className="al-settings al-home-page">
    <div className="al-page">
      {status}
      {home && (page === "watches" ? <Watches home={home} refresh={refresh} /> : <Actions home={home} refresh={refresh} />)}
    </div>
    <Toast />
  </div>;
}

export const HomePageDesktop = ({ page }: { page: HomePage }) => <><h2 className="al-notices-title">{PAGE_TITLE[page]}</h2><Body page={page} /></>;
export function HomePagePhone({ page, onClose }: { page: HomePage; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useBackLayer(onClose);
  useEffect(() => { const el = dialog.current!; if (!el.open) el.showModal(); el.querySelector<HTMLElement>("h1")?.focus(); return () => el.close(); }, []);
  return <dialog ref={dialog} className="al-screen" aria-label={PAGE_TITLE[page]} onCancel={(e) => { e.preventDefault(); onClose(); }}>
    <header className="alfred-memory-header"><button type="button" className="alfred-memory-back" aria-label="Back" onClick={onClose}><ArrowLeft size={20} /></button><h1 tabIndex={-1}>{PAGE_TITLE[page]}</h1><span /></header>
    <div className="al-scroll"><Body page={page} /></div>
  </dialog>;
}
