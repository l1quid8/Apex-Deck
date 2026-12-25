/** One place the settings page, chat home and pill read Alfred from and save through.
 * Every change saves at once on the host and offers Undo. Nothing here keeps its own copy of a setting. */
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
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

export type PageId = "main" | "photo" | "exceptions" | "interruptions" | "connections" | "github" | "google" | "imessage" | "mac" | "advanced";
export const PARENT: Record<PageId, PageId | null> = { main: null, photo: "main", exceptions: "main", interruptions: "main", connections: "main", github: "connections", google: "connections", imessage: "connections", mac: "connections", advanced: "main" };
export const TITLE: Record<PageId, string> = { main: "Settings", photo: "Photo", exceptions: "Exceptions", interruptions: "Quiet hours and daily brief", connections: "Connections", github: "GitHub", google: "Google", imessage: "iMessage", mac: "This Mac", advanced: "Advanced" };
/** Where the chat home's own links go. "calls" is the app's shared voice settings. */
export type Place = "settings" | "memory" | "watches" | "actions" | "notices" | "calls";
/** The small message after a change. `undo` puts back exactly what that change replaced. */
export type Toast = { id: number; text: string; undo?: () => void; problem?: boolean };
/** Only what changes. `profile` is merged into the saved profile. */
export type Change = { settings?: PersonalWorkspaceConfigure["settings"]; profile?: Partial<ParticipantConfig>; avatar?: AvatarSelection };

export type AlfredEnv = {
  lane: PersonalLane; backend: Backend; phone?: boolean;
  /** What to call the computer it runs on: "This Mac" there, its name on the phone. */
  machineName: string;
  open(place: Place): void;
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
      else settings[key] = key === "quietHours" ? record.quietHours ?? null : record[key as keyof PersonalAssistantRecord];
    }
    old.settings = settings as Change["settings"];
  }
  if (change.profile && record.profile) old.profile = Object.fromEntries(Object.keys(change.profile).map(key => [key, record.profile![key as keyof ParticipantConfig]]));
  return old;
}

export function AlfredProvider({ children, ...env }: AlfredEnv & { children: ReactNode }) {
  const { lane, phone = false, machineName } = env, saved = lane.assistant!;
  const latest = useRef(saved), laneNow = useRef(lane); laneNow.current = lane;
  if (latest.current.id !== saved.id || saved.revision >= latest.current.revision) latest.current = saved;
  const [waiting, setWaiting] = useState<Change[]>([]), queue = useRef<Promise<unknown>>(Promise.resolve());
  const [page, go] = useState<PageId>("main"), [toast, setToast] = useState<Toast | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined), seq = useRef(0), alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; clearTimeout(timer.current); }; }, []);
  const later = useCallback((ms: number) => { clearTimeout(timer.current); timer.current = setTimeout(() => setToast(null), ms); }, []);
  const say = useCallback((text: string, extra: Pick<Toast, "undo" | "problem"> = {}) => { if (!alive.current) return; setToast({ id: ++seq.current, text, ...extra }); later(extra.problem ? 12_000 : 6_000); }, [later]);
  /** One at a time, so each save carries the revision the one before it produced. */
  const inOrder = useCallback(<T,>(work: () => Promise<T>) => { const next = queue.current.then(work, work); queue.current = next.catch(() => {}); return next; }, []);
  const offlineText = `${machineName} is offline. Nothing was changed.`;
  const run = useCallback((work: () => Promise<unknown>, text: string, undo?: () => void) => {
    if (laneNow.current.offline) { say(offlineText, { problem: true }); return Promise.resolve(false); }
    return inOrder(async () => { try { await work(); if (text) say(text, { undo }); return true; } catch (cause) { say(`Couldn't save. ${plain(cause)}`, { problem: true }); return false; } });
  }, [inOrder, offlineText, say]);
  const save = useCallback((change: Change, text: string, undoable = true): Promise<boolean> => {
    if (laneNow.current.offline) { say(offlineText, { problem: true }); return Promise.resolve(false); }
    setWaiting(all => [...all, change]);
    return inOrder(async () => {
      try {
        const write = () => {
          const configure = laneNow.current.configureWorkspace; if (!configure) throw new Error(`Update Deck on ${machineName} to change this.`);
          const base = latest.current, { profile, ...rest } = change;
          return configure({ expectedRevision: base.revision, ...rest, ...(profile && base.profile ? { profile: { ...base.profile, ...profile } } : {}) });
        };
        const before = latest.current;
        // Alfred's own messages move the revision too. Look again and try once more.
        const saved = await Promise.resolve().then(write).catch(async cause => { if (!stale(cause)) throw cause; const fresh = await env.backend.call<PersonalAssistantRecord>("personal_get", { assistantId: before.id }); if (fresh.id !== before.id) throw cause; latest.current = fresh; return write(); });
        const undo = undoable && !change.avatar ? inverse(before, change) : null;
        const next = saved ?? laneNow.current.assistant;
        if (next && next.revision >= latest.current.revision) latest.current = next;
        say(text, undo ? { undo: () => { void save(undo, "Put back", false); } } : {});
        return true;
      } catch (cause) { say(`Couldn't save. ${plain(cause)}`, { problem: true }); return false; }
      finally { if (alive.current) setWaiting(all => all.filter(item => item !== change)); }
    });
  }, [env.backend, inOrder, machineName, offlineText, say]);
  const record = waiting.reduce(overlay, latest.current);
  const value = useMemo<Alfred>(() => ({
    ...env, phone, record, name: record.name, policy: record.policy ?? DEFAULT_POLICY, access: record.profile?.access ?? "ask",
    offline: lane.offline, modern: !!lane.home, page, go, back: () => { const up = PARENT[page]; if (up) go(up); },
    toast, say, hold: () => clearTimeout(timer.current), release: () => later(6_000), dismiss: () => { clearTimeout(timer.current); setToast(null); }, save, run,
  }), [lane, record.revision, waiting, page, toast, phone, machineName, env.open, env.openThread, env.backend, save, run]);
  return <Context.Provider value={value}>{children}</Context.Provider>;
}
/** "10:00 PM" from "22:00". */
export const clock = (hhmm: string) => { const [h, m] = hhmm.split(":").map(Number); return `${h % 12 || 12}:${String(m).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`; };
/** "~/Projects/website" from a full path. */
export const short = (path: string) => path.replace(/^\/(Users|home)\/[^/]+/, "~");
