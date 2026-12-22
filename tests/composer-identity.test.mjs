import assert from 'node:assert/strict';
import test from 'node:test';
import { composerRef } from '../src/composerIdentity.ts';

const parentElement = {};
const label = () => ({ current: {
  id:'', parentElement, hidden:true, textContent:'Message the room',
  removeAttribute(name) { assert.equal(name,'id'); this.id = ''; },
} });
const node = () => ({
  id: '', value: 'test draft', selectionStart: 2, selectionEnd: 5, parentElement,
  attributes: new Map([['aria-label','Message the room']]),
  getAttribute(name) { return this.attributes.get(name) ?? null; },
  setAttribute(name,value) { assert.equal(name,'aria-labelledby'); this.attributes.set(name,value); },
  removeAttribute(name) {
    if (name === 'id') this.id = '';
    else { assert.equal(name,'aria-labelledby'); this.attributes.delete(name); }
  },
});
const uuid = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;

test('an old composer retires before a route can reuse the same input', () => {
  const field = node();
  const events = [];
  const bind = entry => events.push([entry === field, field.id]);
  const name = label();
  const first = composerRef(bind, true, name);
  first(field);
  const id = field.id;
  assert.match(id, uuid);
  assert.ok(name.current.id && name.current.id !== id);
  assert.equal(field.getAttribute('aria-labelledby'),name.current.id);
  const old = name.current.id;
  first(null);
  assert.equal(field.id, '');
  assert.equal(name.current.id,'');
  assert.equal(field.getAttribute('aria-labelledby'),null);
  const second = composerRef(bind, true, name);
  second(field);
  assert.match(field.id, uuid);
  assert.notEqual(field.id, id);
  assert.notEqual(name.current.id,old);
  assert.equal(field.getAttribute('aria-labelledby'),name.current.id);
  assert.deepEqual(events, [[true, ''], [false, ''], [true, '']]);
  assert.deepEqual([field.value,field.selectionStart,field.selectionEnd], ['test draft',2,5]);
  second(null);
  assert.equal(field.id, '');
});

test('a dock move, a remount or a disabled route never inherits an identity', () => {
  const editor = node();
  const ref = composerRef(() => {},true,label());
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
  composerRef(() => {},false,label())(editor);
  assert.equal(editor.id,'');
});

test('a missing, unrelated or ambiguous name leaves the field unbound', () => {
  for (const change of ['absent','foreign','label','hidden','id','owned']) {
    const field = node(), name = label();
    if (change === 'absent') name.current = null;
    if (change === 'foreign') name.current.parentElement = {};
    if (change === 'label') name.current.textContent = 'Other';
    if (change === 'hidden') name.current.hidden = false;
    if (change === 'id') name.current.id = 'existing';
    if (change === 'owned') field.attributes.set('aria-labelledby','existing');
    const ref = composerRef(() => {},true,name);
    ref(field);
    assert.equal(field.id,'',change);
    ref(null);
    if (change === 'owned') assert.equal(field.getAttribute('aria-labelledby'),'existing');
    if (change === 'id') assert.equal(name.current.id,'existing');
  }
});

test('retiring the old ref leaves replacement attributes intact', () => {
  const field = node(), name = label();
  const ref = composerRef(() => {},true,name);
  ref(field);
  const old = name.current;
  field.id = 'replacement';
  old.id = 'new-label';
  field.attributes.set('aria-labelledby','new-label');
  name.current = null;
  ref(null);
  assert.equal(field.id,'replacement');
  assert.equal(old.id,'new-label');
  assert.equal(field.getAttribute('aria-labelledby'),'new-label');
});
