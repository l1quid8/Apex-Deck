import { useCallback, useEffect, useState } from "react";
import { AttachmentDeferred, type AttachmentReadOptions } from "../attachmentRead.ts";
import { mediaType } from "./kinds.ts";

export type MediaRead = (path: string, options?: AttachmentReadOptions) => Promise<ArrayBuffer>;
export type MediaUrlState = { url: string } | { error: string } | null;

/** Where a host file's load stands. */
export type MediaLoadState =
  | { status: "loading"; loaded: number; total: number | null }
  /** The file is bigger than the caller wants to pull unasked; `start` loads it. */
  | { status: "deferred"; total: number }
  | { status: "ready"; url: string }
  | { status: "error"; error: string };

/** Loads a host file for playing, with progress. Files over `deferAbove` bytes
 *  wait for `start` (a tap); the first page of the read says how big they are.
 *  `attempt` reads again when it changes. */
export function useMediaLoad(path: string | null, read: MediaRead | undefined, attempt = 0, deferAbove?: number): { state: MediaLoadState | null; start(): void } {
  const [state, setState] = useState<MediaLoadState | null>(null);
  // A tap allows this file, on this attempt, to load whatever its size.
  const key = `${path}\n${attempt}`;
  const [askedKey, setAskedKey] = useState<string | null>(null);
  const asked = askedKey === key;
  useEffect(() => {
    if (!path || !read) { setState(null); return; }
    let made: string | null = null;
    let live = true;
    const stop = new AbortController();
    setState({ status: "loading", loaded: 0, total: null });
    read(path, {
      signal: stop.signal,
      onProgress: (loaded, total) => { if (live) setState({ status: "loading", loaded, total }); },
      confirmSize: deferAbove == null || asked ? undefined : (total) => total <= deferAbove,
    }).then((bytes) => {
      if (!live) return;
      made = URL.createObjectURL(new Blob([bytes], { type: mediaType(path) }));
      setState({ status: "ready", url: made });
    }, (error) => {
      if (!live) return;
      if (error instanceof AttachmentDeferred) setState({ status: "deferred", total: error.total });
      else setState({ status: "error", error: String(error instanceof Error ? error.message : error) });
    });
    return () => { live = false; stop.abort(); if (made) URL.revokeObjectURL(made); };
  }, [path, read, attempt, deferAbove, asked]);
  return { state, start: useCallback(() => setAskedKey(key), [key]) };
}

/** An address the page can show a host file from: null while it loads, then
 *  the address or why it failed. `attempt` reads again when it changes. */
export function useMediaUrl(path: string | null, read: MediaRead | undefined, attempt = 0): MediaUrlState {
  const { state } = useMediaLoad(path, read, attempt);
  return state?.status === "ready" ? { url: state.url } : state?.status === "error" ? { error: state.error } : null;
}
