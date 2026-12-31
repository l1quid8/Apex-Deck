import type { PhoneHost } from "../phoneBackend";
import type { BackgroundCommand, RoomState } from "../types";

/** Keep one machine's snapshot alive across other machines' connection changes. */
export function watchBackgroundCommands(
  host: PhoneHost,
  replace: (rooms: Record<string, BackgroundCommand[]>, hostNow?: number) => void,
  change: (room: string, commands: BackgroundCommand[], hostNow?: number) => void,
) {
  let live = true;
  let online = false;
  let pending: Map<string, BackgroundCommand[]> | undefined;
  let reading: { room: string; clockChanged: boolean } | undefined;
  let unlisten: (() => void) | undefined;
  host.backend.onRoomBackgroundCommandsChanged?.((room, commands, hostNow) => {
    if (!live) return;
    // Include empty events so a slow list can't resurrect a finished command.
    pending?.set(room, commands);
    if (reading?.room === room) reading = undefined;
    else if (reading) reading.clockChanged = true;
    change(room, commands, hostNow);
  }).then(stop => { if (live) unlisten = stop; else stop(); }).catch(() => {});

  const update = () => {
    const connected = host.connection.get().status.kind === "connected";
    if (connected === online) return;
    online = connected;
    pending = undefined;
    reading = undefined;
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
  // Only one thread is open on the phone. Its read can overlap the older
  // reconnect list, and a live event can overtake both.
  const beginRoomRead = (room: string) => {
    const read = reading = { room, clockChanged: false };
    return ({ backgroundCommands, hostNow }: RoomState) => {
      if (!live || reading !== read) return;
      reading = undefined;
      if (!Array.isArray(backgroundCommands)) return;
      pending?.set(room, backgroundCommands);
      change(room, backgroundCommands, read.clockChanged ? undefined : hostNow);
    };
  };
  const stop = () => {
    live = false;
    pending = undefined;
    reading = undefined;
    unsubscribe();
    unlisten?.();
  };
  return { stop, beginRoomRead };
}
