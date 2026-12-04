import { useEffect, useRef, useState } from "react";
import type { Backend } from "./backend";
import { LOCAL_HOST_NAME } from "./hostFacts";
import { machineBlocksReview } from "./reviewQueue";
import { triageReviewers, triageDispatchReview, type TriagePull, type TriageReviewer } from "./triageApi";

type Options = Awaited<ReturnType<typeof triageReviewers>>["reviewers"];
type Receipt = Awaited<ReturnType<typeof triageDispatchReview>>;

interface Props {
  backend: Backend;
  cwd: string;
  repository: string;
  pr: TriagePull;
  mobile?: boolean;
  disabled: boolean;
  note: string;
  onNote(value: string): void;
  onAccepted(receipt: Receipt): void;
}

function accessLabel(access?: TriageReviewer["access"]): string {
  switch (access) {
    case "read": return "Read only";
    case "ask": return "Ask first";
    case "edits": return "Edits";
    case "full": return "Full access";
    default: return "";
  }
}

export function TriageReviewerPicker({ backend, cwd, repository, pr, mobile, disabled, note, onNote, onAccepted }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const sending = useRef(false);
  const [open, setOpen] = useState(false);
  const [attempt, retry] = useState(0);
  const [options, setOptions] = useState<Options | null>(null);
  const [selected, select] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const machine = backend.host?.name ?? LOCAL_HOST_NAME;
  const { number, head, baseHead } = pr;
  const choice = options?.find(row => row.id === selected && row.eligible);

  useEffect(() => {
    if (!open) return;
    const panel = dialog.current!;
    const button = trigger.current!;
    const place = () => {
      if (mobile) return;
      const rect = button.getBoundingClientRect();
      panel.style.left = Math.max(8, Math.min(rect.left, window.innerWidth - panel.offsetWidth - 8)) + "px";
      panel.style.bottom = Math.max(8, window.innerHeight - rect.top + 6) + "px";
    };
    panel.showModal();
    panel.focus({ preventScroll: true });
    place();
    window.addEventListener("resize", place);
    return () => { window.removeEventListener("resize", place); panel.close(); button.focus(); };
  }, [open, mobile]);

  useEffect(() => {
    if (!open) return;
    let active = true;
    setOptions(null); setError(""); select("");
    triageReviewers(backend, cwd, repository, { number, head, baseHead }).then(result => {
      if (active) setOptions(result.reviewers);
    }).catch(reason => { if (active) setError(machineBlocksReview(String(reason), machine) ?? String(reason)); });
    return () => { active = false; };
  }, [open, attempt, backend, cwd, repository, number, head, baseHead, machine]);

  async function request() {
    if (!choice || disabled || sending.current) return;
    sending.current = true;
    setBusy(true); setError("");
    try {
      const receipt = await triageDispatchReview(backend, cwd, repository, pr, choice.id, note.trim());
      onAccepted(receipt);
      setOpen(false);
    } catch (reason) {
      setError(machineBlocksReview(String(reason), machine) ?? String(reason));
    } finally {
      sending.current = false;
      setBusy(false);
    }
  }

  return <>
    <button ref={trigger} type="button" className="cr-ask-review" aria-expanded={open}
      disabled={disabled} onClick={() => setOpen(true)}>Ask an Agent ▾</button>
    {open && <dialog ref={dialog} tabIndex={-1} className="cr-reviewer-picker" aria-label="Ask an Agent"
      onCancel={event => { event.preventDefault(); if (!busy) setOpen(false); }}
      onClick={event => {
        if (busy || event.target !== event.currentTarget) return;
        const r = event.currentTarget.getBoundingClientRect();
        if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) setOpen(false);
      }}>
      <header><h2>Ask an Agent</h2><button type="button" aria-label="Close agent picker" disabled={busy} onClick={() => setOpen(false)}>×</button></header>
      <p className="cr-review-scope">PR #{number} · <code>{head.slice(0, 8)}</code> · {machine}</p>
      {error && <p role="alert">{error} {!options && <button onClick={() => retry(n => n + 1)}>Retry</button>}</p>}
      {!options && !error && <p role="status">Loading agents…</p>}
      {options?.length === 0 && <p>No configured agents on {machine}.</p>}
      {options && [true, false].map(linked => {
        const rows = options.filter(row => row.linked === linked);
        return rows.length > 0 && <fieldset key={String(linked)} disabled={busy}>
          <legend>{linked ? "In linked thread" : "Saved agents"}</legend>
          {rows.map(row => <button className="cr-reviewer-row" type="button" aria-pressed={row.id === selected}
            key={row.id} disabled={!row.eligible} onClick={() => select(row.id)}>
            <span className="cr-agent-initial" aria-hidden="true">{row.name.slice(0, 1)}</span>
            <span><strong>{row.name}</strong><small>{[row.provider, row.model, accessLabel(row.access), row.note, row.reason].filter(Boolean).join(" · ")}</small></span>
            {row.id === selected && <span aria-hidden="true">✓</span>}
          </button>)}
        </fieldset>;
      })}
      <label>Instructions <span>· optional</span>
        <textarea value={note} disabled={busy} maxLength={16000} rows={2} placeholder="What should this agent do? (Leave blank to review)" onChange={event => onNote(event.target.value)} />
      </label>
      {choice && <p className="cr-review-destination">{[choice.linked ? "Linked thread" : "Project thread", choice.destination, accessLabel(choice.access)].filter(Boolean).join(" · ")}</p>}
      <button type="button" className="cr-review-send" disabled={!choice || busy || disabled} onClick={() => void request()}>
        {busy ? "Sending…" : choice ? `Ask ${choice.name}` : "Choose an agent"}
      </button>
    </dialog>}
  </>;
}
