// Artifacts: code from a bot's reply, opened on request and kept with every
// version. Saved beside the thread in rooms/<id>.artifacts.json; the desktop
// side treats the file as opaque JSON. See the spec, section 2.

import { pathBase } from "./paths.ts";
import { designName } from "./designId.ts";
import { mediaKey, mediaLocation, mediaName, type MediaRef } from "./media/kinds.ts";

/** Code Deck shows in its sandbox, and media pinned from a thread. */
export type CodeArtifactKind = "html" | "svg" | "markdown" | "design";
export type MediaArtifactKind = MediaRef["kind"];
export type ArtifactKind = CodeArtifactKind | MediaArtifactKind;

export interface ArtifactVersion {
  /** Its number, from 1: always its position in the list. */
  n: number;
  source: string;
  /** The participant whose reply it came from; null when unknown. */
  by: string | null;
  /** The reply's message number; null when unknown. */
  seq: number | null;
  /** Milliseconds since the epoch. */
  at: number;
  /**
   * For a pinned picture, video, song or embed: what it points at. Only the
   * reference is kept, never the file's bytes; `source` then holds the same
   * path or address, so a reader that only knows `source` still sees text.
   */
  media?: MediaRef;
}

export interface Artifact {
  id: string;
  title: string;
  kind: ArtifactKind;
  versions: ArtifactVersion[];
  /** The workspace file it was read from, as the bot named it; absent for code from a reply. */
  path?: string;
}

export interface ArtifactFile {
  version: 1;
  artifacts: Artifact[];
}

/** What a new version is made from. */
export type NewVersion = Omit<ArtifactVersion, "n">;

export const EMPTY_ARTIFACTS: ArtifactFile = { version: 1, artifacts: [] };
/** The largest version that can be opened, in characters. */
export const MAX_SOURCE = 512 * 1024;
export const KIND_LABEL: Record<ArtifactKind, string> = { html: "HTML", svg: "SVG", markdown: "Markdown", design: "Design", image: "Picture", video: "Video", audio: "Audio", embed: "Embed" };

const MEDIA_KINDS: MediaArtifactKind[] = ["image", "video", "audio", "embed"];
const KINDS: ArtifactKind[] = ["html", "svg", "markdown", "design", ...MEDIA_KINDS];
const FALLBACK_TITLE: Record<ArtifactKind, string> = { html: "HTML page", svg: "SVG image", markdown: "Document", design: "Design", image: "Picture", video: "Video", audio: "Audio", embed: "Embed" };
const EXTENSION: Record<CodeArtifactKind, string> = { html: "html", svg: "svg", markdown: "md", design: "json" };
/** The longest path or address a pin keeps. Anything longer is not a real file or link. */
const MAX_LOCATION = 4096;

/** A pinned picture, video, song or embed, rather than code. */
export const isMediaKind = (kind: ArtifactKind): kind is MediaArtifactKind => (MEDIA_KINDS as string[]).includes(kind);

const record = (value: unknown): Record<string, unknown> => (value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {});

/** The kind a code block can open as, from its language tag and text; null when it can't. */
export function kindOf(language: string, text: string): ArtifactKind | null {
  const tag = language.trim().toLowerCase();
  if (tag === "html" || tag === "htm" || tag === "xhtml") return "html";
  if (tag === "svg") return "svg";
  if ((tag === "xml" || tag === "") && /^\s*(<\?xml[^>]*>\s*)?<svg[\s>]/i.test(text)) return "svg";
  if (tag === "" && /^\s*<!doctype html/i.test(text)) return "html";
  if (tag === "md" || tag === "markdown") return "markdown";
  return null;
}

const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', "#39": "'", apos: "'", nbsp: " " };
const plainText = (html: string) =>
  html.replace(/<[^>]*>/g, "").replace(/&(amp|lt|gt|quot|#39|apos|nbsp);/g, (_, name: string) => ENTITIES[name]).replace(/\s+/g, " ").trim();

/** A title from the source: an HTML or SVG <title>, an HTML <h1>, a Markdown heading; else the kind's own. */
export function titleFor(kind: ArtifactKind, source: string): string {
  if (isMediaKind(kind)) return FALLBACK_TITLE[kind];
  const tag = (name: string) => plainText(source.match(new RegExp(`<${name}(?:\\s[^>]*)?>([\\s\\S]*?)</${name}>`, "i"))?.[1] ?? "");
  const found =
    kind === "markdown" ? (source.match(/^#{1,3}[ \t]+(.+)$/m)?.[1] ?? "").replace(/[#*_`]+/g, "").replace(/\s+/g, " ").trim()
    : kind === "html" ? tag("title") || tag("h1")
    : tag("title");
  if (!found) return FALLBACK_TITLE[kind];
  return found.length > 60 ? `${found.slice(0, 59)}…` : found;
}

/** Read a saved file. What is damaged is left out; versions are renumbered from 1. */
export function readArtifacts(raw: unknown): ArtifactFile {
  const list = record(raw).artifacts;
  if (!Array.isArray(list)) return EMPTY_ARTIFACTS;
  const seen = new Set<string>();
  const artifacts = list.flatMap((value): Artifact[] => {
    const a = record(value);
    if (typeof a.id !== "string" || !a.id || seen.has(a.id)) return [];
    if (!KINDS.includes(a.kind as ArtifactKind)) return [];
    const kind = a.kind as ArtifactKind;
    const versions = (Array.isArray(a.versions) ? a.versions : [])
      .flatMap((item): NewVersion[] => {
        const x = record(item);
        if (typeof x.source !== "string" || x.source.length > MAX_SOURCE) return [];
        const by = typeof x.by === "string" ? x.by : null;
        const seq = typeof x.seq === "number" && Number.isInteger(x.seq) ? x.seq : null;
        const at = typeof x.at === "number" && Number.isFinite(x.at) ? x.at : 0;
        if (!isMediaKind(kind)) return [{ source: x.source, by, seq, at }];
        // A media version must point at something of its artifact's kind; its source is that place.
        const media = readMediaRef(x.media);
        if (!media || media.kind !== kind) return [];
        return [{ source: mediaLocation(media), by, seq, at, media }];
      })
      .map((version, i) => ({ n: i + 1, ...version }));
    if (versions.length === 0) return [];
    seen.add(a.id);
    const title = typeof a.title === "string" && a.title.trim() ? a.title.trim().slice(0, 80) : versions[0].media ? mediaName(versions[0].media) : titleFor(kind, versions[0].source);
    const path = typeof a.path === "string" && a.path ? a.path : undefined;
    return [path ? { id: a.id, title, kind, versions, path } : { id: a.id, title, kind, versions }];
  });
  return { version: 1, artifacts };
}

/** A saved media reference, checked; null when it isn't one. */
export function readMediaRef(value: unknown): MediaRef | null {
  const x = record(value);
  const place = (key: "path" | "url") => (typeof x[key] === "string" && x[key] && (x[key] as string).length <= MAX_LOCATION ? (x[key] as string) : null);
  const url = place("url");
  // Only web addresses load directly; anything else (javascript:, file:) is not a link Deck follows.
  const web = url && /^https?:\/\//i.test(url) ? url : null;
  if (x.kind === "embed") return web ? { kind: "embed", url: web } : null;
  if (x.kind !== "image" && x.kind !== "video" && x.kind !== "audio") return null;
  const path = place("path");
  if (path) return { kind: x.kind, path, by: typeof x.by === "string" && x.by ? x.by : null };
  return web ? { kind: x.kind, url: web } : null;
}

/**
 * Pin a piece of media. The same media pinned again (same mediaKey) opens
 * the version already made; the same file or address reached another way (a
 * different agent's reply linked it) becomes a new version of the same
 * artifact; anything else is a new artifact. `added` is false when nothing
 * changed. Only the reference is saved.
 */
export function pinMedia(file: ArtifactFile, item: MediaRef, at: number, newId: string): { file: ArtifactFile; artifactId: string; n: number; added: boolean } {
  const key = mediaKey(item);
  for (const artifact of file.artifacts) {
    const match = artifact.versions.find((version) => version.media && mediaKey(version.media) === key);
    if (match) return { file, artifactId: artifact.id, n: match.n, added: false };
  }
  const where = "path" in item ? "path" : "url";
  const location = mediaLocation(item);
  const version: NewVersion = { source: location, by: "path" in item ? item.by ?? null : null, seq: null, at, media: item };
  const same = newestFirst(file).find((artifact) => artifact.kind === item.kind && artifact.versions.some((v) => v.media && where in v.media && mediaLocation(v.media) === location));
  if (same) {
    const n = same.versions.length + 1;
    const next: Artifact = { ...same, versions: [...same.versions, { n, ...version }] };
    return { file: { version: 1, artifacts: file.artifacts.map((a) => (a.id === same.id ? next : a)) }, artifactId: same.id, n, added: true };
  }
  const artifact: Artifact = { id: newId, title: mediaName(item).slice(0, 80) || FALLBACK_TITLE[item.kind], kind: item.kind, versions: [{ n: 1, ...version }] };
  return { file: { version: 1, artifacts: [...file.artifacts, artifact] }, artifactId: newId, n: 1, added: true };
}

/** Take an artifact out of the list. Only the entry goes: a pinned file stays where it is. */
export function removeArtifact(file: ArtifactFile, artifactId: string): ArtifactFile {
  if (!file.artifacts.some((a) => a.id === artifactId)) return file;
  return { version: 1, artifacts: file.artifacts.filter((a) => a.id !== artifactId) };
}

export function addArtifact(file: ArtifactFile, id: string, kind: ArtifactKind, version: NewVersion): { file: ArtifactFile; artifact: Artifact } {
  const artifact: Artifact = { id, title: titleFor(kind, version.source), kind, versions: [{ n: 1, ...version }] };
  return { file: { version: 1, artifacts: [...file.artifacts, artifact] }, artifact };
}

/** A new version of an artifact. The same text as its newest version adds nothing; an unknown id gives n 0. */
export function addVersion(file: ArtifactFile, artifactId: string, version: NewVersion): { file: ArtifactFile; n: number } {
  const artifact = file.artifacts.find((a) => a.id === artifactId);
  if (!artifact) return { file, n: 0 };
  const latest = artifact.versions[artifact.versions.length - 1];
  if (latest.source === version.source) return { file, n: latest.n };
  const n = artifact.versions.length + 1;
  const next: Artifact = { ...artifact, versions: [...artifact.versions, { n, ...version }] };
  return { file: { version: 1, artifacts: file.artifacts.map((a) => (a.id === artifactId ? next : a)) }, n };
}

/** The kind a file can open as, from its extension; null when it can't. */
export function kindForPath(path: string): ArtifactKind | null {
  // A design is one artifact per folder, opened from the canvas file that names its artboards.
  if (pathBase(path).toLowerCase() === "canvas.json") return "design";
  // An artboard belongs to its design. Listing one row per file would bury the design itself.
  if (/\.dc\.html$/i.test(path)) return null;
  const ext = pathBase(path).match(/\.([A-Za-z]+)$/)?.[1]?.toLowerCase();
  if (ext === "html" || ext === "htm") return "html";
  if (ext === "svg") return "svg";
  if (ext === "md" || ext === "markdown") return "markdown";
  return null;
}

/**
 * A file a bot wrote: a new artifact for a new path, else a new version of
 * the one already made from it. `added` is false when nothing changed.
 */
export function upsertFromFile(file: ArtifactFile, path: string, version: NewVersion, newId: string): { file: ArtifactFile; artifact: Artifact | null; added: boolean } {
  const kind = kindForPath(path);
  if (!kind || version.source.length > MAX_SOURCE) return { file, artifact: null, added: false };
  const existing = file.artifacts.find((a) => a.path === path);
  if (existing) {
    const next = addVersion(file, existing.id, version);
    const artifact = next.file.artifacts.find((a) => a.id === existing.id) ?? existing;
    // Two designs are two rows the same kind: the folder's name is what tells them apart.
    if (kind === "design" && artifact.title !== designName(path)) {
      const renamed = { ...artifact, title: designName(path) };
      return { file: { version: 1, artifacts: next.file.artifacts.map((a) => (a.id === renamed.id ? renamed : a)) }, artifact: renamed, added: next.file !== file };
    }
    return { file: next.file, artifact, added: next.file !== file };
  }
  const made = addArtifact(file, newId, kind, version);
  const artifact = { ...made.artifact, path, ...(kind === "design" ? { title: designName(path) } : {}) };
  return { file: { version: 1, artifacts: [...file.artifacts, artifact] }, artifact, added: true };
}

/**
 * A finished reply's code: its last HTML or SVG block that isn't an artifact
 * yet becomes one. Markdown fences are usually examples, so they wait for a click.
 */
export function fromReply(file: ArtifactFile, code: { language: string; text: string }[], version: NewVersion, newId: string): { file: ArtifactFile; artifact: Artifact | null } {
  for (let i = code.length - 1; i >= 0; i--) {
    const choices = codeChoices(file, version.seq ?? -1, code[i].language, code[i].text);
    if (!choices || choices.kind === "markdown" || choices.tooLarge) continue;
    if (choices.opened) return { file, artifact: null };
    return addArtifact(file, newId, choices.kind, { ...version, source: code[i].text });
  }
  return { file, artifact: null };
}

const lastAt = (artifact: Artifact) => artifact.versions[artifact.versions.length - 1].at;

/** Most recently changed first. */
export function newestFirst(file: ArtifactFile): Artifact[] {
  return [...file.artifacts].sort((a, b) => lastAt(b) - lastAt(a));
}

/** What a code block in a reply offers. */
export interface CodeChoices {
  kind: ArtifactKind;
  /** The version this block was opened as, if it was. */
  opened: { artifactId: string; n: number } | null;
  /** Artifacts of the same kind it could become a new version of: newest first, at most three. */
  targets: { id: string; title: string; next: number }[];
  tooLarge: boolean;
}

/** Null when the block's kind can't open. */
export function codeChoices(file: ArtifactFile, seq: number, language: string, text: string): CodeChoices | null {
  const kind = kindOf(language, text);
  if (!kind) return null;
  for (const artifact of file.artifacts) {
    const match = artifact.versions.find((version) => version.seq === seq && version.source === text);
    if (match) return { kind, opened: { artifactId: artifact.id, n: match.n }, targets: [], tooLarge: false };
  }
  const targets = newestFirst(file)
    .filter((artifact) => artifact.kind === kind)
    .slice(0, 3)
    .map((artifact) => ({ id: artifact.id, title: artifact.title, next: artifact.versions.length + 1 }));
  return { kind, opened: null, targets, tooLarge: text.length > MAX_SOURCE };
}

/** The version to show: the one asked for, else the newest; the artifact asked for, else the most recently changed. */
export function pickVersion(file: ArtifactFile, artifactId: string | null, n: number | null): { artifact: Artifact; version: ArtifactVersion } | null {
  const artifact = file.artifacts.find((a) => a.id === artifactId) ?? newestFirst(file)[0];
  if (!artifact) return null;
  const version = artifact.versions.find((v) => v.n === n) ?? artifact.versions[artifact.versions.length - 1];
  return { artifact, version };
}

/** "just now", "4m ago", "3h ago", "2d ago". */
export function ago(at: number, now: number): string {
  const minutes = Math.floor(Math.max(0, now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}

/** A file name for saving or opening a version: "welcome-email-v3.html". */
export function exportName(artifact: { title: string; kind: CodeArtifactKind }, n: number): string {
  const slug = artifact.title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40).replace(/-+$/, "") || "artifact";
  return `${slug}-v${n}.${EXTENSION[artifact.kind]}`;
}

const AUTO_OPEN_KEY = "apex-deck.artifacts.autoOpen";

/** Whether the pane opens by itself when a bot writes a file it can show. On unless turned off. */
export function artifactAutoOpen(): boolean {
  try { return localStorage.getItem(AUTO_OPEN_KEY) !== "off"; } catch { return true; }
}

export function setArtifactAutoOpen(on: boolean) {
  try { localStorage.setItem(AUTO_OPEN_KEY, on ? "on" : "off"); } catch { /* not saved */ }
}

/**
 * Whether something a bot just wrote may open itself beside the chat. It may
 * when its pane is already open, or when the person has not dismissed it, is
 * not typing, the window is wide enough to share, and auto-open is on. A
 * design tab follows the same rule as an artifact: writing one is not consent
 * to take the screen.
 */
export function opensItself(at: { wasOpen: boolean; autoOpen: boolean; dismissed: boolean; typing: boolean; roomy: boolean }): boolean {
  return at.wasOpen || (at.autoOpen && !at.dismissed && !at.typing && at.roomy);
}
