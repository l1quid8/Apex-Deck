import { ParticipantQueues } from '../../src/turnQueue.ts';

/** Two messages waiting for the same bot. Keep the first post in flight until the test acknowledges it. */
export async function queuedPair(delivery) {
  const sent = [], receipt = Promise.withResolvers();
  const post = async text => {
    sent.push(text);
    const state = text === 'one' ? await receipt.promise : 'running';
    return { state: state ?? 'running', recipients: ['bot'] };
  };
  const lookup = async () => ['bot'];
  const host = delivery === 'host' ? { enabled: () => true, post: item => post(item.text) } : undefined;
  const queue = new ParticipantQueues(lookup, post, async () => {}, () => {}, undefined, undefined, false, lookup, null, host);
  queue.started('bot');
  await queue.send('one');
  await queue.send('two');
  return { queue, sent, receipt };
}
