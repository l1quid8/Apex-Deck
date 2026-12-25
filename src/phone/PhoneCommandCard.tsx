import { useId, useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import { useBackLayer } from "../backLayers";
import { Avatar } from "../Avatar";
import { answerLabel, choicesFor, requestLabel, scopeLine, type Answer } from "../approvalChoices";
import { copyText } from "../copyText";
import type { ProposedAction } from "../types";

interface Props {
  look: { seed: string; color: string };
  name: string;
  hostName: string;
  action: ProposedAction;
  request?: string;
  by?: string;
  deadline: string | null;
  answered: Answer | null;
  error: string;
  disabled: boolean;
  decide(answer: Answer): void;
}

/** The parent owns submission, expiry and retries. Dismissing the sheet never answers. */
export function PhoneCommandCard({ look, name, hostName, action, request, by, deadline, answered, error, disabled, decide }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const code = useRef<HTMLPreElement>(null);
  const start = useRef<number | null>(null);
  const id = useId();
  const [open, setOpen] = useState(false);
  useBackLayer(() => dialog.current?.close(), open);
  const [confirm, setConfirm] = useState(false);
  const [copyLabel, setCopyLabel] = useState("Copy");
  const [progress, setProgress] = useState<number | null>(null);
  const preview = useRef<HTMLElement>(null);
  const [wrapped, setWrapped] = useState(false);
  // Bound explicit lines first. A single long argument can also wrap past three rows.
  const lines = action.detail.split(/\r\n?|\n/, 4);
  const snippet = lines.slice(0, 3).join("\n");
  useLayoutEffect(() => {
    const el = preview.current;
    if (!el) return;
    const check = () => setWrapped(el.scrollHeight > el.clientHeight);
    const observer = new ResizeObserver(check);
    observer.observe(el);
    check();
    return () => observer.disconnect();
  }, [snippet]);
  const label = requestLabel(name, action);
  const scope = scopeLine(name, action);
  const measure = () => {
    const el = code.current;
    if (!el) return;
    const range = el.scrollHeight - el.clientHeight;
    if (range <= 1) setProgress(null);
    else setProgress(range - el.scrollTop <= 1 ? 100 : Math.max(0, Math.floor(100 * el.scrollTop / range)));
  };
  useLayoutEffect(() => {
    if (!open || !code.current) return;
    if (!dialog.current?.open) dialog.current?.showModal();
    const observer = new ResizeObserver(measure);
    observer.observe(code.current);
    measure();
    return () => observer.disconnect();
  }, [open, action.detail]);
  function show(always: boolean) {
    setConfirm(always);
    if (open) return;
    setOpen(true);
    setCopyLabel("Copy");
  }
  function swipe(event: PointerEvent) {
    if (start.current !== null && event.clientY - start.current > 55) dialog.current?.close();
    start.current = null;
  }
  const buttons = (
    <div className="ph-command-actions">
      {choicesFor(action).slice().reverse().map(answer => (
        <button type="button" key={answer} data-answer={answer} disabled={disabled}
          onClick={() => answer === "always" ? show(true) : decide(answer)}>
          {answer === answered ? answerLabel(action, answer).done : answerLabel(action, answer).ask}
        </button>
      ))}
    </div>
  );
  const notice = <>
    {action.risky && <p>{scope}</p>}
    {deadline && <span>{deadline}</span>}
    {error && <p role="alert">{error}</p>}
  </>;
  return (
    <div className="ph-command" role="group" aria-label={label} data-request={request} data-by={by}
      data-answered={answered !== null ? "" : undefined}>
      <button type="button" className="ph-command-toggle" aria-haspopup="dialog" aria-controls={id}
        aria-expanded={open} onClick={() => show(false)}>
        <Avatar seed={look.seed} color={look.color} size="sm" />
        <span><b style={{ color: look.color }}>{name}</b>{label.slice(name.length)}</span>
        <span aria-hidden="true">›</span>
      </button>
      <button type="button" className="ph-command-preview" aria-haspopup="dialog" aria-controls={id}
        aria-expanded={open} onClick={() => show(false)}>
        <code ref={preview}>{snippet}</code>
        {(lines.length > 3 || wrapped) && <span>… Show full command</span>}
      </button>
      {notice}
      {buttons}
      <dialog ref={dialog} id={id} className="ph-command-sheet" aria-label={label}
        onClick={event => { if (event.target === event.currentTarget && event.clientY < event.currentTarget.getBoundingClientRect().top) event.currentTarget.close(); }}
        onClose={() => { setOpen(false); setConfirm(false); setProgress(null); }}>
        {open && <>
          <div className="ph-command-bar" onPointerDown={event => {
            if ((event.target as Element).closest("button")) return;
            start.current = event.clientY;
            event.currentTarget.setPointerCapture(event.pointerId);
          }} onPointerUp={swipe} onPointerCancel={() => { start.current = null; }}>
            <button type="button" onClick={() => dialog.current?.close()}>Close</button>
            <strong>{confirm ? "Always allow?" : "Review command"}</strong>
            <button type="button" onClick={async () => setCopyLabel(await copyText(action.detail) ? "Copied" : "Retry")}>{copyLabel}</button>
          </div>
          <div className="ph-command-context">{label} · Runs on {hostName}</div>
          <pre tabIndex={0} aria-label="Command" ref={code} onScroll={measure}>{action.detail}</pre>
          <div className="ph-command-nav">
            <span>{action.detail.length.toLocaleString()} characters{progress !== null && ' · ' + progress + '%'}</span>
            {progress !== null && <button type="button" onClick={() => {
              const el = code.current;
              if (el) el.scrollTop = progress === 100 ? 0 : el.scrollHeight;
            }}>{progress === 100 ? "Top ↑" : "End ↓"}</button>}
          </div>
          {notice}
          {confirm ? <>
            {!action.risky && <p>{scope}</p>}
            <div className="ph-command-actions">
              <button type="button" onClick={() => setConfirm(false)}>Back</button>
              <button type="button" disabled={disabled} onClick={() => decide("always")}>Confirm always</button>
            </div>
          </> : buttons}
        </>}
      </dialog>
    </div>
  );
}
