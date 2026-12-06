import { createContext, useContext, useEffect, useRef, useState } from "react";
import { mediaName } from "./kinds";
import { claimPlayback, releasePlayback } from "./playback";
import { resolveProvider } from "./providers";
import "./embeds.css";

/** Optional link-text title passed from LinkedMedia without changing MediaView's props. */
export const EmbedTitleContext = createContext<string | undefined>(undefined);

/** A provider's page (YouTube, Spotify, Vimeo, SoundCloud, Apple Music).
 *  Click to load: nothing is requested from the provider until the person taps
 *  the card. Always offers Open to launch the address outside Deck. */
export function EmbedCard({
  url,
  onOpenLink,
  onLoad,
  title,
}: {
  url: string;
  onOpenLink?(url: string): void;
  onLoad?(): void;
  title?: string;
}) {
  const contextTitle = useContext(EmbedTitleContext);
  const [loaded, setLoaded] = useState(false);
  const embed = resolveProvider(url);
  const playable = useRef({
    pause() {
      setLoaded(false);
    },
  });

  useEffect(() => {
    releasePlayback(playable.current);
    setLoaded(false);
  }, [url]);

  useEffect(() => () => releasePlayback(playable.current), []);

  if (!embed) {
    return (
      <div className="media-embed-card">
        <span className="media-name" title={url}>{mediaName({ kind: "embed", url })}</span>
        {onOpenLink && (
          <button type="button" className="media-action" onClick={() => onOpenLink(url)}>
            Open
          </button>
        )}
      </div>
    );
  }

  const label = title ?? contextTitle ?? embed.label;

  if (!loaded) {
    const activate = () => {
      claimPlayback(playable.current);
      setLoaded(true);
    };
    return (
      <div className="media-embed-card" data-provider={embed.provider} data-loaded="false">
        <button
          type="button"
          className="media-embed-trigger"
          title={`Load ${embed.site}: ${label}`}
          onClick={activate}
        >
          <span className="media-embed-site">{embed.site}</span>
          <span className="media-embed-title">{label}</span>
          <span className="media-embed-cue">Play</span>
        </button>
        {onOpenLink && (
          <button type="button" className="media-action" onClick={() => onOpenLink(embed.pageUrl)}>
            Open
          </button>
        )}
      </div>
    );
  }

  return (
    <div className={`media-embed-loaded media-embed-${embed.layout}`} data-provider={embed.provider} data-loaded="true">
      <iframe
        className="media-embed-frame"
        src={embed.embedUrl}
        title={`${embed.site}: ${label}`}
        sandbox={embed.sandbox}
        allow={embed.allow}
        referrerPolicy={embed.referrerPolicy}
        loading="lazy"
        onLoad={onLoad}
      />
      <div className="media-bar">
        <span className="media-name" title={embed.pageUrl}>{embed.site} · {label}</span>
        {onOpenLink && (
          <button type="button" className="media-action" onClick={() => onOpenLink(embed.pageUrl)}>
            Open
          </button>
        )}
      </div>
      {embed.previewNote && <p className="media-embed-note">{embed.previewNote}</p>}
    </div>
  );
}
