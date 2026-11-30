import { useState } from "react";
import type { ParticipantHold } from "../generated/protocol";
import { splitTldr, withTldr } from "../tldr";

export type PhoneHoldAction = { kind: "resume" } | { kind: "edit"; messageId: string; text: string } | { kind: "remove"; messageId: string };

export function PhoneParticipantHold({ name, hold, disabled, tag, act }: {
  name: string; hold: ParticipantHold; disabled: boolean; tag(): void; act(action: PhoneHoldAction): Promise<void>;
}) {
  const [editing, setEditing] = useState<{ id: string; text: string } | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const run = async (action: PhoneHoldAction) => {
    setPending(true);
    setError("");
    try { await act(action); setEditing(null); }
    catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setPending(false); }
  };
  const locked = disabled || pending;
  return <section className="ph-queued held" aria-label={`Messages held for ${name}`}>
    <div className="ph-queued-meta">
      <strong className="ph-queued-line" role="status">{name} {hold.draining ? "is resuming" : "is paused"}</strong>
      <span className="ph-queued-actions">
        <button type="button" disabled={locked} onClick={tag}>Tag {name}</button>
        <button type="button" disabled={locked || hold.draining} onClick={() => void run({ kind: "resume" })}>Resume {name}</button>
      </span>
    </div>
    {hold.error && <p role="status">{hold.error}</p>}
    {hold.queue.map(row => {
      const body = splitTldr(row.text);
      return <div className="ph-held-row" key={row.id}>
        {editing?.id === row.id ? <>
          <textarea aria-label={`Edit held message for ${name}`} value={editing.text} onChange={event => setEditing({ id: row.id, text: event.target.value })} />
          <span className="ph-queued-actions">
            <button type="button" disabled={locked || !editing.text.trim()} onClick={() => void run({ kind: "edit", messageId: row.id, text: withTldr(editing.text, body.tldr) })}>Save</button>
            <button type="button" onClick={() => setEditing(null)}>Cancel</button>
          </span>
        </> : <>
          <div className="ph-msg human"><p>{body.text}</p></div>
          <div className="ph-queued-meta"><span>Held for {name}</span><span className="ph-queued-actions">
            <button type="button" disabled={locked} aria-label={`Edit held message: ${body.text}`} onClick={() => setEditing({ id: row.id, text: body.text })}>Edit</button>
            <button type="button" disabled={locked} aria-label={`Remove held message: ${body.text}`} onClick={() => void run({ kind: "remove", messageId: row.id })}>Remove</button>
          </span></div>
        </>}
      </div>;
    })}
    {error && <p role="alert">{error}</p>}
  </section>;
}

export function PhoneInterruptedWorkReply({ name, disabled, retry }: { name: string; disabled: boolean; retry(): Promise<void> }) {
  const [requested, setRequested] = useState(false);
  const [error, setError] = useState("");
  return <div className="ph-queued-meta">
    <span role="status">Delivered · {name}’s reply was interrupted</span>
    <span className="ph-queued-actions"><button type="button" disabled={disabled || requested} onClick={async () => {
      setRequested(true);
      setError("");
      try { await retry(); }
      catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); setRequested(false); }
    }}>{requested ? "Retry requested" : "Retry reply"}</button></span>
    {error && <p role="alert">{error}</p>}
  </div>;
}
