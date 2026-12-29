import { assistantComposerDraftFor } from "../assistantComposerDrafts.ts";
import { assistantIdentityKey } from "../assistantIdentity.ts";
import type { PersonalAssistantRecord } from "../personalAssistant.ts";
import { pathBase } from "../paths.ts";
import { alfredTextDraftFor } from "../phone/alfredTextDraft.ts";
import type { DeviceStorage } from "./sharedOwner.ts";

const prefix = "apex-deck.phone.alfred-draft-move.v1:";

export function transferText(text: string) {
  const files: string[] = [];
  const body = text.replace(/^Attached (?:image|video|audio|file|folder): (.*)$/gm, (_, path: string) => {
    files.push(pathBase(path));
    return "";
  });
  return { body: files.length ? body.trimEnd() : body, files };
}

function receipt(record: PersonalAssistantRecord) {
  const link = record.ownerTransfer;
  if (record.archivedAt != null || !link || (link.phase !== "active" && link.phase !== "restored")) return;
  return {
    key: assistantIdentityKey(link.peer),
    id: JSON.stringify([record.hostId, record.id, link.phase, link.attempt]),
  };
}

function host(value: string) {
  try {
    const tuple: unknown = JSON.parse(value);
    if (Array.isArray(tuple) && typeof tuple[0] === "string") return tuple[0];
  } catch {}
  return "";
}

export class TransferDrafts {
  private readonly phone: boolean;
  private store?: DeviceStorage;
  private session = new Map<string, string>();
  private revoked = new Set<string>();
  constructor(phone: boolean, storage?: DeviceStorage) {
    this.phone = phone;
    if (!phone) return;
    try {
      const store = this.store = storage ?? window.localStorage;
      for (let i = 0; i < (store.length ?? 0); i++) {
        const name = store.key?.(i);
        if (!name?.startsWith(prefix)) continue;
        const key = name.slice(prefix.length), id = store.getItem(name);
        if (id && host(key) && host(id)) this.session.set(key, id);
      }
    } catch {}
  }
  private text(key: string) {
    const draft = assistantComposerDraftFor(key)?.fields.get("text") ?? (this.phone ? alfredTextDraftFor(key).text : "");
    return typeof draft === "string" ? transferText(draft).body : "";
  }
  private remove(key: string) {
    try { this.store?.removeItem(prefix + key); }
    catch {
      try { this.store?.setItem(prefix + key, ""); }
      catch { this.revoked.add(key); return false; }
    }
    this.session.delete(key);
    this.revoked.delete(key);
    return true;
  }
  observe(hostId: string, records: PersonalAssistantRecord[]) {
    for (const [key, id] of this.session) {
      if (this.revoked.has(key)) { this.remove(key); continue; }
      if (host(key) === hostId) {
        const source = records.find(record => assistantIdentityKey({hostId, assistantId:record.id}) === key);
        const link = source?.ownerTransfer;
        const phase = link?.phase === "frozen" ? "active" : link?.phase === "released" ? "restored" : undefined;
        if (!link || !phase || source?.archivedAt == null ||
            id !== JSON.stringify([link.peer.hostId, link.peer.assistantId, phase, link.attempt])) this.remove(key);
      } else if (host(id) === hostId && !records.some(record => {
        const current = receipt(record);
        return current?.key === key && current.id === id;
      })) this.remove(key);
    }
  }
  verify(target: PersonalAssistantRecord) {
    const proof = receipt(target);
    if (!proof || !this.text(proof.key).trim()) return;
    const { key, id } = proof;
    if (this.revoked.has(key) && !this.remove(key)) return;
    this.session.set(key, id);
    try {
      if (this.store && this.store.getItem(prefix + key) !== id) this.store.setItem(prefix + key, id);
    } catch {}
  }
  review(target: PersonalAssistantRecord) {
    const proof = receipt(target);
    if (!proof || this.revoked.has(proof.key) || this.session.get(proof.key) !== proof.id) return;
    const text = this.text(proof.key);
    if (text.trim()) return { id: proof.id, text };
  }
  forget(hosts: Set<string>) {
    let complete = true;
    for (const [key, id] of this.session) {
      if ((hosts.has(host(key)) || hosts.has(host(id))) && !this.remove(key)) complete = false;
    }
    return complete;
  }
}
