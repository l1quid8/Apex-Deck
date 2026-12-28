import type { PhoneHost } from "../phoneBackend";
import type { BackgroundCommand } from "../types";

/** Keep one machine's snapshot alive across other machines' connection changes. */
export function watchBackgroundCommands(
  host: PhoneHost,
  replace: (rooms: Record<string, BackgroundCommand[]>, hostNow?: number) => void,
  change: (room: string, commands: BackgroundCommand[], hostNow: number) => void,
) {
  let live = true;
  let online = false;
  let pending: Map<string, BackgroundCommand[]> | undefined;
  let unlisten: (() => void) | undefined;
  host.backend.onRoomBackgroundCommandsChanged?.((room, commands, hostNow) => {
    if (!live) return;
    // Include empty events so a slow list can't resurrect a finished command.
    pending?.set(room, commands);
    change(room, commands, hostNow);
  }).then(stop => { if (live) unlisten = stop; else stop(); }).catch(() => {});

  const update = () => {
    const connected = host.connection.get().status.kind === "connected";
    if (connected === online) return;
    online = connected;
    pending = undefined;
    if (!online || !host.backend.roomBackgroundCommandsList) return;
    const changes = pending = new Map<string, BackgroundCommand[]>();
    void host.backend.roomBackgroundCommandsList().then(({ commands, hostNow }) => {
      if (pending !== changes) return;
      replace({ ...commands, ...Object.fromEntries(changes) }, changes.size ? undefined : hostNow);
    }).catch(() => {}).finally(() => {
      if (pending === changes) pending = undefined;
    });
  };
  const unsubscribe = host.connection.subscribe(update);
  update();
  return () => {
    live = false;
    pending = undefined;
    unsubscribe();
    unlisten?.();
  };
}
