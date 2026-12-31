import assert from 'node:assert/strict';
import test from 'node:test';
import { createElement, useState } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { usePhoneSending } from '../src/phone/usePhoneSending.ts';

// Run each step on a fresh React render while keeping the same hook instance.
function runSteps(steps) {
  function Probe() {
    const [index, advance] = useState(0);
    const [key, check] = steps[index];
    check(usePhoneSending(key));
    if (index + 1 < steps.length) advance(index + 1);
    return null;
  }
  renderToStaticMarkup(createElement(Probe));
}

test('send admission is synchronous and the active key determines the pending indicator', () => {
  let first, second;
  runSteps([
    ['mac:chat', ({ sending, begin, isSending }) => {
      assert.equal(sending, false);
      first = begin('mac:chat');
      assert.equal(isSending('mac:chat'), true);
      assert.equal(begin('mac:chat'), null);
    }],
    ['pc:chat', ({ sending, begin }) => {
      assert.equal(sending, false);
      second = begin('pc:chat');
    }],
    ['mac:chat', ({ sending }) => {
      assert.equal(sending, true);
      first.release();
    }],
    ['pc:chat', ({ sending, isSending }) => {
      assert.equal(sending, true);
      assert.equal(isSending('mac:chat'), false);
      second.release();
    }],
    ['pc:chat', ({ sending }) => assert.equal(sending, false)],
  ]);
});

test('a send holds both draft and room keys and stale cleanup cannot release another send', () => {
  let draft, other, replacement;
  runSteps([
    ['draft', ({ begin, isSending }) => {
      draft = begin('draft');
      other = begin('other');
      assert.equal(draft.reserve('room'), true);
      assert.equal(draft.reserve('room'), true);
      assert.equal(other.reserve('room'), false);
      assert.equal(isSending('other'), true);
      assert.equal(begin('draft'), null);
      assert.equal(begin('room'), null);
    }],
    ['room', ({ sending, begin, isSending }) => {
      assert.equal(sending, true);
      draft.release();
      assert.equal(isSending('draft'), false);
      assert.equal(isSending('room'), false);
      assert.equal(isSending('other'), true);
      replacement = begin('room');
      draft.release();
      assert.equal(draft.reserve('draft'), false);
      other.release();
    }],
    ['room', ({ sending }) => {
      assert.equal(sending, true);
      replacement.release();
    }],
    ['room', ({ sending }) => assert.equal(sending, false)],
  ]);
});
