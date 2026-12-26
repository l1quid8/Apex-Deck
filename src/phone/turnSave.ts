import { latestSaveQueue } from "../settingsSave.ts";
import { withPhoneChange, type TurnChange } from "../phoneRules.ts";
import type { Access, ApiModel, ModelChoice, ParticipantConfig } from "../types.ts";

/**
 * Saving one agent's model, reasoning, Speed and Access from the phone's agent sheet. Each write
 * reads the agent as its machine has it now and lays only the phone's picks over it.
 *
 * Access is held to more: a save waiting its turn still carries the picks made before it, so a level
 * already written could be written again over one lowered on another device in between.
 */

/** One pick of an Access level. `seen` is the level it was picked from; picks made while an earlier one is still saving share its `run`. */
export interface AccessPick { id: number; run: number; seen: Access }

let picks = 0;
/** Note a pick made with the machine's level at `seen`, or on top of `unsaved`, a pick still on its way. */
export function accessPick(seen: Access, unsaved?: AccessPick | null): AccessPick {
  const id = ++picks;
  return unsaved ? { id, run: unsaved.run, seen: unsaved.seen } : { id, run: id, seen };
}

/** One change to a bot, with the lists it was picked from. `folder` is the thread folder on screen: a machine that confines phones raises a bot to Full access only when the phone names it. */
export interface TurnSave { change: TurnChange; pick?: AccessPick | null; reported: ModelChoice[]; apiModels: ApiModel[]; folder?: string }

export interface TurnMachine {
  /** The agent as its machine has it now. Throws when it can't be asked, or the agent is gone. */
  read(): Promise<ParticipantConfig>;
  write(next: ParticipantConfig, base: ParticipantConfig, folder?: string): Promise<void>;
}

const LEVELS: readonly Access[] = ["read", "ask", "edits", "full"];
const raises = (from: Access, to: Access) => LEVELS.indexOf(to) > LEVELS.indexOf(from);

/** One save line for one agent, so its picks reach the machine in the order they were made. */
export function turnSaver(machine: TurnMachine): (save: TurnSave) => Promise<void> {
  // The last Access pick sent to the machine, and how that went.
  let sent: { pick: AccessPick; level: Access; error?: unknown } | null = null;
  /** The Access to write with this save, or undefined to leave the machine's own. */
  const level = (now: Access, wanted: Access | undefined, pick: AccessPick | null | undefined): Access | undefined => {
    if (!wanted || wanted === now) return undefined;
    if (pick && sent?.pick.id === pick.id) {
      if (sent.error !== undefined) throw sent.error;
      return undefined;
    }
    const expected = pick && (sent?.pick.run === pick.run && sent.error === undefined ? sent.level : pick.seen);
    // Taking access away is always fine. Giving more is only for the level the person was looking at.
    if (raises(now, wanted) && now !== expected) throw new Error("This agent's access was just changed on another device. Nothing changed.");
    return wanted;
  };
  return latestSaveQueue<TurnSave>(async ({ change, pick, reported, apiModels, folder }) => {
    const saved = await machine.read();
    const access = level(saved.access, change.access, pick);
    const next = withPhoneChange(saved, { ...change, access }, reported, apiModels);
    const mine = access && pick ? { pick, level: access } : null;
    if (mine) sent = mine;
    try { await machine.write(next, saved, folder); }
    catch (error) {
      if (mine) sent = { ...mine, error: error ?? new Error("The change didn't save.") };
      throw error;
    }
  });
}
