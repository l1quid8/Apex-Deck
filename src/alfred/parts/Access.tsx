// The one level of what the assistant may do. Full access asks before it is given.
import { useEffect, useRef, useState } from "react";
import { Button, Confirm, Segments } from "../kit.tsx";
import type { ParticipantConfig } from "../../types.ts";
import { ACCESS, useAlfred } from "../useAlfred.tsx";
import "./Access.css";

type Level = keyof typeof ACCESS;
const CHOICES = (Object.keys(ACCESS) as Level[]).map((id) => ({ id, label: ACCESS[id] }));
/** The host holds changes for "edits" the way it does for Ask first. */
export const levelOf = (access: ParticipantConfig["access"]): Level => access === "edits" ? "ask" : access;

export default function Access() {
  const { record, lane, name, access: saved, policy, modern, offline, save, say } = useAlfred(), access = levelOf(saved);
  const [asking, setAsking] = useState(false);
  const root = useRef<HTMLDivElement>(null), wasOpen = useRef(false);
  const reason = lane.settingsReadOnly;
  const open = asking && access !== "full" && !offline && !reason;
  const focusSafe = () => root.current?.querySelector<HTMLButtonElement>(".al-confirm button")?.focus();

  // Focus the safe button on opening, and go back to the control on closing.
  useEffect(() => {
    if (open) focusSafe();
    else if (wasOpen.current) root.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
    wasOpen.current = open;
  }, [open]);

  const change = (next: Level, text: string) => {
    // Without a saved profile there is nothing to hold the level, so say so instead of claiming it changed.
    if (!record.profile) say("Choose a model first.", { problem: true });
    else void save({ profile: { access: next } }, text);
  };
  const pick = (next: Level) => {
    if (reason) return;
    if (next === "full" && access !== "full") {
      if (open) focusSafe();
      setAsking(true);
      return;
    }
    setAsking(false);
    if (next !== saved) change(next, next === "read" ? `${name} is now read only` : `${name} now asks first`);
  };
  // An older service only reaches the projects it was given, and has no Always ask list.
  const where = modern ? "every thread" : "its projects";
  const folders = modern ? " Only folders you allow are available." : "";

  return <div ref={root} className="settings-row al-row stacked al-access" onKeyDown={(e) => {
    if (e.key === "Escape" && open) { e.preventDefault(); e.stopPropagation(); setAsking(false); }
  }}>
    {reason && <p className="al-note">Access is read-only on this computer.</p>}
    <Segments label="Access" value={access} options={CHOICES} disabled={!!reason} onChange={pick} />
    <p className="al-note">{access === "read" ? `${name} can read ${where}, but can't change or run anything.`
      : access === "ask" ? `${name} can read ${where}. It asks before making changes you haven't authorized.`
      : modern ? `${name} works in ${where} without asking, except for what is on your Always ask list.` : `${name} works in ${where} without asking.`}{folders}</p>
    {open && <Confirm title={`Give ${name} Full access?`} actions={<>
      <Button onClick={() => setAsking(false)}>Keep {ACCESS[access]}</Button>
      <Button kind="main" onClick={() => { setAsking(false); change("full", `${name} has Full access`); }}>Give Full access</Button>
    </>}>It can run commands, edit files, use apps and manage Deck in {where} without asking.{modern && (policy.alwaysAsk.length ? " It still asks for everything on your Always ask list." : " Your Always ask list is empty.")}{modern && " You still decide spending requests from other agents."}{folders}</Confirm>}
  </div>;
}
