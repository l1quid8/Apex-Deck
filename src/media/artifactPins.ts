// Pin to Artifacts: what a Pin action on a piece of media does, on the Mac
// and on the phone. The shared player (MediaView) only calls the function a
// surface provides through MediaPinContext; this file makes those functions.
//
// A pin keeps a reference (a MediaRef), never the file. See artifacts.ts,
// pinMedia, for what counts as the same media and what makes a new version.

import { useCallback, useMemo, useRef } from "react";
import { pinMedia, removeArtifact, type ArtifactFile } from "../artifacts.ts";
import { updateArtifacts, type ArtifactUpdateStore } from "../artifactUpdates.ts";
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
  change<T>(edit: (file: ArtifactFile) => { file: ArtifactFile; value: T }, done?: (value: T) => void): void;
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
    const at = Date.now();
    const id = newId();
    now.change((file) => {
      const out = pinMedia(file, item, at, id);
      return { file: out.file, value: { artifactId: out.artifactId, n: out.n } };
    }, ({ artifactId, n }) => now.show(artifactId, n));
  }, []);
  const media = useMemo<ArtifactMedia>(() => ({
    read: (by) => (by ? latest.current.readReply(by) : latest.current.readAttachment),
    remove: (artifactId) => {
      latest.current.change((file) => ({ file: removeArtifact(file, artifactId), value: undefined }));
    },
  }), []);
  return { pin: options.enabled ? pin : null, media };
}

/** What a phone pin needs from the thread's machine. */
export type PinStore = ArtifactUpdateStore;

/** Read fresh, then replay the pin if another device saves first. */
export async function pinOnHost(store: PinStore, room: string, item: MediaRef): Promise<{ artifactId: string; n: number }> {
  const at = Date.now();
  const id = newId();
  const { value } = await updateArtifacts(store, room, (file) => {
    const out = pinMedia(file, item, at, id);
    return { file: out.added ? out.file : file, value: { artifactId: out.artifactId, n: out.n } };
  });
  return value;
}

/** Remove only this pin, even if another device adds one concurrently. */
export async function removeOnHost(store: PinStore, room: string, artifactId: string): Promise<void> {
  await updateArtifacts(store, room, (file) => ({ file: removeArtifact(file, artifactId), value: undefined }));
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
