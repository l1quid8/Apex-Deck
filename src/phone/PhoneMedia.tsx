// The videos and songs a message carries, on the phone: the shared player,
// a tile that says why when the machine is offline, and a tap-to-load tile
// with the size for anything big enough to be worth waiting on.
import { useMemo } from "react";
import { MediaView } from "../media/MediaView";
import type { MediaRead } from "../media/useMediaUrl";
import type { MediaRef } from "../media/kinds";
import { pathBase } from "../paths";
import { PHONE_DEFER_BYTES } from "./pictureRules";

interface Props {
  videos: string[];
  audio: string[];
  /** The sender, for a reply's file; null for what the person attached. */
  by: string | null;
  read: MediaRead;
  /** Why none of them can load here, or null. */
  blocked: string | null;
}

export function PhoneMedia({ videos, audio, by, read, blocked }: Props) {
  const items = useMemo<MediaRef[]>(() => [
    ...videos.map((path) => ({ kind: "video" as const, path, by })),
    ...audio.map((path) => ({ kind: "audio" as const, path, by })),
  ], [videos.join("\n"), audio.join("\n"), by]);
  if (!items.length) return null;
  return <div className="ph-media">
    {items.map((item) => blocked
      ? <div key={`${item.kind}\n${(item as { path: string }).path}`} className="ph-picture-missing" role="note"><strong>{pathBase((item as { path: string }).path)}</strong><span>{blocked}</span></div>
      : <MediaView key={`${item.kind}\n${(item as { path: string }).path}`} item={item} read={read} deferAbove={PHONE_DEFER_BYTES} />)}
  </div>;
}
