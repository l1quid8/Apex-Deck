import { useState } from "react";
import { copyText } from "../copyText.ts";
import type { DeliveryControls } from "./delivery.ts";
import "./pendingMessages.css";

const labels = {
  queued: "Queued on this device",
  sending: "Sending…",
  unconfirmed: "Delivery unconfirmed",
  review: "Needs review",
};

const shareRemoval = {
  return: "The shared items will return to Deck’s inbox.",
  discarded: "This also removes the shared items from Deck’s inbox.",
  accepted: "The machine already accepted this message. Removing the local copy clears the shared items from Deck’s inbox without sending them again.",
};

export function PendingMessages({ delivery, offline }: { delivery: DeliveryControls; offline: boolean }) {
  const [confirm, setConfirm] = useState("");
  const [problem, setProblem] = useState("");
  const [copied, setCopied] = useState("");
  const copy = async (id: string, text: string) => {
    setProblem("");
    if (await copyText(text)) setCopied(id);
    else setProblem("Couldn’t copy the message. Select its text to copy it.");
  };
  const act = (id: string, action: "discard" | "retry") => {
    setProblem("");
    try { delivery[action](id); setConfirm(""); }
    catch { setProblem("Couldn’t update this device’s queue. Check available storage."); }
  };
  return <section className="al-delivery" aria-label="Outgoing messages">
    {delivery.pending.map(({id, text, state, problem, shareOnRemove}, index) =>
      <article key={id}>
        <p>{text}</p>
        <strong role="status">{labels[state]}</strong>
        {problem && <span>{problem}</span>}
        {state === "queued" && <span>{offline ? "Open Deck when this machine is back online to send." : index > 0 ? "Waiting for the earlier message." : "Waiting for the machine."}</span>}
        {state !== "sending" && (confirm === id ?
          <div>
            <span>Remove this local copy? Copy the text first if you need it. This won’t stop work the machine already accepted.</span>
            {shareOnRemove && <span>{shareRemoval[shareOnRemove]}</span>}
            <button type="button" onClick={() => setConfirm("")}>Keep</button>
            <button type="button" onClick={() => act(id, "discard")}>Remove from queue</button>
          </div> :
          <div>
            {!offline && !index && state !== "queued" && <button type="button" onClick={() => act(id, "retry")}>Retry same request</button>}
            <button type="button" onClick={() => void copy(id, text)}>{copied === id ? "Copied" : "Copy text"}</button>
            <button type="button" onClick={() => setConfirm(id)}>Remove…</button>
          </div>)}
      </article>
    )}
    {problem && <span role="alert">{problem}</span>}
  </section>;
}
