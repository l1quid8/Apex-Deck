// Ending a terminal's program when its pane goes.
//
// The order can be lost: the connection can drop just as the pane closes, and
// nothing on screen is left to try again. So it is kept and sent again when the
// machine is back. A pane closed with "Close anyway" is the exception: its
// program was said to keep running, so nothing is sent.

import type { Backend } from "./backend";

/** Orders not yet confirmed, by machine and PTY. Calling one drops it. */
const waiting = new Map<string, () => void>();
const leaving = new Set<string>();

const keyOf = (backend: Backend, ptyId: string) => JSON.stringify([backend.host?.id ?? "local", ptyId]);

/** The person closed this pane knowing its program keeps running. */
export function leaveRunning(paneId: string): void {
  leaving.add(paneId);
}

/** End a program now, or once its machine is connected again. */
export function endProgram(backend: Backend, ptyId: string): void {
  const key = keyOf(backend, ptyId);
  waiting.get(key)?.();
  let off = () => {};
  const done = () => {
    off();
    if (waiting.get(key) === done) waiting.delete(key);
  };
  waiting.set(key, done);
  const order = () => backend.ptyKill(ptyId).then(done, () => {});
  const recover = backend.host?.connection.recover;
  if (recover) off = recover(order, () => true);
  void order().then(() => { if (!recover) done(); });
}

/** End a closed pane's program, unless the person was told it stays. */
export function endPaneProgram(backend: Backend, paneId: string, ptyId: string): void {
  if (!leaving.delete(paneId)) endProgram(backend, ptyId);
}

/** A program is starting under this id: an older order must not end it. */
export function programStarting(backend: Backend, ptyId: string): void {
  waiting.get(keyOf(backend, ptyId))?.();
}
