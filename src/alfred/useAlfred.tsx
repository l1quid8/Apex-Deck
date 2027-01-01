/** One place the settings page, chat home and pill read Alfred from and save through.
 * Every change saves at once on the host and offers Undo. Nothing here keeps its own copy of a setting. */
import { createContext, useCallback, useContext, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Backend } from "../backend.ts";
import type { AlfredAsk, AlfredAttention, AlfredPolicy, AlfredPolicyPatch, PersonalAssistantRecord, PersonalLane, PersonalWorkspaceConfigure } from "../personalAssistant.ts";
import type { AvatarSelection } from "../assistantAvatar.ts";
import type { ParticipantConfig } from "../types.ts";

/** What Deck can recognise from an action itself and always hold. Ids are the host's `Ask`. */
export const ASK_MENU: { id: AlfredAsk; label: string; group: "Outside Deck" | "On your computers" | "Inside Deck" }[] = [
  { id: "send", label: "Sending or publishing", group: "Outside Deck" },
  { id: "browser", label: "Using the browser", group: "Outside Deck" },
  { id: "commands", label: "Running commands", group: "On your computers" },
  { id: "files", label: "Editing files", group: "On your computers" },
  { id: "apps", label: "Using apps on your Mac", group: "On your computers" },
  { id: "reading", label: "Reading files", group: "On your computers" },
  { id: "delete", label: "Deleting for good", group: "Inside Deck" },
  { id: "tidy", label: "Archiving or renaming threads", group: "Inside Deck" },
  { id: "work", label: "Starting or stopping work", group: "Inside Deck" },
  { id: "approve", label: "Approving other agents' requests", group: "Inside Deck" },
  { id: "deck", label: "Changing Deck's settings or agents", group: "Inside Deck" },
];
export const askLabel = (id: AlfredAsk) => ASK_MENU.find(item => item.id === id)?.label ?? id;
export const ATTENTION: { id: AlfredAttention; label: string }[] = [{ id: "asked", label: "Only if I ask" }, { id: "needed", label: "When needed" }, { id: "posted", label: "Keep me posted" }];
export const ACCESS = { read: "Read only", ask: "Ask first", full: "Full access" } as const;
/** What a host sends before its first save of the new policy. */
export const DEFAULT_POLICY: AlfredPolicy = { alwaysAsk: ["send", "delete"], preferences: [], attention: "needed", urgentThroughQuiet: false, brief: { on: true, at: "08:00" }, lastBriefDay: 0 };

export type PageId = "main" | "photo" | "exceptions" | "interruptions" | "connections" | "github" | "google" | "imessage" | "mac" | "actions" | "advanced";
export const PARENT: Record<PageId, PageId | null> = { main: null, photo: "main", exceptions: "main", interruptions: "main", connections: "main", github: "connections", google: "connections", imessage: "connections", mac: "connections", actions: "main", advanced: "main" };
export const TITLE: Record<PageId, string> = { main: "Settings", photo: "Photo", exceptions: "Exceptions", interruptions: "Quiet hours and daily brief", connections: "Connections", github: "GitHub", google: "Google", imessage: "iMessage", mac: "This Mac", actions: "Recent actions", advanced: "Advanced" };
/** Where the chat home's own links go. "calls" is the app's shared voice settings. */
export type Place = "settings" | "memory" | "watches" | "actions" | "notices" | "calls";
/** The small message after a change. `undo` puts back exactly what that change replaced. */
export type Toast = { id: number; text: string; undo?: () => void; problem?: boolean };
/** Only what changes. `profile` is merged into the saved profile. */
export type Change = { folderGrant?: PersonalWorkspaceConfigure["folderGrant"]; settings?: PersonalWorkspaceConfigure["settings"]; profile?: Partial<ParticipantConfig>; avatar?: AvatarSelection; projects?: PersonalWorkspaceConfigure["projects"] };

export type AlfredEnv = {
  lane: PersonalLane; backend: Backend; phone?: boolean;
  /** What to call the computer it runs on: "This Mac" there, its name on the phone. */
  machineName: string;
  open(place: Place): void;
  openScheduled?(): void;
  onMove?(): void;
  openThread(threadId: string): void;
  /** The assistant was removed; leave its screens. */
  onRemoved?(): void;
};
export type Alfred = Required<Pick<AlfredEnv, "phone">> & Omit<AlfredEnv, "phone"> & {
  /** The saved record with any change still on its way laid over it. */
  record: PersonalAssistantRecord; name: string; policy: AlfredPolicy; access: ParticipantConfig["access"];
  offline: boolean;
  /** This machine's service knows the new settings. Without it, policy rows are read-only. */
  modern: boolean;
  page: PageId; go(page: PageId): void; back(): void;
  toast: Toast | null; say(text: string, extra?: Pick<Toast, "undo" | "problem">): void; hold(): void; release(): void; dismiss(): void;
  /** Save now and offer Undo. `text` says what is now true. Resolves false, having said so, when the host refused. Pass undoable=false for changes that can't be put back this way. */
  save(change: Change, text: string, undoable?: boolean): Promise<boolean>;
  /** Any other host call (connections, permissions, folders). Same messages, same order as saves. */
  run(work: () => Promise<unknown>, text: string, undo?: () => void): Promise<boolean>;
};
const Context = createContext<Alfred | null>(null);
export const useAlfred = (): Alfred => { const value = useContext(Context); if (!value) throw new Error("useAlfred needs AlfredProvider"); return value; };

const plain = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause)).replace(/^Error: /, "");
const stale = (cause: unknown) => /revision|conflict|stale|assistant changed.*refresh/i.test(plain(cause));
export function overlay(record: PersonalAssistantRecord, change: Change): PersonalAssistantRecord {
  const { policy, quietHours, ...rest } = change.settings ?? {};
  const now = record.policy ?? DEFAULT_POLICY;
  const { preferences, ...patch } = policy ?? {};
  return {
    ...record, ...rest,
    ...(change.settings && "quietHours" in change.settings ? { quietHours: quietHours ?? undefined } : {}),
    ...(change.profile && record.profile ? { profile: { ...record.profile, ...change.profile } } : {}),
    ...(policy ? { policy: {
      ...now, ...(Object.fromEntries(Object.entries(patch).filter(([, value]) => value != null)) as Partial<AlfredPolicy>),
      ...(preferences ? { preferences: preferences.map((text, i) => now.preferences.find(item => item.text === text) ?? { id: `new-${i}`, text, createdAt: 0 }) } : {}),
    } } : {}),
  };
}
/** The change that puts back what `change` replaces in `record`. */
export function inverse(record: PersonalAssistantRecord, change: Change): Change {
  const old: Change = {}, now = record.policy ?? DEFAULT_POLICY;
  if (change.settings) {
    const settings: Record<string, unknown> = {};
    for (const key of Object.keys(change.settings)) {
      if (key === "policy") settings.policy = Object.fromEntries(Object.keys(change.settings.policy!).map(k => [k, k === "preferences" ? now.preferences.map(p => p.text) : now[k as keyof AlfredPolicy]])) as AlfredPolicyPatch;
      else if (key === "privacy" && change.settings.privacy && "pushPreviews" in change.settings.privacy) {
        const cur = record.privacy ?? { localOnly: false, allowedEndpoints: [] };
        settings.privacy = { ...cur, pushPreviews: Boolean(cur.pushPreviews) };
      }
      else settings[key] = key === "quietHours" ? record.quietHours ?? null : record[key as keyof PersonalAssistantRecord];
    }
    old.settings = settings as Change["settings"];
  }
  if (change.profile && record.profile) old.profile = Object.fromEntries(Object.keys(change.profile).map(key => [key, record.profile![key as keyof ParticipantConfig]]));
  return old;
}

const same = (a: unknown, b: unknown): boolean => a === b || (!!a && !!b && typeof a === "object" && typeof b === "object"
  && [...new Set([...Object.keys(a), ...Object.keys(b)])].every(key => same((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key])));
/** Saved whole, though each screen changes one field of them. */
const PARTS = ["budget", "privacy", "brief"];
const isPart = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object";
const mergeList = (next: string[], had: string[], has: string[]) => [...has.filter(item => next.includes(item) || !had.includes(item)), ...next.filter(item => !had.includes(item) && !has.includes(item))];
/** The current fields with only the ones this change made laid over them. Null for an undo with nothing left to put back. */
function mergePart(want: Record<string, unknown>, old: Record<string, unknown>, cur: Record<string, unknown>, undo: boolean) {
  const out = { ...cur };
  let changed = false;
  for (const key of new Set([...Object.keys(want), ...Object.keys(old)])) {
    const value = want[key], before = old[key], current = cur[key];
    if (same(value, before)) continue;
    if (Array.isArray(value) && Array.isArray(before) && Array.isArray(current)) out[key] = mergeList(value, before, current);
    else if (undo && !same(before, current)) continue;
    else out[key] = value;
    changed = true;
  }
  return changed || !undo ? out : null;
}
/** `change` was made looking at `base`; say it again against `now`. Lists keep only what was added or
 * taken off, so another device's entries stay, and so do the other fields of a setting saved whole.
 * An undo leaves alone whatever has changed since. */
export function rebase(change: Change, base: PersonalAssistantRecord, now: PersonalAssistantRecord, undo = false): Change {
  const was = inverse(base, change), is = inverse(now, change);
  const merge = (want: object, before: object = {}, current: object = {}): Record<string, unknown> => Object.fromEntries(Object.entries(want).flatMap(([key, value]) => {
    const old = (before as Record<string, unknown>)[key], cur = (current as Record<string, unknown>)[key];
    if (key === "policy") return [[key, merge(value as object, old as object, cur as object)]];
    if (same(old, cur)) return [[key, value]];
    if (key === "alwaysAsk" || key === "preferences") return [[key, mergeList(value as string[], old as string[], cur as string[])]];
    if (PARTS.includes(key) && isPart(value) && isPart(old) && isPart(cur)) {
      const merged = mergePart(value, old, cur, undo);
      return merged ? [[key, merged]] : [];
    }
    return undo ? [] : [[key, value]];
  }));
  return {
    ...change,
    ...(change.settings ? { settings: merge(change.settings, was.settings, is.settings) as Change["settings"] } : {}),
    ...(change.profile ? { profile: merge(change.profile, was.profile, is.profile) as Change["profile"] } : {}),
  };
}
/** Nothing in it, not even inside its policy. */
const blank = (part?: object): boolean => !part || Object.entries(part).every(([key, value]) => key === "policy" && blank(value as object));
type ActiveOwner = { latest: PersonalAssistantRecord; lane: PersonalLane; backend: Backend; queue: Promise<unknown> };
type Pending = { owner: ActiveOwner; change: Change; base: PersonalAssistantRecord; undo: boolean };
type OwnerId = Pick<PersonalAssistantRecord, "hostId" | "id">;
const sameOwner = (a: OwnerId, b: OwnerId) => a.hostId === b.hostId && a.id === b.id;

function inOrder<T>(owner: ActiveOwner, work: () => Promise<T>) {
  const next = owner.queue.then(work, work);
  owner.queue = next.catch(() => {});
  return next;
}

export function AlfredProvider({ children, ...props }: (AlfredEnv | { disabled: true }) & { children: ReactNode }) {
  const env = 'disabled' in props ? null : props;
  const saved = env?.lane.assistant;
  const owner = useMemo<ActiveOwner | null>(() => !env || !saved ? null : {
    latest: saved, lane: env.lane, backend: env.backend, queue: Promise.resolve(),
  }, [saved?.hostId, saved?.id]);
  const ownerNow = useRef(owner);
  const interrupted = useRef<OwnerId | null>(null);
  const latest = owner && saved && saved.revision >= owner.latest.revision ? saved : owner?.latest;
  const machineName = env?.machineName;
  const [waiting, setWaiting] = useState<Pending[]>([]);
  const [page, go] = useState<PageId>("main"), [toast, setToast] = useState<Toast | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined), seq = useRef(0), alive = useRef(true);
  useLayoutEffect(() => { alive.current = true; return () => { alive.current = false; clearTimeout(timer.current); }; }, []);
  const later = useCallback((ms: number) => { clearTimeout(timer.current); timer.current = setTimeout(() => setToast(null), ms); }, []);
  const say = useCallback((text: string, extra: Pick<Toast, "undo" | "problem"> = {}) => { if (!alive.current) return; setToast({ id: ++seq.current, text, ...extra }); later(extra.problem ? 12_000 : 6_000); }, [later]);
  const offlineText = `${machineName} is offline. Nothing was changed.`;
  useLayoutEffect(() => {
    if (owner && env && saved) {
      if (saved.revision >= owner.latest.revision) owner.latest = saved;
      owner.lane = env.lane;
      owner.backend = env.backend;
    }
    const previous = ownerNow.current;
    if (owner === previous) return;
    ownerNow.current = owner;
    clearTimeout(timer.current);
    setToast(null);
    go("main");
    if (previous && waiting.some(item => item.owner === previous)) {
      const { hostId, id } = previous.latest;
      interrupted.current = { hostId, id };
      setWaiting([]);
    }
    if (owner) {
      if (interrupted.current && sameOwner(interrupted.current, owner.latest)) {
        say("The connection changed while saving. Check your Alfred settings.", { problem: true });
      }
      interrupted.current = null;
    }
  });
  /** Anything queued or offered for one assistant must never reach another. */
  const run = useCallback((work: () => Promise<unknown>, text: string, undo?: () => void) => {
    const here = () => alive.current && ownerNow.current === owner;
    if (!owner || !here()) return Promise.resolve(false);
    if (owner.lane.offline) { say(offlineText, { problem: true }); return Promise.resolve(false); }
    return inOrder(owner, async () => {
      if (!here()) return false;
      try {
        if (owner.lane.offline) { say(offlineText, { problem: true }); return false; }
        await work();
        if (text && here()) say(text, { undo: undo && (() => { if (here()) undo(); }) });
        return true;
      } catch (cause) { if (here()) say(`Couldn't save. ${plain(cause)}`, { problem: true }); return false; }
    });
  }, [owner, offlineText, say]);
  const commit = useCallback(function commit(pending: Pending, text: string, undoable: boolean): Promise<boolean> {
    const { owner } = pending;
    const here = () => alive.current && ownerNow.current === owner;
    if (!here()) return Promise.resolve(false);
    if (owner.lane.offline) { say(offlineText, { problem: true }); return Promise.resolve(false); }
    setWaiting(all => [...all, pending]);
    return inOrder(owner, async () => {
      try {
        if (!here()) return false;
        let before = owner.latest, sent = pending.change, skipped = false;
        const write = () => {
          if (!here() || owner.lane.offline) throw new Error(`${machineName} is offline.`);
          if (owner.lane.settingsReadOnly) throw new Error(owner.lane.settingsReadOnly);
          const configure = owner.lane.configureWorkspace; if (!configure) throw new Error(`Update Deck on ${machineName} to change this.`);
          before = owner.latest; sent = rebase(pending.change, pending.base, before, pending.undo);
          const { profile, ...rest } = sent;
          skipped = pending.undo && blank(rest.settings) && blank(profile);
          if (skipped) return undefined;
          return configure({ expectedRevision: before.revision, ...rest, ...(profile && before.profile ? { profile: { ...before.profile, ...profile } } : {}) });
        };
        // Alfred's own messages move the revision too. Look again and try once more.
        const saved = await Promise.resolve().then(write).catch(async cause => {
          if (!stale(cause) || !here()) throw cause;
          const fresh = await owner.backend.call<PersonalAssistantRecord>("personal_get", { assistantId: before.id });
          if (!here() || !sameOwner(fresh, before)) throw cause;
          if (fresh.revision >= owner.latest.revision) owner.latest = fresh;
          return write();
        });
        if (!here()) return true;
        if (skipped) { say("Nothing was put back, because this has changed since"); return true; }
        const next = saved ?? owner.lane.assistant;
        if (next && sameOwner(next, before) && next.revision >= owner.latest.revision) owner.latest = next;
        const undo: Pending | null = undoable && !sent.avatar && !sent.folderGrant ? { owner: pending.owner, change: inverse(before, sent), base: overlay(before, sent), undo: true } : null;
        say(text, undo ? { undo: () => { void commit(undo, "Put back", false); } } : {});
        return true;
      } catch (cause) { if (here()) say(`Couldn't save. ${plain(cause)}`, { problem: true }); return false; }
      finally { if (alive.current) setWaiting(all => all.filter(item => item !== pending)); }
    });
  }, [machineName, offlineText, say]);
  const record = latest && waiting.filter(item => item.owner === owner).reduce((now, item) => overlay(now, rebase(item.change, item.base, now, item.undo)), latest);
  const value = useMemo<Alfred | null>(() => !owner || !env || !record ? null : ({
    ...env, phone: env.phone ?? false, record, name: record.name, policy: record.policy ?? DEFAULT_POLICY, access: record.profile?.access ?? "ask",
    offline: env.lane.offline, modern: !!env.lane.home, page, go, back: () => { const up = PARENT[page]; if (up) go(up); },
    toast, say, hold: () => clearTimeout(timer.current), release: () => later(6_000), dismiss: () => { clearTimeout(timer.current); setToast(null); }, run,
    // Bound to the record this render shows, which is what the person's choice was made from.
    save: (change, text, undoable = true) => commit({ owner, change, base: record, undo: false }, text, undoable),
  }), [owner, env?.lane, record?.revision, waiting, page, toast, env?.phone, machineName, env?.open, env?.openScheduled, env?.openThread, env?.onRemoved, env?.onMove, env?.backend, commit, run]);
  return <Context.Provider value={value}>{children}</Context.Provider>;
}
/** "10:00 PM" from "22:00". */
export const clock = (hhmm: string) => { const [h, m] = hhmm.split(":").map(Number); return `${h % 12 || 12}:${String(m).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`; };
/** "~/Projects/website" from a full path. */
export const short = (path: string) => path.replace(/^\/(Users|home)\/[^/]+/, "~");
