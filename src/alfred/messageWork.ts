import type { PersonalLane, PersonalMessage } from '../personalAssistant.ts';

export type WorkMenu = {
  key: string;
  open?: () => void;
  stop?: () => void;
  remove?: () => void;
  restore?: () => void;
};

type Context = {
  personal: PersonalLane | null;
  onAlfredThread?: (id: string) => void;
  run: (action: () => Promise<void>) => Promise<void>;
  busy: boolean;
  from: number;
  connection: string | null;
};

function humanRequest(item: PersonalMessage) {
  return item.role === 'human' && item.kind === 'chat' && !item.taskId && !item.legacy && !item.card && !item.outside && !!item.eventId;
}

function target({personal: lane, connection, from}: Context, item: PersonalMessage) {
  const record = lane?.assistant;
  if (!record || !lane?.ref || lane.offline || record.archivedAt != null ||
      record.id !== lane.ref.assistantId || record.hostId !== lane.ref.hostId ||
      record.ownerTransfer?.phase === 'frozen' || record.ownerTransfer?.phase === 'released' ||
      item.at <= from || item.legacy || item.card) return;
  const request = humanRequest(item);
  const reply = item.role === 'assistant' && item.taskId && item.outside !== 'screen' &&
    (item.kind === 'chat' || item.kind === 'result');
  if (!request && !reply) return;
  const links = record.delegatedWork ?? [];
  const work = links.find(link => request ? link.sourceEventId === item.eventId : link.taskId === item.taskId);
  if (!work?.taskId || !work.sourceEventId || !Number.isSafeInteger(work.revision) || work.revision < 0 ||
      (work.deleted && !request) || record.purgedDelegatedTaskIds?.includes(work.taskId) ||
      links.some(other => other !== work && (other.taskId === work.taskId || other.sourceEventId === work.sourceEventId ||
        other.sourceEventId === item.eventId))) return;
  const originals = record.messages.filter(row => row.at > from && row.eventId === work.sourceEventId && humanRequest(row));
  if (originals.length > 1 || (request && originals[0]?.id !== item.id)) return;
  const key = JSON.stringify([connection, lane.routeHostId, record.hostId, record.id, record.revision, record.ownerTransfer?.attempt, item.id,
    originals[0]?.id, work.taskId, work.sourceEventId, work.revision, work.executionThreadId, work.deleted, work.status, work.canStop, work.canRemove]);
  return { work, key, restorable: originals.length === 1 };
}

export function messageWork(item: PersonalMessage, live: { current: Context }): WorkMenu | undefined {
  const context = live.current;
  const hit = target(context, item);
  if (!hit) return;
  const { work, key } = hit;
  const invoke = (action: 'open' | 'stop' | 'delete' | 'restore') => () => {
    const { personal, run, onAlfredThread, busy, from } = live.current;
    if (busy) return;
    const message = personal?.assistant?.messages.find(row => row.id === item.id && row.at > from);
    const latest = message && target(live.current, message);
    if (!latest || latest.key !== key) return;
    if (action === 'open') {
      if (latest.work.executionThreadId) onAlfredThread?.(latest.work.executionThreadId);
    } else if (personal?.manageChatWork) {
      const manage = personal.manageChatWork;
      void run(() => manage(action, latest.work));
    }
  };
  const manage = context.personal?.manageChatWork;
  if (work.deleted) return manage ? {key, restore: invoke('restore')} : undefined;
  const open = work.executionThreadId && context.onAlfredThread ? invoke('open') : undefined;
  const stop = manage && work.canStop ? invoke('stop') : undefined;
  const remove = manage && hit.restorable && work.canRemove ? invoke('delete') : undefined;
  return (open || stop || remove) ? { key, open, stop, remove } : undefined;
}
