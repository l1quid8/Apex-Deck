// The user's own computer: whether the assistant may work on it, and its own folder there.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { onPhone } from "../host.ts";
import { offline, say, save, short, getSettings, useSettings } from "../useAlfred.tsx";
import { Button, Confirm, Group, Note, Row, Switch } from "../kit.tsx";
import "./Mac.css";

const HERE = onPhone ? "your Mac" : "this Mac";

export default function Mac() {
  const s = useSettings();
  const [asking, setAsking] = useState(false);
  const [editing, setEditing] = useState(false);
  /** What is typed but not saved yet. null shows the saved folder. */
  const [draft, setDraft] = useState<string | null>(null);
  const top = useRef<HTMLDivElement>(null), confirm = useRef<HTMLDivElement>(null), folderBox = useRef<HTMLFormElement>(null);
  const change = useRef<HTMLDivElement>(null), refocus = useRef<"switch" | "change" | null>(null);

  useEffect(() => { if (asking) confirm.current?.querySelector("button")?.focus(); }, [asking]);
  useEffect(() => { if (editing) folderBox.current?.querySelector("input")?.focus(); }, [editing]);
  useEffect(() => {
    if (refocus.current === "switch") top.current?.querySelector("input")?.focus();
    if (refocus.current === "change") change.current?.querySelector("button")?.focus();
    refocus.current = null;
  });

  const setOn = (on: boolean) => save({ mac: { ...getSettings().mac, on } }, on ? `${s.name} can work on ${HERE}` : `${s.name} can't run anything on ${HERE}`);
  const closeAsk = () => { refocus.current = "switch"; setAsking(false); };
  const commit = () => {
    const folder = draft?.trim().replace(/(?<=.)\/+$/, "");
    setDraft(null);
    const mac = getSettings().mac;
    if (folder && folder !== mac.folder && folder !== short(mac.folder)) save({ mac: { ...mac, folder } }, "Folder changed");
  };
  const done = (keep: boolean) => { if (keep) commit(); else setDraft(null); refocus.current = "change"; setEditing(false); };
  const escape = (run: () => void) => (e: KeyboardEvent) => { if (e.key !== "Escape") return; e.preventDefault(); e.stopPropagation(); run(); };

  const value = draft ?? s.mac.folder;
  const box = (submit: (e: FormEvent) => void) => <form className="al-mac-form" ref={folderBox} onSubmit={submit}
    onKeyDown={escape(() => editing ? done(false) : setDraft(null))}
    onBlur={(e) => { if (e.relatedTarget && e.currentTarget.contains(e.relatedTarget)) return; commit(); setEditing(false); }}>
    <input id="al-mac-folder" type="text" aria-label="Folder" value={value} disabled={offline} spellCheck={false} autoCapitalize="off" autoComplete="off" onChange={(e) => setDraft(e.target.value)} />
    {/* Keeps the box from saving half-way when a button beside it is pressed. */}
    <div className="al-mac-actions" onMouseDown={(e) => e.preventDefault()}>
      <Button onClick={() => say("Opens the folder picker in the real app")}>Browse…</Button>
      {editing && <>
        <Button type="submit" kind="main" disabled={!value.trim()}>Use this folder</Button>
        <Button kind="quiet" onClick={() => done(false)}>Cancel</Button>
      </>}
    </div>
  </form>;

  return <>
    <Group>
      <div ref={top}>
        <Row label={`Let ${s.name} work on ${HERE}`} note={s.access === "read" ? "Read only is on, so it can't run or change anything." : undefined}>
          <Switch label={`Let ${s.name} work on ${HERE}`} on={s.mac.on} onChange={(on) => { if (on) setOn(true); else setAsking(!asking); }} />
        </Row>
      </div>
      {asking && s.mac.on && <div ref={confirm} className="al-mac-confirm" onKeyDown={escape(closeAsk)}>
        <Confirm title={`Stop using ${HERE}?`} actions={<>
          <Button onClick={closeAsk}>Keep using it</Button>
          <Button kind="danger" onClick={() => { closeAsk(); setEditing(false); setDraft(null); setOn(false); }}>Stop using it</Button>
        </>}>{s.name} can still chat, but can't run anything {onPhone ? "on your Mac" : "here"}. Files stay where they are.</Confirm>
      </div>}
      {onPhone ? <Row label="Its own folder" note={short(s.mac.folder)} />
        : !s.mac.on ? <Row label="Folder" htmlFor="al-mac-folder" stacked>{box((e) => { e.preventDefault(); commit(); })}</Row>
        : editing ? <Row label="Its own folder" htmlFor="al-mac-folder" stacked>{box((e) => { e.preventDefault(); done(true); })}</Row>
        : <Row label="Its own folder" note={short(s.mac.folder)}><div ref={change}><Button label="Change folder" onClick={() => setEditing(true)}>Change…</Button></div></Row>}
    </Group>
    {onPhone ? <Note>Using apps on your Mac, like clicking and typing, is set for all agents in Deck on your computer.</Note> : <Note>Using apps on {HERE}, like clicking and typing, is set for all agents in <button type="button" className="al-inline-link" onClick={() => (window as any).__mkOpenAppSettings?.("computer")}>app Settings</button>.</Note>}
  </>;
}
