import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash, generateKeyPairSync, verify } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { publicKeyObject, rawPublicKey, renderedInstaller, seal } from '../scripts/seal-linux-installer.mjs';
import { planLinuxStable } from '../scripts/stable-linux-release.mjs';

const yaml = createRequire(import.meta.url)('js-yaml');
const text = readFileSync(new URL('../.github/workflows/stable-linux.yml', import.meta.url), 'utf8');
const commit = 'a'.repeat(40);
const green = { id: 1, head_branch: 'main', head_sha: commit, status: 'completed', conclusion: 'success' };
const jobs = ['test (ubuntu-22.04, host)', 'test (ubuntu-22.04-arm, host)', 'build (ubuntu-22.04, x86_64)', 'build (ubuntu-22.04-arm, arm64)', 'changes']
  .map((name) => ({ name, status: 'completed', conclusion: 'success' }));
const jobsWith = (name, conclusion) => ({ 1: jobs.map((job) => (job.name === name ? { ...job, conclusion } : job)) });
const good = { commit, version: '1.2.0', packageVersion: '1.2.0', date: '20261225', keys: { stable: ['S'], nightly: ['N'] }, runs: [green], jobsByRun: { 1: jobs } };

test('plans only a green main commit of the requested version that lists its own Stable key', () => {
  assert.deepEqual(planLinuxStable(good), { commit, version: '1.2.0', date: '20261225' });
  for (const [change, pattern] of [
    [{ packageVersion: '1.1.0' }, /is version 1\.1\.0, not 1\.2\.0/],
    [{ version: '1.2.65536', packageVersion: '1.2.65536' }, /no number above 65535/],
    [{ version: '1.02.0', packageVersion: '1.02.0' }, /must be X\.Y\.Z/],
    [{ version: '1.2' }, /X\.Y\.Z/],
    [{ commit: 'abc' }, /full lowercase SHA/],
    [{ keys: { stable: [], nightly: ['N'] } }, /no Stable publisher key/],
    [{ keys: { nightly: ['N'] } }, /no Stable publisher key/],
    [{ keys: { stable: ['N'], nightly: ['N'] } }, /must not share/],
    [{ runs: [] }, /ran and passed/],
    [{ runs: [{ ...green, head_branch: 'other' }] }, /ran and passed/],
    [{ runs: [{ ...green, head_sha: 'b'.repeat(40) }] }, /ran and passed/],
    // A run that succeeded overall proves nothing when its Linux jobs were skipped or never ran.
    [{ jobsByRun: {} }, /ran and passed/],
    [{ jobsByRun: { 1: [{ name: 'changes', status: 'completed', conclusion: 'success' }] } }, /ran and passed/],
    [{ jobsByRun: jobsWith('test (ubuntu-22.04-arm, host)', 'skipped') }, /ran and passed/],
    [{ jobsByRun: jobsWith('build (ubuntu-22.04-arm, arm64)', 'skipped') }, /ran and passed/],
    [{ jobsByRun: jobsWith('test (ubuntu-22.04, host)', 'failure') }, /ran and passed/],
    [{ jobsByRun: { 1: jobs.filter((job) => !job.name.includes('-arm')) } }, /ran and passed/],
    // A newer failed run outweighs an older green one.
    [{ runs: [green, { ...green, id: 2, conclusion: 'failure' }], jobsByRun: { 1: jobs, 2: jobsWith('test (ubuntu-22.04, host)', 'failure')[1] } }, /ran and passed/],
  ]) assert.throws(() => planLinuxStable({ ...good, ...change }), pattern);
});

test('the workflow starts by hand on main, signs only with the Stable key, and never publishes', () => {
  const workflow = yaml.load(text);
  assert.deepEqual(Object.keys(workflow.on), ['workflow_dispatch']);
  assert.deepEqual(Object.keys(workflow.jobs), ['plan', 'build', 'sign', 'verify']);
  assert.equal(workflow.jobs.plan.if, "github.ref == 'refs/heads/main'");
  assert.deepEqual(text.match(/secrets\.\w+/g), ['secrets.LINUX_STABLE_SIGNING_KEY']);
  assert.doesNotMatch(text, /LINUX_NIGHTLY_SIGNING_KEY|linux-nightly-signing|--channel nightly/);
  assert.doesNotMatch(text, /contents: write|gh release|publish --|git push/);
  const { sign, ...others } = workflow.jobs;
  assert.equal(sign.environment, 'linux-stable-signing');
  assert.match(JSON.stringify(sign.steps), /secrets\.LINUX_STABLE_SIGNING_KEY/);
  for (const [name, job] of Object.entries(others)) {
    assert.doesNotMatch(JSON.stringify(job), /secrets\./, name);
    assert.equal(job.environment, undefined, name);
  }
  assert.doesNotMatch(JSON.stringify(sign.steps), /npm |cargo |npx /);
  for (const step of sign.steps.filter((row) => row.uses)) assert.match(step.uses, /@[0-9a-f]{40}$/, `${step.uses} is pinned`);
  assert.equal(sign.steps[0].with.ref, '${{ github.sha }}');
  assert.equal(workflow.jobs.build.env.APEX_CHANNEL, 'stable');
  const opened = workflow.jobs.build.steps.findIndex((step) => step.run?.includes('scripts/open-linux-appimage.sh'));
  assert.ok(opened > workflow.jobs.build.steps.findIndex((step) => step.run === 'npm run desktop:linux'), 'the finished app is opened');
  assert.equal(workflow.jobs.build.steps[opened]['continue-on-error'], undefined);
  assert.deepEqual(sign.needs, ['plan', 'build']);
  assert.equal(workflow.jobs.build.env.APEX_BUILD_NUMBER, undefined);
});

/** Run the workflow's own signing step in a scratch repository, with the given secret and committed keys. */
function runSigningStep({ secret, keys }) {
  const dir = mkdtempSync(path.join(tmpdir(), 'stable-sign-'));
  const here = path.resolve(import.meta.dirname, '..');
  const repo = path.join(dir, 'repo');
  const files = ['desktop/channels.json', 'scripts/linux-installer/apex-deck-install.sh', 'scripts/seal-linux-installer.mjs'];
  for (const file of files) {
    mkdirSync(path.dirname(path.join(repo, file)), { recursive: true });
    writeFileSync(path.join(repo, file), readFileSync(path.join(here, file)));
  }
  mkdirSync(path.join(repo, 'crates/apex-provenance'), { recursive: true });
  writeFileSync(path.join(repo, 'crates/apex-provenance/linux-publisher-keys.json'), JSON.stringify(keys));
  const git = (...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.test', '-c', 'commit.gpgsign=false', ...args], { cwd: repo, encoding: 'utf8' }).trim();
  git('init', '-q'); git('add', '-A'); git('commit', '-qm', 'planned');
  const sha = git('rev-parse', 'HEAD');

  const top = 'Apex-Deck_1.2.0_x86_64.linux-installer';
  const root = path.join(dir, 'tree', top);
  mkdirSync(path.join(root, 'release'), { recursive: true });
  const payload = Buffer.from('payload bytes');
  writeFileSync(path.join(root, 'release/payload.tar'), payload);
  writeFileSync(path.join(root, 'release/manifest.json'), JSON.stringify({ version: '1.2.0', commit: sha, channel: 'stable', arch: 'x64', protocol: 1,
    evaluation: false, archiveSize: payload.length, archiveSha256: createHash('sha256').update(payload).digest('hex'), files: [{ path: 'apex-deck' }] }));
  writeFileSync(path.join(root, 'apex-deck-install'), renderedInstaller('stable', 'x64'), { mode: 0o755 });
  mkdirSync(path.join(repo, 'unsigned'));
  execFileSync('tar', ['--create', '--file', path.join(repo, 'unsigned', `${top}.unsigned.tar`), '--sort=name', '--owner=0', '--group=0', '--numeric-owner', '-C', path.join(dir, 'tree'), top]);

  const step = yaml.load(text).jobs.sign.steps.find((row) => row.env?.SIGNING_KEY);
  const temp = path.join(dir, 'runner');
  mkdirSync(temp);
  const result = { dir, top, status: 0, output: '' };
  try {
    result.output = execFileSync('bash', ['-c', step.run], { cwd: repo, encoding: 'utf8', stdio: 'pipe', env: { PATH: process.env.PATH, HOME: dir, RUNNER_TEMP: temp,
      SIGNING_KEY: secret, COMMIT: sha, VERSION: '1.2.0', DATE: '20261225', ARCH: 'x86_64', INSTALLER_ARCH: 'x64' } });
  } catch (error) { result.status = error.status; result.output = error.stderr; }
  assert.equal(existsSync(path.join(temp, 'linux-stable-signing.pem')), false, 'the key file never outlives the step');
  result.sealed = path.join(repo, 'sealed');
  return result;
}

test('the signing step signs with the listed Stable key and stops for a missing, unlisted or Nightly key', { skip: process.platform !== 'linux' }, () => {
  const stable = generateKeyPairSync('ed25519').privateKey;
  const nightly = generateKeyPairSync('ed25519').privateKey;
  const pem = (key) => key.export({ type: 'pkcs8', format: 'pem' });
  const keys = { stable: [rawPublicKey(stable)], nightly: [rawPublicKey(nightly)] };
  const dirs = [];
  const attempt = (options) => { const result = runSigningStep(options); dirs.push(result.dir); return result; };
  try {
    const ok = attempt({ secret: pem(stable), keys });
    assert.equal(ok.status, 0, ok.output);
    execFileSync('tar', ['-xf', path.join(ok.sealed, `${ok.top}.tar`), '-C', ok.dir]);
    const read = (name) => readFileSync(path.join(ok.dir, ok.top, 'release', name));
    assert.ok(verify(null, read('manifest.json'), publicKeyObject(keys.stable[0]), read('manifest.sig')));

    for (const [secret, committed, pattern] of [
      ['', keys, /LINUX_STABLE_SIGNING_KEY is not set/],
      ['-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2Vw', keys, /not a complete PEM private key/],
      [pem(nightly), keys, /not a stable publisher key/],
      [pem(generateKeyPairSync('ed25519').privateKey), keys, /not a stable publisher key/],
      [pem(stable), { ...keys, stable: [] }, /not a stable publisher key/],
    ]) {
      const refused = attempt({ secret, keys: committed });
      assert.notEqual(refused.status, 0);
      assert.match(refused.output, pattern);
      assert.doesNotMatch(refused.output, /PRIVATE KEY/);
      assert.equal(existsSync(refused.sealed), false, 'nothing is signed');
    }
  } finally { for (const dir of dirs) rmSync(dir, { recursive: true, force: true }); }
});

test('a Stable key cannot seal a Nightly build', { skip: process.platform !== 'linux' }, () => {
  const dir = mkdtempSync(path.join(tmpdir(), 'stable-sign-'));
  try {
    const { privateKey } = generateKeyPairSync('ed25519');
    const keyPath = path.join(dir, 'key.pem');
    writeFileSync(keyPath, privateKey.export({ type: 'pkcs8', format: 'pem' }), { mode: 0o600 });
    const keysFile = path.join(dir, 'keys.json');
    writeFileSync(keysFile, JSON.stringify({ stable: [rawPublicKey(privateKey)], nightly: [] }));
    assert.throws(() => seal({ unsigned: 'none', keyPath, out: dir, keysFile, channel: 'nightly', version: '1.2.0', commit, arch: 'x64', buildNumber: 1,
      appImage: 'Apex-Deck-Nightly_20261225_aaaaaaa_x86_64.AppImage', date: '20261225' }), /not a nightly publisher key/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
