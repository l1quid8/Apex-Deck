import { assistantComposerDraftFor, setAssistantComposerField } from '../assistantComposerDrafts.ts';

const STORAGE_PREFIX = 'apex-deck.phone.alfred-text.v1:';
// Drafts are filed under the Host's verified id, which the phone only learns
// while connected. This remembers, by the phone's machine id, every Host id a
// machine answered as, so unpairing it while offline still finds its drafts.
const HOSTS_KEY = 'apex-deck.phone.alfred-text-hosts.v1';
const SAVE_DELAY_MS = 250;

// A send may finish after the tab unmounts. Keep revisions shared by the
// Host-qualified lane so its acknowledgement cannot erase a subsequent edit.
const drafts = new Map<string, AlfredTextDraft>();

class AlfredTextDraft {
  text = '';
  private revision = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  // A composer still on screen for an unpaired machine must not write its text back.
  private discarded = false;

  private readonly key: string;
  constructor(key: string) {
    this.key = key;
    try { this.text = localStorage.getItem(key) ?? ''; } catch { /* Storage can be unavailable. */ }
  }

  change(text: string): void {
    this.text = text;
    this.revision += 1;
    clearTimeout(this.timer);
    this.timer = setTimeout(this.flush, SAVE_DELAY_MS);
  }

  flush = (): void => {
    if (this.timer === undefined) return;
    clearTimeout(this.timer);
    this.timer = undefined;
    if (this.discarded) return;
    try {
      if (this.text) localStorage.setItem(this.key, this.text);
      else localStorage.removeItem(this.key);
    } catch { /* The in-memory composer still works with storage disabled. */ }
  };

  discard(): void {
    this.discarded = true;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.text = '';
    this.revision += 1;
    try { localStorage.removeItem(this.key); } catch { /* Nothing to clean up without storage. */ }
  }

  beginSend(text: string) {
    if (text !== this.text) this.change(text);
    this.flush();
    const revision = this.revision;
    const isCurrent = () => this.revision === revision;
    return {
      isCurrent,
      acknowledge: () => {
        if (!isCurrent()) return;
        this.change('');
        this.flush();
      },
      /** A failed send goes back into the box if the box is unchanged or was emptied again. */
      restore: (): boolean => {
        if (isCurrent()) return true;
        if (this.text.trim()) return false;
        this.change(text);
        this.flush();
        return true;
      },
    };
  }
}

export function alfredTextDraftFor(draftKey: string): AlfredTextDraft {
  let draft = drafts.get(draftKey);
  if (!draft) {
    draft = new AlfredTextDraft(STORAGE_PREFIX + draftKey);
    drafts.set(draftKey, draft);
  }
  return draft;
}

function readMachineHosts(): Record<string, string[]> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(HOSTS_KEY) ?? '{}');
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const out: Record<string, string[]> = {};
    for (const [machineId, ids] of Object.entries(parsed)) {
      if (Array.isArray(ids)) out[machineId] = ids.filter((id): id is string => typeof id === 'string' && !!id);
    }
    return out;
  } catch { return {}; }
}

function writeMachineHosts(next: Record<string, string[]>): void {
  try {
    if (Object.keys(next).length) localStorage.setItem(HOSTS_KEY, JSON.stringify(next));
    else localStorage.removeItem(HOSTS_KEY);
  } catch { /* Without storage there are no saved drafts to find later. */ }
}

/** Call whenever a machine connects and its Host id is verified. */
export function rememberAlfredDraftHost(machineId: string, hostId: string): void {
  if (!machineId || !hostId) return;
  const all = readMachineHosts();
  const known = all[machineId] ?? [];
  if (known.includes(hostId)) return;
  writeMachineHosts({ ...all, [machineId]: [...known, hostId] });
}

/** A machine's id changed on this phone (edited, or matched to the Mac's id). */
export function moveAlfredDraftMachine(fromId: string, toId: string): void {
  if (!fromId || !toId || fromId === toId) return;
  const all = readMachineHosts();
  const moving = all[fromId];
  if (!moving) return;
  const { [fromId]: _, ...rest } = all;
  writeMachineHosts({ ...rest, [toId]: [...new Set([...(rest[toId] ?? []), ...moving])] });
}

/** Unpairing a machine, connected or not, removes every Alfred draft saved
 * under any Host id it ever answered as, and forgets those ids. */
export function discardAlfredTextDraftsForMachine(machineId: string, liveHostId?: string): string[] {
  const all = readMachineHosts();
  const { [machineId]: known = [], ...rest } = all;
  const verified = liveHostId ? [...known, liveHostId] : known;
  discardAlfredTextDraftsForHosts([machineId, ...verified]);
  if (machineId in all) writeMachineHosts(rest);
  return verified;
}

/** Unpairing a machine removes every saved Alfred draft for it: on disk, in
 * memory, and in a composer that is still on screen. */
export function discardAlfredTextDraftsForHosts(hostIds: readonly string[]): void {
  const gone = new Set(hostIds.filter(Boolean));
  if (!gone.size) return;
  const forHost = (draftKey: string) => {
    try {
      const parsed: unknown = JSON.parse(draftKey);
      return Array.isArray(parsed) && typeof parsed[0] === 'string' && gone.has(parsed[0]);
    } catch { return false; }
  };
  const keys = new Set([...drafts.keys()].filter(forHost));
  try {
    for (let at = 0; at < localStorage.length; at += 1) {
      const key = localStorage.key(at);
      if (key?.startsWith(STORAGE_PREFIX) && forHost(key.slice(STORAGE_PREFIX.length))) keys.add(key.slice(STORAGE_PREFIX.length));
    }
  } catch { /* Storage unavailable: nothing was saved there. */ }
  for (const draftKey of keys) {
    drafts.get(draftKey)?.discard();
    drafts.delete(draftKey);
    try { localStorage.removeItem(STORAGE_PREFIX + draftKey); } catch { /* As above. */ }
    // Otherwise a composer re-render would save its on-screen words again.
    if (assistantComposerDraftFor(draftKey)?.fields.has('text')) setAssistantComposerField(draftKey, 'text', '');
  }
}
