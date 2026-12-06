import { mediaName } from "./kinds";

/** A provider's page (YouTube, Spotify and the like). Nothing loads from the
 *  provider here: the card names the site and opens the address outside Deck. */
export function EmbedCard({ url, onOpenLink }: { url: string; onOpenLink?(url: string): void; onLoad?(): void }) {
  return <div className="media-embed-card">
    <span className="media-name" title={url}>{mediaName({ kind: "embed", url })}</span>
    {onOpenLink && <button type="button" className="media-action" onClick={() => onOpenLink(url)}>Open</button>}
  </div>;
}
