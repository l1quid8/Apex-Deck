import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { watchWorkerHealth } from "./workerStatus.ts";
import { useAlfred } from "./useAlfred.tsx";

const idle = () => () => {};

export default function WorkerHealth() {
  const { lane, backend, machineName } = useAlfred();
  const connection = backend.host?.connection;
  const connectedHost = useSyncExternalStore(connection?.subscribe ?? idle, () => {
    const status = connection?.get().status;
    return status?.kind === "connected" ? status.hostId : undefined;
  });
  const owner = lane.ref?.hostId ?? lane.assistant?.hostId;
  const offline = lane.offline || (!!connection && (!connectedHost || connectedHost !== owner));
  const profile = JSON.stringify([lane.assistant?.profile, lane.assistant?.privacy]);
  const read = useMemo(() => {
    const check = lane.workerHealth;
    return offline || !check ? undefined : () => check();
  }, [
    offline, connection, backend, lane.routeHostId, owner, lane.ref?.assistantId ?? lane.assistant?.id, !!lane.workerHealth, profile, lane.assistant?.paused,
  ]);
  const row = useRef<HTMLDivElement>(null);
  const [result, setResult] = useState<{ read: typeof read; text: string }>();
  useEffect(() => {
    const element = row.current;
    if (!read || !element) return;
    return watchWorkerHealth(element, read, text => setResult({ read, text }));
  }, [read]);
  const note = offline ? "Offline" : !read ? "Update Deck on this machine to see worker status."
    : result?.read === read ? result.text : "Checking…";
  return <div className="settings-row al-row" ref={row}>
    <div className="settings-label"><strong>Background worker · {machineName}</strong><small>{note}</small></div>
  </div>;
}
