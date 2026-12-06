// Media a thread can show or play: what kind a file is, and the one shape
// every surface (inline chat, Artifacts, phone) uses to name a piece of media.
import { isImage, isVideo, videoType } from "../attachments.ts";

export type MediaKind = "image" | "video" | "audio";

/** One piece of media. A `path` is a file on the thread's machine, read
 *  through the attachment reader. A `url` is an https address the app loads
 *  directly. An embed is a provider's page (YouTube, Spotify) shown in a frame. */
export type MediaRef =
  | { kind: MediaKind; path: string; /** The agent whose reply linked it; absent for the person's own attachment. */ by?: string | null }
  | { kind: MediaKind; url: string }
  | { kind: "embed"; url: string };

const AUDIO_TYPES: Record<string, string> = {
  mp3: "audio/mpeg", m4a: "audio/mp4", aac: "audio/aac", wav: "audio/wav",
  ogg: "audio/ogg", oga: "audio/ogg", opus: "audio/ogg", flac: "audio/flac",
};
const IMAGE_TYPES: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp",
  heic: "image/heic", bmp: "image/bmp", tif: "image/tiff", tiff: "image/tiff",
};

/** The extension of a file name, path or address, in lower case; query and fragment are ignored. */
export function mediaExtension(name: string): string {
  const file = name.split(/[?#]/)[0].split("/").pop() ?? "";
  return file.includes(".") ? file.split(".").pop()!.toLowerCase() : "";
}

export const isAudio = (name: string) => mediaExtension(name) in AUDIO_TYPES;

/** What a file plays or shows as, from its name; null when Deck has no player for it. */
export function mediaKind(name: string): MediaKind | null {
  const file = name.split(/[?#]/)[0];
  return isImage(file) ? "image" : isVideo(file) ? "video" : isAudio(file) ? "audio" : null;
}

/** The content type a media file loads as, from its name. */
export function mediaType(name: string): string {
  const extension = mediaExtension(name);
  return AUDIO_TYPES[extension] ?? IMAGE_TYPES[extension] ?? (isVideo(name.split(/[?#]/)[0]) ? videoType(name.split(/[?#]/)[0]) : "application/octet-stream");
}

/** Where a piece of media lives: its file path or its address. */
export const mediaLocation = (item: MediaRef) => ("path" in item ? item.path : item.url);

/** A short name for a piece of media: its file name, or the site for an embed. */
export function mediaName(item: MediaRef): string {
  const location = mediaLocation(item);
  if (item.kind === "embed") { try { return new URL(location).hostname.replace(/^www\./, ""); } catch { return location; } }
  const file = location.split(/[?#]/)[0].split("/").filter(Boolean).pop() ?? location;
  try { return decodeURIComponent(file); } catch { return file; }
}

/** Stable identity: the same media named twice is the same key. */
export const mediaKey = (item: MediaRef) => `${item.kind}\n${"path" in item ? `path\n${item.by ?? ""}` : "url"}\n${mediaLocation(item)}`;
