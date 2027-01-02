// Files attached before, newest first, for the Work bar's Files list. Only
// files on this Mac are kept (dropped or browsed), so any thread can attach
// them again: a server thread copies them there with the message.

import { pathBase } from "./paths.ts";

export interface RecentFile { path: string; name: string; at: number }

const LIMIT = 30;
const KEY = "apex-deck.recent-files.v1";
/** The list as it was before this version first changed it. */
const BACKUP = `${KEY}.backup`;

export function rememberFile(list: RecentFile[], path: string, at: number): RecentFile[] {
  const name = pathBase(path);
  // Newest pick first: a slow copy can finish after a later one.
  return [{ path, name, at }, ...list.filter((f) => f.path !== path)].sort((a, b) => b.at - a.at).slice(0, LIMIT);
}

export function fileKind(name: string): "img" | "doc" {
  return /\.(png|jpe?g|gif|webp|heic|bmp|svg)$/i.test(name) ? "img" : "doc";
}

export function findFiles(list: RecentFile[], query: string): RecentFile[] {
  const q = query.trim().toLowerCase();
  return q ? list.filter((f) => f.name.toLowerCase().includes(q)) : list;
}

const valid = (f: unknown): f is RecentFile => !!f && typeof f === "object"
  && typeof (f as RecentFile).path === "string" && typeof (f as RecentFile).name === "string" && typeof (f as RecentFile).at === "number";

export function loadRecentFiles(): RecentFile[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(raw) ? raw.filter(valid).slice(0, LIMIT) : [];
  } catch {
    return [];
  }
}

export function saveRecentFiles(list: RecentFile[]): void {
  try {
    // No backup, no change: if this write fails, the saved list stays as it was.
    if (localStorage.getItem(BACKUP) === null) localStorage.setItem(BACKUP, localStorage.getItem(KEY) ?? "[]");
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch { /* storage unavailable: the list lasts this session */ }
}

/** The way back: put the backed-up list in place of the saved one. */
export function restoreRecentFiles(): boolean {
  try {
    const backup = localStorage.getItem(BACKUP);
    if (backup === null) return false;
    localStorage.setItem(KEY, backup);
    current = null;
    listeners.forEach((fn) => fn());
    return true;
  } catch {
    return false;
  }
}

/** One list for every pane, so a file attached in one thread shows in the others. */
let current: RecentFile[] | null = null;
const listeners = new Set<() => void>();
export const recentFiles = {
  get(): RecentFile[] { return (current ??= loadRecentFiles()); },
  remember(path: string, at = Date.now()): void {
    current = rememberFile(recentFiles.get(), path, at);
    saveRecentFiles(current);
    listeners.forEach((fn) => fn());
  },
  subscribe(fn: () => void): () => void { listeners.add(fn); return () => { listeners.delete(fn); }; },
};
