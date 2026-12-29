import type { Backend } from "./backend.ts";
import type { WorkerRoom } from "./chatCatalog.ts";
import type { ParticipantConfig } from "./types.ts";

export type WorkerProfiles = { revision: number; profiles: ParticipantConfig[] };

export function workerProfileChoices(local: ParticipantConfig[], owner: WorkerProfiles | null) {
  const saved = owner?.profiles ?? [];
  const ids = new Set(saved.map(profile => profile.id));
  return [...saved, ...local.filter(profile => !ids.has(profile.id))];
}

/** Remote owner profiles run on the owner, so local disabledProviders only filter local fallbacks. */
export function filterRemoteWorkerProfiles(
  local: ParticipantConfig[],
  owner: WorkerProfiles | null,
  localEnabled: (profile: ParticipantConfig) => boolean,
  allowed: (profile: ParticipantConfig) => boolean,
) {
  const saved = new Set(owner?.profiles ?? []);
  return workerProfileChoices(local, owner).filter(
    profile => (saved.has(profile) || localEnabled(profile)) && allowed(profile),
  );
}

export function openWorkerPicker(backend: Backend, pane: WorkerRoom & { id: string }) {
  const host = backend.host;
  const { id, assistantTaskId, assistantTaskMode } = pane;
  if (!host || host.id === "local" || !assistantTaskId || pane.assistantTaskLinked) return null;
  const { status, revision } = host.connection.get();
  if (status.kind !== "connected") return null;
  let closed = false;
  const current = (route = backend, room = pane) => {
    const latest = host.connection.get();
    return !closed && route === backend && route.host?.connection === host.connection
      && latest.status === status && latest.revision === revision
      && room.id === id && room.assistantTaskId === assistantTaskId && room.assistantTaskMode === assistantTaskMode;
  };
  const read = async () => {
    if (!current()) return null;
    try {
      const list = await backend.call<WorkerProfiles>("agent_profile_list", {});
      if (!current() || !Number.isSafeInteger(list?.revision) || !Array.isArray(list?.profiles)) return null;
      const ids = new Set<string>();
      for (const profile of list.profiles) {
        if (!profile?.id?.trim() || ids.has(profile.id) || !profile.display_name?.trim()) return null;
        const provider = profile.backend;
        if (!provider || !["agent", "scripted", "cli", "open_ai_compatible"].includes(provider.kind)
          || (provider.kind === "open_ai_compatible" && typeof provider.base_url !== "string")) return null;
        ids.add(profile.id);
      }
      return list;
    } catch {
      return null;
    }
  };
  return {
    current, read,
    close() { closed = true; },
    async verify(owner: WorkerProfiles | null, saved: ParticipantConfig[]) {
      if (!owner || !saved.some(profile => owner.profiles.includes(profile))) return current();
      const next = await read();
      return current() && !!next && next.revision === owner.revision
        && saved.every(profile => !owner.profiles.includes(profile)
          || JSON.stringify(next.profiles.find(row => row.id === profile.id)) === JSON.stringify(profile));
    },
    async add(profile: ParticipantConfig) {
      if (!current()) throw new Error("The project machine changed. Open Add agent again.");
      await backend.roomAddParticipant(id, profile);
    },
  };
}
