import type { AppSession } from "../types";
import type { PhoneHost } from "../phoneBackend";

/** The offline thread index never owns an agent roster, even during migration. */
export function layoutOnly<T extends AppSession>(session: T): T {
  const layout = { ...session, profiles: [] };
  delete layout.profileRevision;
  delete layout.profileSavedBy;
  return layout;
}

export function cacheLayout(storage: Storage, key: string, session: AppSession) {
  try { storage.setItem(key, JSON.stringify(layoutOnly(session))); }
  catch {
    // A failed migration should not leave the old roster on disk.
    try { storage.removeItem(key); } catch { /* storage unavailable */ }
  }
}

/** One instance per uninterrupted connection, even when a replacement uses the same ID. */
export class LiveAgents {
  profiles: AppSession["profiles"] = [];
  disabledProviders: AppSession["disabledProviders"];
  ready = false;
  problem = "";
  private revision = -1;
  private request = 0;
  private stop = () => {};
  active = true;

  readonly host: PhoneHost;
  private changed: () => void;

  constructor(host: PhoneHost, changed: () => void) {
    this.host = host;
    this.changed = changed;
  }

  start() {
    this.host.backend.onSessionChanged?.(session => {
      if (!this.active) return;
      if (Array.isArray(session?.profiles)) this.accept(session);
      else void this.refresh();
    }).then(stop => { if (this.active) this.stop = stop; else stop(); }).catch(() => {});
    void this.refresh();
  }

  close() {
    this.active = false;
    this.stop();
    this.profiles = [];
    this.disabledProviders = undefined;
    this.ready = false;
  }

  accept(session: AppSession | null) {
    if (!this.active || (session?.profileRevision ?? 0) < this.revision) return false;
    this.request++;
    // Layout-only events should not restart open chat pickers.
    if (this.ready && !this.problem && session?.profileRevision === this.revision) {
      this.disabledProviders = session.disabledProviders;
      return true;
    }
    this.revision = session?.profileRevision ?? 0;
    this.profiles = session?.profiles ?? [];
    this.disabledProviders = session?.disabledProviders;
    this.ready = true;
    this.problem = "";
    this.changed();
    return true;
  }

  async refresh() {
    if (!this.active) return;
    const request = ++this.request;
    if (this.problem) {
      this.problem = "";
      this.changed();
    }
    let session: AppSession | null | undefined;
    try { session = await this.host.backend.sessionLoad(); }
    catch { session = undefined; }
    if (!this.active || request !== this.request) return;
    if (session !== undefined) {
      const accepted = this.accept(session);
      if (!accepted && !this.ready && this.revision >= 0) {
        this.ready = true;
        this.changed();
      }
      return;
    }
    this.ready = false;
    this.problem = "Couldn’t load agents. Reconnect to try again.";
    this.changed();
  }

  async save(edit: (profiles: AppSession["profiles"]) => AppSession["profiles"], savedBy: string) {
    const check = () => { if (!this.active) throw new Error("Reconnect before editing agents."); };
    check();
    const fresh = await this.host.backend.sessionLoad();
    check();
    if (!fresh) throw new Error("This machine has no saved session.");
    const profiles = edit(fresh.profiles ?? []);
    await this.host.backend.sessionSave({ ...fresh, profiles, savedBy });
    check();
    const saved = await this.host.backend.sessionLoad();
    check();
    this.accept(saved);
    if (!saved || (saved.profileSavedBy !== savedBy && JSON.stringify(saved.profiles) !== JSON.stringify(profiles))) {
      throw new Error("Agents changed on this machine. Check the latest list and try again.");
    }
  }
}

export function threadAgentOptions(owner: LiveAgents | undefined, members: readonly { id: string }[]) {
  const machine = owner?.host.machine.name || "this machine";
  const available = owner?.active && owner.ready && !owner.problem
    ? owner.profiles.filter(profile => !members.some(member => member.id === profile.id))
    : [];
  const status = !owner?.active ? "Reconnect to see saved agents."
    : owner.problem ? `Couldn’t load agents from ${machine}.`
    : !owner.ready ? `Loading agents from ${machine}…`
    : !owner.profiles.length ? `No saved agents on ${machine}. Check this machine in More → Agents.`
    : !available.length ? `All saved agents on ${machine} are already here. Open More → Agents to create another on this machine.`
    : "";
  const retry = owner?.active && owner.problem ? () => {
    if (owner.active && owner.problem) return owner.refresh();
  } : undefined;
  return { available, status, retry };
}

// Observe transitions directly. React may batch a disconnect and reconnect into one render.
export function watchAgents(host: PhoneHost, current: Map<PhoneHost, LiveAgents>, changed: () => void) {
  const clear = () => {
    current.get(host)?.close();
    current.delete(host);
  };
  const update = () => {
    const online = host.connection.get().status.kind === "connected";
    if (online === current.has(host)) return;
    if (online) {
      const owner = new LiveAgents(host, changed);
      current.set(host, owner);
      owner.start();
    } else clear();
    changed();
  };
  const stop = host.connection.subscribe(update);
  update();
  return () => { stop(); clear(); };
}

/** A host may stay connected after its New Agent sheet closes or is replaced. */
export function loadSheetTemplates<T>(
  owner: LiveAgents, load: (hostId: string) => Promise<T[]>,
  accept: (rows: T[]) => void, fail: (error: unknown) => void,
) {
  let open = true;
  load(owner.host.machine.id).then(rows => {
    if (open && owner.active) accept(rows);
  }, error => {
    if (open && owner.active) fail(error);
  });
  return () => { open = false; };
}
