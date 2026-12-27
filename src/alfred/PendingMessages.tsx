import { useState } from "react";
import { copyText } from "../copyText.ts";
import { pathBase } from "../paths.ts";
import { deliveryLabels, type DeliveryControls, type TransferReview } from "./delivery.ts";
import "./pendingMessages.css";

const shareRemoval = {
  return: "The shared items will return to Deck’s inbox.",
  discarded: "This also removes the shared items from Deck’s inbox.",
  accepted: "The machine already accepted this message. Removing the local copy clears the shared items from Deck’s inbox without sending them again.",
};

export function PendingMessages({ delivery, offline, onAppend }: {
  delivery: DeliveryControls | TransferReview; offline: boolean; onAppend?: (text: string) => void;
}) {
  const held = "owner" in delivery;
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
    try {
      if (action === "discard") delivery.discard(id);
      else if (!held) delivery.retry(id);
      setConfirm("");
    }
    catch { setProblem("Couldn’t update this device’s queue. Check available storage."); }
  };
  return <section className="al-delivery" aria-label={held ? "Messages held after a move" : "Outgoing messages"}>
    {delivery.pending.map(({id, text, state, problem, shareOnRemove}, index) => {
      const files: string[] = [];
      const body = held ? text.replace(/^Attached (?:image|video|audio|file|folder): (.*)$/gm, (_, path: string) => {
        files.push(pathBase(path));
        return "";
      }).trimEnd() : text;
      return <article key={id}>
        {body && <p>{body}</p>}
        {files.length > 0 && <span>Reattach {files.join(", ")} on this machine.</span>}
        <strong role="status">{deliveryLabels[state]}</strong>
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
            {!held && !offline && !index && state !== "queued" && <button type="button" onClick={() => act(id, "retry")}>Retry same request</button>}
            {held && body && onAppend && <button type="button" onClick={() => onAppend(body)}>Append to draft</button>}
            {body && <button type="button" onClick={() => void copy(id, body)}>{copied === id ? "Copied" : "Copy text"}</button>}
            <button type="button" onClick={() => setConfirm(id)}>Remove…</button>
          </div>)}
      </article>;
    })}
    {problem && <span role="alert">{problem}</span>}
  </section>;
}
