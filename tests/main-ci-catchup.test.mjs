import assert from 'node:assert/strict';
import fs from 'node:fs';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import yaml from 'js-yaml';
import { classifyDaemonChanges } from '../scripts/ci-changes.mjs';

const load = (name) => yaml.load(fs.readFileSync(new URL(`../.github/workflows/${name}`, import.meta.url), 'utf8'));
const catchup = load('main-ci-catchup.yml');
const script = catchup.jobs.catchup.steps[0].run;
const SHA = '41702564203e86e178dedda3887abc117a13d246';

/** Run the real step with a fake gh that reports `runs` earlier runs for main's newest commit. */
function runStep(runs) {
  const gh = `gh() {
    case "$*" in
      *commits/main*) echo ${SHA} ;;
      *"head_sha=${SHA}"*) ${runs === null ? 'return 1' : `echo ${runs}`} ;;
      "workflow run daemon.yml --ref main") echo DISPATCHED ;;
      *) echo "unexpected gh $*" >&2; return 1 ;;
    esac
  }\n`;
  return spawnSync('bash', ['-s'], { input: gh + script, encoding: 'utf8', env: { ...process.env, GH_REPO: 'o/r' } });
}

test('a main commit with no run gets one, and a commit that has one is left alone', () => {
  const missing = runStep(0);
  assert.equal(missing.status, 0, missing.stderr);
  assert.match(missing.stdout, /DISPATCHED/);
  const covered = runStep(1);
  assert.equal(covered.status, 0, covered.stderr);
  assert.doesNotMatch(covered.stdout, /DISPATCHED/);
});

test('a failed lookup never dispatches', () => {
  const broken = runStep(null);
  assert.notEqual(broken.status, 0);
  assert.doesNotMatch(broken.stdout, /DISPATCHED/);
});

test('the dispatched daemon run is allowed, permitted, and as full as a push', () => {
  assert.ok('workflow_dispatch' in load('daemon.yml').on);
  assert.deepEqual(catchup.permissions, { actions: 'write', contents: 'read' });
  assert.ok(catchup.on.schedule.length > 0);
  assert.match(script, /select\(\.event == "push" or \.event == "workflow_dispatch"\)/);
  assert.deepEqual(classifyDaemonChanges(null, { event: 'workflow_dispatch' }), classifyDaemonChanges(null, { event: 'push' }));
});
