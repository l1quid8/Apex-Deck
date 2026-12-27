import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

// Desktop settings: SitePermissions and DataSection must tell the user when a
// lookup fails, offer Retry, and never swallow errors silently.
const source = readFileSync(new URL('../src/SettingsPage.tsx', import.meta.url), 'utf8');

function block(startMarker, endMarker) {
  const start = source.indexOf(startMarker);
  assert.ok(start >= 0, `missing marker: ${startMarker}`);
  const end = source.indexOf(endMarker, start);
  assert.ok(end > start, `missing end marker: ${endMarker}`);
  return source.slice(start, end);
}

const sitePermissions = block('function SitePermissions()', 'function errorMessage(');
const dataSection = block('function SavedWorkRow(', 'function AboutSection(');

const has = (text, needle, label) => assert.ok(text.includes(needle), `${label}: expected ${needle}`);
const hasNot = (text, needle, label) => assert.ok(!text.includes(needle), `${label}: unexpected ${needle}`);

test('site permissions surface a lookup failure with a Retry button instead of hiding the card', () => {
  has(sitePermissions, 'setStatus("error")', 'lookup failure sets an error state');
  has(sitePermissions, 'setError(errorMessage(err))', 'the failure reason is kept for display');
  has(sitePermissions, 'role="alert"', 'the failure is announced');
  has(sitePermissions, 'setAttempt((n) => n + 1)', 'Retry re-runs the lookup');
  has(sitePermissions, '[browser, attempt]', 'the retry counter is an effect dependency');
  hasNot(sitePermissions, '.catch(() => {})', 'lookup errors are no longer swallowed');
  has(sitePermissions, 'if (!rows.length) return null;', 'an empty list after a successful load stays quiet');
});

test('removing a site permission disables the row, keeps it on failure, and names the site', () => {
  has(sitePermissions, 'setRemoving(key)', 'pending state is tracked per row');
  has(sitePermissions, 'disabled={removing === `${row.origin} ${row.kind}`}', 'the pending row cannot be clicked twice');
  has(sitePermissions, 'Could not remove ${permissionKindLabel(row.kind)} for ${row.origin}', 'failure text names the permission and site');
  has(sitePermissions, 'aria-label={`Remove ${permissionKindLabel(row.kind)} permission for ${row.origin}`}', 'each Remove button has a distinct accessible name');
});

test('the saved work folder shows loading, error and Retry, and reports open failures', () => {
  has(dataSection, 'setFolderState("error")', 'a failed folder lookup sets an error state');
  has(dataSection, 'setFolderState("loading")', 'a pending lookup shows a loading state');
  has(dataSection, 'setFolderAttempt((n)=>n+1)', 'Retry re-runs the folder lookup');
  has(dataSection, '[backend, folderAttempt]', 'the folder effect depends on backend and the retry counter');
  hasNot(dataSection, '.catch(()=>{})', 'open failures are no longer swallowed');
  has(dataSection, 'Could not open the folder.', 'a failed open shows an inline message');
  has(dataSection, 'Could not find the saved work folder.', 'a failed lookup explains itself');
});
