// Finding direct media links and allowlisted provider pages in chat messages.
// Code blocks, inline code and apex-ui fences are skipped the same way
// replyFiles in src/attachments.ts skips them.
import { swapFences } from "../markdownText.ts";
import { mediaKey, mediaKind, mediaName, type MediaRef } from "./kinds.ts";
import { isRedirectorHost, parseSafeHttpsUrl, resolveProvider, type ProviderEmbed } from "./providers.ts";

export interface LinkedMediaItem {
  ref: MediaRef;
  /** Hostname or provider display name shown on the collapsed card. */
  site: string;
  /** Short title shown on the collapsed card (markdown link text, file name or provider label). */
  title: string;
  /** Present when ref.kind === "embed". */
  provider?: ProviderEmbed;
}

const DIRECT_KIND_LABEL: Record<"image" | "video" | "audio", string> = {
  image: "Image",
  video: "Video",
  audio: "Audio",
};

// Strip apex-ui cards (both fence styles, closed or unclosed), fenced code
// blocks (``` and ~~~), and inline code spans before scanning for links.
function stripCodeAndCards(message: string): string {
  const withoutCards = swapFences(message, "apex-ui", () => "");
  const withoutFences = withoutCards
    .replace(/(?:^|\n)[ \t]{0,3}(```+|~~~+)[^\n]*(?:\n[\s\S]*?(?:\n[ \t]{0,3}\1[ \t]*(?=\n|$)|$)|$)/g, "\n")
    .replace(/```[\s\S]*?(```|$)/g, "");
  return withoutFences
    .replace(/(`+)(?!`)[\s\S]*?\1(?!`)/g, "")
    .replace(/`[^`\n]*`/g, "");
}

function trimTrailingPunctuation(raw: string): string {
  let url = raw;
  while (url.length > 0) {
    const last = url[url.length - 1];
    if (last === ")") {
      const opens = (url.match(/\(/g) ?? []).length;
      const closes = (url.match(/\)/g) ?? []).length;
      if (closes > opens) {
        url = url.slice(0, -1);
        continue;
      }
      break;
    }
    if (/[.,;:!?'"\]}>]/.test(last)) {
      url = url.slice(0, -1);
      continue;
    }
    break;
  }
  return url;
}

function cleanLabel(label: string | undefined, url: string): string | null {
  if (!label) return null;
  const trimmed = label.replace(/\s+/g, " ").trim();
  if (!trimmed || trimmed === url) return null;
  if (/^https?:\/\//i.test(trimmed)) return null;
  return trimmed.length > 80 ? `${trimmed.slice(0, 79)}…` : trimmed;
}

/** Classify a single URL as an allowlisted provider embed or direct https media
 *  file. Anything else (non-https, look-alike hosts, userinfo, unusual ports,
 *  redirectors, or non-media pages) returns null. */
export function classifyMediaUrl(rawUrl: string, markdownLabel?: string): LinkedMediaItem | null {
  const provider = resolveProvider(rawUrl);
  if (provider) {
    const ref: MediaRef = { kind: "embed", url: provider.pageUrl };
    const title = cleanLabel(markdownLabel, rawUrl) ?? provider.label;
    return { ref, site: provider.site, title, provider };
  }

  const parsed = parseSafeHttpsUrl(rawUrl);
  if (!parsed) return null;
  if (isRedirectorHost(parsed.hostname)) return null;

  // Extension is checked on the pathname only, never query/fragment tricks.
  const kind = mediaKind(parsed.pathname);
  if (!kind) return null;

  const url = parsed.toString();
  const ref: MediaRef = { kind, url };
  const site = parsed.hostname.toLowerCase().replace(/^www\./, "");
  const fileTitle = mediaName(ref);
  const title = cleanLabel(markdownLabel, rawUrl) ?? (fileTitle || DIRECT_KIND_LABEL[kind]);
  return { ref, site, title };
}

interface Candidate {
  index: number;
  url: string;
  label?: string;
}

/** Find all direct media links and allowlisted provider pages in a message,
 *  in order, deduplicated, skipping code blocks, inline code and apex-ui cards. */
export function messageMediaLinks(message: string): LinkedMediaItem[] {
  if (!message) return [];
  const prose = stripCodeAndCards(message);
  const candidates: Candidate[] = [];

  // Mask markdown link spans after recording them so bare-URL matching cannot
  // emit duplicates or match URLs embedded inside another URL's query string.
  const mdLink = /!?\[([^\]\n]*)\]\((?:<([^>\n]+)>|([^)\s]+))\)/g;
  const masked = prose.replace(mdLink, (whole, label: string, angled: string | undefined, bare: string | undefined, offset: number) => {
    const url = angled ?? bare ?? "";
    if (url) candidates.push({ index: offset, url, label });
    return " ".repeat(whole.length);
  });

  // Match complete scheme tokens only at word/boundary starts (never inside
  // another URL's query/path such as `https://evil.com/?next=https://...`).
  const bareUrl = /(^|[\s([<{"'])([a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^\s<>\]"`']+)/g;
  let match: RegExpExecArray | null;
  while ((match = bareUrl.exec(masked))) {
    const prefix = match[1];
    const url = trimTrailingPunctuation(match[2]);
    if (url) candidates.push({ index: match.index + prefix.length, url });
  }

  candidates.sort((a, b) => a.index - b.index);

  const items: LinkedMediaItem[] = [];
  const seen = new Set<string>();
  for (const candidate of candidates) {
    const item = classifyMediaUrl(candidate.url, candidate.label);
    if (!item) continue;
    const key = item.provider ? `embed\n${item.provider.embedUrl}` : mediaKey(item.ref);
    if (seen.has(key)) continue;
    seen.add(key);
    items.push(item);
  }
  return items;
}
