import type { RemoteProjectAction, RemoteProjectControl, RemoteProjectMode } from '../generated/protocol';
import type { PersonalAssistantRecord } from '../personalAssistant';
import { activeJob, projectResponse, type LinkedJob, type SharedProject } from './projectLinks.ts';

export type ProjectChatAction = { kind: 'queue'; mode: RemoteProjectMode } | Extract<RemoteProjectAction, { kind: 'control' }>;
export type ProjectChat = { kind: 'reviewProject'; grant: SharedProject; job: LinkedJob }
  | { kind: 'showChanges'; grant: SharedProject; job: LinkedJob }
  | { kind: 'project'; grantId: string; action: ProjectChatAction } | { kind: 'clarify'; text: string };
type Verb = 'ask' | 'answer' | 'cancel' | 'requestChanges' | 'followUp' | 'stopAndFollowUp';
type Target = { grant: SharedProject; note: string };

const clarify = (text: string): ProjectChat => ({ kind: 'clarify', text });
const identifier = (grant: SharedProject) => 'link ' + grant.id.slice(0, 8).toUpperCase();
const attachment = /^\s*Attached (?:file|image|video|audio|folder):/imu;
const plain = (text: string) => text.trim().replace(/[.!]+$/u, '').trim();
const equal = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

function target(grant: SharedProject, verb: Verb, body: string): Target | undefined {
  const { project, worker, computer } = grant;
  const names = [project, worker, worker + ' in ' + project, project + ' on ' + computer,
    project + ' with ' + worker, identifier(grant)].sort((a, b) => b.length - a.length);
  for (const name of names) {
    if (!equal(body.slice(0, name.length), name)) continue;
    const rest = body.slice(name.length);
    if (verb === 'cancel') {
      if (/^(?:['’]s)?(?:\s+(?:request|job|work|task))?[.!]*$/iu.test(rest)) return { grant, note: '' };
      continue;
    }
    const prefix = verb === 'ask' ? /^\s+to\s+/iu
      : verb === 'stopAndFollowUp' ? /^\s+and\s+follow[ -]up(?:\s*[,:]\s*|\s+)/iu
      : /^(?:\s*[,:]\s*|\s+)/u;
    const hit = rest.match(prefix);
    if (hit) return { grant, note: rest.slice(hit[0].length).trim() };
  }
}

function control(job: LinkedJob, control: RemoteProjectControl): ProjectChat {
  return { kind: 'project', grantId: job.grantId, action: {
    kind: 'control', jobId: job.id, revision: job.revision, snapshot: job.snapshot, control,
  } };
}

function reply(record: PersonalAssistantRecord, text: string, active: LinkedJob[]) {
  const questions = active.filter(j => j.snapshot.state === 'question' && !j.pending);
  if (!questions.length) return;
  const message = record.messages.at(-1);
  const current = questions.find(j => record.messages.some(m => m.id === j.messageId && m.role === 'human' &&
    !m.legacy && m.at >= (record.conversationFrom ?? 0) && m.eventId && m.eventId === message?.eventId));
  if (!current || message?.role !== 'assistant' || message.kind !== 'chat' || message.legacy ||
      !('outside' in message) || message.outside !== 'report') return;
  const summary = current.snapshot.summary;
  if (!summary || !message.text.endsWith('\n' + summary)) return;
  const answer = plain(text);
  const [question, ...choices] = summary.split('\n');
  const name = record.remoteProjects?.grants.find(g => g.id === current.grantId)?.project;
  if (!name) return;
  const explicit = () => clarify('Which answer should I send? Say “Tell ' + name + '” followed by your answer.');
  if (/^(?:yes|no|y|n|ok|okay|sure|go|go ahead|do it|approve|allow|deny|cancel|stop|continue|start|retry)$/iu.test(answer)) return explicit();
  if (!question.endsWith('?') || choices.length < 2 || !choices.every(label => /^[\p{L}\p{N} _-]{1,50}$/u.test(label)) ||
      choices.filter(option => equal(answer, option)).length !== 1) return;
  if (questions.length !== 1 || ('chatReplyTarget' in record && record.chatReplyTarget) ||
      ('chatCancelTarget' in record && record.chatCancelTarget) || record.pendingHandoffs?.length ||
      record.handoffControlConfirmations?.length || record.responsibilities?.some(r => r.decision?.status === 'pending')) return explicit();
  return control(current, { kind: 'answer', text: answer });
}

export function projectChat(record: PersonalAssistantRecord, text: string): ProjectChat | undefined {
  const book = record.remoteProjects;
  if (!book?.grants.length) return;
  const active = book.jobs.filter(activeJob);
  const words = text.trim().replace(/^(?:(?:can|could|would) you\s+)?(?:please\s+)?/iu, '');
  const review = words.match(/^(review|show changes for)\s+([^\n]+)$/iu);
  const mark = words.match(/^mark\s+([^\n]+)\s+reviewed[.!]*$/iu);
  const targetName = mark?.[1] ?? review?.[2];
  if (targetName && !words.endsWith('?')) {
    const name = plain(targetName);
    const grants = book.grants.filter(g => equal(name, identifier(g)) || equal(name, g.project) || equal(plain(g.project), name));
    if (grants.length > 1) return clarify('Which project do you mean? Use the link name from Settings.');
    const grant = grants[0];
    if (grant) {
      const jobs = active.filter(j => j.grantId === grant.id);
      const job = jobs[0];
      const changes = review?.[1].toLowerCase() === 'show changes for';
      const ready = job && !job.pending && job.snapshot.state === 'review';
      const available = changes ? ready && job.mode === 'isolated'
        : (ready && job.mode === 'readOnly' && job.snapshot.summary && job.snapshot.threadId && job.snapshot.runId) || (!mark && (job?.pending || job?.snapshot.state === 'proposed'));
      if (jobs.length !== 1 || !available)
        return clarify('There’s nothing ready to review for ' + grant.project + ' right now.');
      return {kind: changes ? 'showChanges' : 'reviewProject', grant, job};
    }
    if (/^link\s/iu.test(name)) return clarify('I can’t find that link. Check the linked project in Settings.');
  }
  const command = words.match(/^(ask|tell|answer|cancel|stop|request changes (?:to|from|for)|follow[ -]up with)\s+([\s\S]+)$/iu);
  if (!command) return reply(record, text, active);
  const op = command[1].toLowerCase();
  const verb: Verb = op === 'ask' || op === 'cancel' ? op : op === 'stop' ? 'stopAndFollowUp' :
    op.startsWith('follow') ? 'followUp' : op.startsWith('request') ? 'requestChanges' : 'answer';
  const body = command[2].replace(/^linked project\s+/iu, '');
  const matches = book.grants.flatMap(grant => target(grant, verb, body) ?? []);
  if (!matches.length) {
    if (body !== command[2] || /^link\s+/iu.test(body)) return clarify('Which linked project did you mean? Check the project name in Settings.');
    return;
  }
  if (matches.length > 1) {
    const options = matches.map(({ grant: g }) => g.project + ' with ' + g.worker + ' on ' + g.computer + ' (' + identifier(g) + ')');
    return clarify('Which linked project did you mean? ' + options.join(' or ') + '. Use the link name in your request.');
  }
  const { grant, note } = matches[0];
  if (attachment.test(text) || attachment.test(note)) return clarify('Send the request as text without attachments. I haven’t shared anything.');
  const job = active.find(j => j.grantId === grant.id);
  if (verb === 'ask') {
    if (job) return clarify(grant.worker + ' already has work in ' + grant.project + '. Finish or cancel that request first.');
    const mode = /^(?:work |make changes )?in (?:an? )?(?:isolated|separate) copy\b/iu.test(note) ? 'isolated' : 'readOnly';
    if (mode === 'isolated' && !grant.isolated) return clarify('This computer allows read-only work for ' + grant.project + '.');
    return { kind: 'project', grantId: grant.id, action: { kind: 'queue', mode } };
  }
  if (!job) return clarify('There’s no active request for ' + grant.project + '.');
  if (verb === 'cancel') return control(job, { kind: 'cancel' });
  if (job.pending) return clarify('Your previous response is waiting for confirmation on your ' + grant.computer + '.');
  if (!note) return clarify('What should I tell ' + grant.worker + '?');
  const kind = projectResponse(job.snapshot)?.kind;
  if (kind !== (verb === 'stopAndFollowUp' ? 'followUp' : verb)) return clarify('That response doesn’t match the current work on ' + grant.project + '. Check the latest message.');
  if (verb === 'followUp') return clarify('A follow-up stops the current turn. To request that, say “Stop ' + grant.project + ' and follow up” followed by your note.');
  const choice = kind === 'answer' && job.snapshot.summary?.split('\n').slice(1).some(label => equal(plain(note), label));
  return control(job, { kind, text: choice ? plain(note) : note });
}
