// The Google page: Gmail and Drive, read only. Signing in needs the desktop app; keys are saved on the assistant's computer.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button, Confirm, Field, Group, Note, Row, Status } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import { Failed, Paused, Unknown, useConnectors } from "./Connections.tsx";
import "./Google.css";

const KEYS = ["GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET", "GOOGLE_REFRESH_TOKEN"] as const;
const SETUP_PAGE = "https://console.cloud.google.com/apis/credentials";
type SignIn = (args: { clientId: string; clientSecret: string }) => Promise<{ refreshToken: string }>;
const bridge = (): SignIn | undefined => (globalThis as { apexDeck?: { googleSignIn?: SignIn } }).apexDeck?.googleSignIn;
const reason = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause)).replace(/^.*?Error invoking remote method '[^']*': /, "").replace(/^Error: /, "");

export default function Google() {
  const { lane, record, name, phone, offline, run } = useAlfred();
  const { list, failed, on, reload } = useConnectors();
  const [id, setId] = useState(""), [secret, setSecret] = useState(""), [problem, setProblem] = useState("");
  const [stage, setStage] = useState<"" | "waiting" | "saving">(""), [asking, setAsking] = useState(false), [busy, setBusy] = useState(false);
  const root = useRef<HTMLDivElement>(null), attempt = useRef(0);
  const focus = (selector: string) => requestAnimationFrame(() => root.current?.querySelector<HTMLElement>(selector)?.focus());
  const focusTitle = () => (root.current?.closest("dialog") ?? root.current?.closest(".al-settings"))?.querySelector<HTMLElement>("[data-page-title]")?.focus({ preventScroll: true });
  const connected = on("gmail", "drive"), paused = !!record.privacy?.localOnly, signIn = bridge();
  useEffect(() => { if (asking) focus(".al-confirm button"); }, [asking]);

  const connect = async (e: FormEvent) => {
    e.preventDefault();
    if (stage || offline || !signIn || !lane.saveKey || !id.trim() || !secret.trim()) return;
    const mine = ++attempt.current, keys = [id.trim(), secret.trim()];
    setProblem(""); setStage("waiting"); focus("[data-cancel] button");
    try {
      const { refreshToken } = await signIn({ clientId: keys[0], clientSecret: keys[1] });
      if (mine !== attempt.current) return; // Cancelled: nothing is saved.
      setStage("saving");
      const saved = await run(async () => { for (const [i, value] of [...keys, refreshToken].entries()) await lane.saveKey!(KEYS[i], value); }, "Google sign-in saved");
      if (saved) { setId(""); setSecret(""); focusTitle(); }
      await reload();
    } catch (cause) {
      if (mine !== attempt.current) return;
      // An error can echo what was sent, so the ID and secret never reach the screen.
      setProblem(`Sign-in didn't finish. ${keys.reduce((text, key) => text.split(key).join("[hidden]"), reason(cause))}`);
    }
    setStage("");
  };
  const cancel = () => { attempt.current++; setStage(""); focus("button[type=submit]"); };
  const keep = () => { setAsking(false); focus("[data-disconnect] button"); };
  const disconnect = async () => {
    setBusy(true);
    const done = await run(async () => { for (const key of KEYS) await lane.removeKey!(key); }, "Google is disconnected");
    if (done) focusTitle();
    setAsking(false); setBusy(false);
    await reload();
  };
  const escape = (close: () => void) => (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } };

  if (!list) return <div className="al-google" ref={root}>
    <Group><Row label="Gmail and Drive" note={<Unknown failed={failed} />} /></Group>
    {failed && <Failed onRetry={() => void reload()} />}
  </div>;

  if (connected) return <div className="al-google" ref={root} onKeyDown={asking ? escape(keep) : undefined}>
    {paused && <Paused what="Google is paused" />}
    <Group note={`${name} can search and read Gmail and Drive. It never sends or changes anything.`}><Row label="Gmail and Drive" note={<Status state={paused ? "off" : "on"}>{paused ? "Paused" : "Connected"}</Status>} /></Group>
    {phone || !lane.removeKey ? <Note>Disconnect Google from Deck on your computer.</Note> : <div className="al-google-action" data-disconnect><Button kind="danger" onClick={() => setAsking(true)}>Disconnect</Button></div>}
    {asking && <Confirm danger title="Disconnect Google?" actions={<><Button onClick={keep}>Keep connected</Button><Button kind="danger" disabled={busy} onClick={() => void disconnect()}>Disconnect</Button></>}>{name} will no longer be able to read Gmail or Drive.</Confirm>}
  </div>;

  if (phone || !signIn || !lane.saveKey) return <div className="al-google" ref={root}>
    <Group><Row label="Gmail and Drive" note={<Status state="off">Not connected</Status>} /></Group>
    <Note>Connect Google from the Deck app on your computer. It then works here too.</Note>
  </div>;

  return <div className="al-google" ref={root} onKeyDown={stage === "waiting" ? escape(cancel) : undefined}>
    <form onSubmit={connect}>
      <Group note={`${name} will be able to search and read Gmail and Drive. It never sends or changes anything.`}>
        <Row stacked label="1. Paste your Google app's ID and secret" note="Make the app as a desktop app, and turn on the Gmail and Drive APIs.">
          <Field label="Client ID"><input type="text" autoComplete="off" spellCheck={false} value={id} disabled={offline || !!stage} onChange={(e) => setId(e.target.value)} /></Field>
          <Field label="Client secret"><input type="password" autoComplete="new-password" value={secret} disabled={offline || !!stage} onChange={(e) => setSecret(e.target.value)} /></Field>
          <a className="al-inline-link al-google-help" href={SETUP_PAGE} target="_blank" rel="noreferrer">Open Google's setup page</a>
        </Row>
        <Row stacked label="2. Sign in">
          {stage === "waiting"
            ? <div className="al-google-wait" data-cancel><span role="status">Waiting for Google…</span><Button onClick={cancel}>Cancel</Button></div>
            : <div className="al-google-action"><Button type="submit" kind="main" disabled={!!stage || !id.trim() || !secret.trim()}>{stage === "saving" ? "Saving…" : "Sign in with Google"}</Button></div>}
          {problem && <p className="al-google-error" role="alert">{problem}</p>}
        </Row>
      </Group>
    </form>
  </div>;
}
