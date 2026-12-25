import { Fragment } from "react";
import type { ParticipantMessage, ParticipantQueues, QueueHold } from "./turnQueue";

export function ParticipantPause({ id, name, queue, disabled }: {
  id: string;
  name: string;
  queue: ParticipantQueues;
  disabled: boolean;
}) {
  return <span className="chip-pause">
    <span>Paused</span>
    <button type="button" aria-label={`Resume ${name}`} disabled={disabled} onClick={() => queue.resume(id)}>Resume</button>
  </span>;
}

export function QueueRowResume({ queue, item, hold, nameOf, disabled }: {
  queue: ParticipantQueues;
  item: ParticipantMessage;
  hold: QueueHold | null;
  nameOf: (id: string) => string;
  disabled: boolean;
}) {
  if (!hold || hold === "behind") return null;
  if (hold === "connection") return <><i className="q-sep" /><button type="button" disabled={disabled} onClick={() => queue.resume()}>Resume</button></>;
  return item.to.filter(id => item.held || queue.paused.has(id) || queue.isParticipantHalted(id)).map(id =>
    <Fragment key={id}>
      <i className="q-sep" />
      <button type="button" disabled={disabled} aria-label={`Resume ${nameOf(id)}`} onClick={() => queue.resume(id)}>
        {item.to.length > 1 ? `Resume ${nameOf(id)}` : "Resume"}
      </button>
    </Fragment>
  );
}
