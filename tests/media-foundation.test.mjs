import test from 'node:test';
import assert from 'node:assert/strict';
import { isAudio, mediaKey, mediaKind, mediaName, mediaType } from '../src/media/kinds.ts';
import { claimPlayback, releasePlayback } from '../src/media/playback.ts';

test('a file name says what kind of media it is', () => {
  assert.equal(mediaKind('/a/shot.PNG'), 'image');
  assert.equal(mediaKind('/a/clip.mov'), 'video');
  assert.equal(mediaKind('/a/song.mp3'), 'audio');
  assert.equal(mediaKind('https://example.com/track.m4a?token=1#t=3'), 'audio');
  assert.equal(mediaKind('/a/notes.txt'), null);
  assert.equal(mediaKind('/a/mp3'), null);
  assert.equal(isAudio('take.FLAC'), true);
});

test('a media file loads as its own content type', () => {
  assert.equal(mediaType('song.mp3'), 'audio/mpeg');
  assert.equal(mediaType('voice.m4a'), 'audio/mp4');
  assert.equal(mediaType('clip.mov'), 'video/quicktime');
  assert.equal(mediaType('shot.jpg'), 'image/jpeg');
  assert.equal(mediaType('notes.txt'), 'application/octet-stream');
});

test('media is named by its file, and an embed by its site', () => {
  assert.equal(mediaName({ kind: 'audio', path: '/lib/My%20Song.mp3' }), 'My Song.mp3');
  assert.equal(mediaName({ kind: 'video', url: 'https://cdn.example.com/a/clip.mp4?x=1' }), 'clip.mp4');
  assert.equal(mediaName({ kind: 'embed', url: 'https://www.youtube.com/watch?v=abc' }), 'youtube.com');
});

test('the same media has the same key, and different readers differ', () => {
  assert.equal(mediaKey({ kind: 'image', path: '/a.png' }), mediaKey({ kind: 'image', path: '/a.png', by: null }));
  assert.notEqual(mediaKey({ kind: 'image', path: '/a.png', by: 'Forge' }), mediaKey({ kind: 'image', path: '/a.png' }));
  assert.notEqual(mediaKey({ kind: 'video', url: 'https://x/a.mp4' }), mediaKey({ kind: 'embed', url: 'https://x/a.mp4' }));
});

test('starting one player pauses the one before it', () => {
  const paused = [];
  const player = (name) => ({ pause: () => paused.push(name) });
  const first = player('first'), second = player('second');
  claimPlayback(first);
  claimPlayback(first);
  assert.deepEqual(paused, []);
  claimPlayback(second);
  assert.deepEqual(paused, ['first']);
  releasePlayback(second);
  claimPlayback(first);
  assert.deepEqual(paused, ['first'], 'a player that already stopped is not paused again');
  releasePlayback(first);
});
