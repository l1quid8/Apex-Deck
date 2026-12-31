import type { PersonalAssistantRecord } from '../personalAssistant';

type WatchReply = { kind: 'watch'; messageId: string; text: string } | { kind: 'clarify'; text: string };
const clarify = (text: string): WatchReply => ({ kind: 'clarify', text });

function competing(a: PersonalAssistantRecord) {
  return ('chatReplyTarget' in a && a.chatReplyTarget) || ('chatCancelTarget' in a && a.chatCancelTarget) ||
    ('chatReviewNeeded' in a && a.chatReviewNeeded) || a.pendingHandoffs?.length ||
    a.handoffControlConfirmations?.length || a.tasks.some(t => t.status === 'needsYou' && t.decision?.status === 'open') ||
    a.schedules?.some(s => s.status === 'proposed' && !('paused' in s && s.paused)) ||
    a.remoteProjects?.jobs.some(j => j.pending || ['question', 'review', 'paused', 'proposed', 'uncertain'].includes(j.snapshot.state));
}

const words = (s: string) => s.trim().replace(/\s+/gu, ' ').toLowerCase();

export function watchChat() {
  let offered: string | undefined;
  let attempt = 0;
  return (record: PersonalAssistantRecord, text: string, onSelection?: (restore: () => void) => void): WatchReply | undefined => {
    const current = ++attempt;
    const prior = offered;
    offered = undefined;
    const input = text.trim();
    if (/[\n\r?？]/u.test(input) || /^["'“‘>\x60]/u.test(input)) return;
    const line = words(input).replace(/[.!]$/u, '');
    const selection = line.match(/ (?:for|on) watch ([1-9]\d*)$/u);
    const answer = selection ? line.slice(0, selection.index) : line;
    const wait = /^(?:wait|wait for the receipt|let['’]s wait|hold off for now)$/u.test(answer);
    const ask = answer.match(/^(?:yes[.,]? )?(?:only )?ask (.+)$/u)?.[1];
    if (!wait && !ask) return;
    const pending = (record.responsibilities ?? []).flatMap(w =>
      w.state === 'watching' && w.decision?.status === 'pending' ? [w.decision] : []);
    const matches = (d: typeof pending[number]) => wait || words(d.workerName) === ask;
    if (!pending.some(matches) && !selection) return;
    const visible = record.messages.flatMap(m => {
      if (m.role !== 'assistant' || m.kind !== 'chat' || m.legacy || m.card || m.at <= (record.conversationFrom ?? 0)) return [];
      return pending.filter(d => d.messageId === m.id);
    });
    if (!visible.length || !record.counters || record.paused || record.archivedAt != null)
      return clarify('Check the latest watch question before answering. I haven’t changed anything.');
    const stamp = JSON.stringify([record.hostId, record.id, record.ownerTransfer?.attempt,
      record.counters.event, record.counters.message, visible.map(d => [d.messageId, d.workerName])]);
    const selected = selection ? visible[Number(selection[1]) - 1] : visible[0];
    const direct = pending.length === 1 && visible[0].messageId === record.messages.at(-1)?.id && !competing(record);
    if (!selected || !matches(selected) || (selection ? stamp !== prior : !direct)) {
      offered = stamp;
      const choices = visible.map((d, i) => (i + 1) + '. ' + d.workerName).join('   ');
      const first = visible[0].workerName;
      return clarify('Which watch do you mean? From oldest to newest, ' + choices +
        '. Say “Ask ' + first + ' for watch 1” or “Wait on watch 1” with the number you mean.');
    }
    if (selection) onSelection?.(() => { if (current === attempt) offered = prior; });
    return { kind: 'watch', messageId: selected.messageId, text: wait ? 'Wait' : 'Ask ' + selected.workerName };
  };
}
