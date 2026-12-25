import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { transform } from 'sucrase';
const source = fs.readFileSync(new URL('../src/ChatPane.tsx', import.meta.url), 'utf8');
const start = source.indexOf('transcriptMounted.current && <StillWhileTyping');
const expression = source.slice(start, source.indexOf('\n        })} />}', start) + '\n        })} />'.length);
const compiled = transform(`return (${expression});`, { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const render = new Function('transcriptMounted', 'entries', 'React', 'typing', 'busy', 'dividerAt', 'StillWhileTyping', compiled);
const React = { createElement: (part, props) => part(props) };
const draw = (mounted, entries) => render(mounted, entries, React, false, false, null, ({ draw }) => draw());
test('unvisited saved chats defer transcript rows; hydrated panes keep their DOM', () => {
  let rows = 0;
  const entries = { flatMap: () => { rows++; return 'rendered'; } };
  draw({ current: false }, entries);
  assert.equal(rows, 0, 'hidden chats must not construct Markdown and attachment rows at startup');
  assert.equal(draw({ current: true }, entries), 'rendered');
  assert.equal(rows, 1);
});
