import test from 'node:test';
import assert from 'node:assert/strict';
import { attachmentName, isImage, withAttachments } from '../src/attachments.ts';

test('pasted screenshots get a usable name from their type', () => {
  assert.equal(attachmentName('image.png', 'image/png'), 'image.png');
  assert.equal(attachmentName('', 'image/jpeg'), 'image.jpg');
  assert.equal(attachmentName('', ''), 'file');
});

test('names become plain ASCII with no leading dots or slashes', () => {
  assert.equal(attachmentName('Screenshot 2026-10-03 at 3.14.15 PM.png'), 'Screenshot-2026-10-03-at-3.14.15-PM.png');
  assert.equal(attachmentName('../../.ssh/id'), 'ssh-id');
  assert.equal(attachmentName('café.jpg'), 'cafe.jpg');
  assert.ok(!attachmentName('.env').startsWith('.'));
});

test('images are told apart from other files', () => {
  assert.ok(isImage('/a/shot.PNG'));
  assert.ok(isImage('photo.jpeg'));
  assert.ok(!isImage('notes.pdf'));
});

test('attachments are appended as one line per path', () => {
  assert.equal(withAttachments('look at this', ['/x/a.png', '/x/b.pdf']), 'look at this\n\nAttached image: /x/a.png\nAttached file: /x/b.pdf');
  assert.equal(withAttachments('', ['/x/a.png']), 'Attached image: /x/a.png');
  assert.equal(withAttachments('hi', []), 'hi');
});

test('attached pictures are found by their lines', async () => {
  const { attachedImages } = await import('../src/attachments.ts');
  assert.deepEqual(attachedImages('Picture from Grok: an apple\n\nAttached image: /a/grok-image.png\nAttached file: /a/notes.txt'), ['/a/grok-image.png']);
  assert.deepEqual(attachedImages('Attached image: is how I say it'), ['is how I say it']);
  assert.deepEqual(attachedImages('no pictures'), []);
});

test('reply pictures include local markdown links and attachments, once each', async () => {
  const { replyImages } = await import('../src/attachments.ts');
  assert.equal(typeof replyImages, 'function');
  assert.deepEqual(replyImages('Here is [apple.png](/Users/me/.codex/generated_images/apple.png).\n![photo](</a/photo (2).jpg>)\nAttached image: /a/photo (2).jpg'), ['/Users/me/.codex/generated_images/apple.png', '/a/photo (2).jpg']);
});

test('reply pictures ignore remote URLs, nonimages, and code examples', async () => {
  const { replyImages } = await import('../src/attachments.ts');
  assert.equal(typeof replyImages, 'function');
  assert.deepEqual(replyImages('`[example](/a/fake.png)`\n```md\n![example](/a/fake2.png)\n```\n[web](https://example.com/a.png) [notes](/a/notes.txt)\n[encoded](/a/my%20apple.png)'), ['/a/my apple.png']);
});

test('videos are told apart and labelled in attachment lines', async () => {
  const { isVideo, withAttachments, attachedVideos } = await import('../src/attachments.ts');
  assert.ok(isVideo('/a/clip.MP4'));
  assert.ok(isVideo('take.mov') && isVideo('a.webm') && isVideo('b.m4v'));
  assert.ok(!isVideo('photo.png'));
  assert.equal(withAttachments('', ['/x/clip.mp4', '/x/a.png']), 'Attached video: /x/clip.mp4\nAttached image: /x/a.png');
  assert.deepEqual(attachedVideos('Attached video: /a/seedance.mp4\nAttached image: /a/x.png'), ['/a/seedance.mp4']);
});

test('reply videos include local links and attached video lines, and reply pictures stay pictures only', async () => {
  const { replyVideos, replyImages } = await import('../src/attachments.ts');
  const message = 'Clip [run](/Users/me/clip%20one.mov) and ![pic](/a/apple.png)\nAttached video: /a/seedance.mp4\n`[example](/a/fake.mp4)`\n[web](https://example.com/b.mp4)';
  assert.deepEqual(replyVideos(message), ['/Users/me/clip one.mov', '/a/seedance.mp4']);
  assert.deepEqual(replyImages(message), ['/a/apple.png']);
});

test('generated card data cannot import Deck files through reply image or video discovery', async () => {
  const { replyImages, replyVideos } = await import('../src/attachments.ts');
  const card = { schemaVersion: 1, kind: 'generated', cardId: 'isolated', title: 'Interface', summary: 'Local controls', html: '<output>0</output>', css: '', js: 'const sample = "![file](/Users/me/private.png) [video](/Users/me/private.mp4)";', fallback: '![fallback](/Users/me/fallback.png)' };
  for (const marker of ['```', '~~~', '````']) {
    const message = marker + 'apex-ui\n' + JSON.stringify(card) + '\n' + marker;
    assert.deepEqual(replyImages(message), []);
    assert.deepEqual(replyVideos(message), []);
    assert.deepEqual(replyImages('[result](/a/real.png)\n\n' + message), ['/a/real.png']);
  }
  for (const message of ['~~~apex-ui\n![invalid](/a/secret.png)\nAttached video: /a/secret.mp4\n~~~', '~~~apex-ui\n![partial](/a/secret.png)']) {
    assert.deepEqual(replyImages(message), []);
    assert.deepEqual(replyVideos(message), []);
  }
});

test('songs are attached and linked like pictures and videos', async () => {
  const { attachedAudio, replyAudio, replyImages, replyVideos } = await import('../src/attachments.ts');
  assert.equal(withAttachments('listen', ['/x/take.mp3', '/x/a.m4a', '/x/b.flac', '/x/c.mp4']), 'listen\n\nAttached audio: /x/take.mp3\nAttached audio: /x/a.m4a\nAttached audio: /x/b.flac\nAttached video: /x/c.mp4');
  assert.deepEqual(attachedAudio('hi\n\nAttached audio: /x/take.mp3\nAttached image: /x/a.png'), ['/x/take.mp3']);
  const reply = 'Here is [the song](/Users/me/song.mp3), the [clip](/v/clip.mp4) and ![cover](/v/cover.png).\nAttached audio: /Users/me/song.mp3\nAttached audio: /a/b.wav\n`/code/example.mp3`';
  assert.deepEqual(replyAudio(reply), ['/Users/me/song.mp3', '/a/b.wav']);
  assert.deepEqual(replyVideos(reply), ['/v/clip.mp4']);
  assert.deepEqual(replyImages(reply), ['/v/cover.png']);
  assert.deepEqual(replyAudio('```\nAttached audio: /in/code.mp3\n```'), []);
  assert.deepEqual(replyAudio('[web](https://example.com/a.mp3)'), [], 'web links are not host files');
});
