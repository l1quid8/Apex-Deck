import { useEffect, useState } from "react";
import { mediaType } from "./kinds";

export type MediaRead = (path: string) => Promise<ArrayBuffer>;
export type MediaUrlState = { url: string } | { error: string } | null;

/** An address the page can show a host file from: null while it loads, then
 *  the address or why it failed. `attempt` reads again when it changes. */
export function useMediaUrl(path: string | null, read: MediaRead | undefined, attempt = 0): MediaUrlState {
  const [state, setState] = useState<MediaUrlState>(null);
  useEffect(() => {
    if (!path || !read) { setState(null); return; }
    let made: string | null = null;
    let live = true;
    setState(null);
    read(path).then((bytes) => {
      if (!live) return;
      made = URL.createObjectURL(new Blob([bytes], { type: mediaType(path) }));
      setState({ url: made });
    }, (error) => { if (live) setState({ error: String(error instanceof Error ? error.message : error) }); });
    return () => { live = false; if (made) URL.revokeObjectURL(made); };
  }, [path, read, attempt]);
  return state;
}
