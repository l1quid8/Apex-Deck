// Pin to Artifacts: what a Pin action on a piece of media does, on the Mac
// and on the phone. The shared player (MediaView) only calls the function a
// surface provides through MediaPinContext; this file makes those functions.
//
// A pin keeps a reference (a MediaRef), never the file. See artifacts.ts,
// pinMedia, for what counts as the same media and what makes a new version.

import { useCallback, useMemo, useRef } from "react";
import { pinMedia, readArtifacts, removeArtifact, type ArtifactFile } from "../artifacts.ts";
import type { MediaRef } from "./kinds";
import type { MediaRead } from "./useMediaUrl";

const newId = () => `art-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;

/** What the Artifacts panel needs to play pinned media and take a pin out. */
export interface ArtifactMedia {
  /** A reader for host files a reply by `by` linked, or the person's own when null. Stable per `by`. */
  read(by: string | null): MediaRead;
  /** Take the artifact out of the list. The file itself is never touched. */
  remove(artifactId: string): void;
}

interface DesktopPins {
  /** False where nothing may be saved: a talk-only pane, a standalone tab that only follows. */
  enabled: boolean;
  /** The newest artifacts, ahead of the next render. */
  current(): ArtifactFile;
  change(next: ArtifactFile): void;
  show(artifactId: string, n: number): void;
  readAttachment: MediaRead;
  readReply(by: string): MediaRead;
}

/**
 * The Mac: pin into the thread's artifacts and open the panel on it. The
 * returned `pin` is null where pinning can't be saved, so MediaView shows no
 * Pin action there. Both results keep their identity across renders, so a
 * playing pin is not reloaded when the thread changes.
 */
export function useArtifactPins(options: DesktopPins): { pin: ((item: MediaRef) => void) | null; media: ArtifactMedia } {
  const latest = useRef(options);
  latest.current = options;
  const pin = useCallback((item: MediaRef) => {
    const now = latest.current;
    const out = pinMedia(now.current(), item, Date.now(), newId());
    if (out.added) now.change(out.file);
    now.show(out.artifactId, out.n);
  }, []);
  const media = useMemo<ArtifactMedia>(() => ({
    read: (by) => (by ? latest.current.readReply(by) : latest.current.readAttachment),
    remove: (artifactId) => {
      const now = latest.current;
      const next = removeArtifact(now.current(), artifactId);
      if (next !== now.current()) now.change(next);
    },
  }), []);
  return { pin: options.enabled ? pin : null, media };
}

/** What a phone pin needs from the thread's machine. */
export interface PinStore {
  artifactsLoad(room: string): Promise<unknown>;
  artifactsSave(room: string, artifacts: unknown): Promise<void>;
}

/**
 * The phone: read the thread's artifacts fresh from its machine, add the pin,
 * write them back. Reading first keeps what the Mac saved since the sheet was
 * last opened. A file that can't be read is not written over.
 */
export async function pinOnHost(store: PinStore, room: string, item: MediaRef): Promise<{ artifactId: string; n: number }> {
  const raw = await store.artifactsLoad(room);
  const file = raw == null ? { version: 1 as const, artifacts: [] } : readArtifacts(raw);
  const out = pinMedia(file, item, Date.now(), newId());
  if (out.added) await store.artifactsSave(room, out.file);
  return { artifactId: out.artifactId, n: out.n };
}

/** Remove a pin on the phone the same way: fresh read, then write. */
export async function removeOnHost(store: PinStore, room: string, artifactId: string): Promise<void> {
  const raw = await store.artifactsLoad(room);
  if (raw == null) return;
  const file = readArtifacts(raw);
  const next = removeArtifact(file, artifactId);
  if (next !== file) await store.artifactsSave(room, next);
}

/**
 * The phone's pinners, one per machine and thread, so the context value a
 * thread gets doesn't change on every render. `opened` shows the pin; `failed`
 * says why it couldn't be saved.
 */
export function usePhonePins(storeOf: (hostId: string) => PinStore | null, opened: (room: string, artifactId: string) => void, failed: (words: string) => void): (hostId: string, room: string) => (item: MediaRef) => void {
  const latest = useRef({ storeOf, opened, failed });
  latest.current = { storeOf, opened, failed };
  const made = useRef(new Map<string, (item: MediaRef) => void>());
  return useCallback((hostId: string, room: string) => {
    const key = `${hostId}\n${room}`;
    let pin = made.current.get(key);
    if (!pin) made.current.set(key, pin = (item) => {
      const store = latest.current.storeOf(hostId);
      if (!store) { latest.current.failed("That machine isn't paired, so this can't be pinned."); return; }
      pinOnHost(store, room, item).then(
        ({ artifactId }) => latest.current.opened(room, artifactId),
        (error) => latest.current.failed(`Couldn't pin that: ${error instanceof Error ? error.message : String(error)}`),
      );
    });
    return pin;
  }, []);
}
