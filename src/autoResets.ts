// Deck uses a granted usage reset shortly before it would expire. The host
// does the work (`crates/apex-host/src/auto_resets.rs`); this keeps one copy of
// what each machine says about it, for the countdowns, the switch and the notices.

import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "./backend.ts";
import { getCachedUsage, refreshUsage } from "./moreDataStore.ts";
import { clockCountdown } from "./resetCredits.ts";
import type { AgentTool, AutoResetsState, ResetCredit } from "./types.ts";

interface Entry {
  state?: AutoResetsState;
  listeners: Set<() => void>;
  /** Numbers the reads and writes, so an older answer never replaces a newer one. */
  asked: number;
  heard: number;
}

const entries = new WeakMap<Backend, Entry>();
/** A machine that hasn't answered yet, such as one still connecting, is asked again this often. */
const FIRST_MS = 5_000;
/** The host says when something changes; this covers a change missed while disconnected. */
const REFRESH_MS = 60_000;

const offers = (backend: Backend) => typeof backend.autoResetsGet === "function" && backend.supports?.("auto_resets_v1") !== false;

function entryOf(backend: Backend): Entry {
  let entry = entries.get(backend);
  if (!entry) {
    entry = { listeners: new Set(), asked: 0, heard: 0 };
    entries.set(backend, entry);
    void backend.onAutoResetsChanged?.(() => {
      void refreshAutoResets(backend);
      // A reset that went through also changed the plan.
      if (getCachedUsage(backend)) void refreshUsage(backend);
    }).catch(() => {});
  }
  return entry;
}

async function take(backend: Backend, ask: () => Promise<AutoResetsState>): Promise<void> {
  const entry = entryOf(backend), turn = ++entry.asked;
  const state = await ask();
  if (turn < entry.heard) return;
  entry.heard = turn;
  entry.state = state;
  for (const listener of entry.listeners) listener();
}

export async function refreshAutoResets(backend: Backend): Promise<void> {
  if (!offers(backend)) return;
  try { await take(backend, () => backend.autoResetsGet!()); } catch { /* asked again on the next refresh */ }
}

export function setAutoResets(backend: Backend, enabled: boolean): Promise<void> {
  if (!backend.autoResetsSet) return Promise.reject(new Error("Update Apex Deck on that machine first."));
  return take(backend, () => backend.autoResetsSet!(enabled));
}

export function seenAutoResets(backend: Backend, notice: boolean, results: string[]): Promise<void> {
  if (!backend.autoResetsSeen) return Promise.resolve();
  return take(backend, () => backend.autoResetsSeen!(notice, results));
}

/** What `backend`'s machine says about automatic resets; undefined when it doesn't offer them. */
export function useAutoResets(backend: Backend | null | undefined): AutoResetsState | undefined {
  const state = useSyncExternalStore(
    (listener) => {
      if (!backend) return () => {};
      const { listeners } = entryOf(backend);
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    () => backend ? entries.get(backend)?.state : undefined,
  );
  const known = state !== undefined;
  useEffect(() => {
    if (!backend) return;
    void refreshAutoResets(backend);
    const timer = setInterval(() => void refreshAutoResets(backend), known ? REFRESH_MS : FIRST_MS);
    return () => clearInterval(timer);
  }, [backend, known]);
  return state;
}

/** What a credit's countdown says when Deck will use it, or null when it won't. */
export function autoUseLine(auto: AutoResetsState | undefined, tool: AgentTool, credit: ResetCredit, nowSeconds: number): { at: number; text: string } | null {
  if (!auto?.enabled || credit.expires_at == null) return null;
  if (auto.done.some((done) => done.provider === tool && done.credit === credit.id)) return null;
  const at = credit.expires_at - auto.leadSeconds;
  return { at, text: at > nowSeconds ? `Auto-uses in ${clockCountdown(at, nowSeconds)}` : "Using now…" };
}

/** The switch's words, the same on desktop and phone. */
export const AUTO_USE_TITLE = "Use resets before they expire";
export const autoUseHint = (leadSeconds: number) => `Uses one ${Math.round(leadSeconds / 60)} minutes before it would be lost. Applies to this computer.`;
