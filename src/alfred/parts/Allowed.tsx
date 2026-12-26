// "Never ask me about": the saved "Always allow" answers, so they can be taken back.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button, Confirm, Group, Note, Row } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import { allowedLabel, neverAsk, overriddenBy, whereLabel } from "../neverAsk.ts";
import type { CapabilityGrant } from "../../personalAssistant.ts";
import "./Allowed.css";

export default function Allowed() {
  const { record, policy, name, offline, modern, lane, backend, machineName, run } = useAlfred();
  const root = useRef<HTMLDivElement>(null), next = useRef<number | null>(null), was = useRef(false);
  const [asking, setAsking] = useState(false), [busy, setBusy] = useState(false), [threads, setThreads] = useState<Record<string, string>>({});
  // Each change needs the lane drawn after the one before it.
  const latest = useRef(lane); latest.current = lane;
  const list = neverAsk(record), able = !!lane.setPermission, open = asking && list.length > 1 && !offline;
  const find = (selector: string) => root.current?.querySelector<HTMLElement>(selector);

  const oneThread = list.some((grant) => grant.scope.kind === "thread");
  useEffect(() => {
    if (!oneThread || offline) return;
    let gone = false;
    void backend.call<{ rooms?: { id: string; title?: string }[] }>("chat_list", {})
      .then((reply) => { if (!gone) setThreads(Object.fromEntries((reply?.rooms ?? []).map((room) => [room.id, room.title ?? ""]))); })
      .catch(() => {}); // the row still says which project
    return () => { gone = true; };
  }, [oneThread, offline]);

  // After a removal, focus moves to the Remove button that took its place.
  useLayoutEffect(() => {
    if (next.current === null || busy) return;
    const buttons = root.current?.querySelectorAll<HTMLElement>(".al-row button") ?? [];
    const to = buttons[Math.min(next.current, buttons.length - 1)] ?? document.querySelector<HTMLElement>("[data-page-title]");
    next.current = null;
    to?.focus();
  }, [list.length, busy]);
  // The question opens on the safe button and closes back onto "Remove all".
  useEffect(() => {
    if (open) find(".al-confirm button")?.focus();
    else if (was.current) find(".al-allowed-all button")?.focus();
    was.current = open;
  }, [open]);

  const set = async (grants: CapabilityGrant[], mode: "ask" | "always") => {
    for (const grant of grants) {
      const write = latest.current.setPermission;
      if (!write) throw new Error(`Update Deck on ${machineName} to change this.`);
      await write(grant.capability, grant.scope, mode, mode === "always" && grant.delegate);
      await new Promise((done) => setTimeout(done));
    }
  };
  const apply = async (grants: CapabilityGrant[], at: number, text: string) => {
    next.current = at; setBusy(true);
    const undo = grants.every(g => g.scope.kind === "allProjects" && g.confirmedGlobal)
      ? () => { void run(() => set(grants, "always"), "Put back"); }
      : undefined;
    const ok = await run(() => set(grants, "ask"), text, undo);
    if (!ok) next.current = null;
    setBusy(false);
  };
  const remove = (grant: CapabilityGrant, at: number) => void apply([grant], at, `${name} will ask again about ${allowedLabel(grant)[0].toLowerCase() + allowedLabel(grant).slice(1)}`);
  const removeAll = () => { setAsking(false); void apply(list, 0, `${name} will ask again about all of them`); };
  const off = busy || !able;

  return <div className="al-allowed" ref={root}>
    {!able && list.length > 0 && <Note>Update Deck on {machineName} to change this.</Note>}
    {list.length > 0 && <Note>Saved approvals apply only where your current access allows them.</Note>}
    {list.length === 0 ? <Note>Nothing here. When you choose Always allow on a request, it shows up here.</Note> : <Group>
      {list.map((grant, at) => <Row key={grant.id} label={allowedLabel(grant)} note={<>
        {whereLabel(grant.scope, threads)}{grant.delegate && ". Can also approve this for other agents"}
        {modern && !grant.confirmedGlobal && <span className="al-allowed-wins">Older approval. Ask first may still require confirmation.</span>}
        {modern && overriddenBy(grant, policy.alwaysAsk) && <span className="al-allowed-wins">On your Always ask list, so {name} still asks.</span>}
      </>}>
        <Button label={`Remove: ${allowedLabel(grant)}, ${whereLabel(grant.scope, threads)}`} disabled={off} onClick={() => remove(grant, at)}>Remove</Button>
      </Row>)}
    </Group>}
    {list.length > 1 && (open
      ? <div onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setAsking(false); } }}>
        <Confirm danger title="Remove all of these?" actions={<>
          <Button onClick={() => setAsking(false)}>Keep them</Button>
          <Button kind="danger" disabled={off} onClick={removeAll}>Remove all</Button>
        </>}>{name} will ask again before doing them.</Confirm>
      </div>
      : <div className="al-allowed-all"><Button kind="quiet" disabled={off} onClick={() => setAsking(true)}>Remove all</Button></div>)}
  </div>;
}
