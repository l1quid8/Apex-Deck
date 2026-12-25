// "Always allowed": what the user answered "Always allow" to, so they can take it back.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button, Confirm, Group, Note, Row } from "../kit.tsx";
import { getSettings, save, useSettings } from "../useAlfred.tsx";
import "./Allowed.css";

export default function Allowed() {
  const s = useSettings();
  const root = useRef<HTMLDivElement>(null), next = useRef<number | null>(null), was = useRef(false);
  const [asking, setAsking] = useState(false);
  const used = s.access === "ask", several = s.allowed.length > 1, open = asking && several;
  const find = (selector: string) => root.current?.querySelector<HTMLElement>(selector);

  // After a removal, focus moves to the Remove button that took its place.
  useLayoutEffect(() => {
    if (next.current === null) return;
    const buttons = root.current?.querySelectorAll<HTMLElement>(".al-row button") ?? [];
    const to = buttons[Math.min(next.current, buttons.length - 1)] ?? document.querySelector<HTMLElement>("[data-page-title]");
    next.current = null;
    to?.focus();
  }, [s.allowed]);
  // The question opens on the safe button and closes back onto "Remove all".
  useEffect(() => {
    if (open) find(".al-confirm button")?.focus();
    else if (was.current) find(".al-allowed-all button")?.focus();
    was.current = open;
  }, [open]);

  const remove = (id: string, label: string, at: number) => {
    next.current = at;
    save({ allowed: s.allowed.filter((a) => a.id !== id) }, used ? `Will ask again about ${label[0].toLowerCase() + label.slice(1)}` : `Removed ${label}`);
    if (getSettings().allowed === s.allowed) next.current = null; // not saved
  };
  const removeAll = () => {
    next.current = 0;
    save({ allowed: [] }, used ? "Will ask again about all of them" : "Removed all of them");
    if (getSettings().allowed === s.allowed) next.current = null;
    setAsking(false);
  };

  return <div className="al-allowed" ref={root}>
    {!used && <Note>This list is only used with Ask first.</Note>}
    {used && s.allowed.length > 0 && <Note>{s.name} does these without asking.</Note>}
    {s.allowed.length === 0 ? <Note>Nothing here. When you choose Always allow on a request, it shows up here.</Note> : <Group>
      {s.allowed.map((a, at) => <Row key={a.id} label={a.label} note={`Since ${a.since}`}>
        <Button label={`Remove: ${a.label}`} onClick={() => remove(a.id, a.label, at)}>Remove</Button>
      </Row>)}
    </Group>}
    {several && (open
      ? <div onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setAsking(false); } }}>
        <Confirm danger title="Remove all of these?" actions={<>
          <Button onClick={() => setAsking(false)}>Keep them</Button>
          <Button kind="danger" onClick={removeAll}>Remove all</Button>
        </>}>{used ? `${s.name} will ask again before doing them.` : null}</Confirm>
      </div>
      : <div className="al-allowed-all"><Button kind="quiet" onClick={() => setAsking(true)}>Remove all</Button></div>)}
  </div>;
}
