// Explicit allowlist mapping provider page addresses to their official embed
// frames. Everything outside this list returns null and stays a normal link.

export type ProviderId = "youtube" | "spotify" | "vimeo" | "soundcloud" | "apple-music";

export type EmbedLayout = "video" | "compact" | "tall";

export interface ProviderEmbed {
  provider: ProviderId;
  /** Short provider display name shown on the collapsed card. */
  site: string;
  /** Default text label derived locally from the URL (never fetched). */
  label: string;
  /** Cleaned canonical page address opened by Deck's Open action. */
  pageUrl: string;
  /** Official embed frame address on the provider's embed host. */
  embedUrl: string;
  /** Exact iframe sandbox tokens needed for this provider. */
  sandbox: string;
  /** Exact iframe Permissions-Policy allow attribute. */
  allow: string;
  /** Referrer policy so providers like YouTube do not reject the embed. */
  referrerPolicy: "strict-origin-when-cross-origin";
  /** Shape hint for sizing the frame once loaded. */
  layout: EmbedLayout;
  /** Quiet note shown when the web embed may only play a preview. */
  previewNote?: string;
}

/** Exact embed origins allowed in CSP frame-src and Electron child-frame checks. */
export const EMBED_FRAME_ORIGINS = [
  "https://www.youtube-nocookie.com",
  "https://open.spotify.com",
  "https://player.vimeo.com",
  "https://w.soundcloud.com",
  "https://embed.music.apple.com",
] as const;

const MAX_URL_LENGTH = 2048;

// Known link shorteners and redirector hosts that must never be treated as
// direct media or embeds, even when their path ends in a media extension.
const REDIRECTOR_HOSTS = new Set([
  "bit.ly",
  "t.co",
  "tinyurl.com",
  "goo.gl",
  "g.co",
  "ow.ly",
  "is.gd",
  "rebrand.ly",
  "cutt.ly",
  "rb.gy",
  "shorturl.at",
  "buff.ly",
  "lnkd.in",
  "on.soundcloud.com",
  "spotify.link",
  "spoti.fi",
  "apple.co",
  "youtu.be",
]);

const YOUTUBE_HOSTS = new Set([
  "youtube.com",
  "www.youtube.com",
  "m.youtube.com",
  "music.youtube.com",
  "youtu.be",
  "youtube-nocookie.com",
  "www.youtube-nocookie.com",
]);

const SPOTIFY_HOSTS = new Set(["open.spotify.com", "play.spotify.com"]);
const VIMEO_HOSTS = new Set(["vimeo.com", "www.vimeo.com", "player.vimeo.com"]);
const SOUNDCLOUD_HOSTS = new Set(["soundcloud.com", "www.soundcloud.com", "m.soundcloud.com"]);
const APPLE_MUSIC_HOSTS = new Set(["music.apple.com", "embed.music.apple.com"]);

const SOUNDCLOUD_RESERVED = new Set([
  "discover", "stream", "upload", "search", "you", "charts", "people", "pages",
  "terms-of-use", "imprint", "signin", "signup", "settings", "notifications",
  "messages", "pro", "jobs", "go", "stations", "likes", "sets", "popular",
  "tags", "mobile", "apps", "developers", "help",
]);

const SPOTIFY_KINDS: Record<string, string> = {
  track: "Track",
  album: "Album",
  playlist: "Playlist",
  episode: "Episode",
  show: "Show",
};

const APPLE_KINDS: Record<string, string> = {
  album: "Album",
  playlist: "Playlist",
  song: "Song",
  "music-video": "Music video",
};

const YOUTUBE_ID = /^[A-Za-z0-9_-]{11}$/;
const YOUTUBE_LIST = /^[A-Za-z0-9_-]{10,64}$/;
const SPOTIFY_ID = /^[A-Za-z0-9]{15,32}$/;
const VIMEO_ID = /^\d{5,15}$/;
const VIMEO_HASH = /^[0-9a-fA-F]{6,32}$/;
const SOUNDCLOUD_SEGMENT = /^[A-Za-z0-9][A-Za-z0-9._-]{0,120}$/;
const APPLE_STOREFRONT = /^[a-z]{2}$/;
const APPLE_ID = /^(?:pl\.[A-Za-z0-9._-]{4,80}|\d{4,20})$/;
const APPLE_SLUG = /^[A-Za-z0-9._~%-]{1,160}$/;
const DIGITS_4_20 = /^\d{4,20}$/;
const IPV4_LITERAL = /^\d{1,3}(?:\.\d{1,3}){3}$/;

/** Parse an untrusted URL string, accepting only clean public https addresses
 *  with no userinfo, no explicit/unusual port, no backslashes or control chars. */
export function parseSafeHttpsUrl(raw: string): URL | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > MAX_URL_LENGTH) return null;
  if (/[\u0000-\u001f\u007f\s\\]/.test(trimmed)) return null;
  if (!/^https:\/\//i.test(trimmed)) return null;

  // Reject userinfo (`user:pass@host`) and explicit ports/IPv6 brackets before
  // URL normalization can silently strip `:443` or accept unusual syntax.
  const rest = trimmed.slice("https://".length);
  const authorityEnd = rest.search(/[/?#]/);
  const authority = authorityEnd === -1 ? rest : rest.slice(0, authorityEnd);
  if (!authority || authority.includes("@") || authority.includes(":")) return null;

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== "https:") return null;
  if (parsed.username !== "" || parsed.password !== "" || parsed.port !== "") return null;

  const host = parsed.hostname.toLowerCase();
  if (!host || !host.includes(".") || host.startsWith(".") || host.endsWith(".") || host.includes("..")) return null;
  if (host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) return null;
  if (IPV4_LITERAL.test(host) || host.startsWith("[")) return null;
  return parsed;
}

/** True when the host is a known link shortener / redirector (refused for direct media). */
export function isRedirectorHost(hostname: string): boolean {
  return REDIRECTOR_HOSTS.has(hostname.toLowerCase());
}

function pathSegments(pathname: string): string[] {
  return pathname.split("/").filter(Boolean);
}

function cleanSlugTitle(slug: string): string {
  let decoded = slug;
  try {
    decoded = decodeURIComponent(slug);
  } catch {
    decoded = slug;
  }
  const text = decoded.replace(/[-_]+/g, " ").replace(/\s+/g, " ").trim();
  if (!text) return "";
  return text.length > 72 ? `${text.slice(0, 71)}…` : text;
}

function parseYouTubeStart(raw: string | null): number | null {
  if (!raw) return null;
  const value = raw.trim().toLowerCase();
  if (/^\d+$/.test(value)) {
    const n = Number(value);
    return Number.isSafeInteger(n) && n > 0 && n <= 86_400 ? n : null;
  }
  const match = /^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$/.exec(value);
  if (!match || (!match[1] && !match[2] && !match[3])) return null;
  const seconds = Number(match[1] ?? 0) * 3600 + Number(match[2] ?? 0) * 60 + Number(match[3] ?? 0);
  return Number.isSafeInteger(seconds) && seconds > 0 && seconds <= 86_400 ? seconds : null;
}

function resolveYouTube(parsed: URL): ProviderEmbed | null {
  const host = parsed.hostname.toLowerCase();
  if (!YOUTUBE_HOSTS.has(host)) return null;
  const segs = pathSegments(parsed.pathname);
  const start = parseYouTubeStart(parsed.searchParams.get("t") ?? parsed.searchParams.get("start"));
  const startQuery = start ? `?start=${start}` : "";

  let videoId: string | null = null;
  let label = "Video";

  if (host === "youtu.be") {
    if (segs.length === 1 && YOUTUBE_ID.test(segs[0])) videoId = segs[0];
  } else if (host === "youtube-nocookie.com" || host === "www.youtube-nocookie.com") {
    if (segs.length === 2 && segs[0] === "embed" && YOUTUBE_ID.test(segs[1])) videoId = segs[1];
  } else {
    if (segs.length === 1 && segs[0] === "watch") {
      const v = parsed.searchParams.get("v") ?? "";
      if (YOUTUBE_ID.test(v)) videoId = v;
    } else if (segs.length === 2 && (segs[0] === "shorts" || segs[0] === "live" || segs[0] === "embed")) {
      if (YOUTUBE_ID.test(segs[1])) {
        videoId = segs[1];
        if (segs[0] === "shorts") label = "Short";
        else if (segs[0] === "live") label = "Live";
      }
    } else if (segs.length === 1 && segs[0] === "playlist") {
      const list = parsed.searchParams.get("list") ?? "";
      if (YOUTUBE_LIST.test(list)) {
        return {
          provider: "youtube",
          site: "YouTube",
          label: "Playlist",
          pageUrl: `https://www.youtube.com/playlist?list=${encodeURIComponent(list)}`,
          embedUrl: `https://www.youtube-nocookie.com/embed/videoseries?list=${encodeURIComponent(list)}`,
          sandbox: "allow-scripts allow-same-origin allow-presentation",
          allow: "encrypted-media; picture-in-picture; fullscreen",
          referrerPolicy: "strict-origin-when-cross-origin",
          layout: "video",
        };
      }
    }
  }

  if (!videoId) return null;
  const pageUrl = start
    ? `https://www.youtube.com/watch?v=${videoId}&t=${start}s`
    : `https://www.youtube.com/watch?v=${videoId}`;

  return {
    provider: "youtube",
    site: "YouTube",
    label,
    pageUrl,
    embedUrl: `https://www.youtube-nocookie.com/embed/${videoId}${startQuery}`,
    sandbox: "allow-scripts allow-same-origin allow-presentation",
    allow: "encrypted-media; picture-in-picture; fullscreen",
    referrerPolicy: "strict-origin-when-cross-origin",
    layout: "video",
  };
}

function resolveSpotify(parsed: URL): ProviderEmbed | null {
  const host = parsed.hostname.toLowerCase();
  if (!SPOTIFY_HOSTS.has(host)) return null;
  const segs = pathSegments(parsed.pathname);
  let i = 0;
  if (segs[i] && /^intl-[a-z]{2}(?:-[a-z]{2})?$/i.test(segs[i])) i++;
  if (segs[i] === "embed") i++;
  if (segs.length - i !== 2) return null;
  const kind = segs[i];
  const id = segs[i + 1];
  const label = SPOTIFY_KINDS[kind];
  if (!label || !SPOTIFY_ID.test(id)) return null;

  return {
    provider: "spotify",
    site: "Spotify",
    label,
    pageUrl: `https://open.spotify.com/${kind}/${id}`,
    embedUrl: `https://open.spotify.com/embed/${kind}/${id}`,
    sandbox: "allow-scripts allow-same-origin allow-presentation",
    allow: "encrypted-media; picture-in-picture",
    referrerPolicy: "strict-origin-when-cross-origin",
    layout: kind === "track" || kind === "episode" ? "compact" : "tall",
    previewNote: "Web embed may play a 30-second preview unless signed in; use Open for Spotify.",
  };
}

function resolveVimeo(parsed: URL): ProviderEmbed | null {
  const host = parsed.hostname.toLowerCase();
  if (!VIMEO_HOSTS.has(host)) return null;
  const segs = pathSegments(parsed.pathname);

  let videoId: string | null = null;
  let hash: string | null = null;

  if (host === "player.vimeo.com") {
    if (segs.length === 2 && segs[0] === "video" && VIMEO_ID.test(segs[1])) {
      videoId = segs[1];
      const h = parsed.searchParams.get("h");
      if (h && VIMEO_HASH.test(h)) hash = h;
    }
  } else {
    if (segs.length === 1 && VIMEO_ID.test(segs[0])) {
      videoId = segs[0];
    } else if (segs.length === 2 && VIMEO_ID.test(segs[0]) && VIMEO_HASH.test(segs[1])) {
      videoId = segs[0];
      hash = segs[1];
    } else if (segs.length === 3 && segs[0] === "channels" && VIMEO_ID.test(segs[2])) {
      videoId = segs[2];
    } else if (segs.length === 4 && segs[0] === "groups" && segs[2] === "videos" && VIMEO_ID.test(segs[3])) {
      videoId = segs[3];
    } else if (segs.length === 4 && segs[0] === "album" && /^\d+$/.test(segs[1]) && segs[2] === "video" && VIMEO_ID.test(segs[3])) {
      videoId = segs[3];
    } else if (segs.length === 3 && segs[0] === "ondemand" && VIMEO_ID.test(segs[2])) {
      videoId = segs[2];
    }
  }

  if (!videoId) return null;
  const pageUrl = hash ? `https://vimeo.com/${videoId}/${hash}` : `https://vimeo.com/${videoId}`;
  const embedUrl = hash
    ? `https://player.vimeo.com/video/${videoId}?h=${hash}&dnt=1`
    : `https://player.vimeo.com/video/${videoId}?dnt=1`;

  return {
    provider: "vimeo",
    site: "Vimeo",
    label: "Video",
    pageUrl,
    embedUrl,
    sandbox: "allow-scripts allow-same-origin allow-presentation",
    allow: "encrypted-media; picture-in-picture; fullscreen",
    referrerPolicy: "strict-origin-when-cross-origin",
    layout: "video",
  };
}

function resolveSoundCloud(parsed: URL): ProviderEmbed | null {
  const host = parsed.hostname.toLowerCase();
  if (!SOUNDCLOUD_HOSTS.has(host)) return null;
  const segs = pathSegments(parsed.pathname);
  if (segs.length !== 2 && !(segs.length === 3 && segs[1] === "sets")) return null;
  for (const seg of segs) {
    if (!SOUNDCLOUD_SEGMENT.test(seg) || seg === "." || seg === ".." || seg.includes("..")) return null;
  }
  const user = segs[0];
  const item = segs[segs.length - 1];
  if (SOUNDCLOUD_RESERVED.has(user.toLowerCase()) || SOUNDCLOUD_RESERVED.has(item.toLowerCase())) return null;

  const isSet = segs.length === 3;
  const canonicalPath = isSet ? `${user}/sets/${item}` : `${user}/${item}`;
  const pageUrl = `https://soundcloud.com/${canonicalPath}`;
  const embedUrl = `https://w.soundcloud.com/player/?url=${encodeURIComponent(pageUrl)}&auto_play=false&show_teaser=false&visual=false`;
  const title = cleanSlugTitle(item);

  return {
    provider: "soundcloud",
    site: "SoundCloud",
    label: title || (isSet ? "Playlist" : "Track"),
    pageUrl,
    embedUrl,
    sandbox: "allow-scripts allow-same-origin allow-presentation",
    allow: "encrypted-media",
    referrerPolicy: "strict-origin-when-cross-origin",
    layout: isSet ? "tall" : "compact",
  };
}

function resolveAppleMusic(parsed: URL): ProviderEmbed | null {
  const host = parsed.hostname.toLowerCase();
  if (!APPLE_MUSIC_HOSTS.has(host)) return null;
  const segs = pathSegments(parsed.pathname);
  if (segs.length !== 3 && segs.length !== 4) return null;
  const storefront = segs[0].toLowerCase();
  const kind = segs[1].toLowerCase();
  if (!APPLE_STOREFRONT.test(storefront) || !(kind in APPLE_KINDS)) return null;

  let slug: string | null = null;
  let id: string;
  if (segs.length === 3) {
    id = segs[2];
  } else {
    slug = segs[2];
    id = segs[3];
    if (!APPLE_SLUG.test(slug) || slug === "." || slug === ".." || /%2f|%5c/i.test(slug)) return null;
  }
  if (!APPLE_ID.test(id)) return null;

  const trackParam = parsed.searchParams.get("i");
  const trackId = trackParam && DIGITS_4_20.test(trackParam) ? trackParam : null;
  const cleanPath = slug ? `${storefront}/${kind}/${slug}/${id}` : `${storefront}/${kind}/${id}`;
  const query = trackId ? `?i=${trackId}` : "";
  const slugLabel = slug ? cleanSlugTitle(slug) : "";

  return {
    provider: "apple-music",
    site: "Apple Music",
    label: slugLabel || APPLE_KINDS[kind],
    pageUrl: `https://music.apple.com/${cleanPath}${query}`,
    embedUrl: `https://embed.music.apple.com/${cleanPath}${query}`,
    sandbox: "allow-scripts allow-same-origin allow-presentation",
    allow: "encrypted-media; picture-in-picture",
    referrerPolicy: "strict-origin-when-cross-origin",
    layout: kind === "music-video" ? "video" : kind === "song" || trackId ? "compact" : "tall",
    previewNote: "Web embed may play a 30-second preview unless signed in; use Open for Apple Music.",
  };
}

/** Resolve a provider page URL to its official embed configuration, or null if
 *  not on the explicit allowlist or if the URL fails safety checks. */
export function resolveProvider(raw: string): ProviderEmbed | null {
  const parsed = parseSafeHttpsUrl(raw);
  if (!parsed) return null;
  return (
    resolveYouTube(parsed) ??
    resolveSpotify(parsed) ??
    resolveVimeo(parsed) ??
    resolveSoundCloud(parsed) ??
    resolveAppleMusic(parsed)
  );
}
