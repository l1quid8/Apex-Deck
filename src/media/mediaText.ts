// The plain words a media tile uses: sizes, and why a file could not load or play.
import { mediaExtension } from "./kinds.ts";

/** "48 MB", "320 KB". */
export function mediaSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  const mb = bytes / (1024 * 1024);
  return `${mb < 10 ? mb.toFixed(1) : Math.round(mb)} MB`;
}

/** Why reading a file from the host failed, in a few plain words. */
export function loadReason(error: unknown): string {
  const text = String(error instanceof Error ? error.message : error).replace(/^Error: /, "");
  if (/frame|too large|too big|exceeds/i.test(text)) return "Too large to load here";
  if (/not found|no such file|ENOENT|not an attachment/i.test(text)) return "The file is gone";
  return "Couldn't load";
}

const SPOTTY = new Set(["webm", "ogg", "oga", "opus", "flac"]);

/** Why a loaded file would not play. These formats are the ones iPhone and some browsers skip. */
export function playReason(name: string): string {
  const extension = mediaExtension(name);
  if (SPOTTY.has(extension)) return `This device can't play .${extension} files`;
  return "This file won't play here";
}
