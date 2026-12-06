// The one player for a piece of media, used inline in a thread, in Artifacts
// and on the phone. Callers say what to show (a MediaRef) and how to read
// host files; this decides the element, the actions and one-at-a-time playback.
import { createContext, useContext, useEffect, useRef, useState } from "react";
import { EmbedCard } from "./EmbedCard";
import { mediaName, type MediaRef } from "./kinds";
import { loadReason, mediaSize, playReason } from "./mediaText";
import { claimPlayback, releasePlayback } from "./playback";
import { useMediaLoad, type MediaRead } from "./useMediaUrl";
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
  /** A video or song bigger than this many bytes waits for a tap, showing its size. Host files only. */
  deferAbove?: number;
  /** Shown instead of the file's name, for media whose address is not a name (a data address). */
  name?: string;
}

export function MediaView({ item, read, onReveal, onOpenLink, onLoad, pinned, deferAbove, name: given }: MediaViewProps) {
  const pin = useContext(MediaPinContext);
  const [attempt, setAttempt] = useState(0);
  const [unplayable, setUnplayable] = useState(false);
  const { state: loaded, start } = useMediaLoad("path" in item ? item.path : null, read, attempt, item.kind === "image" ? undefined : deferAbove);
  const player = useRef<HTMLMediaElement | null>(null);
  useEffect(() => () => { if (player.current) releasePlayback(player.current); }, []);
  const where = "path" in item ? item.path : item.url;
  useEffect(() => { setUnplayable(false); }, [where, attempt]);
  // A tile that changes height (loading, size shown, error) settles the transcript too.
  const phase = unplayable ? "unplayable" : loaded?.status === "deferred" || loaded?.status === "error" ? loaded.status : "";
  useEffect(() => { if (phase) onLoad?.(); }, [phase]);
  const name = given ?? mediaName(item);
  const actions = <>
    {pin && !pinned && <button type="button" className="media-action" onClick={() => pin(item)}>Pin</button>}
    {"path" in item && onReveal && <button type="button" className="media-action" title={item.path} onClick={() => onReveal(item.path)}>Show in folder</button>}
    {"url" in item && onOpenLink && !given && <button type="button" className="media-action" onClick={() => onOpenLink(item.url)}>Open</button>}
  </>;
  if (item.kind === "embed") {
    return <div className="media-view media-embed" data-media-kind="embed">
      <EmbedCard url={item.url} onOpenLink={onOpenLink} onLoad={onLoad} />
      {pin && !pinned && <div className="media-bar"><button type="button" className="media-action" onClick={() => pin(item)}>Pin</button></div>}
    </div>;
  }
  const tile = (why: string, retry: boolean) => <div className="media-view media-missing" data-media-kind={item.kind} role="note">
    <span className="media-name" title={where}>{name}</span>
    <span className="media-why">{why}</span>
    {retry && <button type="button" className="media-action" onClick={() => setAttempt((n) => n + 1)}>Try again</button>}
    {"path" in item && onReveal && <button type="button" className="media-action" onClick={() => onReveal(item.path)}>Show in folder</button>}
    {"url" in item && onOpenLink && !given && <button type="button" className="media-action" onClick={() => onOpenLink(item.url)}>Open</button>}
  </div>;
  if ("path" in item && loaded?.status === "error") return tile(loadReason(loaded.error), true);
  if ("path" in item && loaded?.status === "deferred") {
    return <button type="button" className="media-view media-defer" data-media-kind={item.kind} onClick={start}>
      <span className="media-name" title={item.path}>{name}</span>
      <span className="media-why">{item.kind === "video" ? "Load video" : "Load song"} · {mediaSize(loaded.total)}</span>
    </button>;
  }
  const url = "url" in item ? item.url : loaded?.status === "ready" ? loaded.url : null;
  if (!url) {
    const progress = loaded?.status === "loading" && loaded.total ? Math.min(100, Math.round((loaded.loaded / loaded.total) * 100)) : null;
    return <div className="media-view media-loading" data-media-kind={item.kind} aria-label={`Loading ${name}`}>
      {progress !== null && progress > 0 && <progress className="media-progress" max={100} value={progress} aria-label={`Loading ${name}`}>{progress}%</progress>}
    </div>;
  }
  if (unplayable && item.kind !== "image") return tile(playReason(name), "path" in item);
  const playing = {
    ref: (element: HTMLMediaElement | null) => { player.current = element; },
    onPlay: (event: { currentTarget: HTMLMediaElement }) => claimPlayback(event.currentTarget),
    onPause: (event: { currentTarget: HTMLMediaElement }) => releasePlayback(event.currentTarget),
    onEnded: (event: { currentTarget: HTMLMediaElement }) => releasePlayback(event.currentTarget),
    onError: () => setUnplayable(true),
  };
  return <div className={`media-view media-${item.kind}`} data-media-kind={item.kind}>
    {item.kind === "image" && <img src={url} alt={name} onLoad={onLoad} referrerPolicy="no-referrer" {...("path" in item && onReveal ? { className: "media-clickable", title: item.path, onClick: () => onReveal(item.path) } : {})} />}
    {item.kind === "video" && <video src={url} controls preload="metadata" playsInline aria-label={name} onLoadedMetadata={onLoad} {...playing} />}
    {item.kind === "audio" && <audio src={url} controls preload="metadata" aria-label={name} onLoadedMetadata={onLoad} {...playing} />}
    <div className="media-bar"><span className="media-name" title={where}>{name}</span>{actions}</div>
  </div>;
}
