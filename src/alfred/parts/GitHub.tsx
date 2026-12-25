// The GitHub page: connect, replace the token, disconnect.
import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button, Confirm, Field, Group, Note, Row, Status } from "../kit.tsx";
import { getSettings, go, offline, save, say, useSettings } from "../useAlfred.tsx";
import "./GitHub.css";

const promise = (name: string) => `${name} can read your code, issues and pull requests. It can't change them.`;
/** After something under the finger disappears, start again from the page title. */
const focusTitle = () => setTimeout(() => document.querySelector<HTMLElement>("[data-page-title]")?.focus({ preventScroll: true }));
const onEscape = (close: () => void) => (e: KeyboardEvent) => { if (e.key !== "Escape") return; e.preventDefault(); e.stopPropagation(); close(); };

function TokenForm({ replacing, onDone, onCancel }: { replacing?: boolean; onDone: () => void; onCancel?: () => void }) {
  const [token, setToken] = useState(""), [checking, setChecking] = useState(false), [failed, setFailed] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined), box = useRef<HTMLInputElement>(null), errorId = useId();
  useEffect(() => () => clearTimeout(timer.current), []);
  useEffect(() => { if (replacing) box.current?.focus(); }, []);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!token.trim() || checking || offline) return;
    setFailed(false); setChecking(true);
    timer.current = setTimeout(() => {
      setChecking(false);
      if (token.trim().length < 8) { setFailed(true); box.current?.focus(); return; }
      const before = getSettings().github;
      save({ github: { on: true } }, "GitHub is connected");
      if (getSettings().github === before) return; // Not saved: keep the box so they can try again.
      if (replacing) say("GitHub token replaced"); // The old token is gone, so there is nothing to undo.
      setToken(""); onDone();
    }, 1000);
  };
  return <form className="al-github-form" onSubmit={submit} onKeyDown={onCancel && onEscape(onCancel)}>
    <Field label="GitHub token">
      <input ref={box} type="password" autoComplete="new-password" spellCheck={false} value={token} disabled={offline} readOnly={checking}
        aria-invalid={failed || undefined} aria-describedby={failed ? errorId : undefined} onChange={(e) => { setToken(e.target.value); setFailed(false); }} />
    </Field>
    {failed && <p className="al-github-error" id={errorId} role="alert">That token didn't work. Check it and try again.</p>}
    <p className="al-note">Make a fine-grained token with read-only access, then paste it here. <button type="button" className="al-inline-link al-github-link" onClick={() => say("Opens github.com in the real app")}>Open GitHub</button></p>
    <div className="al-github-actions">
      <Button type="submit" kind="main" disabled={!token.trim() || checking}>{checking ? "Checking…" : "Connect"}</Button>
      {onCancel && <Button kind="quiet" onClick={onCancel}>Cancel</Button>}
    </div>
    <span className="al-github-live" role="status">{checking ? "Checking…" : ""}</span>
  </form>;
}

function Connected({ name, paused }: { name: string; paused: boolean }) {
  const [open, setOpen] = useState<"replace" | "disconnect" | null>(null);
  const actions = useRef<HTMLDivElement>(null), ask = useRef<HTMLDivElement>(null), replace = useRef<HTMLSpanElement>(null), last = useRef(open);
  // Focus goes to the safe button when the question opens, and back to what opened a box when it closes.
  useEffect(() => {
    const was = last.current; last.current = open;
    if (open === "disconnect") ask.current?.querySelector<HTMLElement>(".al-confirm button")?.focus();
    else if (!open && was) (was === "replace" ? replace : actions).current?.querySelector<HTMLElement>("button")?.focus();
  }, [open]);
  const close = () => setOpen(null);
  return <div className="al-github">
    {paused && <Note>GitHub is paused while Local only is on. Change it in <button type="button" className="al-inline-link" onClick={() => go("advanced")}>Advanced</button>.</Note>}
    <Group note={promise(name)}>
      <Row label="GitHub account" note={<Status state={paused ? "off" : "on"}>{paused ? "Paused" : "Connected"}</Status>}>
        <span ref={replace}><Button label="Replace GitHub token" onClick={() => setOpen("replace")}>Replace token</Button></span>
      </Row>
      {open === "replace" && <div className="settings-row al-row stacked"><TokenForm replacing onDone={close} onCancel={close} /></div>}
    </Group>
    <div className="al-github-actions" ref={actions}><Button kind="danger" onClick={() => setOpen("disconnect")}>Disconnect</Button></div>
    {open === "disconnect" && <div ref={ask} onKeyDown={onEscape(close)}>
      <Confirm danger title="Disconnect GitHub?" actions={<>
        <Button onClick={close}>Keep connected</Button>
        <Button kind="danger" onClick={() => { save({ github: { on: false } }, "GitHub is disconnected"); if (getSettings().github.on) close(); else focusTitle(); }}>Disconnect</Button>
      </>}>{name} can't read from GitHub until you connect it again.</Confirm>
    </div>}
  </div>;
}

export default function GitHub() {
  const s = useSettings();
  if (s.github.on) return <Connected name={s.name} paused={s.localOnly} />;
  return <Group>
    <Row stacked label={<Status state="off">Not connected</Status>} note={promise(s.name)}>
      <TokenForm onDone={focusTitle} />
    </Row>
  </Group>;
}
