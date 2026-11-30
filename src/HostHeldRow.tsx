import { useState } from "react";
import type { HeldMessage } from "./generated/protocol";
import { splitTldr, withTldr } from "./tldr";

interface Props {
  message: HeldMessage;
  name: string;
  disabled: boolean;
  draining: boolean;
  onResume(): void;
  onEdit(text: string): Promise<unknown>;
  onRemove(): Promise<unknown>;
  onError(error: unknown): void;
}

export function HostHeldRow({ message, name, disabled, draining, onResume, onEdit, onRemove, onError }: Props) {
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const { text, tldr } = splitTldr(message.text);
  const save = async () => {
    if (!draft?.trim() || saving || disabled) return;
    setSaving(true);
    try {
      if (draft !== text) await onEdit(withTldr(draft, tldr));
      setDraft(null);
    } catch (error) { onError(error); }
    finally { setSaving(false); }
  };
  return <div className="queued-inline">
    {draft === null
      ? <button type="button" className="q-text" disabled={disabled} title="Edit held message" onClick={() => setDraft(text)}>{text}</button>
      : <textarea className="q-edit" aria-label={`Edit held message for ${name}`} rows={2} autoFocus disabled={disabled || saving} value={draft}
          onChange={event => setDraft(event.target.value)} onKeyDown={event => {
            if (event.key === "Escape") { event.preventDefault(); setDraft(null); }
            if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); void save(); }
          }} />}
    <div className="q-meta"><span className="q-for">{draining ? "Resuming" : "Paused"} for {name}</span>
      {draft !== null ? <>
        <button type="button" disabled={disabled || saving || !draft.trim()} onClick={() => void save()}>Save</button>
        <button type="button" disabled={saving} onClick={() => setDraft(null)}>Cancel</button>
      </> : <>
        <button type="button" aria-label={`Resume ${name}`} disabled={disabled} onClick={onResume}>Resume</button>
        <button type="button" aria-label={`Remove held message for ${name}`} disabled={disabled} onClick={() => void onRemove().catch(onError)}>Remove</button>
      </>}
    </div>
  </div>;
}

export function InterruptedReply({ name, disabled, retry, onError }: {
  name: string; disabled: boolean; retry(): Promise<unknown>; onError(error: unknown): void;
}) {
  const [requested, setRequested] = useState(false);
  return <div className="q-meta"><span role="status">Delivered · {name}’s reply was interrupted</span>
    <button type="button" disabled={disabled || requested} onClick={async () => {
      setRequested(true);
      try { await retry(); }
      catch (error) { setRequested(false); onError(error); }
    }}>{requested ? "Retry requested" : "Retry reply"}</button>
  </div>;
}
