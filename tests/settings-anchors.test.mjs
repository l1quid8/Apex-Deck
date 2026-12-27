import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { CATALOG_ENTRIES, STUDIO_ANCHORS } from '../src/settingsCatalog.ts';

const dir = new URL('../src/', import.meta.url);
const source = fs.readdirSync(dir).filter((name) => name.endsWith('.tsx')).map((name) => fs.readFileSync(new URL(name, dir), 'utf8')).join('\n');

test('every settings search result leads to a control that exists', () => {
  const lost = CATALOG_ENTRIES.filter(({ section, anchorId }) => section === 'appearance'
    ? !STUDIO_ANCHORS[anchorId]
    : !source.includes(`id="${anchorId}"`) && !source.includes(`'${anchorId}' : undefined`));
  assert.deepEqual(lost.map((entry) => entry.id), []);
});
