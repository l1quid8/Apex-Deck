// The computer page: whether the assistant may work on this computer, what it can use there, and its browser.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { computerSummary } from "../../assistantCapabilities.ts";
import { useBackLayer } from "../../backLayers.ts";
import { LOCAL_HOST_REFERENCE } from "../../hostFacts.ts";
import { OPEN_SETTINGS_EVENT } from "../../ModView.tsx";
import { isWindows } from "../../paths.ts";
import { PersonalBrowser } from "../../PersonalBrowser.tsx";
import type { PersonalLane } from "../../personalAssistant.ts";
import { pathPrompt } from "../../typedPath.ts";
import { Button, Confirm, Group, Note, Row, Status, Switch } from "../kit.tsx";
import { short, useAlfred } from "../useAlfred.tsx";
import { MachineFolder } from "../MachineFolder.tsx";
import "./Mac.css";

const DEFAULT_FOLDER = "~/apex-assistant";
type Computer = { available?: boolean; enabled?: boolean; platform?: string; skipAppPrompts?: boolean };
type Shell = { pickPath?: (kind: "directory", title: string) => Promise<string | null> };

function picker(): (() => Promise<string | null>) | null {
  const shell = (window as unknown as { apexDeck?: { shell?: Shell } }).apexDeck?.shell;
  if (!shell?.pickPath) return null;
  return () => isWindows ? pathPrompt.ask({ hostId: "local", kind: "directory", title: "Choose a folder" }) : shell.pickPath!("directory", "Choose a folder");
}

export default function Mac() {
  const { lane, backend, record, name, phone, machineName, access, offline, run, save, say } = useAlfred();
  const laneNow = useRef(lane); laneNow.current = lane;
  const [asking, setAsking] = useState(false);
  const [editing, setEditing] = useState(false);
  /** What is typed but not saved yet. null shows the saved folder. */
  const [draft, setDraft] = useState<string | null>(null);
  const [computer, setComputer] = useState<Computer | null>(null);
  const [browser, setBrowser] = useState<boolean | null>(null);
  const [browsing, setBrowsing] = useState(false);
  const top = useRef<HTMLDivElement>(null), confirm = useRef<HTMLDivElement>(null), folderBox = useRef<HTMLFormElement>(null);
  const change = useRef<HTMLDivElement>(null), refocus = useRef<"switch" | "change" | null>(null), picking = useRef(false);
  useBackLayer(() => setAsking(false), asking);
  useEffect(() => { if (asking) confirm.current?.querySelector("button")?.focus(); }, [asking]);
  useEffect(() => { if (editing) folderBox.current?.querySelector("input")?.focus(); }, [editing]);
  useEffect(() => {
    if (refocus.current === "switch") top.current?.querySelector("input")?.focus();
    if (refocus.current === "change") change.current?.querySelector("button")?.focus();
    refocus.current = null;
  });
  useEffect(() => {
    if (offline) return;
    let live = true;
    void Promise.resolve().then(() => backend.call<Computer>("computer_status")).then((next) => { if (live) setComputer(next ?? {}); }).catch(() => { if (live) setComputer({}); });
    void laneNow.current.connectors?.().then((all) => { if (live) setBrowser(!!all.find((item) => item.kind === "browser")?.connected); }).catch(() => {});
    return () => { live = false; };
  }, [backend, offline]);

  const here = LOCAL_HOST_REFERENCE;
  const mine = (record.machines ?? []).find((machine) => machine.hostId === lane.localHostId);
  const livesHere = !!lane.localHostId && (lane.ref?.hostId ?? record.hostId) === lane.localHostId;
  // Only the computer itself can let an assistant in, and one that already runs here needs no link.
  const linkable = !phone && !livesHere && !!lane.linkThisMac;
  const granted = record.allowedFolders ?? [];
  const [path, setPath] = useState("");
  const available = (record.projects ?? []).map(b => b.project).filter(project =>
    project.hostId === record.hostId && !project.workspaceId.startsWith("folder-") &&
    !granted.some(folder => project.cwd === folder || project.cwd.startsWith(folder + "/")));
  const selected = available.find(p => p.cwd === path);
  const browse = picker();

  const link = (folder: string) => run(async () => { await laneNow.current.linkThisMac!(folder); }, `${name} can work on ${here}`,
    () => { void run(async () => { await laneNow.current.unlinkMachine!(laneNow.current.localHostId!); }, "Put back"); });
  const unlink = () => {
    const folder = mine!.folder;
    void run(async () => { await laneNow.current.unlinkMachine!(laneNow.current.localHostId!); }, `${name} can't run anything on ${here}`,
      laneNow.current.linkThisMac ? () => { void run(async () => { await laneNow.current.linkThisMac!(folder); }, "Put back"); } : undefined);
  };
  const move = (typed: string | null) => {
    const folder = typed?.trim().replace(/(?<=.)\/+$/, "");
    if (!mine || !folder || folder === mine.folder || folder === short(mine.folder)) { setDraft(null); return; }
    const old = mine.folder;
    setDraft(folder);
    void run(async () => { await laneNow.current.linkThisMac!(folder); }, "Folder changed",
      () => { void run(async () => { await laneNow.current.linkThisMac!(old); }, "Put back"); }).then(() => setDraft(null));
  };
  const closeAsk = () => { refocus.current = "switch"; setAsking(false); };
  const done = (keep: boolean) => { if (keep) move(draft); else setDraft(null); refocus.current = "change"; setEditing(false); };
  const escape = (act: () => void) => (e: KeyboardEvent) => { if (e.key !== "Escape") return; e.preventDefault(); e.stopPropagation(); act(); };
  const choose = async () => {
    picking.current = true;
    try {
      const picked = await browse!();
      if (!picked) return;
      if (mine) { setEditing(false); move(picked); } else setDraft(picked);
    } catch (cause) { say(`Couldn't open the folder picker. ${cause instanceof Error ? cause.message : String(cause)}`, { problem: true }); }
    finally { picking.current = false; }
  };

  const value = draft ?? mine?.folder ?? DEFAULT_FOLDER;
  const box = (submit: (e: FormEvent) => void) => <form className="al-mac-form" ref={folderBox} onSubmit={submit}
    onKeyDown={escape(() => mine ? done(false) : setDraft(null))}
    onBlur={(e) => { if (!mine || picking.current || (e.relatedTarget && e.currentTarget.contains(e.relatedTarget))) return; move(draft); setEditing(false); }}>
    <input id="al-mac-folder" type="text" aria-label="Folder" value={value} disabled={offline} spellCheck={false} autoCapitalize="off" autoComplete="off" onChange={(e) => setDraft(e.target.value)} />
    {/* Keeps the box from saving half-way when a button beside it is pressed. */}
    <div className="al-mac-actions" onMouseDown={(e) => e.preventDefault()}>
      {browse && <Button onClick={() => void choose()}>Browse…</Button>}
      {mine && <>
        <Button type="submit" kind="main" disabled={!value.trim()}>Use this folder</Button>
        <Button kind="quiet" onClick={() => done(false)}>Cancel</Button>
      </>}
    </div>
  </form>;

  const summary = computer && computerSummary({ name, profile: record.profile, record, access, enabled: computer.enabled, available: computer.available, platform: computer.platform, skipPrompts: computer.skipAppPrompts });
  const readOnly = access === "read" ? "Read only is on, so it can't run or change anything." : undefined;

  return <>
    {lane.machineFolder && !phone ? <MachineFolder key={JSON.stringify(lane.machineFolder.ref)} target={lane.machineFolder} name={name} offline={offline} />
    : lane.actionLimits?.machine && !livesHere ? <Group note={lane.actionLimits.machine}>
      <Row label={`Let ${name} work on ${here}`} note={mine ? short(mine.folder) : undefined}>
        <Switch label={`Let ${name} work on ${here}`} on={!!mine} disabled onChange={() => {}} />
      </Row>
    </Group>
    : linkable ? <Group note={`Commands for ${here} run here. Nothing moves to another computer.`}>
      <div ref={top}>
        <Row label={`Let ${name} work on ${here}`} note={readOnly}>
          <Switch label={`Let ${name} work on ${here}`} on={!!mine} disabled={!!mine && !lane.unlinkMachine} onChange={(on) => { if (!on) setAsking(!asking); else if (value.trim()) { void link(value.trim()).then((ok) => { if (ok) setDraft(null); }); } }} />
        </Row>
      </div>
      {asking && mine && <div ref={confirm} className="al-mac-confirm" onKeyDown={escape(closeAsk)}>
        <Confirm title={`Stop using ${here}?`} actions={<>
          <Button onClick={closeAsk}>Keep using it</Button>
          <Button kind="danger" onClick={() => { closeAsk(); setEditing(false); setDraft(null); unlink(); }}>Stop using it</Button>
        </>}>{name} can still chat, but can't run anything here. Files stay where they are.</Confirm>
      </div>}
      {!mine ? <Row label="Folder" htmlFor="al-mac-folder" stacked>{box((e) => e.preventDefault())}</Row>
        : editing ? <Row label="Its own folder" htmlFor="al-mac-folder" stacked>{box((e) => { e.preventDefault(); done(true); })}</Row>
        : <Row label="Its own folder" note={<span className="al-mac-path">{short(draft ?? mine.folder)}</span>}><div ref={change}><Button label="Change folder" onClick={() => setEditing(true)}>Change…</Button></div></Row>}
    </Group> : <Group note={phone ? "To let it work on another computer, open Deck on that computer." : undefined}>
      <Row label={`${name} runs on ${phone ? machineName : here}`} note={readOnly} />
    </Group>}
    <Group note="These limit which folders it can work in, even with Full access. Seeing a thread, or starting a new project thread, doesn't add one.">
      <Row label={`Folders you've allowed${linkable || lane.machineFolder ? ` on ${lane.hostName}` : ""}`} note={granted.length
        ? granted.map((folder) => <span className="al-mac-path" key={folder}>{short(folder)} and its subfolders</span>)
        : "No folders allowed."} />
      {!!available.length && lane.configureWorkspace && <Row label="Allow a folder" stacked>
        <select aria-label="Choose a folder to allow" disabled={offline} value={selected?.cwd ?? ""} onChange={e => setPath(e.target.value)}>
          <option value="">Choose a folder…</option>
          {available.map(p => <option key={p.cwd} value={p.cwd}>{short(p.cwd)}</option>)}
        </select>
        {selected && <Confirm title="Allow this folder and its subfolders?" actions={<>
          <Button onClick={() => setPath("")}>Cancel</Button>
          <Button kind="main" onClick={() => void save({ folderGrant: selected }, "Folder allowed", false).then(ok => { if (ok) setPath(""); })}>Allow folder</Button>
        </>}>{selected.cwd}</Confirm>}
      </Row>}
    </Group>
    <Group note={phone ? "Using apps, like clicking and typing, is set for all agents in Deck on your computer."
      : <>Using apps, like clicking and typing, is set for all agents in <button type="button" className="al-inline-link" onClick={() => window.dispatchEvent(new CustomEvent(OPEN_SETTINGS_EVENT, { detail: "computer" }))}>app Settings</button>.</>}>
      <Row label="Using apps" note={summary?.notes.length ? summary.notes.join(" ") : undefined}>
        <span className="al-value" role="status">{summary ? summary.state : offline ? "Offline" : "Checking…"}</span>
      </Row>
      {lane.browserView && <Row label="Its browser" note={<>{browser != null && <Status state={browser ? "on" : "off"}>{browser ? "Available" : "Not available"}</Status>}<span className="al-mac-path">Separate from your regular browser. It opens pages itself. Take over to click or sign in.</span></>}>
        <Button onClick={() => setBrowsing(true)}>Open browser / Take over</Button>
      </Row>}
    </Group>
    {linkable && !mine && <Note>Turn the switch on to use the folder above.</Note>}
    {browsing && <BrowserDialog lane={lane} onClose={() => setBrowsing(false)} />}
  </>;
}

function BrowserDialog({ lane, onClose }: { lane: PersonalLane; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useBackLayer(onClose);
  useEffect(() => {
    const element = dialog.current, opener = document.activeElement as HTMLElement | null;
    element?.showModal();
    return () => { element?.close(); opener?.focus(); };
  }, []);
  return <dialog ref={dialog} className="al-mac-browser" aria-label={`${lane.name}'s browser`}
    onKeyDown={(e) => { if (e.key === "Escape") e.stopPropagation(); }} onCancel={(e) => { e.preventDefault(); e.stopPropagation(); onClose(); }}>
    <PersonalBrowser lane={lane} onClose={onClose} />
  </dialog>;
}
