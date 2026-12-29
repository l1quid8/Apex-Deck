import { assistantIdentityKey, type AssistantRef } from "../assistantIdentity.ts";

export type SharedOwner = { ref: AssistantRef; routeId: string; name: string; hostName: string; queueAfterEvent?: number; ownerAttempt?: string };
export type DeviceStorage = Pick<Storage, "getItem" | "setItem" | "removeItem"> & Partial<Pick<Storage, "key" | "length">>;
const key = "apex.alfred.shared-owner.v1";

export function sameAssistant(a?: AssistantRef | null, b?: AssistantRef | null) {
  return !!a && !!b && a.hostId === b.hostId && a.assistantId === b.assistantId;
}

export function loadSharedOwner(storage?: DeviceStorage): SharedOwner | null {
  try {
    const raw = (storage ?? window.localStorage).getItem(key);
    if (!raw) return null;
    const { ref, routeId, name, hostName, queueAfterEvent, ownerAttempt } = JSON.parse(raw);
    assistantIdentityKey(ref);
    if (ref.hostId === "local" || ![routeId, name, hostName].every(v => typeof v === "string" && v.trim())) return null;
    return { ref: { hostId: ref.hostId, assistantId: ref.assistantId }, routeId, name, hostName,
      ...(typeof ownerAttempt === "string" && ownerAttempt ? { ownerAttempt } : {}),
      ...(Number.isSafeInteger(queueAfterEvent) && queueAfterEvent >= 0 ? { queueAfterEvent } : {}) };
  } catch { return null; }
}

export function saveSharedOwner(owner: SharedOwner | null, storage?: DeviceStorage) {
  try {
    const target = storage ?? window.localStorage;
    if (owner) target.setItem(key, JSON.stringify(owner));
    else {
      try { target.removeItem(key); }
      catch { target.setItem(key, ""); }
    }
  } catch { throw new Error("Couldn’t save the default assistant on this device. Check device storage and try again."); }
}
