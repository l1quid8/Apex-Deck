// Two pages behind the chat: what Alfred is watching, and what it did.
import { useEffect, useRef } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { ArrowLeft } from "../../phone/icons";
import { Button, Group, Note, Row, Switch } from "../kit.tsx";
import { useSettings } from "../useAlfred.tsx";
import { setWatch, undoAction, useHome, type Watch } from "./home.ts";
import Toast from "../parts/Toast.tsx";

export const PAGE_TITLE = { watches: "Watches and schedules", actions: "Recent actions" };
function Watches() {
  const { watches } = useHome();
  const group = (title: string, list: Watch[], empty: string) => <Group title={title}>{list.length ? list.map((w) => <Row key={w.id} label={w.title} note={w.on ? w.note : "Off"}><Switch label={w.title} on={w.on} onChange={(on) => setWatch(w.id, on)} /></Row>) : <div className="settings-row al-row"><Note>{empty}</Note></div>}</Group>;
  return <>{group("Watching", watches.filter((w) => !w.repeats), "Nothing yet.")}{group("On a schedule", watches.filter((w) => w.repeats), "Nothing yet.")}<Note>To add one, tell Alfred in the chat. For example: “Watch the release thread, only ping me if it's blocked.”</Note></>;
}
function Actions() {
  const { actions } = useHome(), s = useSettings();
  if (!actions.length) return <Note>{s.access === "read" ? `Nothing yet. ${s.name} is Read only, so it can't change anything.` : `Nothing yet. What ${s.name} does or approves shows up here.`}</Note>;
  return <><Note>What {s.name} did or approved for you.</Note><Group>{actions.map((a) => <Row key={a.id} label={a.text} note={`${a.where}, ${a.when[0].toLowerCase()}${a.when.slice(1)}`}>
    {a.undone ? <span className="al-value">Undone</span> : a.undo ? <Button label={`Undo: ${a.text}`} onClick={() => undoAction(a.id)}>Undo</Button> : <span className="al-value">{a.fixed}</span>}
  </Row>)}</Group></>;
}
export type HomePage = keyof typeof PAGE_TITLE;
const Body = ({ page }: { page: HomePage }) => <div className="al-settings al-home-page"><div className="al-page">{page === "watches" ? <Watches /> : <Actions />}</div><Toast /></div>;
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
