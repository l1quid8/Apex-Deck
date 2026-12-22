// Add to chat / Add to sub-thread / More details, floated over text picked inside one message. The desktop shows them
// above the text; the phone picks a `side`, the one iPhone's own Copy menu leaves free.
// The buttons keep the selection when pressed, so the picked text is still there when they act.
// Add to sub-thread is drawn only where `onSubThread` is given; `subThreadBlocked` leaves it visible
// but off, and names why.

import type { Ref } from "react";

export function SelectionActions(props: {
  x: number; y: number; side?: "above" | "below";
  /** A bot can answer More details. */
  canExplain: boolean;
  onAdd(): void; onExplain(): void;
  /** Add to sub-thread. Absent where this thread can't have sub-threads. */
  onSubThread?(): void;
  /** Why Add to sub-thread is off, such as "1-level max" inside a sub-thread. */
  subThreadBlocked?: string;
  ref?: Ref<HTMLSpanElement>;
}) {
  return <span ref={props.ref} className={`selection-actions${props.side ? ` ${props.side}` : ""}`} role="toolbar" aria-label="Selected text" style={{ left: props.x, top: props.y }}>
    <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={props.onAdd}>Add to chat</button>
    {props.onSubThread && <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={props.onSubThread} disabled={Boolean(props.subThreadBlocked)}
      title={props.subThreadBlocked || undefined} aria-label={props.subThreadBlocked ? `Add to sub-thread (${props.subThreadBlocked})` : undefined}>Add to sub-thread</button>}
    <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={props.onExplain} disabled={!props.canExplain}>More details</button>
  </span>;
}
