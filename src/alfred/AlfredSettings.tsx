// Alfred's settings: which part goes where, and moving between pages. Each part lives in ./parts.
import { Component, Suspense, lazy, useEffect, useLayoutEffect, useRef, type ReactNode } from "react";
import { useBackLayer } from "../backLayers.ts";
import { ArrowLeft } from "../phone/icons";
import { AlfredProvider, PARENT, TITLE, clock, useAlfred, type AlfredEnv, type PageId } from "./useAlfred.tsx";
import { RemoteProjects } from "./RemoteProjects.tsx";
import { SharedSetting } from "./SharedAlfred.tsx";
import { Group, LinkRow, Row } from "./kit.tsx";
import { limited } from "./parts/Limits.tsx";
import WorkerHealth from "./WorkerHealth.tsx";
import { neverAsk } from "./neverAsk.ts";

const Banner = lazy(() => import("./parts/Banner.tsx"));
const Toast = lazy(() => import("./parts/Toast.tsx"));
const Identity = lazy(() => import("./parts/Identity.tsx"));
const Model = lazy(() => import("./parts/Model.tsx"));
const Access = lazy(() => import("./parts/Access.tsx"));
const Personality = lazy(() => import("./parts/Personality.tsx"));
const Attention = lazy(() => import("./parts/Attention.tsx"));
const PAGES: Record<Exclude<PageId, "main">, ReturnType<typeof lazy>> = {
  photo: lazy(() => import("./parts/Photo.tsx")), exceptions: lazy(() => import("./parts/Exceptions.tsx")), interruptions: lazy(() => import("./parts/Interruptions.tsx")),
  connections: lazy(() => import("./parts/Connections.tsx")), github: lazy(() => import("./parts/GitHub.tsx")), google: lazy(() => import("./parts/Google.tsx")),
  imessage: lazy(() => import("./parts/IMessage.tsx")), mac: lazy(() => import("./parts/Mac.tsx")), actions: lazy(() => import("./home/Pages.tsx").then(pages => ({ default: pages.RecentActions }))), advanced: lazy(() => import("./parts/Advanced.tsx")),
};
/** One broken part never takes the page down. */
class Part extends Component<{ name: string; children: ReactNode; readOnly?: string }, { error?: Error }> {
  state: { error?: Error } = {};
  static getDerivedStateFromError(error: Error) { return { error }; }
  render() { return this.state.error ? <p role="alert" data-broken-part={this.props.name}>{this.props.name} broke: {this.state.error.message}</p> : <Suspense fallback={null}>
    {this.props.readOnly ? <fieldset disabled aria-description={this.props.readOnly} style={{ display: "contents" }}>{this.props.children}</fieldset> : this.props.children}
  </Suspense>; }
}

function Main() {
  const { record, policy, access, name, phone, open, openScheduled, onMove, machineName, go, lane } = useAlfred(), quiet = record.quietHours;
  const always = policy.alwaysAsk.length, never = access === "ask" ? neverAsk(record).length : 0, own = limited(record, access).length;
  const exceptions = [always && `${always} always ask`, never && `${never} never ask`, policy.preferences.length && `${policy.preferences.length} preferences`, own && `${own} project${own === 1 ? "" : "s"} with a limit`].filter(Boolean).join(", ");
  return <div className="al-page">
    {lane.settingsReadOnly && <p className="al-group-note">{lane.settingsReadOnly}</p>}
    <Group>
      <Part name="Identity" readOnly={lane.settingsReadOnly}><Identity /></Part>
      {!phone && onMove && (lane.routeHostId === "local" && record.ownerTransfer?.phase === "active"
        ? <Row label="Agent location" note="Use the original desktop to move this agent again.">This computer</Row>
        : <LinkRow label="Agent location" value={lane.routeHostId === "local" ? "This computer" : machineName}
          note="Move agent to a trusted computer or VPS" onClick={onMove} />)}
      <Part name="Background worker"><WorkerHealth /></Part>
    </Group>
    <Group><Part name="Model"><Model /></Part></Group>
    {lane.shared && <Group><SharedSetting lane={lane} /></Group>}
    <Group title="Access">
      <Part name="Access"><Access /></Part>
      {access !== "read" && <LinkRow label="Exceptions" value={exceptions || "None"} onClick={() => go("exceptions")} />}
    </Group>
    <Group title="Personality"><Part name="Personality" readOnly={lane.settingsReadOnly}><Personality /></Part></Group>
    <Group title="Interruptions">
      <Part name="Attention" readOnly={lane.settingsReadOnly}><Attention /></Part>
      <LinkRow label="Quiet hours and daily brief" value={quiet ? `Quiet ${clock(quiet.start)} to ${clock(quiet.end)}` : policy.brief.on ? `Brief at ${clock(policy.brief.at)}` : "Off"} onClick={() => go("interruptions")} />
    </Group>
    <Group note={phone ? "Voice is shared by every agent. Change it in Deck on your computer." : <>Voice is shared by every agent. Change it in <button type="button" className="al-inline-link" onClick={() => open("calls")}>app Settings</button>.</>}>
      {lane.requestProject && <Part name="Linked projects"><RemoteProjects key={JSON.stringify([lane.routeHostId,record.hostId,record.id])} lane={lane} assistant={record} /></Part>}
      <LinkRow label="Connections" onClick={() => go("connections")} />
      <LinkRow label="Memory" onClick={() => open("memory")} />
      {phone && openScheduled && <LinkRow label="Scheduled" onClick={openScheduled} />}
      {!phone && <LinkRow label="Watches and schedules" onClick={() => open("watches")} />}
      <LinkRow label="Recent actions" onClick={() => phone ? go("actions") : open("actions")} />
      {!phone && <LinkRow label="Notifications" onClick={() => open("notices")} />}
      <LinkRow label="Advanced" note={`Daily spending limit, Local only, remove ${name}`} onClick={() => go("advanced")} />
    </Group>
  </div>;
}

/** Keeps your place: going back returns to the row you came from. */
function usePlace(page: PageId) {
  const root = useRef<HTMLDivElement>(null), place = useRef<Record<string, number>>({}), last = useRef(page);
  const scroller = () => root.current?.closest<HTMLElement>(".al-scroll,.assistant-workspace-subview") ?? null;
  useEffect(() => {
    const box = scroller(); if (!box) return;
    const keep = () => { place.current[last.current] = box.scrollTop; };
    box.addEventListener("scroll", keep, { passive: true });
    return () => box.removeEventListener("scroll", keep);
  }, []);
  useLayoutEffect(() => {
    if (last.current === page) return;
    const from = last.current; last.current = page;
    const box = scroller(); if (box) box.scrollTop = page === "main" || from !== "main" ? place.current[page] ?? 0 : 0;
    const label = TITLE[from];
    const row = [...(root.current?.querySelectorAll<HTMLElement>(".al-link,.al-photo-button") ?? [])].find((el) => (el.getAttribute("aria-label") ?? el.textContent)?.startsWith(label));
    (row ?? (root.current?.closest("dialog") ?? root.current)?.querySelector<HTMLElement>("[data-page-title]"))?.focus({ preventScroll: true });
  }, [page]);
  return root;
}
function Body({ phone }: { phone?: boolean }) {
  const { page, back, machineName, lane } = useAlfred(), root = usePlace(page), title = page === "mac" ? machineName : TITLE[page];
  const Sub = page === "main" ? null : PAGES[page];
  const readOnly = ["photo", "exceptions", "interruptions", "advanced"].includes(page) ? lane.settingsReadOnly : undefined;
  return <div className={`al-settings${Sub ? " al-sub" : ""}`} data-page={page} ref={root}>
    <Part name="Banner"><Banner /></Part>
    {Sub ? <div className="al-page">
      {!phone && <div className="al-page-head"><button type="button" className="al-back" onClick={back}>‹ {PARENT[page] === "main" ? "Settings" : "Connections"}</button><h2 tabIndex={-1} data-page-title>{title}</h2></div>}
      {readOnly && <p className="al-group-note">{readOnly}</p>}
      <Part name={page} key={page} readOnly={readOnly}><Sub /></Part>
    </div> : <Main />}
    {!phone && <Part name="Toast"><Toast /></Part>}
  </div>;
}
/** Desktop: sits in Alfred's own workspace. */
export const AlfredSettings = (env: AlfredEnv) => <AlfredProvider {...env}><Body /></AlfredProvider>;
/** Phone: its own full screen, with the same header as Alfred's other phone screens. */
export const AlfredSettingsPhone = ({ onClose, ...env }: AlfredEnv & { onClose: () => void }) => <AlfredProvider {...env} phone><Screen onClose={onClose} /></AlfredProvider>;
function Screen({ onClose }: { onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null), { page, back, machineName } = useAlfred(), title = page === "mac" ? machineName : TITLE[page];
  const leave = () => page === "main" ? onClose() : back();
  useBackLayer(leave);
  useEffect(() => { const el = dialog.current; if (el && !el.open) { el.showModal(); el.querySelector<HTMLElement>("[data-page-title]")?.focus({ preventScroll: true }); } return () => { if (el?.open) el.close(); }; }, []);
  return <dialog ref={dialog} className="al-screen" aria-label={title} onCancel={(e) => { e.preventDefault(); leave(); }} onKeyDown={(e) => { if (e.key === "Escape") e.stopPropagation(); }}>
    <header className="alfred-memory-header"><button type="button" className="alfred-memory-back" aria-label="Back" onClick={leave}><ArrowLeft size={20} /></button><h1 tabIndex={-1} data-page-title>{title}</h1><span /></header>
    <Part name="Toast"><Toast /></Part>
    <div className="al-scroll"><Body phone /></div>
  </dialog>;
}
