// Settings every machine keeps for itself but a person sets once. One change
// goes to every machine; one that is away gets it when it is back, unless
// someone changed it since. A change that gives agents more room never waits:
// it is made while the machine is here, or not at all.
import { autoCompactEnabled } from "./autoCompact.ts";
import { copyPolicy, type CopyPolicy } from "./copyNames.ts";
import { agentsOpenPullRequests } from "./gitSettings.ts";
import { suggestionsMode, type SuggestionsMode } from "./replyDecision.ts";
import { telemetryLayerMode, type TelemetryLayerMode } from "./telemetryLayer.ts";

export interface SharedValues {
  suggestions: SuggestionsMode;
  emoji: TelemetryLayerMode;
  compact: boolean;
  codeMode: boolean;
  copies: CopyPolicy;
  pullRequests: boolean;
  skills: boolean;
}
export type SharedKey = keyof SharedValues;

interface Shared<K extends SharedKey> {
  /** What a machine must support to have it. Without one, every machine does. */
  capability?: string;
  read(raw: unknown): SharedValues[K];
  command: string;
  args(value: SharedValues[K]): Record<string, unknown>;
  /** What the machine says it saved. */
  saved(answer: unknown): SharedValues[K];
  words(value: SharedValues[K]): string;
  /** Whether going from one to the other gives agents more room. */
  raises?(from: SharedValues[K], to: SharedValues[K]): boolean;
}

const field = (answer: unknown, name: string) => (answer as Record<string, unknown> | null)?.[name];
const onOff = (on: boolean) => (on ? "On" : "Off");
const turnsOn = (from: boolean, to: boolean) => to && !from;

export const SHARED: { [K in SharedKey]: Shared<K> } = {
  suggestions: {
    capability: "reply_suggestions_v1", read: suggestionsMode, command: "settings_reply_suggestions_set", args: (mode) => ({ mode }),
    saved: (answer) => field(answer, "mode") as SuggestionsMode, words: (mode) => ({ off: "Off", decision_card: "One", next_steps: "Up to three" })[mode],
  },
  emoji: {
    capability: "telemetry_layer_v1", read: telemetryLayerMode, command: "settings_telemetry_layer_set", args: (mode) => ({ mode }),
    saved: (answer) => field(answer, "mode") as TelemetryLayerMode, words: (mode) => ({ off: "Off", minimal: "Minimal", full: "Full" })[mode],
  },
  compact: {
    capability: "auto_compact_v1", read: autoCompactEnabled, command: "settings_auto_compact_set", args: (enabled) => ({ enabled }),
    saved: (answer) => field(answer, "enabled") === true, words: onOff,
  },
  codeMode: {
    read: (raw) => field(raw, "apexCodeMode") !== "off", command: "settings_code_mode_set", args: (enabled) => ({ enabled }),
    saved: (answer) => field(answer, "mode") === "auto", words: onOff, raises: turnsOn,
  },
  copies: {
    read: copyPolicy, command: "settings_agent_copies_set", args: ({ enabled, maxPerAgent }) => ({ enabled, maxPerAgent }),
    saved: (answer) => copyPolicy({ agentCopies: answer }), words: (policy) => (policy.enabled ? `Up to ${policy.maxPerAgent}` : "Off"),
    raises: (from, to) => to.enabled && (!from.enabled || to.maxPerAgent > from.maxPerAgent),
  },
  pullRequests: {
    capability: "git_settings_v1", read: agentsOpenPullRequests, command: "settings_agents_open_pull_requests_set", args: (enabled) => ({ enabled }),
    saved: (answer) => field(answer, "enabled") === true, words: onOff, raises: turnsOn,
  },
  skills: {
    capability: "skills_v1", read: (raw) => field(raw, "agentsLoadSkills") !== false, command: "settings_skills_set", args: (agentsLoad) => ({ agentsLoad }),
    saved: (answer) => field(answer, "agentsLoad") === true, words: onOff, raises: turnsOn,
  },
};
const KEYS = Object.keys(SHARED) as SharedKey[];

export interface SharedMachine {
  id: string;
  name: string;
  online: boolean;
  backend: {
    call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
    onSettingsChanged?(cb: (raw: unknown) => void): Promise<() => void>;
    supports?(capability: string): boolean;
  } | null;
}

/** What one machine says beside the shared control. Nothing when it agrees. */
export type SharedTag =
  | { kind: "differs"; id: string; name: string; words: string; kept: boolean; away: boolean }
  | { kind: "waiting"; id: string; name: string }
  | { kind: "failed"; id: string; name: string; phoneOnly: boolean; why: string };

export interface SharedView<K extends SharedKey> {
  /** What the control shows. None while no machine has answered. */
  value: SharedValues[K] | null;
  busy: boolean;
  tags: SharedTag[];
}

interface Store { getItem(key: string): string | null; setItem(key: string, value: string): void }
interface Saved {
  /** The last value each machine gave, for one that is away. */
  seen: Record<string, Partial<Record<SharedKey, unknown>>>;
  /** Changes for a machine that was away: what it becomes, what it had then, and the part that was changed. */
  pending: Record<string, Partial<Record<SharedKey, { value: unknown; was: unknown; change: unknown }>>>;
  /** Machines set apart on purpose. */
  kept: Record<string, SharedKey[]>;
}
export const SHARED_STORE = "apex-deck.shared-settings.v1";

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
/** A change can name part of a value, like the count of copies, and leaves the rest as each machine has it. */
export type SharedChange<K extends SharedKey> = K extends SharedKey ? (SharedValues[K] extends object ? Partial<SharedValues[K]> : SharedValues[K]) : never;
const isPart = (change: unknown): change is object => change !== null && typeof change === "object";
const applied = (own: unknown, change: unknown) => (isPart(change) ? { ...(own as object), ...change } : change);
const LOAD_RETRY_MS = 4000;
const LOAD_TRIES = 5;
const AWAY = "It's away, and this gives agents more room.";
const words = (error: unknown) => (error instanceof Error ? error.message : String(error));

export class SharedSettings {
  private readonly store: Store;
  private data: Saved = { seen: {}, pending: {}, kept: {} };
  private machines: SharedMachine[] = [];
  private live = new Map<string, { backend: SharedMachine["backend"]; answered: boolean; stop: () => void }>();
  private busy = new Map<SharedKey, number>();
  private failed = new Map<string, string>();
  /** The last change made here, for the machines that refused it. */
  private asked = new Map<SharedKey, unknown>();
  private readonly heard = new Set<() => void>();
  private version = 0;

  constructor(store: Store) {
    this.store = store;
    try {
      const saved = JSON.parse(store.getItem(SHARED_STORE) ?? "null") as Partial<Saved> | null;
      if (saved && typeof saved === "object") this.data = { seen: saved.seen ?? {}, pending: saved.pending ?? {}, kept: saved.kept ?? {} };
    } catch { /* unreadable: every machine is asked again */ }
  }

  subscribe = (cb: () => void) => { this.heard.add(cb); return () => { this.heard.delete(cb); }; };
  snapshot = () => this.version;

  private changed(write = true) {
    if (write) try { this.store.setItem(SHARED_STORE, JSON.stringify(this.data)); } catch { /* full or blocked: it lasts until the app closes */ }
    this.version++;
    for (const cb of this.heard) cb();
  }

  /** The machines there are now. Reads one when it comes online, and stops listening when it goes. */
  setMachines(list: readonly SharedMachine[]) {
    const before = this.machines;
    this.machines = list.map((machine) => ({ ...machine }));
    const ids = new Set(list.map((machine) => machine.id));
    let forgot = false;
    for (const id of new Set([...Object.keys(this.data.seen), ...Object.keys(this.data.pending), ...Object.keys(this.data.kept)])) {
      // Only one that was here is gone. The list an app opens with says nothing about the rest.
      if (before.some((machine) => machine.id === id) && !ids.has(id)) { delete this.data.seen[id]; delete this.data.pending[id]; delete this.data.kept[id]; forgot = true; }
    }
    for (const [id, on] of this.live) {
      const now = list.find((machine) => machine.id === id);
      if (!now?.online || now.backend !== on.backend) { on.stop(); this.live.delete(id); }
    }
    for (const machine of this.machines) if (machine.online && machine.backend && !this.live.has(machine.id)) this.listen(machine);
    if (forgot || !same(before.map(({ id, name, online }) => [id, name, online]), list.map(({ id, name, online }) => [id, name, online]))) this.changed(forgot);
  }

  private listen(machine: SharedMachine) {
    const backend = machine.backend!;
    let on = true;
    let told = false;
    let off: (() => void) | undefined;
    this.live.set(machine.id, { backend, answered: false, stop: () => { on = false; off?.(); } });
    const take = (raw: unknown) => {
      if (!on) return;
      this.live.get(machine.id)!.answered = true;
      const seen: Partial<Record<SharedKey, unknown>> = {};
      const last = this.data.seen[machine.id];
      for (const key of KEYS) if (this.has(machine, key)) seen[key] = SHARED[key].read(raw);
      this.data.seen[machine.id] = seen;
      for (const key of KEYS) if (last && key in seen && !same(last[key], seen[key]) && !this.kept(machine.id, key)) this.overtaken(machine.id, key, seen[key]);
      for (const key of KEYS) if (this.failed.get(`${machine.id} ${key}`) === AWAY) this.failed.delete(`${machine.id} ${key}`);
      this.changed();
      void this.catchUp(machine.id);
    };
    const ready = backend.onSettingsChanged?.((raw) => { told = true; take(raw); }).then((stop) => { if (on) off = stop; else stop(); }, () => {}) ?? Promise.resolve();
    void ready.then(async () => {
      for (let tries = 0; on && !told && tries < LOAD_TRIES; tries++) {
        if (tries > 0) await new Promise((resolve) => setTimeout(resolve, LOAD_RETRY_MS));
        try {
          if (!on || told) return;
          const raw = await backend.call("settings_load");
          if (!told) take(raw);
          return;
        } catch { /* its last known values stand until it answers */ }
      }
    });
  }

  /** Someone set this to something else since, here or on another device, so an older change that still waits is off. */
  private overtaken(id: string, key: SharedKey, value: unknown) {
    for (const other of Object.keys(this.data.pending)) {
      const waiting = this.data.pending[other][key];
      if (other !== id && waiting && !same(applied(value, waiting.change), value)) this.unqueue(other, key);
    }
    if (this.asked.has(key) && !same(applied(value, this.asked.get(key)), value)) this.asked.delete(key);
  }

  private unqueue(id: string, key: SharedKey) {
    const { [key]: _gone, ...rest } = this.data.pending[id] ?? {};
    if (Object.keys(rest).length) this.data.pending[id] = rest; else delete this.data.pending[id];
  }

  private raises(key: SharedKey, from: unknown, to: unknown) {
    return (SHARED[key].raises as ((from: unknown, to: unknown) => boolean) | undefined)?.(from, to) ?? false;
  }

  private has(machine: SharedMachine, key: SharedKey) {
    const capability = SHARED[key].capability;
    return !capability || !machine.backend?.supports || machine.backend.supports(capability);
  }

  /** Send what waited for this machine, where it still has what it had then. */
  private async catchUp(id: string) {
    const waiting = Object.keys(this.data.pending[id] ?? {}) as SharedKey[];
    if (!waiting.length) return;
    for (const key of waiting) {
      // One at a time, so what is still to come waits on if the machine goes, and can be called off.
      const entry = this.data.pending[id]?.[key];
      if (!entry) continue;
      if (!this.here(id)) return;
      this.unqueue(id, key);
      const { value, was, change } = entry;
      if (!(key in SHARED) || !same(this.data.seen[id]?.[key], was) || same(was, value) || this.raises(key, was, value)) continue;
      await this.send(id, key, value as SharedValues[typeof key], change);
    }
    this.changed();
  }

  /** Where to send to. One that is back but hasn't said what it has now still counts as away, or an old value could be sent to it. */
  private here(id: string) {
    const machine = this.machines.find((item) => item.id === id);
    const on = this.live.get(id);
    return machine?.online && machine.backend && on?.answered && on.backend === machine.backend ? machine.backend : null;
  }

  private async send<K extends SharedKey>(id: string, key: K, value: SharedValues[K], change: unknown) {
    const backend = this.here(id);
    if (!backend) return;
    const mark = `${id} ${key}`;
    this.failed.delete(mark);
    this.busy.set(key, (this.busy.get(key) ?? 0) + 1);
    this.changed(false);
    try {
      const saved = SHARED[key].saved(await backend.call(SHARED[key].command, SHARED[key].args(value)));
      this.data.seen[id] = { ...this.data.seen[id], [key]: saved };
      if (!same(saved, value)) this.failed.set(mark, "It did not confirm this change.");
    } catch (error) {
      const was = this.data.seen[id]?.[key];
      const left = this.machines.some((item) => item.id === id && !item.online);
      // It went away before it could answer, so the change waits like any other, unless a newer one does already.
      if (this.data.pending[id]?.[key]) return;
      if (left && was !== undefined && !this.raises(key, was, value)) this.data.pending[id] = { ...this.data.pending[id], [key]: { value, was, change } };
      else this.failed.set(mark, words(error));
    }
    finally { this.busy.set(key, this.busy.get(key)! - 1); this.changed(); }
  }

  private kept(id: string, key: SharedKey) { return this.data.kept[id]?.includes(key) ?? false; }

  view<K extends SharedKey>(key: K): SharedView<K> {
    const rows = this.machines.flatMap((machine) => {
      const seen = this.data.seen[machine.id];
      return seen && key in seen ? [{ machine, value: seen[key] as SharedValues[K] }] : [];
    });
    // A change on its way counts as made. The first machine in the list speaks for the rest.
    const own = (row: (typeof rows)[number]) => (this.data.pending[row.machine.id]?.[key]?.value as SharedValues[K] | undefined) ?? row.value;
    const following = rows.filter((row) => !this.kept(row.machine.id, key));
    // When the first one refused a change that others took, the control shows the change and the first one gets the tag.
    const change = this.asked.get(key);
    const refused = change !== undefined && following.some((row) => this.failed.has(`${row.machine.id} ${key}`));
    const lead = (refused ? following.find((row) => same(own(row), applied(own(row), change))) : undefined) ?? following[0] ?? rows[0];
    const value = lead ? own(lead) : null;
    const tags = rows.flatMap((row): SharedTag[] => {
      const { id, name } = row.machine;
      const why = this.failed.get(`${id} ${key}`);
      if (why) return [{ kind: "failed", id, name, phoneOnly: /paired device/i.test(why), why }];
      if (this.data.pending[id]?.[key]) return [{ kind: "waiting", id, name }];
      return same(row.value, value) ? [] : [{ kind: "differs", id, name, words: SHARED[key].words(row.value), kept: this.kept(id, key), away: !row.machine.online }];
    });
    return { value, busy: (this.busy.get(key) ?? 0) > 0, tags };
  }

  /** Set it on every machine but the ones set apart. With all of them apart, the control is the first one's own. */
  async save<K extends SharedKey>(key: K, change: SharedChange<K>) {
    const having = this.machines.filter((machine) => key in (this.data.seen[machine.id] ?? {}));
    const following = having.filter((machine) => !this.kept(machine.id, key));
    this.asked.set(key, change);
    const to = following.length ? following : having.slice(0, 1);
    // With none of them here, a change that can't wait has to say that it wasn't made.
    const alone = !to.some((machine) => this.here(machine.id));
    await Promise.all(to.map((machine) => this.set(machine, key, change, alone)));
  }

  private async set(machine: SharedMachine, key: SharedKey, change: unknown, alone = true) {
    const seen = this.data.seen[machine.id];
    if (!seen || !(key in seen)) return;
    const was = seen[key];
    const waiting = this.data.pending[machine.id]?.[key];
    const value = applied(waiting?.value ?? was, change);
    // This choice is newer than whatever still waited or failed.
    this.unqueue(machine.id, key);
    this.failed.delete(`${machine.id} ${key}`);
    if (!same(was, value)) {
      const whole = waiting && isPart(change) ? { ...(waiting.change as object), ...change } : change;
      if (this.here(machine.id)) return this.send(machine.id, key, value as never, whole);
      if (!this.raises(key, was, value)) this.data.pending[machine.id] = { ...this.data.pending[machine.id], [key]: { value, was, change: whole } };
      else if (alone) this.failed.set(`${machine.id} ${key}`, AWAY);
    }
    this.changed();
  }

  /** Give one machine what the control shows. */
  async match(key: SharedKey, id: string) {
    const machine = this.machines.find((item) => item.id === id);
    // A retry sends what was asked for, even when no machine took it.
    const value = this.failed.has(`${id} ${key}`) && this.asked.has(key) ? this.asked.get(key) : this.view(key).value;
    const kept = this.data.kept[id]?.filter((item) => item !== key) ?? [];
    if (kept.length) this.data.kept[id] = kept; else delete this.data.kept[id];
    this.changed();
    if (machine && value !== null) await this.set(machine, key, value);
  }

  /** Leave one machine as it is, now and for later changes. */
  keep(key: SharedKey, id: string) {
    if (!this.kept(id, key)) this.data.kept[id] = [...(this.data.kept[id] ?? []), key];
    this.failed.delete(`${id} ${key}`);
    this.changed();
  }

  close() { for (const on of this.live.values()) on.stop(); this.live.clear(); }
}
