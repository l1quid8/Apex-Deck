// The one player for a piece of media, used inline in a thread, in Artifacts
// and on the phone. Callers say what to show (a MediaRef) and how to read
// host files; this decides the element, the actions and one-at-a-time playback.
import { createContext, useContext, useEffect, useRef, useState } from "react";
import { EmbedCard } from "./EmbedCard";
import { mediaName, type MediaRef } from "./kinds";
import { claimPlayback, releasePlayback } from "./playback";
import { useMediaUrl, type MediaRead } from "./useMediaUrl";
import "./media.css";

/** Pins a piece of media to Artifacts. A surface that can pin provides this
 *  around its transcript; every MediaView inside then shows a Pin action. */
export const MediaPinContext = createContext<((item: MediaRef) => void) | null>(null);

export interface MediaViewProps {
  item: MediaRef;
  /** Reads a host file; required for an item with a `path`. */
  read?: MediaRead;
  /** Show a host file in its folder. Omit where that can't be done (the phone). */
  onReveal?(path: string): void;
  /** Open an address outside Deck. */
  onOpenLink?(url: string): void;
  /** The media's size became known; the transcript may need to settle. */
  onLoad?(): void;
  /** Leave out the Pin action, for media already shown in Artifacts. */
  pinned?: boolean;
}

export function MediaView({ item, read, onReveal, onOpenLink, onLoad, pinned }: MediaViewProps) {
  const pin = useContext(MediaPinContext);
  const [attempt, setAttempt] = useState(0);
  const loaded = useMediaUrl("path" in item ? item.path : null, read, attempt);
  const player = useRef<HTMLMediaElement | null>(null);
  useEffect(() => () => { if (player.current) releasePlayback(player.current); }, []);
  const name = mediaName(item);
  const actions = <>
    {pin && !pinned && <button type="button" className="media-action" onClick={() => pin(item)}>Pin</button>}
    {"path" in item && onReveal && <button type="button" className="media-action" title={item.path} onClick={() => onReveal(item.path)}>Show in folder</button>}
    {"url" in item && onOpenLink && <button type="button" className="media-action" onClick={() => onOpenLink(item.url)}>Open</button>}
  </>;
  if (item.kind === "embed") {
    return <div className="media-view media-embed" data-media-kind="embed">
      <EmbedCard url={item.url} onOpenLink={onOpenLink} onLoad={onLoad} />
      {pin && !pinned && <div className="media-bar"><button type="button" className="media-action" onClick={() => pin(item)}>Pin</button></div>}
    </div>;
  }
  const url = "url" in item ? item.url : loaded && "url" in loaded ? loaded.url : null;
  if ("path" in item && loaded && "error" in loaded) {
    return <div className="media-view media-missing" data-media-kind={item.kind} role="note">
      <span className="media-name" title={item.path}>{name}</span>
      <span className="media-why">Couldn&apos;t load</span>
      <button type="button" className="media-action" onClick={() => setAttempt((n) => n + 1)}>Try again</button>
    </div>;
  }
  if (!url) return <div className="media-view media-loading" data-media-kind={item.kind} aria-label={`Loading ${name}`} />;
  const playing = {
    ref: (element: HTMLMediaElement | null) => { player.current = element; },
    onPlay: (event: { currentTarget: HTMLMediaElement }) => claimPlayback(event.currentTarget),
    onPause: (event: { currentTarget: HTMLMediaElement }) => releasePlayback(event.currentTarget),
    onEnded: (event: { currentTarget: HTMLMediaElement }) => releasePlayback(event.currentTarget),
  };
  return <div className={`media-view media-${item.kind}`} data-media-kind={item.kind}>
    {item.kind === "image" && <img src={url} alt={name} onLoad={onLoad} referrerPolicy="no-referrer" />}
    {item.kind === "video" && <video src={url} controls preload="metadata" playsInline aria-label={name} onLoadedMetadata={onLoad} {...playing} />}
    {item.kind === "audio" && <audio src={url} controls preload="metadata" aria-label={name} onLoadedMetadata={onLoad} {...playing} />}
    <div className="media-bar"><span className="media-name" title={"path" in item ? item.path : item.url}>{name}</span>{actions}</div>
  </div>;
}
