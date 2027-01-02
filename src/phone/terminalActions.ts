import type { Backend } from "../backend";
import { LOST } from "../daemon/client.ts";
import { fromPhone } from "./phoneTerminals.ts";

export async function renameTerminal(backend: Backend, id: string, name: string): Promise<void> {
  await backend.ptyRename(id, name);
}

export async function endTerminal(backend: Backend, id: string): Promise<void> {
  await backend.ptyKill(id);
}

/** "sending": the request is out. "unsure": the connection dropped, so wait for a fresh list. */
export type Ending = "sending" | "unsure";
const endings = new Map<string, { state: Ending }>();
const endingListeners = new Set<() => void>();
const endingKey = (machineId: string, id: string) => JSON.stringify([machineId, id]);
const endingsChanged = () => endingListeners.forEach((listener) => listener());

export function endingState(machineId: string, id: string): Ending | undefined {
  return endings.get(endingKey(machineId, id))?.state;
}

export function onEndingChange(listener: () => void): () => void {
  endingListeners.add(listener);
  return () => { endingListeners.delete(listener); };
}

/** The connection went while the request was out, so the terminal may or may not have ended. */
export function mayHaveEnded(error: unknown): boolean {
  return error instanceof Error && error.message === LOST;
}

/** One request per computer and terminal at a time. Null when nothing was sent because one is already out or unsure. */
export function endTerminalOnce(backend: Backend, machineId: string, id: string): Promise<void> | null {
  const key = endingKey(machineId, id);
  if (endings.has(key)) return null;
  const ending: { state: Ending } = { state: "sending" };
  endings.set(key, ending);
  endingsChanged();
  return endTerminal(backend, id).then(
    () => { endings.delete(key); endingsChanged(); },
    (error) => {
      if (mayHaveEnded(error)) ending.state = "unsure";
      else endings.delete(key);
      endingsChanged();
      throw error;
    },
  );
}

/** Call before asking a computer for its full list, and call the result once the list arrives. */
export function listingTerminals(machineId: string): () => void {
  const unsure = [...endings].filter(([key, ending]) => ending.state === "unsure" && JSON.parse(key)[0] === machineId);
  return () => {
    let changed = false;
    for (const [key, ending] of unsure) if (endings.get(key) === ending) changed = endings.delete(key);
    if (changed) endingsChanged();
  };
}

export async function copyLastOutput(text: string, copy: (value: string) => Promise<boolean>): Promise<boolean> {
  return copy(text);
}

export async function resizePhoneTerminal(backend: Backend, id: string, cols: number, rows: number): Promise<boolean> {
  if (!fromPhone(id)) return false;
  await backend.ptyResize(id, cols, rows);
  return true;
}
