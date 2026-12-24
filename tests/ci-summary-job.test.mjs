import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { load } from 'js-yaml';

test('daemon CI always summarizes every other job', () => {
  const workflow = readFileSync(new URL('../.github/workflows/daemon.yml', import.meta.url), 'utf8');
  const { jobs } = load(workflow);
  const { 'all-checks-passed': summary, ...otherJobs } = jobs;

  assert.ok(summary, 'daemon CI must define all-checks-passed');
  assert.equal(summary.if, 'always()');
  assert.deepEqual([...summary.needs].sort(), Object.keys(otherJobs).sort());
});

test('Windows Rust jobs partition the same packages with complementary libtest filters', () => {
  const { jobs } = load(readFileSync(new URL('../.github/workflows/daemon.yml', import.meta.url), 'utf8'));
  const command = 'cargo test --locked --no-fail-fast -p apex-core -p apex-adapters -p apex-host -- ';
  const filters = ['assistant_service::tests::', 'thread_git::tests::'];
  for (const [name, args] of [
    ['test-windows', filters.map((filter) => '--skip ' + filter)],
    ['test-windows-checks', filters],
  ]) {
    const job = jobs[name];
    assert.equal(job.if, "needs.changes.outputs.rust == 'true'");
    const steps = job.steps.filter((step) => step.run?.startsWith(command));
    assert.equal(steps.length, 1);
    assert.equal(steps[0].run, command + args.join(' '));
    assert.equal(steps[0].env.RUST_MIN_STACK, '8388608');
    assert.equal(steps[0].if, '${{ !cancelled() }}');
  }
});

test('the Linux and macOS host suite runs with the same stack as Windows', () => {
  const { jobs } = load(readFileSync(new URL('../.github/workflows/daemon.yml', import.meta.url), 'utf8'));
  const steps = jobs.test.steps.filter((step) => step.if === "matrix.suite == 'host'");
  assert.equal(steps.length, 1);
  assert.equal(steps[0].run, 'cargo test --locked -p apex-core -p apex-adapters -p apex-host');
  assert.equal(steps[0].env?.RUST_MIN_STACK, '8388608');
});
