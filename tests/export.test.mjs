import test from 'node:test';
import assert from 'node:assert/strict';
import { identiconCells } from '../src/identicon.ts';
import { exportMarkdown, exportHtml, exportJson, exportFileName } from '../src/exportThread.ts';

const at = new Date('2026-10-03T15:00:00Z');
const thread = {
  title: 'Slash commands',
  participants: [{ id: 'jigga', display_name: 'Jigga', backend: { kind: 'scripted', lines: [] }, persona: '', access: 'read', effort: null }],
  transcript: [
    { seq: 0, speaker: { kind: 'human' }, text: 'Plan /pin' },
    { seq: 1, speaker: { kind: 'bot', id: 'jigga' }, text: '**Plan**\n\n- one' },
    { seq: 2, speaker: { kind: 'bot', id: 'gone' }, text: 'left the room' },
  ],
  pins: ['we are on Tauri 2'],
  compaction: { summary: 'secret summary', upto: 1 },
};

test('markdown has a title, pins and every message under its speaker', () => {
  const md = exportMarkdown(thread, at);
  assert.ok(md.startsWith('# Slash commands\n'));
  assert.ok(md.includes('Exported from Apex Deck on 2026-10-03'));
  assert.ok(md.includes('## Pinned\n\n- we are on Tauri 2'));
  assert.ok(md.includes('### Human\n\nPlan /pin'));
  assert.ok(md.includes('### Jigga\n\n**Plan**\n\n- one'));
  assert.ok(md.includes('### Former agent\n\nleft the room'));
  assert.ok(!md.includes('secret summary'));
});

test('readable exports use former names only for attribution, and keep message text intact', () => {
  const saved = { ...thread, formerParticipants: [{ id: 'gone', display_name: 'Nova' }, { id: 'jigga', display_name: 'Legacy' }] };
  for (const text of [exportMarkdown(saved, at), exportHtml(saved, at)]) {
    assert.match(text, /Nova/);
    assert.match(text, /left the room/);
    assert.doesNotMatch(text, /Legacy|@nova|\bgone\b/);
  }
});

test('a renamed bot is listed with the mention it answers to now', () => {
  const renamed = { ...thread, participants: [{ ...thread.participants[0], display_name: 'Atlas' }] };
  assert.ok(exportMarkdown(renamed, at).includes('Participants: Atlas (@atlas).'));
  assert.ok(exportHtml(renamed, at).includes('Atlas (@atlas)'));
});

test('a legacy roster with an opaque id stored as its own name does not print that id', () => {
  const id = 'agent-00000000-0000-4000-8000-000000000001';
  const saved = { ...thread, participants: [{ ...thread.participants[0], id, display_name: id }] };
  for (const text of [exportMarkdown(saved, at), exportHtml(saved, at)]) assert.ok(!text.includes(id));
});

test('json preserves the full thread for later re-import', () => {
  const data = JSON.parse(exportJson(thread, at));
  assert.equal(data.format, 'apex-deck-thread');
  assert.equal(data.version, 1);
  assert.equal(data.exported_at, at.toISOString());
  for (const key of ['title', 'participants', 'transcript', 'pins', 'compaction']) assert.deepEqual(data[key], thread[key]);
});

test('file names are safe and dated', () => {
  assert.equal(exportFileName('Slash commands', 'markdown', at), 'Slash commands 2026-10-03.md');
  assert.equal(exportFileName('a/b:c?', 'json', at), 'a-b-c- 2026-10-03.json');
  assert.equal(exportFileName('   ', 'markdown', at), 'Thread 2026-10-03.md');
  assert.equal(exportFileName('.hidden', 'markdown', at), '-hidden 2026-10-03.md');
  assert.equal(exportFileName('x'.repeat(100), 'json', at), `${'x'.repeat(80)} 2026-10-03.json`);
});

test('pdf file names use the pdf extension', () => {
  assert.equal(exportFileName('Slash commands', 'pdf', at), 'Slash commands 2026-10-03.pdf');
});

test('printable html escapes messages and keeps names, times, code and tables', () => {
  const html = exportHtml({
    ...thread,
    transcript: [
      ...thread.transcript,
      { seq: 3, speaker: { kind: 'bot', id: 'jigga' }, text: 'Hi <script>alert(1)</script> <img src=x onerror=alert(1)>', at: Date.parse('2026-10-03T12:00:00Z') },
      { seq: 4, speaker: { kind: 'human' }, text: '```js\nconst long = "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";\n```\n\n| A | B |\n| --- | --- |\n| 1 | 2 |' },
    ],
  }, at);
  assert.ok(html.includes('Content-Security-Policy'));
  assert.ok(html.includes('Jigga'));
  assert.ok(html.includes('Human'));
  assert.ok(html.includes('we are on Tauri 2'));
  assert.ok(html.includes('&lt;script&gt;'));
  assert.ok(!/<script[\s>]/i.test(html));
  assert.ok(!/<[^>]*\sonerror=/i.test(html));
  assert.ok(html.includes('<pre>'));
  assert.ok(html.includes('white-space: pre-wrap'));
  assert.ok(html.includes('<table>'));
  assert.ok(html.includes('datetime="2026-10-03T12:00:00.000Z"'));
  assert.ok(!html.includes('secret summary'));
});

test('empty markdown uses fallback title and participants and omits pins', () => {
  const md = exportMarkdown({ title: ' ', participants: [], transcript: [], pins: [], compaction: null }, at);
  assert.ok(md.startsWith('# Thread\n'));
  assert.ok(md.includes('Participants: none.'));
  assert.ok(!md.includes('## Pinned'));
});

test('the PDF page draws bot avatars inline and keeps the user side plain', () => {
  const html = exportHtml({
    title: 'T', participants: [{ id: 'jigga', display_name: 'Jigga', appearance: { seed: 's', color: '#22c55e' } }],
    transcript: [{ speaker: { kind: 'human' }, text: 'hi' }, { speaker: { kind: 'agent', id: 'jigga' }, text: 'yo' }],
    pins: [], compaction: null,
  }, new Date());
  assert.equal((html.match(/<svg class="avatar"/g) ?? []).length, 1);
  const paths = [...html.matchAll(/<path fill="#22c55e"( fill-opacity="0.09")? d="([^"]+)"\/>/g)];
  assert.equal(paths.length, 2);
  const pixels = paths.flatMap(([, dim, path]) =>
    [...path.matchAll(/M(\d+) (\d+)h2v2h-2z/g)].map(([, x, y]) => [+x, +y, !dim]));
  assert.equal(pixels.length, 100);
  pixels.sort(([x1, y1], [x2, y2]) => y1 - y2 || x1 - x2);
  assert.deepEqual(pixels, identiconCells('s').map(({ on }, i) => [7 + (i % 10) * 3, 7 + Math.floor(i / 10) * 3, on]));
  assert.doesNotMatch(html, /https?:|src=/);
});
