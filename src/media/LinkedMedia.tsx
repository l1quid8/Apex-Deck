// Quiet click-to-load cards rendered under a chat message for direct https
// media links (images, videos, audio) and allowlisted provider embeds.
// Nothing is requested from a third party until the person taps a card.
import { useContext, useMemo, useState } from "react";
import { EmbedTitleContext } from "./EmbedCard";
import { mediaKey } from "./kinds";
import { messageMediaLinks, type LinkedMediaItem } from "./links";
import { MediaPinContext, MediaView } from "./MediaView";
import "./embeds.css";

function DirectMediaCard({
  item,
  onOpenLink,
  onLoad,
}: {
  item: LinkedMediaItem;
  onOpenLink?(url: string): void;
  onLoad?(): void;
}) {
  const [loaded, setLoaded] = useState(false);
  const pin = useContext(MediaPinContext);
  const url = "url" in item.ref ? item.ref.url : "";

  if (loaded) {
    return <MediaView item={item.ref} onOpenLink={onOpenLink} onLoad={onLoad} />;
  }

  const cue = item.ref.kind === "image" ? "Show" : "Play";

  return (
    <div className="media-view" data-media-kind={item.ref.kind} data-loaded="false">
      <div className="media-embed-card">
        <button
          type="button"
          className="media-embed-trigger"
          title={`Load ${item.site}: ${item.title}`}
          onClick={() => setLoaded(true)}
        >
          <span className="media-embed-site">{item.site}</span>
          <span className="media-embed-title">{item.title}</span>
          <span className="media-embed-cue">{cue}</span>
        </button>
        {pin && (
          <button type="button" className="media-action" onClick={() => pin(item.ref)}>
            Pin
          </button>
        )}
        {onOpenLink && url && (
          <button type="button" className="media-action" onClick={() => onOpenLink(url)}>
            Open
          </button>
        )}
      </div>
    </div>
  );
}

export function LinkedMedia({
  text,
  onOpenLink,
  onLoad,
}: {
  text: string;
  onOpenLink?(url: string): void;
  onLoad?(): void;
}) {
  const items = useMemo(() => messageMediaLinks(text), [text]);
  if (items.length === 0) return null;

  return (
    <div className="linked-media">
      {items.map((item) => {
        const key = mediaKey(item.ref);
        if (item.ref.kind === "embed") {
          return (
            <EmbedTitleContext.Provider key={key} value={item.title}>
              <MediaView item={item.ref} onOpenLink={onOpenLink} onLoad={onLoad} />
            </EmbedTitleContext.Provider>
          );
        }
        return <DirectMediaCard key={key} item={item} onOpenLink={onOpenLink} onLoad={onLoad} />;
      })}
    </div>
  );
}
