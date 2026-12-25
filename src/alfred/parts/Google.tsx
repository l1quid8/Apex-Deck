// The Google page: Gmail and Drive, read only.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button, Confirm, Field, Group, Note, Row, Status } from "../kit.tsx";
import { getSettings, go, offline, save, say, useSettings } from "../useAlfred.tsx";
import { onPhone } from "../host.ts";
import "./Google.css";

export default function Google() {
  const s = useSettings();
  const [id, setId] = useState(""), [secret, setSecret] = useState("");
  const [waiting, setWaiting] = useState(false), [asking, setAsking] = useState(false);
  const root = useRef<HTMLDivElement>(null), timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const focus = (selector: string) => requestAnimationFrame(() => root.current?.querySelector<HTMLElement>(selector)?.focus());
  // Undo can switch the page over mid-way, so drop any wait or question left from before.
  useEffect(() => { setWaiting(false); setAsking(false); return () => clearTimeout(timer.current); }, [s.google.on]);
  useEffect(() => { if (asking) focus(".al-confirm button"); }, [asking]);

  const signIn = (e: FormEvent) => {
    e.preventDefault();
    if (waiting || offline || !id.trim() || !secret.trim()) return;
    setWaiting(true); focus("[data-cancel] button");
    timer.current = setTimeout(() => {
      setWaiting(false);
      save({ google: { on: true, email: "demo@example.com" } }, "Google is connected");
      if (getSettings().google.on) { setId(""); setSecret(""); focus("[data-disconnect] button"); } else focus("button[type=submit]");
    }, 1200);
  };
  const cancel = () => { clearTimeout(timer.current); setWaiting(false); focus("button[type=submit]"); };
  const keep = () => { setAsking(false); focus("[data-disconnect] button"); };
  const disconnect = () => {
    setAsking(false);
    save({ google: { on: false, email: "" } }, "Google is disconnected");
    if (getSettings().google.on) focus("[data-disconnect] button");
    else requestAnimationFrame(() => (root.current?.closest(".al-screen") ?? root.current?.closest(".al-settings"))?.querySelector<HTMLElement>("[data-page-title]")?.focus());
  };
  const escape = (close: () => void) => (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } };

  if (s.google.on) return <div className="al-google" ref={root} onKeyDown={asking ? escape(keep) : undefined}>
    {s.localOnly && <Note>Google is paused while Local only is on. Change it in <button type="button" className="al-inline-link" onClick={() => go("advanced")}>Advanced</button>.</Note>}
    <Group note={`${s.name} can search and read Gmail and Drive. It never sends or changes anything.`}><Row label={s.google.email} note={<Status state={s.localOnly ? "off" : "on"}>{s.localOnly ? "Paused" : "Connected"}</Status>} /></Group>
    <div className="al-google-action" data-disconnect><Button kind="danger" onClick={() => setAsking(true)}>Disconnect</Button></div>
    {asking && <Confirm danger title="Disconnect Google?" actions={<><Button onClick={keep}>Keep connected</Button><Button kind="danger" onClick={disconnect}>Disconnect</Button></>}>{s.name} will no longer be able to read Gmail or Drive.</Confirm>}
  </div>;

  if (onPhone) return <div className="al-google" ref={root}><Note>Connect Google from Deck on your computer. It then works here too.</Note></div>;

  return <div className="al-google" ref={root} onKeyDown={waiting ? escape(cancel) : undefined}>
    <form onSubmit={signIn}>
      <Group note={`${s.name} will be able to search and read Gmail and Drive. It never sends or changes anything.`}>
        <Row stacked label="1. Paste your Google app's ID and secret">
          <Field label="Client ID"><input type="text" autoComplete="off" spellCheck={false} value={id} disabled={offline || waiting} onChange={(e) => setId(e.target.value)} /></Field>
          <Field label="Client secret"><input type="password" autoComplete="new-password" value={secret} disabled={offline || waiting} onChange={(e) => setSecret(e.target.value)} /></Field>
          <button type="button" className="al-inline-link al-google-help" onClick={() => say("Opens the setup guide in the real app")}>How to get these</button>
        </Row>
        <Row stacked label="2. Sign in">
          {waiting
            ? <div className="al-google-wait" data-cancel><span role="status">Waiting for Google…</span><Button onClick={cancel}>Cancel</Button></div>
            : <div className="al-google-action"><Button type="submit" kind="main" disabled={!id.trim() || !secret.trim()}>Sign in with Google</Button></div>}
        </Row>
      </Group>
    </form>
  </div>;
}
