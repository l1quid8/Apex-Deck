// Ending a terminal's program when its pane goes.
//
// The order can be lost: the connection can drop just as the pane closes, and
// nothing on screen is left to try again. So it is kept and sent again when the
// machine is back. A pane closed with "Close anyway" is the exception: its
// program was said to keep running, so nothing is sent.

import type { Backend } from "./backend";

/** Orders not yet confirmed, by machine and PTY. Calling one drops it. */
const waiting = new Map<string, () => void>();
/** Orders on their way, answered or not. */
const sending = new Map<string, Promise<void>>();
/** Programs waiting to start until such an order is answered. Calling one drops the start. */
const starting = new Map<string, () => void>();
const leaving = new Set<string>();
/** A connection can stall without dropping, and then an order is never answered. */
const ANSWER_LIMIT_MS = 3000;

const keyOf = (backend: Backend, ptyId: string) => JSON.stringify([backend.host?.id ?? "local", ptyId]);

/** The person closed this pane knowing its program keeps running. */
export function leaveRunning(paneId: string): void {
  leaving.add(paneId);
}

/** End a program now, or once its machine is connected again. */
export function endProgram(backend: Backend, ptyId: string, kill: () => Promise<unknown> = () => backend.ptyKill(ptyId)): void {
  const key = keyOf(backend, ptyId);
  waiting.get(key)?.();
  starting.get(key)?.();
  let off = () => {};
  const done = () => {
    off();
    if (waiting.get(key) === done) waiting.delete(key);
  };
  waiting.set(key, done);
  const order = () => {
    const sent = Promise.all([sending.get(key), kill().then(done, () => {})]).then(() => {
      if (sending.get(key) === sent) sending.delete(key);
    });
    sending.set(key, sent);
    return sent;
  };
  const recover = backend.host?.connection.recover;
  if (recover) off = recover(order, () => true);
  void order().then(() => { if (!recover) done(); });
}

/** End a closed pane's program, unless the person was told it stays. */
export function endPaneProgram(backend: Backend, paneId: string, ptyId: string): void {
  if (!leaving.delete(paneId)) endProgram(backend, ptyId);
  else starting.get(keyOf(backend, ptyId))?.();
}

/**
 * A program is starting under this id, so an older order must not end it. One
 * already on its way could still arrive second: then this gives a promise to
 * wait for, false when the program was ended meanwhile and must not start.
 * It waits `limitMs` at most, so a terminal always starts.
 */
export function programStarting(backend: Backend, ptyId: string, limitMs = ANSWER_LIMIT_MS): Promise<boolean> | null {
  const key = keyOf(backend, ptyId);
  waiting.get(key)?.();
  const older = sending.get(key);
  if (!older) return null;
  let wanted = true;
  const drop = () => { wanted = false; };
  starting.set(key, drop);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const limit = new Promise<void>((resolve) => { timer = setTimeout(resolve, limitMs); });
  return Promise.race([older, limit]).then(() => {
    clearTimeout(timer);
    if (sending.get(key) === older) sending.delete(key);
    if (starting.get(key) === drop) starting.delete(key);
    return wanted;
  });
}
