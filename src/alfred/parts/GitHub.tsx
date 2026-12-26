// The GitHub page: connect, replace the token, disconnect. The token is saved on the assistant's computer and never read back.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button, Confirm, Field, Group, Note, Row, Status } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import { Failed, Paused, Unknown, useConnectors } from "./Connections.tsx";
import "./GitHub.css";

const TOKEN_PAGE = "https://github.com/settings/personal-access-tokens/new";
const onEscape = (close: () => void) => (e: KeyboardEvent) => { if (e.key !== "Escape") return; e.preventDefault(); e.stopPropagation(); close(); };

export function TokenForm({ onSaved, onCancel, text }: { onSaved: () => void; onCancel?: () => void; text: string }) {
  const { lane, run, offline } = useAlfred();
  const [token, setToken] = useState(""), [saving, setSaving] = useState(false);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => { if (onCancel) box.current?.focus(); }, []);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const value = token.trim();
    if (!value || saving || offline) return;
    setSaving(true);
    const saved = await run(() => lane.saveKey!("GITHUB_TOKEN", value), text);
    setSaving(false);
    if (saved) { setToken(""); onSaved(); }
    else box.current?.focus();
  };
  return <form className="al-github-form" onSubmit={submit} onKeyDown={onCancel && onEscape(onCancel)}>
    <Field label="GitHub token">
      <input ref={box} type="password" autoComplete="new-password" spellCheck={false} value={token} disabled={offline} readOnly={saving} onChange={(e) => setToken(e.target.value)} />
    </Field>
    <p className="al-note">Make a fine-grained token with read-only access, then paste it here. <a className="al-inline-link al-github-link" href={TOKEN_PAGE} target="_blank" rel="noreferrer">Open GitHub</a></p>
    <div className="al-github-actions">
      <Button type="submit" kind="main" disabled={offline || !token.trim() || saving}>{saving ? "Saving…" : "Connect"}</Button>
      {onCancel && <Button kind="quiet" onClick={onCancel}>Cancel</Button>}
    </div>
  </form>;
}

export default function GitHub() {
  const { lane, record, name, phone, run, machineName } = useAlfred();
  const { list, failed, on, reload } = useConnectors();
  const [open, setOpen] = useState<"replace" | "disconnect" | null>(null), [busy, setBusy] = useState(false);
  const root = useRef<HTMLDivElement>(null), ask = useRef<HTMLDivElement>(null), last = useRef(open);
  const connected = on("github"), paused = !!record.privacy?.localOnly;
  const promise = `${name} can read your code, issues and pull requests. It can't change them.`;
  // Focus goes to the safe button when the question opens, and back to what opened a box when it closes.
  useEffect(() => {
    const was = last.current; last.current = open;
    if (open === "disconnect") ask.current?.querySelector<HTMLElement>(".al-confirm button")?.focus();
    else if (!open && was) root.current?.querySelector<HTMLElement>(`[data-open=${was}] button`)?.focus();
  }, [open]);
  const close = () => setOpen(null);
  /** After something under the finger disappears, start again from the page title. */
  const focusTitle = () => (root.current?.closest("dialog") ?? root.current?.closest(".al-settings"))?.querySelector<HTMLElement>("[data-page-title]")?.focus({ preventScroll: true });
  const disconnect = async () => {
    setBusy(true);
    const done = await run(() => lane.removeKey!("GITHUB_TOKEN"), "GitHub is disconnected");
    if (done) focusTitle();
    setOpen(null); setBusy(false);
    await reload();
  };
  const saved = () => { setOpen(null); void reload(); };

  if (!list) return <div className="al-github" ref={root}>
    <Group><Row label="GitHub account" note={<Unknown failed={failed} />} /></Group>
    {failed && <Failed onRetry={() => void reload()} />}
  </div>;

  // A phone can't save or remove keys, so it only shows where things stand.
  const canEdit = !phone && !!lane.saveKey;
  const elsewhere = `Change this in Deck on ${machineName === "This Mac" ? "this Mac" : "your computer"}.`;
  return <div className="al-github" ref={root}>
    {connected && paused && <Paused what="GitHub is paused" />}
    {connected ? <>
      <Group note={promise}>
        <Row label="GitHub account" note={<Status state={paused ? "off" : "on"}>{paused ? "Paused" : "Connected"}</Status>}>
          {canEdit && <span data-open="replace"><Button label="Replace GitHub token" onClick={() => setOpen("replace")}>Replace token</Button></span>}
        </Row>
        {canEdit && open === "replace" && <div className="settings-row al-row stacked"><TokenForm text="GitHub token replaced" onSaved={saved} onCancel={close} /></div>}
      </Group>
      {canEdit && lane.removeKey && <div className="al-github-actions" data-open="disconnect"><Button kind="danger" onClick={() => setOpen("disconnect")}>Disconnect</Button></div>}
      {canEdit && open === "disconnect" && <div ref={ask} onKeyDown={onEscape(close)}>
        <Confirm danger title="Disconnect GitHub?" actions={<>
          <Button onClick={close}>Keep connected</Button>
          <Button kind="danger" disabled={busy} onClick={() => void disconnect()}>Disconnect</Button>
        </>}>{name} can't read from GitHub until you connect it again.</Confirm>
      </div>}
    </> : <Group>
      <Row stacked label={<Status state="off">Not connected</Status>} note={promise}>
        {canEdit && <TokenForm text="GitHub token saved" onSaved={() => { focusTitle(); void reload(); }} />}
      </Row>
    </Group>}
    {!canEdit && <Note>{elsewhere}</Note>}
  </div>;
}
