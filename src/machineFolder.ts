import type { HostEntry } from './backend';
import type { PersonalAssistantRecord } from './personalAssistant';

export type MachineRef = { ownerId: string; assistantId: string; hostId: string; routeId: string };
export type MachineTarget = { ref: MachineRef; problem?: string };
export type MachineStatus = {
  state: 'off' | 'other' | 'running' | 'connecting' | 'disconnected' | 'blocked' | 'stopped' | 'removing' | 'locked' | 'asleep' | 'unreadable' | 'reviewing';
  textEdit?: boolean;
  folder?: string;
};
export type MachineApi = Record<'status' | 'start' | 'stop' | 'remove', (ref: MachineRef) => Promise<MachineStatus>>;
type MachineLink = NonNullable<PersonalAssistantRecord['machines']>[number];

export function machineTarget(entry: HostEntry | undefined, localId: string | undefined, assistant: PersonalAssistantRecord, supported: boolean): MachineTarget | undefined {
  if (!entry?.remote || !localId || assistant.hostId === localId) return;
  const linked = assistant.machines?.find(m => m.hostId === localId);
  if (linked && !linked.service) return;
  const ref = { ownerId: assistant.hostId, assistantId: assistant.id, hostId: localId, routeId: entry.id };
  const problem = entry.transport !== 'paired' || entry.tier !== 'full' || entry.daemonHostId !== assistant.hostId
    ? 'Pair this computer with the assistant’s host and allow full access.'
    : !supported ? 'Update the paired host to allow search and read.'
    : assistant.privacy.localOnly ? 'Local-only mode prevents sharing files with this assistant.' : undefined;
  return { ref, problem };
}

export function machinePresence(machine: MachineLink, now = Date.now()): string {
  const availability = machine.service?.availability;
  if (availability === 'locked') return 'Locked';
  if (availability === 'asleep') return 'Asleep';
  if (availability === 'stopped') return 'Stopped';
  if (availability === 'ready' && machine.lastSeen != null && Math.abs(now - machine.lastSeen) < 75000) return 'Running';
  return 'Disconnected';
}

export async function previewCopy(file: File) {
  const invalid = 'Choose a plain text, Markdown, CSV or TSV file up to 4,000 bytes.';
  if (file.size > 4000 || file.name.startsWith('.') || !/\.(txt|md|csv|tsv)$/i.test(file.name)) throw new Error(invalid);
  let text: string;
  try { text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer()); }
  catch { throw new Error(invalid); }
  if (!text.trim() || /[\p{Cc}\p{Cf}]/u.test(text.replace(/[\t\r\n]/g, ''))) throw new Error(invalid);
  return text;
}
