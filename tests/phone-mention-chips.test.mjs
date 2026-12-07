import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const appPath = 'src/phone/PhoneApp.tsx';
const cssPath = 'src/phone/phone.css';

/** The mention picker block, from the listbox down to the end of its map. */
function mentionBlock(app) {
  const start = app.indexOf('ph-mentions composer-bots');
  assert.ok(start > 0, 'the mention picker is still rendered');
  return app.slice(start, start + 2000);
}

test('composer mention chips use plain @everyone text and themed chip classes', () => {
  const app = fs.readFileSync(appPath, 'utf8');
  const css = fs.readFileSync(cssPath, 'utf8');

  // @everyone in crew bar should be plain text @everyone
  assert.match(app, /chip-label.*@everyone/, 'crew bar renders @everyone as plain text');

  // mention picker should not use ph-mention-all icon for everyone
  assert.doesNotMatch(app, /ph-mention-all.*@.*Everyone[\s\S]*?pick\.id === "all"/, 'no icon check is too brittle');
  // Instead ensure the mention picker branch for all uses @everyone string
  assert.match(mentionBlock(app), /@everyone/, 'mention picker uses @everyone plain text');

  // Ensure old icon span for everyone is removed in mention picker context (no <span class="ph-mention-all" aria-hidden="true">@</span> + Everyone)
  // The old pattern still exists in css but shouldn't be used for everyone label in JS
  assert.equal(app.includes('<span className="ph-mention-all"'), false, 'mention picker does not render ph-mention-all icon for everyone');

  // CSS should theme mention chips via composer-bots
  assert.match(css, /\.ph-mentions\.composer-bots\[data-chip-style\].*ph-mention\.chip/, 'mention chips themed via chip-style');
  assert.match(css, /\.ph-crew-control.*ph-crew-chip/, 'controls match theme with neutral colors');
});

test('the @ list is the live roster, not unstarted copies', () => {
  const app = fs.readFileSync(appPath, 'utf8');

  // Both the desktop and the phone hand the picker the roster, so no "-2 · new copy" rows.
  assert.doesNotMatch(app, /withNewCopyPicks/, 'the phone does not offer unstarted copies');
  assert.match(app, /mentionPeople=\{[^}]*copiesUnderOriginals\(openRoom\.participants\)/, 'the phone lists the roster, copies under their originals');

  const desktop = fs.readFileSync('src/ChatPane.tsx', 'utf8');
  assert.doesNotMatch(desktop, /withNewCopyPicks/, 'the desktop does not offer unstarted copies');
  assert.match(desktop, /mentionPeople = useMemo\(\(\) => copiesUnderOriginals\(participants\)/, 'the desktop lists the roster, copies under their originals');
});

test('a mention chip never shows a synthetic pick id', () => {
  const app = fs.readFileSync(appPath, 'utf8');
  const block = mentionBlock(app);

  // A pick that is not a live participant (a "new-copy:<orig>" entry) resolves to its
  // original for the look, and names itself from the pick's detail — never from pick.id.
  assert.match(block, /pick\.id\.startsWith\("new-copy:"\)/, 'synthetic new-copy ids are recognised');
  assert.match(block, /props\.participants\.find\(\(participant\) => participant\.id === pick\.id\)/, 'a live participant wins');
  assert.match(block, /pick\.detail \|\| pick\.label/, 'the label falls back to the pick detail');
  assert.equal(/chip-label">\{pick\.id\}/.test(block), false, 'never renders pick.id as the chip label');
  assert.equal(/chip-label">\{who ? who\.display_name/.test(block), false, 'no bare display_name fallback that can print an id');
});

test('chip style preview exists in phone settings', () => {
  const app = fs.readFileSync(appPath, 'utf8');
  assert.match(app, /Agent chip style/, 'settings has agent chip style section');
  assert.match(app, /ChipStylePicker/, 'settings renders ChipStylePicker preview');
});
