// Native bridge and pure helpers for the iOS "Ask Apex Deck" Action Extension inbox.
// Safe to import on web and Android: returns empty / no-op when the native plugin is absent.

import { Capacitor, registerPlugin, type PluginListenerHandle } from "@capacitor/core";
import type { ComposerAttachment } from "./ComposerPanel";

export type ShareDestination = {
  kind: "alfred" | "new" | "thread";
  key: string;
  hostId?: string;
  workspaceId?: string;
  paneId?: string;
};

export interface NativeShareFile {
  id: string;
  storedName: string;
  name: string;
  type: string;
  size: number;
}

export interface NativeShareBatch {
  id: string;
  createdAt: number;
  text: string;
  files: NativeShareFile[];
  warnings: string[];
  assigned?: ShareDestination;
}

export interface SharedNote {
  batchId?: string;
  text: string;
  files: ComposerAttachment[];
  warnings?: string[];
  assigned?: ShareDestination;
}

export interface ShareInboxBridge {
  list(): Promise<{ batches?: unknown }>;
  readFile(options: { batchId: string; storedName: string }): Promise<{ base64?: unknown }>;
  assign(options: { batchId: string; destination: ShareDestination }): Promise<{ ok?: unknown }>;
  unassign(options: { batchId: string }): Promise<{ ok?: unknown }>;
  consume(options: { batchId: string }): Promise<{ ok?: unknown }>;
  addListener(eventName: "inboxChanged", listener: (data: { pendingCount?: number }) => void): Promise<PluginListenerHandle>;
}

const PLUGIN_NAME = "ApexShareInbox";
const plugin = registerPlugin<ShareInboxBridge>(PLUGIN_NAME);

export const shareInboxPresent = () => Capacitor.isPluginAvailable(PLUGIN_NAME);

/** Appends a shared note under whatever is already in the box; never replaces existing text.
 *  A note that would open the message with a slash is escaped, so shared words never run as a command. */
export const joinNote = (box: string, note: string): string => {
  const before = box.trimEnd();
  const words = note.trim();
  return [before, !before.trim() && words.startsWith("/") ? `/${words}` : words].filter(Boolean).join("\n\n");
};

/** The longest message an assistant takes, in bytes: MAX_TEXT_BYTES in crates/apex-host/src/personal.rs. */
const ASSISTANT_TEXT_BYTES = 20 * 1024;

/** Whether `text` is more than an assistant takes in one message. */
export const tooLongForAssistant = (text: string): boolean => new TextEncoder().encode(text.trim()).length > ASSISTANT_TEXT_BYTES;

/** Appends shared attachments without duplicating items that already share the same id. */
export function mergeSharedFiles(
  existing: readonly ComposerAttachment[],
  incoming: readonly ComposerAttachment[],
): ComposerAttachment[] {
  const seen = new Set(existing.map((file) => file.id));
  const extra = incoming.filter((file) => !seen.has(file.id));
  return extra.length ? [...existing, ...extra] : [...existing];
}

/** Decodes a base64 string to Uint8Array (supported natively in WKWebView and Node 16+). */
export function base64ToBytes(base64: string): Uint8Array {
  const binary = globalThis.atob(base64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) out[i] = binary.charCodeAt(i);
  return out;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function parseDestination(raw: unknown): ShareDestination | undefined {
  const obj = asRecord(raw);
  if (!obj) return undefined;
  const kind = obj.kind;
  const key = obj.key;
  if ((kind !== "alfred" && kind !== "new" && kind !== "thread") || typeof key !== "string" || !key) {
    return undefined;
  }
  return {
    kind,
    key,
    ...(typeof obj.hostId === "string" && obj.hostId ? { hostId: obj.hostId } : {}),
    ...(typeof obj.workspaceId === "string" && obj.workspaceId ? { workspaceId: obj.workspaceId } : {}),
    ...(typeof obj.paneId === "string" && obj.paneId ? { paneId: obj.paneId } : {}),
  };
}

function parseFile(raw: unknown): NativeShareFile | null {
  const obj = asRecord(raw);
  if (!obj) return null;
  if (
    typeof obj.id !== "string" || !obj.id ||
    typeof obj.storedName !== "string" || !obj.storedName ||
    typeof obj.name !== "string" || !obj.name
  ) {
    return null;
  }
  return {
    id: obj.id,
    storedName: obj.storedName,
    name: obj.name,
    type: typeof obj.type === "string" ? obj.type : "application/octet-stream",
    size: typeof obj.size === "number" && Number.isFinite(obj.size) ? obj.size : 0,
  };
}

export function parseShareBatch(raw: unknown): NativeShareBatch | null {
  const obj = asRecord(raw);
  if (!obj || typeof obj.id !== "string" || !obj.id) return null;
  const text = typeof obj.text === "string" ? obj.text : "";
  const createdAt = typeof obj.createdAt === "number" && Number.isFinite(obj.createdAt) ? obj.createdAt : 0;
  const files = Array.isArray(obj.files)
    ? obj.files.map(parseFile).filter((item): item is NativeShareFile => item !== null)
    : [];
  const warnings = Array.isArray(obj.warnings)
    ? obj.warnings.filter((item): item is string => typeof item === "string" && item.trim().length > 0)
    : [];
  if (!text.trim() && files.length === 0) return null;
  const assigned = parseDestination(obj.assigned);
  return { id: obj.id, createdAt, text, files, warnings, ...(assigned ? { assigned } : {}) };
}

export async function listShareBatches(bridge: Pick<ShareInboxBridge, "list"> | null = shareInboxPresent() ? plugin : null): Promise<NativeShareBatch[]> {
  if (!bridge) return [];
  try {
    const result = await bridge.list();
    if (!result || !Array.isArray(result.batches)) return [];
    return result.batches.map(parseShareBatch).filter((item): item is NativeShareBatch => item !== null);
  } catch {
    return [];
  }
}

/** A share's contents, "empty" when nothing in it can ever be read, or "later" when it couldn't be read this time. */
export type LoadedShare = SharedNote | "empty" | "later";

/** Refusals that trying again won't change. The native side sends them as error codes (ShareInboxPlugin.swift). */
const GONE_FOR_GOOD = new Set(["FILE_MISSING", "FILE_REFUSED"]);

/** Reads a share's files. Only a file the inbox says is gone for good is dropped: the app locking, or a
 *  read that failed once, leaves the whole share for later. */
export async function loadSharedBatch(
  batch: NativeShareBatch,
  bridge: Pick<ShareInboxBridge, "readFile"> | null = shareInboxPresent() ? plugin : null,
): Promise<LoadedShare> {
  if (!bridge) return "later";
  const files: ComposerAttachment[] = [];
  const warnings = [...batch.warnings];
  for (const entry of batch.files) {
    let base64: unknown;
    try {
      base64 = (await bridge.readFile({ batchId: batch.id, storedName: entry.storedName }))?.base64;
    } catch (error) {
      if (!GONE_FOR_GOOD.has(String((error as { code?: unknown } | null)?.code ?? ""))) return "later";
    }
    if (typeof base64 !== "string") { warnings.push(`Couldn’t load ${entry.name}.`); continue; }
    files.push({
      id: `share:${batch.id}:${entry.id}`,
      name: entry.name,
      type: entry.type,
      bytes: base64ToBytes(base64),
      shareBatchId: batch.id,
    });
  }
  if (!batch.text.trim() && files.length === 0) return "empty";
  return {
    batchId: batch.id,
    text: batch.text,
    files,
    warnings: warnings.length ? warnings : undefined,
    assigned: batch.assigned,
  };
}

export async function assignShareBatch(
  batchId: string,
  destination: ShareDestination,
  bridge: Pick<ShareInboxBridge, "assign"> | null = shareInboxPresent() ? plugin : null,
): Promise<boolean> {
  if (!bridge || !batchId) return false;
  try {
    const res = await bridge.assign({ batchId, destination });
    return res?.ok === true;
  } catch {
    return false;
  }
}

export async function unassignShareBatch(
  batchId: string,
  bridge: Pick<ShareInboxBridge, "unassign"> | null = shareInboxPresent() ? plugin : null,
): Promise<boolean> {
  if (!bridge || !batchId) return false;
  try {
    const res = await bridge.unassign({ batchId });
    return res?.ok === true;
  } catch {
    return false;
  }
}

export async function consumeShareBatch(
  batchId: string,
  bridge: Pick<ShareInboxBridge, "consume"> | null = shareInboxPresent() ? plugin : null,
): Promise<boolean> {
  if (!bridge || !batchId) return false;
  try {
    const res = await bridge.consume({ batchId });
    return res?.ok === true;
  } catch {
    return false;
  }
}

export async function watchShareInbox(
  listener: () => void,
  bridge: Pick<ShareInboxBridge, "addListener"> | null = shareInboxPresent() ? plugin : null,
): Promise<() => Promise<void>> {
  if (!bridge) return async () => {};
  try {
    const handle = await bridge.addListener("inboxChanged", () => listener());
    return () => handle.remove();
  } catch {
    return async () => {};
  }
}
