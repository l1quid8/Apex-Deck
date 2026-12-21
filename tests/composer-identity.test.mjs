import assert from 'node:assert/strict';
import test from 'node:test';
import { composerRef } from '../src/composerIdentity.ts';

const node = () => ({
  id: '', value: 'test draft', selectionStart: 2, selectionEnd: 5,
  removeAttribute(name) { assert.equal(name, 'id'); this.id = ''; },
});
const uuid = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;

test('an old composer retires before a route can reuse the same input', () => {
  const field = node();
  const events = [];
  const bind = entry => events.push([entry === field, field.id]);
  const first = composerRef(bind, true);
  first(field);
  const id = field.id;
  assert.match(id, uuid);
  first(null);
  assert.equal(field.id, '');
  const second = composerRef(bind, true);
  second(field);
  assert.match(field.id, uuid);
  assert.notEqual(field.id, id);
  assert.deepEqual(events, [[true, ''], [false, ''], [true, '']]);
  assert.deepEqual([field.value,field.selectionStart,field.selectionEnd], ['test draft',2,5]);
  second(null);
  assert.equal(field.id, '');
});

test('a dock move, a remount or a disabled route never inherits an identity', () => {
  const editor = node();
  const ref = composerRef(() => {},true);
  ref(editor);
  const old = editor.id;
  const moved = node();
  ref(moved);
  assert.equal(editor.id, '');
  assert.match(moved.id,uuid);
  assert.notEqual(moved.id,old);
  ref(null);
  ref(editor);
  assert.notEqual(editor.id,old);
  ref(null);
  composerRef(() => {},false)(editor);
  assert.equal(editor.id,'');
});
