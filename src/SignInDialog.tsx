import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Backend, ProviderLogin } from "./backend";
import { copyText } from "./copyText.ts";
import { LOGIN_NAMES, useSignIn, type LoginTool } from "./useProviderLogins.ts";
import "./provider-dialog.css";

/** What each login is for, said only where a machine keeps two. */
const STORE_LABEL: Record<ProviderLogin["store"], string> = { person: "For Full access agents", deck: "For every other agent" };

/** Sign a tool in to its subscription: open the tool's own page, and enter or bring back a code. */
export function SignInDialog({ backend, tool, stores, onClose, onDone }: {
  backend: Backend;
  tool: LoginTool;
  /** The logins to make, one after the other. */
  stores: ProviderLogin["store"][];
  onClose: () => void;
  onDone: () => void;
}) {
  const [at, setAt] = useState(0);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const opener = document.activeElement;
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close.current(); } };
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("keydown", key, true); if (opener instanceof HTMLElement && opener.isConnected) opener.focus(); };
  }, []);
  return createPortal(
    <div className="confirm-backdrop">
      <div className="confirm connection-dialog provider-dialog sign-in-dialog" role="dialog" aria-modal="true" aria-labelledby="sign-in-title">
        <strong id="sign-in-title">Sign in to {LOGIN_NAMES[tool]}</strong>
        {stores.length > 1 && <p className="muted">{STORE_LABEL[stores[at]]} · {at + 1} of {stores.length}</p>}
        <SignInStep key={stores[at]} backend={backend} tool={tool} store={stores[at]} onClose={onClose}
          onDone={() => { onDone(); if (at + 1 < stores.length) setAt(at + 1); else onClose(); }} />
      </div>
    </div>,
    document.body,
  );
}

function SignInStep({ backend, tool, store, onClose, onDone }: { backend: Backend; tool: LoginTool; store: ProviderLogin["store"]; onClose: () => void; onDone: () => void }) {
  const { step, problem, submit, again } = useSignIn(backend, tool, store);
  const [code, setCode] = useState("");
  const [copied, setCopied] = useState(false);
  const [openProblem, setOpenProblem] = useState("");
  const done = useRef(onDone);
  done.current = onDone;
  const stage = step?.stage;
  useEffect(() => { if (stage === "done") done.current(); }, [stage]);
  const failed = stage === "failed" || (!step && !!problem);
  const waiting = stage === "waiting" && !!step?.url;
  const open = () => { setOpenProblem(""); backend.openTarget(step!.url!, null, false).catch((error: unknown) => setOpenProblem(error instanceof Error ? error.message : String(error))); };
  const send = () => { const typed = code.trim(); setCode(""); void submit(typed); };
  return (
    <form onSubmit={(event) => { event.preventDefault(); if (code.trim()) send(); }}>
      {waiting && step.kind === "device_code" && step.code && <div className="sign-in-code">
        <output aria-label="Code">{step.code}</output>
        <button type="button" className="ghost" onClick={() => void copyText(step.code!).then(setCopied)}>{copied ? "Copied" : "Copy"}</button>
      </div>}
      {waiting && step.kind === "paste_code" && <label>Code from the page
        <input name="sign-in-code" type="password" autoComplete="off" spellCheck={false} value={code} onChange={(event) => setCode(event.target.value)} />
      </label>}
      {!failed && !waiting && <p className="muted" role="status">{stage === "checking" ? "Finishing…" : "Getting the sign-in page…"}</p>}
      {(problem || openProblem) && <div className="conn-test bad" role="alert">{problem || openProblem}</div>}
      <div className="confirm-actions">
        <button type="button" onClick={onClose}>Cancel</button>
        {failed && <button type="button" className="primary" onClick={again}>Try again</button>}
        {waiting && <button type="button" className={code.trim() ? "" : "primary"} onClick={open}>Open sign-in page</button>}
        {waiting && step.kind === "paste_code" && <button type="submit" className={code.trim() ? "primary" : ""} disabled={!code.trim()}>Sign in</button>}
      </div>
    </form>
  );
}
