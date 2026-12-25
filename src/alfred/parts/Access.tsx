import { useEffect, useRef, useState } from "react";
import { Button, Confirm, Segments } from "../kit.tsx";
import { offline, save, useSettings, type Access as Choice } from "../useAlfred.tsx";
import "./Access.css";

const CHOICES: { id: Choice; label: string }[] = [{ id: "read", label: "Read only" }, { id: "ask", label: "Ask first" }, { id: "full", label: "Full access" }];

export default function Access() {
  const s = useSettings();
  const [asking, setAsking] = useState(false);
  const root = useRef<HTMLDivElement>(null), wasOpen = useRef(false);
  const open = asking && s.access !== "full" && !offline;
  const current = CHOICES.find((c) => c.id === s.access)!.label;
  const focusSafe = () => root.current?.querySelector<HTMLButtonElement>(".al-confirm button")?.focus();

  // Focus the safe button on opening, and go back to the control on closing.
  useEffect(() => {
    if (open) focusSafe();
    else if (wasOpen.current) root.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
    wasOpen.current = open;
  }, [open]);

  const pick = (access: Choice) => {
    if (access === "full" && s.access !== "full") {
      if (open) focusSafe();
      setAsking(true);
      return;
    }
    setAsking(false);
    if (access !== s.access) save({ access }, access === "read" ? `${s.name} is now read only` : `${s.name} now asks first`);
  };

  return <div ref={root} className="settings-row al-row stacked al-access" onKeyDown={(e) => {
    if (e.key === "Escape" && open) { e.preventDefault(); e.stopPropagation(); setAsking(false); }
  }}>
    <Segments label="Access" value={s.access} options={CHOICES} onChange={pick} />
    <p className="al-note">{s.access === "read" ? `${s.name} can read every thread and project, but can't change or run anything.`
      : s.access === "ask" ? `${s.name} can read every thread and project. It asks before it changes anything, unless you asked for that change or already allowed it.`
      : `${s.name} works in every thread and project without asking, except for what is on your Always ask list.`}</p>
    {open && <Confirm title={`Give ${s.name} Full access?`} actions={<>
      <Button onClick={() => setAsking(false)}>Keep {current}</Button>
      <Button kind="main" onClick={() => { setAsking(false); save({ access: "full" }, `${s.name} has Full access`); }}>Give Full access</Button>
    </>}>It can run commands, edit files, use apps and manage Deck in every thread and project without asking. {s.askBefore.some((a) => !a.own) ? "It still asks for everything on your Always ask list." : "Your Always ask list is empty, so it won't ask about anything."}</Confirm>}
  </div>;
}
