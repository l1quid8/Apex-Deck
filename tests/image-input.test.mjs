import test from 'node:test';
import assert from 'node:assert/strict';
import { checkingImages, imageInputNotice } from '../src/imageInput.ts';

const roster = [
  ...['Vision', 'Text', 'Custom'].map((name, id) => ({
    id: String(id), display_name: name, can_read_images: name === 'Text',
    backend: { kind: 'open_ai_compatible', model: name },
  })),
  { id: '3', display_name: 'UnlistedAgent', backend: { kind: 'agent', tool: 'codex', model: 'custom-unlisted-model' } },
  { id: '4', display_name: 'TextCodex', backend: { kind: 'agent', tool: 'codex', model: 'o3-mini' } },
];
const lookup = b => ({ image_input: { Vision: true, Text: false }[b.model] });

test('only routed recipients affect an image draft, regardless of legacy profile flags', () => {
  assert.equal(imageInputNotice(['0'], roster, lookup), null);
  const notice = imageInputNotice(['0', '1', '2'], roster, lookup);
  assert.equal(notice.blocked, true);
  assert.match(notice.text, /Text can’t receive images/);
});

test('unknown image support produces no warning banner', () => {
  assert.equal(imageInputNotice(['2'], roster, lookup), null);
  assert.equal(imageInputNotice(['0', '2'], roster, lookup), null);
  assert.equal(imageInputNotice(['3'], roster, lookup), null);
});

test('confirmed non-image agents and pending model lookups still block', () => {
  const codexNotice = imageInputNotice(['4'], roster, lookup);
  assert.equal(codexNotice.blocked, true);
  assert.match(codexNotice.text, /TextCodex can’t receive images/);
  assert.equal(imageInputNotice(['2'], roster, () => null), checkingImages);
});
