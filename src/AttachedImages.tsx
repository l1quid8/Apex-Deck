import { useMemo } from "react";
import { MediaView } from "./media/MediaView";
import type { MediaRead } from "./media/useMediaUrl";
import type { MediaRef } from "./media/kinds";

/** Videos and songs bigger than this wait for a tap instead of loading with the thread. */
const DEFER_ABOVE = 64 * 1024 * 1024;

interface Props {
  /** The files a message attached or a reply linked, by kind, in order. */
  images?: string[];
  videos?: string[];
  audio?: string[];
  /** The agent whose reply linked them; absent for the person's own attachments. */
  by?: string | null;
  read: MediaRead;
  /** Show the file in its folder. */
  onOpen: (path: string) => void;
  /** Settle the transcript after asynchronous media loading changes its height. */
  onLoad?: () => void;
}

/** The pictures, videos and songs a message carries, each in the shared media
 *  player. Reading is paged and happens once per file, however often the chat redraws. */
export function AttachedMedia({ images = [], videos = [], audio = [], by = null, read, onOpen, onLoad }: Props) {
  const items = useMemo<MediaRef[]>(() => [
    ...images.map((path) => ({ kind: "image" as const, path, by })),
    ...videos.map((path) => ({ kind: "video" as const, path, by })),
    ...audio.map((path) => ({ kind: "audio" as const, path, by })),
  ], [images.join("\n"), videos.join("\n"), audio.join("\n"), by]);
  if (!items.length) return null;
  return <div className="attached-images attached-media">{items.map((item) => <MediaView key={`${item.kind}\n${(item as { path: string }).path}`} item={item} read={read} onReveal={onOpen} onLoad={onLoad} deferAbove={DEFER_ABOVE} />)}</div>;
}
