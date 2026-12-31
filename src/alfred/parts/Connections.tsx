// The "Connections" page: what the assistant can reach, and the other computers it may use.
import { useCallback, useEffect, useRef, useState } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { PersonalBrowser } from "../../PersonalBrowser.tsx";
import { machinePresence } from "../../machineFolder.ts";
import { sendblueLineNote, type ConnectorState, type SendblueStatus } from "../../personalAssistant.ts";
import { GitBranch, Globe, Laptop, Eye, MessageSquare } from "../../phone/icons";
import { Button, Confirm, Group, LinkRow, Note, Row, Status } from "../kit.tsx";
import { TITLE, short, useAlfred } from "../useAlfred.tsx";
import "./Connections.css";

/** What the service last said about connected apps. No list and not failed means still asking. */
export function useConnectors() {
  const { lane, offline } = useAlfred();
  const [state, setState] = useState<{ list?: ConnectorState[]; failed?: boolean }>({});
  const now = useRef(lane); now.current = lane;
  const asked = useRef(0);
  const reload = useCallback(async () => {
    const mine = ++asked.current, ask = now.current.connectors;
    try {
      if (!ask) throw new Error("unavailable");
      setState((before) => ({ list: before.list }));
      const list = await ask();
      if (mine === asked.current) setState({ list });
    } catch { if (mine === asked.current) setState({ failed: true }); }
  }, []);
  useEffect(() => { if (!offline) void reload(); return () => { asked.current++; }; }, [offline, reload]);
  const on = (...kinds: ConnectorState["kind"][]) => state.list?.some((item) => kinds.includes(item.kind) && item.connected);
  return { ...state, on, reload };
}

export function textingState(status: SendblueStatus): "on" | "off" | "problem" {
  if (!status.configured) return "off";
  if (status.lineWarning || status.lastError || status.lineHealthNote || status.deliveryFailure || (status.enabled && !status.connected)) return "problem";
  return status.enabled ? "on" : "off";
}

/** Shown while the answer is missing: asking, failed, or nothing to ask. */
export function Unknown({ failed }: { failed?: boolean }) {
  const { offline } = useAlfred();
  return <Status state={failed ? "problem" : "off"}>{failed ? "Couldn't check" : offline ? "Unknown" : "Checking…"}</Status>;
}
export function Failed({ onRetry }: { onRetry: () => void }) {
  return <div className="al-connections-failed"><p className="al-note" role="alert">Couldn't check what is connected.</p><Button onClick={onRetry}>Try again</Button></div>;
}
export function Paused({ what }: { what: string }) {
  const { go } = useAlfred();
  return <Note>{what} while Local only is on. Change it in <button type="button" className="al-inline-link" onClick={() => go("advanced")}>Advanced</button>.</Note>;
}

const lead = (Icon: typeof Globe) => <span className="al-connections-icon" aria-hidden="true"><Icon size={18} /></span>;

export default function Connections() {
  const { lane, record, name, machineName, offline, go } = useAlfred();
  const { list, failed, on, reload } = useConnectors();
  const local = !!record.privacy?.localOnly;
  const [texting, setTexting] = useState<SendblueStatus | "failed">();
  const sendblue = useRef(lane.sendblue); sendblue.current = lane.sendblue;
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    let live = true;
    if (offline || !sendblue.current) return;
    // Another view can turn texting on, or another copy can start or stop.
    let timer: ReturnType<typeof setTimeout>;
    const check = async () => {
      if (!sendblue.current) return;
      try {
        const status = await sendblue.current();
        if (live) setTexting(status);
      } catch { if (live) setTexting("failed"); }
      if (live) timer = setTimeout(check, 5000);
    };
    void check();
    return () => { live = false; clearTimeout(timer); };
  }, [offline, asked]);

  const linked = (connected: boolean, problem?: boolean) => problem ? <Status state="problem">Needs attention</Status>
    : !connected ? <Status state="off">Off</Status>
    : local ? <Status state="off">Paused</Status> : <Status state="on">Connected</Status>;
  const app = (connected: boolean | undefined) => list ? linked(!!connected) : <Unknown failed={failed} />;
  const imessage = !texting || texting === "failed" ? <Unknown failed={texting === "failed"} />
    : linked(textingState(texting) === "on", textingState(texting) === "problem");
  const lineNote = texting && texting !== "failed" && !offline && !local && !record.paused ? sendblueLineNote(texting) : undefined;

  const machines = record.machines ?? [], here = lane.localHostId ?? record.hostId;
  const linkedHere = machines.find((m) => m.hostId === here);
  const presence = linkedHere?.service ? machinePresence(linkedHere) : record.hostId === here || linkedHere ? "On" : "Off";
  const others = machines.filter((machine) => machine.hostId !== here);
  return <>
    {local && <Paused what="Connected apps, texting and web pages are paused" />}
    <Group>
      <LinkRow lead={lead(GitBranch)} label={TITLE.github} value={app(on("github"))} onClick={() => go("github")} />
      <LinkRow lead={lead(Globe)} label={TITLE.google} note="Gmail and Drive" value={app(on("gmail", "drive"))} onClick={() => go("google")} />
      {lane.sendblue && <LinkRow lead={lead(MessageSquare)} label={TITLE.imessage} note={lineNote} value={imessage} onClick={() => go("imessage")} />}
      <LinkRow lead={lead(Laptop)} label={machineName} value={<Status state={presence === "On" || presence === "Running" ? "on" : "off"}>{presence}</Status>} onClick={() => go("mac")} />
    </Group>
    {(failed || texting === "failed") && <Failed onRetry={() => { setTexting(undefined); setAsked(asked + 1); void reload(); }} />}
    {lane.browserView && <Browser available={on("browser")} known={!!list} failed={failed} />}
    {(on("document") || on("sandbox")) && <Group>
      {on("document") && <Row label="Document reader" note={local ? "Paused while Local only is on." : "Reads public HTTPS pages as text after approval. No sign-in or interactive sites."} />}
      {on("sandbox") && <Row label="Sandbox mail" note="Draft a message and approve one copy on this machine. No external email is sent." />}
    </Group>}
    {others.length > 0 && <Group title="Other computers">
      {others.map((computer) => <Computer key={computer.hostId} computer={computer} name={name} />)}
    </Group>}
  </>;
}

function Browser({ available, known, failed }: { available?: boolean; known: boolean; failed?: boolean }) {
  const { lane, name } = useAlfred();
  const [open, setOpen] = useState(false);
  return <Group note={`${name} can open web pages. Open the browser to take over, click and sign in.`}>
    <Row lead={lead(Eye)} label="Browser" note={!known ? <Unknown failed={failed} /> : available ? "Available" : "Not available"}>
      <Button label="Open browser" onClick={() => setOpen(true)}>Open</Button>
    </Row>
    {open && <BrowserDialog lane={lane} onClose={() => setOpen(false)} />}
  </Group>;
}

function BrowserDialog({ lane, onClose }: { lane: ReturnType<typeof useAlfred>["lane"]; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useBackLayer(onClose);
  useEffect(() => { const el = dialog.current; if (el && !el.open) el.showModal(); return () => { if (el?.open) el.close(); }; }, []);
  // The settings screen behind is a dialog too: keep Escape from closing both.
  return <dialog ref={dialog} className="al-connections-browser" aria-label="Browser" onCancel={(e) => { e.preventDefault(); e.stopPropagation(); onClose(); }} onKeyDown={(e) => { if (e.key === "Escape") e.stopPropagation(); }}>
    <PersonalBrowser lane={lane} onClose={onClose} />
  </dialog>;
}

type Machine = NonNullable<ReturnType<typeof useAlfred>["record"]["machines"]>[number];
function Computer({ computer, name }: { computer: Machine; name: string }) {
  const { lane, run, offline } = useAlfred(), [asking, setAsking] = useState(false), [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null), was = useRef(false);
  useBackLayer(() => setAsking(false), asking);
  useEffect(() => {
    // The safe button on opening, back to Remove on closing.
    if (asking) {
      box.current?.querySelector<HTMLElement>(".al-confirm button")?.focus({ preventScroll: true });
      box.current?.querySelector(".al-confirm")?.scrollIntoView({ block: "nearest" }); // the whole question, buttons too
    }
    else if (was.current) box.current?.querySelector<HTMLElement>(".al-row button")?.focus();
    was.current = asking;
  }, [asking]);
  const remove = async () => {
    const page = box.current?.closest("dialog") ?? box.current?.closest(".al-settings"); // the phone's title sits outside .al-settings
    setBusy(true);
    const done = await run(() => lane.unlinkMachine!(computer.hostId), `${computer.name} removed`);
    setBusy(false);
    // A failed save keeps the row; otherwise it goes, so focus moves to the page title.
    if (done) page?.querySelector<HTMLElement>("[data-page-title]")?.focus({ preventScroll: true });
    else setAsking(false);
  };
  return <div className="al-connections-computer" ref={box} onKeyDown={(e) => {
    if (asking && e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setAsking(false); }
  }}>
    <Row label={computer.name} note={computer.service ? "Search and read · " + machinePresence(computer) : short(computer.folder)}>
      {(lane.unlinkMachine || lane.actionLimits?.unlink) && <Button disabled={!lane.unlinkMachine} label={`Remove ${computer.name}`} onClick={() => setAsking(true)}>Remove</Button>}
    </Row>
    {lane.actionLimits?.unlink && <p className="al-group-note">{lane.actionLimits.unlink}</p>}
    {asking && !offline && lane.unlinkMachine && <div className="al-connections-ask">
      <Confirm title={`Stop using ${computer.name}?`} actions={<>
        <Button onClick={() => setAsking(false)}>Keep it</Button>
        <Button kind="danger" disabled={busy} onClick={() => void remove()}>Remove</Button>
      </>}>{name} won't run anything there. Files stay where they are.</Confirm>
    </div>}
  </div>;
}
