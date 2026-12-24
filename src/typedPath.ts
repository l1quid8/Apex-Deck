// Asking for a folder or file on a host on another machine, where this Mac's
// file dialog can't look. PathPrompt.tsx shows it, browsing the host's folders.

import { pathDir } from "./paths.ts";
import type { FolderListing } from "./types";

export interface PathRequest {
  hostId?: string;
  kind: "directory" | "file";
  title: string;
}

export interface FolderRow {
  name: string;
  path: string;
  folder: boolean;
}

/** The rows the picker shows: folders, then files when a file is wanted.
 *  Names starting with a dot only with `hidden`. */
export function folderRows(listing: FolderListing, kind: PathRequest["kind"], hidden: boolean): FolderRow[] {
  const shown = (name: string) => hidden || !name.startsWith(".");
  const row = (folder: boolean) => (name: string): FolderRow => ({ name, path: childPath(listing.path, name), folder });
  return [
    ...listing.folders.filter(shown).map(row(true)),
    ...(kind === "file" ? listing.files.filter(shown).map(row(false)) : []),
  ];
}

export interface DriveRow {
  name: string;
  path: string;
  current: boolean;
}

/** The drives to offer, with the one shown marked. Empty when there is no other drive to go to. */
export function driveRows(listing: FolderListing): DriveRow[] {
  // The host sends resolved Windows paths, which start with `\\?\`.
  const letter = /^(?:\\\\\?\\)?([a-z]:)/i.exec(listing.path)?.[1].toUpperCase();
  const rows = (listing.drives ?? []).map((path) => {
    const name = path.slice(0, 2).toUpperCase();
    return { name, path, current: name === letter };
  });
  return rows.some((row) => !row.current) ? rows : [];
}

/** Whether listing failed because the host's apex-daemon predates `folder_list`. */
export function listingUnsupported(error: unknown): boolean {
  return /unknown variant `folder_list`/.test(error instanceof Error ? error.message : String(error));
}

/** Whether creating a folder failed because the host's apex-daemon predates `folder_create`. */
export function createFolderUnsupported(error: unknown): boolean {
  return /unknown variant `folder_create`/.test(error instanceof Error ? error.message : String(error));
}

function childPath(dir: string, name: string): string {
  return dir.endsWith("/") ? `${dir}${name}` : `${dir}/${name}`;
}

function parentPath(path: string): string {
  const dir = pathDir(path);
  return dir || "/";
}

export function pathPromptStore() {
  let current: (PathRequest & { resolve: (path: string | null) => void }) | null = null;
  const last = new Map<string, string>();
  const listeners = new Set<() => void>();
  const change = (next: typeof current) => {
    current = next;
    listeners.forEach((cb) => cb());
  };
  return {
    get: (): PathRequest | null => current,
    /** The folder the last answer was in, so the next question opens there. Null for home. */
    startAt: (hostId = "local"): string | null => last.get(hostId) ?? null,
    subscribe(cb: () => void) {
      listeners.add(cb);
      return () => { listeners.delete(cb); };
    },
    /** Resolves with the path, or null when cancelled. */
    ask(request: PathRequest): Promise<string | null> {
      current?.resolve(null);
      return new Promise((resolve) => change({ ...request, resolve }));
    },
    answer(path: string | null) {
      const asked = current;
      if (!asked) return;
      const chosen = path === null ? null : path.trim();
      if (chosen) last.set(asked.hostId ?? "local", parentPath(chosen));
      change(null);
      asked.resolve(chosen);
    },
  };
}

/** The app's one path prompt. */
export const pathPrompt = pathPromptStore();
