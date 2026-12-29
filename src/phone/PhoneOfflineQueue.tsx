import { useLayoutEffect, useRef, useState } from "react";
import { PendingMessages } from "../alfred/PendingMessages.tsx";
import { assistantIdentityKey } from "../assistantIdentity.ts";
import type { usePersonalAssistants } from "../usePersonalAssistants.ts";
import { lockPresent, lockStatus, NO_LOCK, watchLock } from "./appLock";

type Queues = ReturnType<typeof usePersonalAssistants>["unavailableQueues"];

export function PhoneOfflineQueue({ queues }: { queues: Queues }) {
  const [view, setView] = useState<"closed" | "open" | "locked">("closed");
  const ticket = useRef(0);
  useLayoutEffect(() => {
    const close = () => { ticket.current++; setView("closed"); };
    const stop = watchLock(status => { if (status.locked) close(); });
    document.addEventListener("visibilitychange", close);
    return () => {
      ticket.current++;
      document.removeEventListener("visibilitychange", close);
      void stop.then(unsubscribe => unsubscribe());
    };
  }, []);
  const open = view === "open" && !document.hidden;
  const toggle = async () => {
    const request = ++ticket.current;
    if (open || document.hidden) { setView("closed"); return; }
    const status = await lockStatus();
    if (request !== ticket.current || document.hidden) return;
    setView(status.locked || (status === NO_LOCK && lockPresent()) ? "locked" : "open");
  };
  const count = queues.reduce((total, queue) => total + queue.count, 0);
  return <section className="ph-offline-queue" aria-label="Offline conversations">
    <button type="button" aria-expanded={open} onClick={toggle}>
      {open ? "Hide outgoing messages" : "Review outgoing messages"} ({count})
    </button>
    {view === "locked" && <span role="status">Unlock Deck to review outgoing messages.</span>}
    {open && <div>{queues.map(({ref, review}) => <section key={assistantIdentityKey(ref)}>
      <div className="al-shared-id">
        <span>Machine <code>{ref.hostId}</code></span>
        <span>Assistant <code>{ref.assistantId}</code></span>
      </div>
      <PendingMessages delivery={review()} offline />
    </section>)}</div>}
  </section>;
}
