// Linked machines for Alfred threads: this computer's own saved project checklist
// (saved locally, so it works even while Alfred's machine is offline) and a read-only
// list of other linked machines.
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { LOCAL_HOST_REFERENCE } from "../../hostFacts.ts";
import { pathBase } from "../../paths.ts";
import type { AllowedRemoteProject, DisallowReceipt, MachineAllow, MachineAllows, PersonalAssistantRecord, RemoteProjectTools } from "../../personalAssistant.ts";
import type { Workspace } from "../../types.ts";
import { ago } from "../home/homeData.ts";
import { Button, Confirm, Group, Note, Row, Status } from "../kit.tsx";
import { short, useAlfred } from "../useAlfred.tsx";
import "./Machines.css";

/** Same 20-second online window as Alfred's host (`MACHINE_ONLINE_WINDOW_MS` in personal_remote.rs). */
export const MACHINE_ONLINE_WINDOW_MS = 20_000;
const STATUS_TICK_MS = 5_000;

/** True with and without the background service, since the window can't tell which it has. */
export const RESTART_LINE = "After a restart, jobs start again when you sign in. If they don't, open Deck once.";
/** Where the assistant's own commands run when no folder was picked before. Never a project's folder. */
const COMMAND_FOLDER = "~/apex-assistant";

export function machineStatus(lastSeen: number | undefined, now = Date.now()): { online: boolean; text: string } {
  if (typeof lastSeen !== "number" || !Number.isFinite(lastSeen)) {
    return { online: false, text: "Offline" };
  }
  if (Math.max(0, now - lastSeen) < MACHINE_ONLINE_WINDOW_MS) {
    return { online: true, text: "Online" };
  }
  return { online: false, text: `Last seen ${ago(lastSeen, now)}` };
}

export function toolsLabel(tools: RemoteProjectTools): string {
  return tools === "full" ? "Full access" : "Ask first";
}

export type ProjectPatch =
  | { kind: "tick"; project: AllowedRemoteProject }
  | { kind: "untick"; workspaceId: string; cwd: string }
  | { kind: "tools"; workspaceId: string; cwd: string; tools: RemoteProjectTools };

/** One spelling per folder: Windows adds `\\\\?\\` to saved paths and ignores case. */
function folderKey(path: string): string {
  if (!/^(\\\\\?\\|[a-z]:[\\/]|\\\\)/i.test(path)) return path;
  return path.replace(/^\\\\\?\\UNC\\/i, "\\\\").replace(/^\\\\\?\\/, "").replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

export function sameProject(
  a: Pick<AllowedRemoteProject, "workspaceId" | "cwd">,
  b: Pick<AllowedRemoteProject, "workspaceId" | "cwd">,
): boolean {
  return a.workspaceId === b.workspaceId && folderKey(a.cwd) === folderKey(b.cwd);
}

/** Apply one user edit to the latest saved project list. A new tick always starts on Ask first. */
export function applyProjectPatch(list: AllowedRemoteProject[], patch: ProjectPatch): AllowedRemoteProject[] {
  if (patch.kind === "tick") {
    if (list.some((item) => sameProject(item, patch.project))) return list;
    return [
      ...list,
      {
        workspaceId: patch.project.workspaceId,
        cwd: patch.project.cwd,
        tools: "ask",
        name: patch.project.name ?? null,
      },
    ];
  }
  if (patch.kind === "untick") {
    return list.filter((item) => !sameProject(item, patch));
  }
  return list.map((item) => (sameProject(item, patch) ? { ...item, tools: patch.tools } : item));
}

/** Saved project workspaces owned by this computer (not hidden, not remote, not standalone folders). */
export function localProjectsOf(workspaces: Workspace[] | undefined, localHostId?: string): Workspace[] {
  return (workspaces ?? []).filter((workspace) =>
    !workspace.hidden
    && (!workspace.hostId || workspace.hostId === "local" || (!!localHostId && workspace.hostId === localHostId))
    && typeof workspace.id === "string" && workspace.id.trim().length > 0 && !workspace.id.startsWith("folder-")
    && typeof workspace.path === "string" && workspace.path.trim().length > 0
  );
}

const plain = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause)).replace(/^Error: /, "");
const escape = (act: () => void) => (e: KeyboardEvent) => {
  if (e.key !== "Escape") return;
  e.preventDefault();
  e.stopPropagation();
  act();
};

type MachineRecord = NonNullable<PersonalAssistantRecord["machines"]>[number];
type LocalProjectItem = { workspaceId: string; cwd: string; name: string };

export default function Machines() {
  const { lane, backend, record, name, phone, machineName, policy, offline, say } = useAlfred();
  const laneNow = useRef(lane); laneNow.current = lane;
  const recordNow = useRef(record); recordNow.current = record;

  const here = LOCAL_HOST_REFERENCE;
  const localHostId = lane.localHostId;
  const livesHere = !!localHostId && (lane.ref?.hostId ?? record.hostId) === localHostId;
  const localBackend = lane.localBackend;
  const inBrowser = Boolean(backend?.demo || localBackend?.demo || (typeof window !== "undefined" && !window.apexDeck));
  // Only this computer's desktop app can change its own local allow list.
  // Phone, browser, and the machine where Alfred already lives show only Section B.
  const showLocalSection = !phone && !livesHere && !inBrowser && !!localBackend;

  const owner = `${record.hostId}/${record.id}`;
  const ownerNow = useRef(owner); ownerNow.current = owner;

  const [loaded, setLoaded] = useState(false);
  const [loadProblem, setLoadProblem] = useState("");
  const [savedAllow, setSavedAllow] = useState<MachineAllow | null>(null);
  const savedAllowRef = useRef<MachineAllow | null>(null);
  const [workspaces, setWorkspaces] = useState<Workspace[]>([]);
  const [pendingOps, setPendingOps] = useState<{ id: number; patch: ProjectPatch }[]>([]);
  const [draftProjects, setDraftProjects] = useState<AllowedRemoteProject[]>([]);
  const [confirmFull, setConfirmFull] = useState<LocalProjectItem | null>(null);
  const [confirmOff, setConfirmOff] = useState(false);
  const [linking, setLinking] = useState(false);
  const [turningOff, setTurningOff] = useState(false);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const opSeq = useRef(0);
  const fullConfirmRef = useRef<HTMLDivElement>(null);
  const offConfirmRef = useRef<HTMLDivElement>(null);
  const offButtonRef = useRef<HTMLButtonElement>(null);
  const fullTriggerRef = useRef<HTMLElement | null>(null);

  useBackLayer(() => setConfirmFull(null), !!confirmFull);
  useBackLayer(() => setConfirmOff(false), confirmOff);
  useEffect(() => { if (confirmFull) fullConfirmRef.current?.querySelector("button")?.focus({ preventScroll: true }); }, [confirmFull]);
  useEffect(() => { if (confirmOff) offConfirmRef.current?.querySelector("button")?.focus({ preventScroll: true }); }, [confirmOff]);

  const enqueue = <T,>(work: () => Promise<T>): Promise<T> => {
    const next = queue.current.then(work, work);
    queue.current = next.catch(() => {});
    return next;
  };

  useEffect(() => {
    if (!showLocalSection || !localBackend) return;
    let live = true;
    const mine = owner;
    setLoaded(false);
    setLoadProblem("");
    setPendingOps([]);
    setDraftProjects([]);
    setConfirmFull(null);
    setConfirmOff(false);
    savedAllowRef.current = null;
    setSavedAllow(null);

    void Promise.all([
      localBackend.call<MachineAllows>("personal_machine_allowed", {}).then(
        (res) => ({ ok: true as const, res }),
        (cause) => ({ ok: false as const, cause }),
      ),
      localBackend.sessionLoad().catch(() => null),
    ]).then(([allowedResult, session]) => {
      if (!live || ownerNow.current !== mine) return;
      setWorkspaces(localProjectsOf(session?.workspaces, localHostId));
      if (allowedResult.ok) {
        const found = (allowedResult.res?.allows ?? []).find(
          (item) => item.assistantId === record.id && item.assistantHostId === record.hostId,
        ) ?? null;
        savedAllowRef.current = found;
        setSavedAllow(found);
        setLoadProblem("");
      } else {
        setLoadProblem(`Couldn't read saved projects on ${here}. ${plain(allowedResult.cause)}`);
      }
      setLoaded(true);
    });
    return () => { live = false; };
  }, [showLocalSection, localBackend, owner, record.id, record.hostId, localHostId, here]);

  // A link saved under another machine id (settings copied from another computer) carries nothing.
  const isThreadLinked = Boolean(savedAllow?.linkId?.trim() && (!localHostId || savedAllow.hostId === localHostId));
  const mineOnHost = (record.machines ?? []).find((m) => !!localHostId && m.hostId === localHostId);
  const hasAnyAllow = Boolean(savedAllow || mineOnHost || loadProblem);
  const commandFolder = savedAllow?.folder || mineOnHost?.folder || COMMAND_FOLDER;

  const savedProjects = savedAllow?.projects ?? [];
  const shownProjects = isThreadLinked
    ? pendingOps.reduce((acc, item) => applyProjectPatch(acc, item.patch), savedProjects)
    : draftProjects;

  const projectItems: LocalProjectItem[] = [];
  for (const workspace of workspaces) {
    projectItems.push({ workspaceId: workspace.id, cwd: workspace.path, name: workspace.name || pathBase(workspace.path) || workspace.path });
  }
  for (const saved of shownProjects) {
    if (!projectItems.some((item) => sameProject(item, saved))) {
      projectItems.push({ workspaceId: saved.workspaceId, cwd: saved.cwd, name: saved.name?.trim() || pathBase(saved.cwd) || saved.cwd });
    }
  }

  const closeFullConfirm = () => {
    setConfirmFull(null);
    fullTriggerRef.current?.focus({ preventScroll: true });
    fullTriggerRef.current = null;
  };
  const closeOffConfirm = () => {
    setConfirmOff(false);
    offButtonRef.current?.focus({ preventScroll: true });
  };

  const readAllow = async (): Promise<MachineAllow | null> => {
    const fresh = await localBackend!.call<MachineAllows>("personal_machine_allowed", {});
    return (fresh?.allows ?? []).find(
      (entry) => entry.assistantId === recordNow.current.id && entry.assistantHostId === recordNow.current.hostId,
    ) ?? null;
  };
  const showAllow = (allow: MachineAllow | null) => { savedAllowRef.current = allow; setSavedAllow(allow); };

  /** Save one project edit on THIS machine's local backend, strictly in order from the latest saved list. */
  const savePatch = (patch: ProjectPatch): Promise<boolean> => {
    if (!localBackend) return Promise.resolve(false);
    const mine = ownerNow.current;
    const id = ++opSeq.current;
    const link = savedAllowRef.current?.linkId;
    setPendingOps((all) => [...all, { id, patch }]);
    return enqueue(async () => {
      if (ownerNow.current !== mine) return false;
      try {
        // Meant for the link shown at the time, never for one that has replaced it since.
        if (savedAllowRef.current?.linkId !== link) throw new Error("This computer was linked again. Check the settings and try again.");
        const base = savedAllowRef.current?.projects ?? [];
        const next = applyProjectPatch(base, patch);
        const updated = await localBackend.call<MachineAllow>("personal_remote_projects_set", {
          assistantId: recordNow.current.id,
          assistantHostId: recordNow.current.hostId,
          expectedLinkId: savedAllowRef.current?.linkId ?? "",
          expectedProjects: base,
          projects: next,
        });
        if (ownerNow.current !== mine) return false;
        showAllow(updated ?? { ...(savedAllowRef.current!), projects: next });
        return true;
      } catch (cause) {
        if (ownerNow.current === mine) {
          say(`Couldn't save. ${plain(cause)}`, { problem: true });
          // Another window may have changed it: show what is saved now.
          try {
            const saved = await readAllow();
            if (ownerNow.current === mine) showAllow(saved);
          } catch { /* Keep what was shown. */ }
        }
        return false;
      } finally {
        setPendingOps((all) => all.filter((item) => item.id !== id));
      }
    });
  };

  const toggleProject = (item: LocalProjectItem, checked: boolean) => {
    const patch: ProjectPatch = checked
      ? { kind: "tick", project: { workspaceId: item.workspaceId, cwd: item.cwd, tools: "ask", name: item.name } }
      : { kind: "untick", workspaceId: item.workspaceId, cwd: item.cwd };
    if (!checked && confirmFull && sameProject(confirmFull, item)) {
      setConfirmFull(null);
    }
    if (isThreadLinked) {
      void savePatch(patch);
    } else {
      setDraftProjects((current) => applyProjectPatch(current, patch));
    }
  };

  const applyTools = (item: LocalProjectItem, tools: RemoteProjectTools) => {
    const patch: ProjectPatch = { kind: "tools", workspaceId: item.workspaceId, cwd: item.cwd, tools };
    if (isThreadLinked) {
      void savePatch(patch);
    } else {
      setDraftProjects((current) => applyProjectPatch(current, patch));
    }
  };

  const requestTools = (item: LocalProjectItem, tools: RemoteProjectTools, trigger?: HTMLElement | null) => {
    if (tools === "full") {
      fullTriggerRef.current = trigger ?? null;
      setConfirmFull(item);
      return;
    }
    if (confirmFull && sameProject(confirmFull, item)) setConfirmFull(null);
    applyTools(item, "ask");
  };

  const linkForThreads = () => {
    if (!localBackend || !laneNow.current.linkThisMachineForThreads || draftProjects.length === 0 || linking) return;
    const picked = draftProjects.map((project) => ({ ...project }));
    // Its commands keep their own folder. A ticked project only allows threads there.
    const folder = commandFolder;
    const mine = ownerNow.current;
    setLinking(true);
    void enqueue(async () => {
      if (ownerNow.current !== mine) return;
      try {
        // Linking replaces whatever link is there, so a window left open from before another one
        // linked must not put its older choices over the newer ones.
        const saved = await readAllow();
        if (ownerNow.current !== mine) return;
        if ((saved?.linkId ?? "") !== (savedAllowRef.current?.linkId ?? "")) {
          throw new Error("It was linked in another window. Check the settings and try again.");
        }
        const linkId = await laneNow.current.linkThisMachineForThreads!(folder);
        if (ownerNow.current !== mine) return;
        const updated = await localBackend.call<MachineAllow>("personal_remote_projects_set", {
          assistantId: recordNow.current.id,
          assistantHostId: recordNow.current.hostId,
          expectedLinkId: linkId,
          expectedProjects: [],
          projects: picked,
        });
        if (ownerNow.current !== mine) return;
        showAllow(updated);
        setDraftProjects([]);
        say(`${name} can start threads on ${here}`);
      } catch (cause) {
        if (ownerNow.current !== mine) return;
        try {
          const saved = await readAllow();
          if (ownerNow.current === mine) showAllow(saved);
        } catch {
          // Preserve the original link failure message.
        }
        say(`Couldn't link ${here}. ${plain(cause)}`, { problem: true });
      } finally {
        if (ownerNow.current === mine) setLinking(false);
      }
    });
  };

  const turnOff = () => {
    if (!localBackend || turningOff) return;
    const mine = ownerNow.current;
    setTurningOff(true);
    void enqueue(async () => {
      if (ownerNow.current !== mine) return;
      try {
        await localBackend.call<DisallowReceipt>("personal_machine_disallow", {
          assistantId: recordNow.current.id,
          assistantHostId: recordNow.current.hostId,
        });
      } catch (cause) {
        if (ownerNow.current === mine) {
          say(`Couldn't turn ${name} off on ${here}. ${plain(cause)}`, { problem: true });
          setTurningOff(false);
        }
        return;
      }
      if (ownerNow.current !== mine) return;
      savedAllowRef.current = null;
      setSavedAllow(null);
      setDraftProjects([]);
      setPendingOps([]);
      setConfirmFull(null);
      setConfirmOff(false);
      setTurningOff(false);

      // Removing the link on Alfred's host is tried after local disallow succeeds.
      // An unreachable host or an already-removed link is never treated as a failure to turn off.
      const cur = laneNow.current;
      const hostId = cur.localHostId;
      const stillOnHost = Boolean(hostId && (cur.assistant?.machines ?? recordNow.current.machines ?? []).some((m) => m.hostId === hostId));
      if (!hostId || !cur.unlinkMachine) {
        say(stillOnHost ? `${name} is off on ${here}. ${machineName} couldn't be reached to remove the link there.` : `${name} is off on ${here}.`);
        return;
      }
      if (cur.offline) {
        say(`${name} is off on ${here}. ${machineName} couldn't be reached to remove the link there.`);
        return;
      }
      if (!stillOnHost) {
        say(`${name} is off on ${here}.`);
        return;
      }
      try {
        await cur.unlinkMachine(hostId);
        if (ownerNow.current === mine) say(`${name} is off on ${here}.`);
      } catch (cause) {
        if (ownerNow.current !== mine) return;
        if (/isn't linked|not linked/i.test(plain(cause))) {
          say(`${name} is off on ${here}.`);
        } else {
          say(`${name} is off on ${here}. ${machineName} couldn't be reached to remove the link there.`);
        }
      }
    });
  };

  // Other machines (Section B): everything linked except this machine when Section A shows it.
  const others = (record.machines ?? []).filter((machine) => !showLocalSection || machine.hostId !== localHostId);
  const [now, setNow] = useState(() => Date.now());
  const [seen, setSeen] = useState<Record<string, number>>({});
  useEffect(() => {
    if (!others.length) return;
    const tick = () => { setNow(Date.now()); setSeen(laneNow.current.machinesSeen?.() ?? {}); };
    tick();
    const timer = setInterval(tick, STATUS_TICK_MS);
    return () => clearInterval(timer);
  }, [others.length]);

  const workAlwaysAsks = (policy?.alwaysAsk ?? []).includes("work");
  const problem = lane.machineThreadsProblem;

  return <>
    {showLocalSection && <Group
      title={`Projects on ${here}`}
      note={!problem ? `For ticked projects, ${machineName} gets the project name and folder, thread titles, agent names and reports. ${name}'s own commands run in ${short(commandFolder.replace(/^\\\\\?\\/, ""))}.` : undefined}
    >
      {problem ? <Row label={`Projects on ${here}`} note={<span role="status">{problem}</span>} />
        : !loaded ? <Row label={`Loading saved projects on ${here}…`} note={<span role="status">Checking…</span>} />
        : loadProblem ? <Row label={`Projects on ${here}`} note={<span role="status">{loadProblem}</span>} />
        : <>
          {!isThreadLinked && <Row
            label={`Not linked for threads on ${here}`}
            note={`Tick at least one project below, then link ${here} so ${name} can start threads here.`}
          />}
          {projectItems.length === 0 ? <Row label={`No saved projects on ${here}`} note="Open a project folder in Deck first." />
            : projectItems.map((item) => {
              const allowed = shownProjects.find((p) => sameProject(p, item));
              const checked = !!allowed;
              const checkId = `al-machine-proj-${item.workspaceId}`;
              const confirming = !!confirmFull && sameProject(confirmFull, item);
              return <div className="al-machines-project" key={`${item.workspaceId}:${item.cwd}`}>
                <Row
                  label={item.name}
                  note={<span className="al-machines-path">{short(item.cwd)}</span>}
                  htmlFor={checkId}
                  lead={<input
                    id={checkId}
                    type="checkbox"
                    className="al-machines-check"
                    aria-label={`Allow ${item.name}`}
                    checked={checked}
                    disabled={linking || turningOff}
                    onChange={(e) => toggleProject(item, e.target.checked)}
                  />}
                >
                  {checked && <select
                    className="al-select"
                    aria-label={`Access for ${item.name}`}
                    value={allowed.tools}
                    disabled={linking || turningOff}
                    onChange={(e) => requestTools(item, e.target.value as RemoteProjectTools, e.currentTarget)}
                  >
                    <option value="ask">Ask first</option>
                    <option value="full">Full access</option>
                  </select>}
                </Row>
                {confirming && <div className="al-machines-confirm" ref={fullConfirmRef} onKeyDown={escape(closeFullConfirm)}>
                  <Confirm title={`Give ${name} Full access to ${item.name}?`} actions={<>
                    <button type="button" className="al-button" onClick={closeFullConfirm}>Keep Ask first</button>
                    <button type="button" className="al-button primary" onClick={() => { closeFullConfirm(); applyTools(item, "full"); }}>Use Full access</button>
                  </>}>{name} can start work in this project without asking, even with Deck closed.</Confirm>
                </div>}
              </div>;
            })}
          {!isThreadLinked && <Row label={`Link ${here} for threads`}>
            <Button
              kind="main"
              disabled={linking || draftProjects.length === 0 || !lane.linkThisMachineForThreads}
              onClick={linkForThreads}
            >{linking ? "Linking…" : `Link ${here}`}</Button>
          </Row>}
        </>}
      {hasAnyAllow && <div className="al-machines-off">
        <Row label={`Turn ${name} off on ${here}`} note={offline ? `Saved on ${here}; works while ${machineName} is offline.` : undefined}>
          <button
            ref={offButtonRef}
            type="button"
            className="al-button"
            data-kind="danger"
            disabled={turningOff}
            onClick={() => setConfirmOff(true)}
          >Turn {name} off on {here}</button>
        </Row>
        {confirmOff && <div className="al-machines-confirm" ref={offConfirmRef} onKeyDown={escape(closeOffConfirm)}>
          <Confirm danger title={`Turn ${name} off on ${here}?`} actions={<>
            <button type="button" className="al-button" disabled={turningOff} onClick={closeOffConfirm}>Keep it on</button>
            <button type="button" className="al-button" data-kind="danger" disabled={turningOff} onClick={turnOff}>Turn {name} off</button>
          </>}>{name} won&apos;t be able to start new work on {here}. Any job already running carries on as a normal thread.</Confirm>
        </div>}
      </div>}
    </Group>}
    {showLocalSection && !problem && workAlwaysAsks && <Note>Starting work is on {name}&apos;s Always ask list, so you&apos;ll press Start for each job.</Note>}
    {showLocalSection && <Note>{RESTART_LINE}</Note>}
    {others.length > 0 && <Group title="Other computers" note="Change these on that machine.">
      {others.map((machine) => <OtherMachine key={machine.hostId} machine={{ ...machine, lastSeen: Math.max(machine.lastSeen ?? 0, seen[machine.hostId] ?? 0) || undefined }} name={name} now={now} />)}
    </Group>}
  </>;
}

function OtherMachine({ machine, name, now }: { machine: MachineRecord; name: string; now: number }) {
  const { lane, run, offline } = useAlfred();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const was = useRef(false);

  useBackLayer(() => setAsking(false), asking);
  useEffect(() => {
    if (asking) {
      box.current?.querySelector<HTMLElement>(".al-confirm button")?.focus({ preventScroll: true });
    } else if (was.current) {
      box.current?.querySelector<HTMLElement>(".al-row button")?.focus({ preventScroll: true });
    }
    was.current = asking;
  }, [asking]);

  const status = machineStatus(machine.lastSeen, now);
  const projects = machine.projects ?? [];

  const remove = async () => {
    if (!lane.unlinkMachine) return;
    setBusy(true);
    const done = await run(() => lane.unlinkMachine!(machine.hostId), `${machine.name} removed`);
    setBusy(false);
    if (!done) setAsking(false);
  };

  const note = <div className="al-machines-other-meta">
    <span className="al-machines-status" role="status"><Status state={status.online ? "on" : "off"}>{status.text}</Status></span>
    {projects.length > 0 ? <ul className="al-machines-readonly-list" aria-label={`Projects on ${machine.name}`}>
      {projects.map((project) => <li key={`${project.workspaceId}:${project.cwd}`}>
        <span className="al-machines-readonly-name">{project.name}</span>
        <span className="al-machines-readonly-access">{toolsLabel(project.tools)}</span>
      </li>)}
    </ul>
      : machine.threadsCapable ? <span className="al-machines-path">No projects allowed</span>
      : machine.folder ? <span className="al-machines-path">{short(machine.folder)}</span> : null}
  </div>;

  return <div className="al-machines-other" ref={box} onKeyDown={escape(() => { if (asking) setAsking(false); })}>
    <Row label={machine.name} note={note}>
      {lane.unlinkMachine && <Button label={`Remove ${machine.name}`} onClick={() => setAsking(true)}>Remove</Button>}
    </Row>
    {asking && !offline && <div className="al-machines-confirm">
      <Confirm danger title={`Remove ${machine.name}?`} actions={<>
        <Button onClick={() => setAsking(false)}>Keep it</Button>
        <Button kind="danger" disabled={busy} onClick={() => void remove()}>Remove</Button>
      </>}>{name} won&apos;t be able to run anything there. Files stay where they are.</Confirm>
    </div>}
  </div>;
}
