import test from 'node:test';
import assert from 'node:assert/strict';
import { classifyMediaUrl, messageMediaLinks } from '../src/media/links.ts';
import { EMBED_FRAME_ORIGINS, parseSafeHttpsUrl, resolveProvider } from '../src/media/providers.ts';

test('resolves all five allowlisted providers to their official embed URLs', () => {
  const yt = resolveProvider('https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s');
  assert.equal(yt?.provider, 'youtube');
  assert.equal(yt?.site, 'YouTube');
  assert.equal(yt?.embedUrl, 'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=90');
  assert.equal(yt?.referrerPolicy, 'strict-origin-when-cross-origin');
  assert.equal(yt?.sandbox, 'allow-scripts allow-same-origin allow-presentation');

  const ytShort = resolveProvider('https://youtu.be/dQw4w9WgXcQ?t=42');
  assert.equal(ytShort?.embedUrl, 'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=42');

  const ytShorts = resolveProvider('https://youtube.com/shorts/dQw4w9WgXcQ');
  assert.equal(ytShorts?.label, 'Short');
  assert.equal(ytShorts?.embedUrl, 'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ');

  const ytLive = resolveProvider('https://m.youtube.com/live/dQw4w9WgXcQ');
  assert.equal(ytLive?.label, 'Live');

  const ytList = resolveProvider('https://www.youtube.com/playlist?list=PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj');
  assert.equal(ytList?.embedUrl, 'https://www.youtube-nocookie.com/embed/videoseries?list=PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj');

  const sp = resolveProvider('https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abcdef');
  assert.equal(sp?.provider, 'spotify');
  assert.equal(sp?.site, 'Spotify');
  assert.equal(sp?.label, 'Track');
  assert.equal(sp?.embedUrl, 'https://open.spotify.com/embed/track/4cOdK2wGLETKBW3PvgPWqT');
  assert.equal(sp?.layout, 'compact');
  assert.ok(sp?.previewNote);

  const spIntl = resolveProvider('https://open.spotify.com/intl-de/album/1DFixLWuPkv3KT3TnV35m3');
  assert.equal(spIntl?.embedUrl, 'https://open.spotify.com/embed/album/1DFixLWuPkv3KT3TnV35m3');
  assert.equal(spIntl?.layout, 'tall');

  const vm = resolveProvider('https://vimeo.com/76979871');
  assert.equal(vm?.provider, 'vimeo');
  assert.equal(vm?.embedUrl, 'https://player.vimeo.com/video/76979871?dnt=1');

  const vmUnlisted = resolveProvider('https://vimeo.com/76979871/abcdef1234');
  assert.equal(vmUnlisted?.embedUrl, 'https://player.vimeo.com/video/76979871?h=abcdef1234&dnt=1');

  const sc = resolveProvider('https://soundcloud.com/forss/flickermood');
  assert.equal(sc?.provider, 'soundcloud');
  assert.equal(sc?.embedUrl, 'https://w.soundcloud.com/player/?url=https%3A%2F%2Fsoundcloud.com%2Fforss%2Fflickermood&auto_play=false&show_teaser=false&visual=false');
  assert.equal(sc?.layout, 'compact');

  const scSet = resolveProvider('https://soundcloud.com/forss/sets/soulhack');
  assert.equal(scSet?.layout, 'tall');

  const am = resolveProvider('https://music.apple.com/us/album/random-access-memories/617154241?i=617154366');
  assert.equal(am?.provider, 'apple-music');
  assert.equal(am?.site, 'Apple Music');
  assert.equal(am?.embedUrl, 'https://embed.music.apple.com/us/album/random-access-memories/617154241?i=617154366');
  assert.equal(am?.layout, 'compact');
  assert.ok(am?.previewNote);

  const amAlbum = resolveProvider('https://music.apple.com/us/album/random-access-memories/617154241');
  assert.equal(amAlbum?.layout, 'tall');

  for (const resolved of [yt, sp, vm, sc, am]) {
    assert.ok(resolved);
    assert.ok(EMBED_FRAME_ORIGINS.includes(new URL(resolved.embedUrl).origin));
    assert.doesNotMatch(resolved.sandbox, /allow-top-navigation|allow-popups/);
  }
});

test('refuses look-alike hosts, user:pass@ tricks, unusual ports, redirectors and non-https schemes', () => {
  const refused = [
    // Non-https schemes
    'http://www.youtube.com/watch?v=dQw4w9WgXcQ',
    'http://cdn.example.com/song.mp3',
    'javascript:alert(1)//https://www.youtube.com/watch?v=dQw4w9WgXcQ',
    'data:text/html,<script>alert(1)</script>.mp4',
    'blob:https://example.com/video.mp4',
    'file:///Users/me/song.mp3',
    'ftp://cdn.example.com/clip.mp4',
    'app://deck/image.png',

    // Look-alike hosts
    'https://youtube.com.evil.com/watch?v=dQw4w9WgXcQ',
    'https://notyoutube.com/watch?v=dQw4w9WgXcQ',
    'https://www.youtube-nocookie.com.attacker.tld/embed/dQw4w9WgXcQ',
    'https://open.spotify.com.evil.org/track/4cOdK2wGLETKBW3PvgPWqT',
    'https://vimeo.com.evil.com/76979871',
    'https://soundcloud.com.phish.net/artist/track',
    'https://music.apple.com.evil.com/us/album/x/617154241',
    'https://xn--youtub-e2a.com/watch?v=dQw4w9WgXcQ',
    'https://youtu.be.evil.com/dQw4w9WgXcQ',

    // user:pass@ and backslash authority tricks
    'https://www.youtube.com@evil.com/watch?v=dQw4w9WgXcQ',
    'https://user:pass@www.youtube.com/watch?v=dQw4w9WgXcQ',
    'https://user@cdn.example.com/song.mp3',
    'https://user:pass@cdn.example.com/clip.mp4',
    'https://www.youtube.com\\@evil.com/watch?v=dQw4w9WgXcQ',

    // Unusual and explicit ports
    'https://www.youtube.com:8443/watch?v=dQw4w9WgXcQ',
    'https://www.youtube.com:443/watch?v=dQw4w9WgXcQ',
    'https://cdn.example.com:8080/video.mp4',
    'https://cdn.example.com:443/song.mp3',

    // Redirectors and shorteners
    'https://bit.ly/3abc123',
    'https://bit.ly/trick.mp4',
    'https://t.co/xyz.mp3',
    'https://tinyurl.com/clip.png',
    'https://on.soundcloud.com/AbCdE',
    'https://spotify.link/AbCdE',
    'https://spoti.fi/AbCdE',
    'https://apple.co/AbCdE',
    'https://www.youtube.com/redirect?q=https://cdn.example.com/song.mp3',
    'https://www.google.com/url?q=https://www.youtube.com/watch?v=dQw4w9WgXcQ',
    'https://w.soundcloud.com/player/?url=https://evil.com/x',

    // Local / IP / internal hosts
    'https://localhost/video.mp4',
    'https://127.0.0.1/video.mp4',
    'https://169.254.169.254/pic.png',
    'https://[::1]/song.mp3',
    'https://mybox.local/song.mp3',

    // Non-media pages and query-extension spoofing
    'https://example.com/page',
    'https://example.com/download?file=song.mp3',
    'https://example.com/viewer#clip.mp4',
    'https://cdn.example.com/vector.svg',
    'https://soundcloud.com/discover/sets',
    'https://soundcloud.com/settings/account',
    'https://www.youtube.com/watch?v=too-short',
    'https://open.spotify.com/user/alice',
  ];

  for (const bad of refused) {
    assert.equal(classifyMediaUrl(bad), null, `expected refusal for: ${bad}`);
  }
  assert.equal(parseSafeHttpsUrl('https://example.com/a\nb.mp4'), null);
});

test('extracts direct media and provider links while skipping code blocks, inline code and apex-ui cards', () => {
  const message = [
    'Check out this song: https://cdn.example.com/audio/demo.mp3.',
    'And [watch this clip](https://youtu.be/dQw4w9WgXcQ) or https://cdn.example.com/img/cover.webp?w=800',
    'Inline code must be ignored: `https://cdn.example.com/ignored.mp4` and ``https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT``',
    '```ts',
    'const sample = "https://cdn.example.com/codeblock.mp4";',
    'const yt = "https://www.youtube.com/watch?v=9bZkp7q19f0";',
    '```',
    '~~~',
    'https://vimeo.com/76979871',
    '~~~',
    '```apex-ui',
    '{"schemaVersion":1,"kind":"bars","cardId":"x","title":"t","summary":"https://cdn.example.com/in-card.png","unit":"m","points":[{"label":"a","value":1},{"label":"b","value":2}]}',
    '```',
    'Redirect query must not leak inner link: https://evil.com/go?to=https://www.youtube.com/watch?v=9bZkp7q19f0',
    'Duplicate YouTube by canonical embed: https://www.youtube.com/watch?v=dQw4w9WgXcQ',
  ].join('\n');

  const items = messageMediaLinks(message);
  assert.equal(items.length, 3);

  assert.deepEqual(items[0].ref, { kind: 'audio', url: 'https://cdn.example.com/audio/demo.mp3' });
  assert.equal(items[0].site, 'cdn.example.com');
  assert.equal(items[0].title, 'demo.mp3');

  assert.deepEqual(items[1].ref, { kind: 'embed', url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ' });
  assert.equal(items[1].site, 'YouTube');
  assert.equal(items[1].title, 'watch this clip');

  assert.deepEqual(items[2].ref, { kind: 'image', url: 'https://cdn.example.com/img/cover.webp?w=800' });
  assert.equal(items[2].site, 'cdn.example.com');
  assert.equal(items[2].title, 'cover.webp');
});

test('unclosed fences and apex-ui cards still suppress links after them', () => {
  const unclosedCard = 'Before https://cdn.example.com/ok.png\n```apex-ui\n{"url":"https://cdn.example.com/no.png"}';
  const items = messageMediaLinks(unclosedCard);
  assert.equal(items.length, 1);
  assert.equal(items[0].ref.kind, 'image');

  const unclosedCode = '```\nhttps://www.youtube.com/watch?v=dQw4w9WgXcQ';
  assert.deepEqual(messageMediaLinks(unclosedCode), []);
});
